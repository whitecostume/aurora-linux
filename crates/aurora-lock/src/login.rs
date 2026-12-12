//! Greeter-only authentication. A desktop lock never supplies credentials to
//! another account, nor does a successful greeter request unlock a desktop.
use std::{
    env,
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use aurora_common::accounts::{LocalLoginAccount, local_login_accounts};
use serde_json::{Value, json};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    zvariant::OwnedObjectPath,
};
use zeroize::Zeroizing;

const LOGIN: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";
const SELF: &str = "/org/freedesktop/login1/session/self";
// tty6 is the recovery console. Keep one VT for the chooser even when all
// desktop slots are occupied so a locked user can always return.
const LAST_VT: u32 = 5;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Started,
    Switched,
    Rejected,
}

pub enum Action {
    Switch,
    Back,
    Resume(u32),
    Login(u32, String, Zeroizing<String>),
}

#[derive(Debug)]
struct Session {
    id: String,
    uid: u32,
    vt: u32,
    class: String,
    closing: bool,
    locked: bool,
    idle_since: u64,
    service: String,
}

impl Session {
    fn locked_desktop(&self) -> bool {
        !self.closing && self.class == "user" && self.service == "greetd" && self.locked
    }
}

#[derive(Debug, PartialEq)]
enum Target<'a> {
    Session(&'a str),
    VacantVt(u32),
}

fn target<'a>(sessions: &'a [Session], action: &Action) -> Result<Option<Target<'a>>> {
    let desktop = |s: &&Session| s.locked_desktop();
    let existing = |s: &'a Session| Target::Session(&s.id);
    match action {
        Action::Switch => sessions
            .iter()
            .find(|s| !s.closing && s.class == "greeter" && s.service == "greetd-greeter")
            .map(existing)
            .or_else(|| {
                (2..=LAST_VT)
                    .find(|vt| !sessions.iter().any(|s| s.vt == *vt))
                    .map(Target::VacantVt)
            })
            .map(Some)
            .context("no unused login VT"),
        Action::Back => sessions
            .iter()
            .filter(desktop)
            .max_by_key(|s| s.idle_since)
            .map(|s| Some(existing(s)))
            .context("no locked session"),
        Action::Resume(uid) => sessions
            .iter()
            .filter(desktop)
            .find(|s| s.uid == *uid)
            .map(|s| Some(existing(s)))
            .context("locked session disappeared"),
        Action::Login(uid, ..) => {
            if let Some(s) = sessions.iter().find(|s| s.uid == *uid) {
                ensure!(desktop(&s), "account already has a session");
                return Ok(Some(existing(s)));
            }
            ensure!(
                sessions.iter().filter(|s| s.class == "user").count() < (LAST_VT - 1) as usize,
                "no available desktop VT"
            );
            Ok(None)
        }
    }
}

type SessionRow = (String, u32, String, String, OwnedObjectPath);

fn sessions(bus: &Connection) -> Result<Vec<Session>> {
    let manager = Proxy::new(
        bus,
        LOGIN,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let rows: Vec<SessionRow> = manager.call("ListSessions", &())?;
    let mut result = Vec::new();
    for (id, uid, _, seat, path) in rows {
        if seat != "seat0" {
            continue;
        }
        let properties = Proxy::new(bus, LOGIN, path, "org.freedesktop.DBus.Properties")?;
        let mut values: std::collections::HashMap<String, zbus::zvariant::OwnedValue> =
            match properties.call("GetAll", &(SESSION,)) {
                Ok(values) => values,
                // Sessions can disappear while the manager's list is being read.
                Err(zbus::Error::MethodError(name, _, _))
                    if matches!(
                        name.as_str(),
                        "org.freedesktop.DBus.Error.UnknownObject"
                            | "org.freedesktop.login1.NoSuchSession"
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(err.into()),
            };
        let mut take = |name| {
            values
                .remove(name)
                .with_context(|| format!("missing {name}"))
        };
        let vt = u32::try_from(take("VTNr")?)?;
        if !(1..=LAST_VT).contains(&vt) {
            continue;
        }
        result.push(Session {
            id,
            uid,
            vt,
            class: String::try_from(take("Class")?)?,
            closing: String::try_from(take("State")?)? == "closing",
            locked: bool::try_from(take("LockedHint")?)?,
            idle_since: u64::try_from(take("IdleSinceHintMonotonic")?)?,
            service: String::try_from(take("Service")?)?,
        });
    }
    Ok(result)
}

fn system_bus() -> Result<Connection> {
    Ok(Builder::system()?
        .method_timeout(Duration::from_secs(2))
        .build()?)
}

fn locked_users_on(bus: &Connection) -> Result<Vec<u32>> {
    let mut users: Vec<_> = sessions(bus)?
        .iter()
        .filter(|s| s.locked_desktop())
        .map(|s| s.uid)
        .collect();
    users.sort_unstable();
    users.dedup();
    Ok(users)
}

pub fn locked_users() -> Vec<u32> {
    system_bus()
        .ok()
        .and_then(|bus| locked_users_on(&bus).ok())
        .unwrap_or_default()
}

pub struct Inventory {
    pub accounts: Vec<LocalLoginAccount>,
    pub locked: Vec<u32>,
    pub active: bool,
}

impl Inventory {
    fn read(bus: &Connection) -> Result<Self> {
        let here = Proxy::new(bus, LOGIN, SELF, SESSION)?;
        Ok(Self {
            accounts: local_login_accounts()?,
            locked: locked_users_on(bus)?,
            active: here.get_property("Active")?,
        })
    }
}

pub fn watch_inventory(output: Sender<Inventory>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("login-inventory".into())
        .spawn(move || {
            let mut bus = None;
            loop {
                if bus.is_none() {
                    bus = system_bus().ok();
                }
                if let Some(connection) = &bus {
                    match Inventory::read(connection) {
                        Ok(inventory) => {
                            if output.send(inventory).is_err() {
                                return;
                            }
                        }
                        Err(_) => bus = None,
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })?;
    Ok(())
}

pub fn clear_hint() -> Result<()> {
    let bus = system_bus()?;
    let here = Proxy::new(&bus, LOGIN, SELF, SESSION)?;
    here.call::<_, _, ()>("SetLockedHint", &(false,))?;
    here.call::<_, _, ()>("SetIdleHint", &(false,))?;
    Ok(())
}

pub fn run(action: Action) -> Result<Outcome> {
    let bus = system_bus()?;
    let here = Proxy::new(&bus, LOGIN, SELF, SESSION)?;
    ensure!(here.get_property::<bool>("Active")?, "inactive session");
    let (seat, path): (String, OwnedObjectPath) = here.get_property("Seat")?;
    ensure!(seat == "seat0", "not the local seat");
    let switch = matches!(action, Action::Switch);
    let expected = if switch { "user" } else { "greeter" };
    ensure!(
        here.get_property::<String>("Class")? == expected,
        "wrong session class"
    );
    if switch {
        // Only a confirmed ext-session-lock client can reach this action.
        here.call::<_, _, ()>("SetLockedHint", &(true,))?;
    }
    let list = sessions(&bus)?;
    if let Some(target) = target(&list, &action)? {
        let seat = Proxy::new(&bus, LOGIN, path, "org.freedesktop.login1.Seat")?;
        if switch {
            // A person can switch again without unlocking. Record a fresh
            // idle transition so Back follows the last departure even when
            // a lower-numbered VT was used more recently.
            here.call::<_, _, ()>("SetIdleHint", &(false,))?;
            here.call::<_, _, ()>("SetIdleHint", &(true,))?;
        }
        let result = match target {
            // A stale session ID must fail instead of activating a different
            // session that just started on the same VT.
            Target::Session(id) => seat.call::<_, _, ()>("ActivateSession", &(id,)),
            Target::VacantVt(vt) => seat.call::<_, _, ()>("SwitchTo", &(vt,)),
        };
        if let Err(err) = result {
            if switch {
                let _ = here.call::<_, _, ()>("SetIdleHint", &(false,));
            }
            return Err(err.into());
        }
        return Ok(Outcome::Switched);
    }
    let Action::Login(uid, username, password) = action else {
        bail!("missing account")
    };
    ensure!(
        local_login_accounts()?
            .iter()
            .any(|a| a.uid == uid && a.username == username),
        "account changed"
    );
    let mut socket = UnixStream::connect(env::var_os("GREETD_SOCK").context("no greetd socket")?)?;
    socket.set_read_timeout(Some(Duration::from_secs(60)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    authenticate(&mut socket, &username, &password)
}

// greetd-ipc(7) uses native-endian length-prefixed JSON. Serialize the
// password directly into a wiped frame, without a second owned JSON string.
fn send(socket: &mut UnixStream, bytes: &[u8]) -> Result<()> {
    socket.write_all(&u32::try_from(bytes.len())?.to_ne_bytes())?;
    socket.write_all(bytes)?;
    Ok(())
}

fn exchange(socket: &mut UnixStream, username: &str, password: &str) -> Result<Outcome> {
    send(
        socket,
        &serde_json::to_vec(&json!({"type":"create_session","username":username}))?,
    )?;
    let mut prompted = false;
    let mut starting = false;
    for _ in 0..16 {
        let mut header = [0; 4];
        socket.read_exact(&mut header)?;
        let size = u32::from_ne_bytes(header) as usize;
        ensure!(size <= 65536, "oversize greetd reply");
        let mut bytes = vec![0; size];
        socket.read_exact(&mut bytes)?;
        let message: Value = serde_json::from_slice(&bytes)?;
        match message["type"].as_str() {
            Some("auth_message") if !starting => match message["auth_message_type"].as_str() {
                Some("secret") if !prompted => {
                    prompted = true;
                    let mut frame = Zeroizing::new(Vec::with_capacity(64 + password.len() * 6));
                    frame.extend_from_slice(br#"{"type":"post_auth_message_response","response":"#);
                    serde_json::to_writer(&mut *frame, password)?;
                    frame.push(b'}');
                    send(socket, &frame)?;
                }
                Some("info" | "error") => send(
                    socket,
                    br#"{"type":"post_auth_message_response","response":null}"#,
                )?,
                _ => bail!("unsupported PAM conversation"),
            },
            Some("success") if starting => return Ok(Outcome::Started),
            Some("success") if prompted => {
                starting = true;
                send(socket, br#"{"type":"start_session","cmd":["/usr/bin/aurora-session --authenticated"],"env":["XDG_SESSION_TYPE=wayland","XDG_CURRENT_DESKTOP=Aurora"]}"#)?;
            }
            Some("error") if message["error_type"] == "auth_error" => return Ok(Outcome::Rejected),
            _ => bail!("unexpected greetd reply"),
        }
    }
    bail!("too many greetd replies")
}

fn authenticate(socket: &mut UnixStream, username: &str, password: &str) -> Result<Outcome> {
    let result = exchange(socket, username, password);
    if !matches!(result, Ok(Outcome::Started)) {
        let _ = send(socket, br#"{"type":"cancel_session"}"#);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn desktop(uid: u32, vt: u32) -> Session {
        Session {
            id: format!("desktop-{uid}"),
            uid,
            vt,
            class: "user".into(),
            closing: false,
            service: "greetd".into(),
            locked: true,
            idle_since: u64::from(vt),
        }
    }
    fn login(uid: u32) -> Action {
        Action::Login(uid, "alice".into(), Zeroizing::new("demo".into()))
    }

    #[test]
    fn switching_preserves_locked_desktops_and_reserves_a_way_back() {
        let mut list = vec![desktop(1000, 1), desktop(1001, 2)];
        assert_eq!(
            target(&list, &Action::Switch).unwrap(),
            Some(Target::VacantVt(3))
        );
        assert_eq!(
            target(&list, &Action::Back).unwrap(),
            Some(Target::Session("desktop-1001"))
        );
        list[0].idle_since = 42;
        assert_eq!(
            target(&list, &Action::Back).unwrap(),
            Some(Target::Session("desktop-1000"))
        );
        assert_eq!(
            target(&list, &login(1000)).unwrap(),
            Some(Target::Session("desktop-1000"))
        );
        assert_eq!(target(&list, &login(1002)).unwrap(), None);
        list[0].locked = false;
        assert!(target(&list, &Action::Resume(1000)).is_err());
        assert!(target(&list, &Action::Resume(1002)).is_err());
        assert_eq!(
            target(&list, &Action::Resume(1001)).unwrap(),
            Some(Target::Session("desktop-1001"))
        );
        assert!(target(&list, &login(1000)).is_err());
        list.extend([desktop(1002, 3), desktop(1003, 4)]);
        assert!(target(&list, &login(1004)).is_err());
        assert_eq!(
            target(&list, &Action::Switch).unwrap(),
            Some(Target::VacantVt(5))
        );
        list.push(Session {
            id: "greeter".into(),
            class: "greeter".into(),
            service: "greetd-greeter".into(),
            ..desktop(123, 5)
        });
        assert_eq!(
            target(&list, &Action::Switch).unwrap(),
            Some(Target::Session("greeter"))
        );
        list.last_mut().unwrap().closing = true;
        assert!(target(&list, &Action::Switch).is_err());
        list[1].closing = true;
        assert!(target(&list, &Action::Resume(1001)).is_err());
    }

    fn request(stream: &mut UnixStream) -> Value {
        let mut len = [0; 4];
        stream.read_exact(&mut len).unwrap();
        let mut bytes = vec![0; u32::from_ne_bytes(len) as usize];
        stream.read_exact(&mut bytes).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }
    #[test]
    fn only_an_authenticated_conversation_starts_the_fixed_session() {
        for accepted in [false, true] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            let daemon = std::thread::spawn(move || {
                assert_eq!(
                    request(&mut server),
                    json!({"type":"create_session","username":"alice"})
                );
                send(
                    &mut server,
                    br#"{"type":"auth_message","auth_message_type":"secret"}"#,
                )
                .unwrap();
                assert_eq!(request(&mut server)["response"], "a\"b");
                if accepted {
                    send(&mut server, br#"{"type":"success"}"#).unwrap();
                    let start = request(&mut server);
                    assert_eq!(start["type"], "start_session");
                    assert_eq!(
                        start["cmd"],
                        json!(["/usr/bin/aurora-session --authenticated"])
                    );
                    send(&mut server, br#"{"type":"success"}"#).unwrap();
                } else {
                    send(
                        &mut server,
                        br#"{"type":"error","error_type":"auth_error"}"#,
                    )
                    .unwrap();
                    assert_eq!(request(&mut server)["type"], "cancel_session");
                }
            });
            let outcome = authenticate(&mut client, "alice", "a\"b").unwrap();
            assert_eq!(
                outcome,
                if accepted {
                    Outcome::Started
                } else {
                    Outcome::Rejected
                }
            );
            daemon.join().unwrap();
        }
    }
    #[test]
    fn unsolicited_success_and_multiple_secrets_fail_closed() {
        for prompt in [false, true] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            let daemon = std::thread::spawn(move || {
                request(&mut server);
                let secret = br#"{"type":"auth_message","auth_message_type":"secret"}"#;
                if prompt {
                    send(&mut server, secret).unwrap();
                    request(&mut server);
                    send(&mut server, secret).unwrap();
                } else {
                    send(&mut server, br#"{"type":"success"}"#).unwrap();
                }
                assert_eq!(request(&mut server)["type"], "cancel_session");
            });
            assert!(authenticate(&mut client, "alice", "demo").is_err());
            daemon.join().unwrap();
        }
    }
}
