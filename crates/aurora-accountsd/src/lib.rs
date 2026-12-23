//! Dedicated local account administration service (`org.aurora.Accounts1`).
//!
//! Separated from `aurora-updated` (`org.aurora.Update1`) so OS/application
//! updates and local user-account mutations run in distinct systemd units with
//! separate PolicyKit actions, separate D-Bus names, and independent failure
//! domains.
//!
//! The bus supplies the actor. Requests may only identify the target, and
//! passwords travel strictly over a sealed anonymous file descriptor.

use std::{
    collections::HashMap,
    fs::File,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::FileExt,
    },
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result};
use aurora_common::account_management::{self, Change};
use zbus::{
    Connection, fdo,
    message::Header,
    zvariant::{Structure, Value},
};
use zeroize::Zeroizing;

mod accounts;
mod migration;

pub const SERVICE_NAME: &str = account_management::SERVICE_NAME;
pub const OBJECT_PATH: &str = account_management::OBJECT_PATH;
pub const INTERFACE: &str = account_management::INTERFACE;

static DIRECTORY: Mutex<()> = Mutex::new(());

fn effective_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Map a requested account change to its dedicated PolicyKit action ID and
/// optional target UID. Self-service password/profile edits require `auth_self`;
/// every other mutation requires `auth_admin`.
pub fn authorization(change: &Change, caller: u32) -> (&'static str, Option<u32>) {
    match change {
        Change::Password { uid, .. } if *uid == caller => {
            ("org.aurora.accounts.password", Some(*uid))
        }
        Change::Profile { uid, .. } if *uid == caller => {
            ("org.aurora.accounts.profile", Some(*uid))
        }
        Change::Create { .. } => ("org.aurora.accounts.create", None),
        Change::Profile { uid, .. } => ("org.aurora.accounts.edit", Some(*uid)),
        Change::Password { uid, .. } => ("org.aurora.accounts.reset", Some(*uid)),
        Change::Admin { uid, .. } => ("org.aurora.accounts.role", Some(*uid)),
        Change::Disable { uid, .. } => ("org.aurora.accounts.disable", Some(*uid)),
        Change::Delete { uid, .. } => ("org.aurora.accounts.delete", Some(*uid)),
        Change::EndSession { uid, .. } => ("org.aurora.accounts.terminate", Some(*uid)),
        Change::Migrate => ("org.aurora.accounts.migrate", None),
    }
}

fn read_password(fd: OwnedFd, required: bool) -> Result<Zeroizing<String>, String> {
    let file = File::from(fd);
    // A regular descriptor alone could designate a device or mutable input.
    // Verify immutability before inspecting the length or doing a bounded pread.
    let seals = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) };
    let mask = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
    if seals < 0 || seals & mask != mask {
        return Err("invalid".into());
    }
    let meta = file.metadata().map_err(|_| "invalid")?;
    if !meta.is_file() || meta.len() > 512 || (meta.len() != 0) != required {
        return Err("password".into());
    }
    let mut buf = Zeroizing::new(vec![0; meta.len() as usize]);
    file.read_exact_at(&mut buf, 0).map_err(|_| "invalid")?;
    let value = std::str::from_utf8(&buf).map_err(|_| "password")?;
    Ok(Zeroizing::new(value.to_owned()))
}

// Keep shadow-utils and logind waits off the bus executor. A second request
// cannot observe an account halfway through creation or queue unbounded jobs.
async fn run(work: impl FnOnce() -> Result<String, String> + Send + 'static) -> String {
    let (tx, rx) = async_channel::bounded(1);
    let job = std::thread::Builder::new()
        .name("accounts".into())
        .spawn(move || {
            let response = match DIRECTORY.try_lock() {
                Ok(_guard) => work().unwrap_or_else(|code| code),
                Err(_) => "busy".into(),
            };
            let _ = tx.send_blocking(response);
        });
    if job.is_err() {
        return "failed".into();
    }
    rx.recv().await.unwrap_or_else(|_| "failed".into())
}

async fn caller_uid(connection: &Connection, header: &Header<'_>) -> fdo::Result<u32> {
    let sender = header
        .sender()
        .ok_or_else(|| fdo::Error::AccessDenied("no caller identity".into()))?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixUser",
            &(sender.as_str(),),
        )
        .await
        .map_err(|err| fdo::Error::AccessDenied(format!("cannot resolve caller uid: {err}")))?;
    reply
        .body()
        .deserialize()
        .map_err(|err| fdo::Error::AccessDenied(format!("invalid uid reply: {err}")))
}

async fn check_policy(
    connection: &Connection,
    header: &Header<'_>,
    action: &str,
) -> fdo::Result<()> {
    let sender = header
        .sender()
        .ok_or_else(|| fdo::Error::AccessDenied("no caller identity".to_string()))?;
    // The bus assigns this unique name. Let polkit resolve its credentials and
    // session from the live connection, avoiding a PID lookup race.
    let subject = HashMap::from([("name", Value::from(sender.as_str()))]);
    let details: HashMap<&str, &str> = HashMap::new();
    let reply = connection
        .call_method(
            Some("org.freedesktop.PolicyKit1"),
            "/org/freedesktop/PolicyKit1/Authority",
            Some("org.freedesktop.PolicyKit1.Authority"),
            "CheckAuthorization",
            &(("system-bus-name", subject), action, details, 1u32, ""),
        )
        .await
        .map_err(|err| fdo::Error::AccessDenied(format!("polkit is not available: {err}")))?;
    let body = reply.body();
    let result: Structure<'_> = body
        .deserialize()
        .map_err(|err| fdo::Error::AccessDenied(format!("invalid polkit reply: {err}")))?;
    let authorized = result
        .fields()
        .first()
        .and_then(|field| field.downcast_ref::<bool>().ok())
        .unwrap_or(false);
    if authorized {
        Ok(())
    } else {
        Err(fdo::Error::AccessDenied(format!(
            "{action} was not authorized by polkit"
        )))
    }
}

/// Start the account service on the system bus and export `org.aurora.Accounts1`.
pub async fn start() -> Result<(Connection, AccountService)> {
    let service = AccountService::new();
    let connection = zbus::connection::Builder::system()
        .context("connecting to the system bus")?
        .name(SERVICE_NAME)
        .context("claiming the account service name")?
        .serve_at(OBJECT_PATH, service.clone())
        .context("exporting the account interface")?
        .build()
        .await
        .context("building the D-Bus connection")?;
    Ok((connection, service))
}

#[derive(Clone)]
pub struct AccountService {
    inner: Arc<Inner>,
}

struct Inner {
    busy: AtomicBool,
    require_root: bool,
}

struct Gate(Arc<Inner>);
impl Drop for Gate {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

impl AccountService {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                busy: AtomicBool::new(false),
                require_root: true,
            }),
        }
    }

    #[cfg(test)]
    fn new_unprivileged_for_test() -> Self {
        Self {
            inner: Arc::new(Inner {
                busy: AtomicBool::new(false),
                require_root: false,
            }),
        }
    }
}

impl Default for AccountService {
    fn default() -> Self {
        Self::new()
    }
}

impl Inner {
    async fn actor(&self, connection: &Connection, header: &Header<'_>) -> fdo::Result<u32> {
        if self.require_root && effective_uid() != 0 {
            return Err(fdo::Error::AccessDenied(
                "system account service required".into(),
            ));
        }
        caller_uid(connection, header).await
    }

    async fn list_accounts(
        &self,
        connection: &Connection,
        header: &Header<'_>,
    ) -> fdo::Result<String> {
        let caller = self.actor(connection, header).await?;
        Ok(run(move || {
            let mut snapshot = accounts::snapshot(caller)?;
            (snapshot.legacy, snapshot.pending) =
                migration::status(Path::new("/")).map_err(|_| "unavailable")?;
            serde_json::to_string(&snapshot).map_err(|_| "failed".into())
        })
        .await)
    }

    async fn change_account(
        self: &Arc<Self>,
        connection: &Connection,
        header: &Header<'_>,
        request: &str,
        fd: zbus::zvariant::OwnedFd,
    ) -> fdo::Result<String> {
        let caller = self.actor(connection, header).await?;
        if request.len() > 4096 {
            return Ok("invalid".into());
        }
        let Ok(change) = serde_json::from_str::<Change>(request) else {
            return Ok("invalid".into());
        };
        let (action, target) = authorization(&change, caller);
        let password = match read_password(
            fd.into(),
            matches!(change, Change::Create { .. } | Change::Password { .. }),
        ) {
            Ok(value) => value,
            Err(code) => return Ok(code),
        };
        // Every account write goes through a fresh PolicyKit check; there is
        // intentionally no development override or session-bus fallback.
        if let Err(error) = check_policy(connection, header, action).await {
            eprintln!("account actor={caller} action={action} target={target:?} result=denied");
            return Err(error);
        }
        if self.actor(connection, header).await? != caller {
            return Ok("denied".into());
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return Ok("busy".into());
        }
        let gate = Gate(Arc::clone(self));
        Ok(run(move || {
            let _gate = gate;
            let result = if change == Change::Migrate {
                if accounts::has_usable_admin()? {
                    migration::enable(Path::new("/")).map_err(|_| "failed".to_owned())
                } else {
                    Err("last_admin".to_owned())
                }
            } else {
                accounts::apply(caller, &change, &password)
            };
            let code = result.as_ref().err().map_or("ok", String::as_str);
            eprintln!("account actor={caller} action={action} target={target:?} result={code}");
            result.map(|()| "ok".into())
        })
        .await)
    }
}

#[zbus::interface(name = "org.aurora.Accounts1")]
impl AccountService {
    async fn list_accounts(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner.list_accounts(connection, &header).await
    }

    async fn change_account(
        &self,
        request: &str,
        password: zbus::zvariant::OwnedFd,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<String> {
        self.inner
            .change_account(connection, &header, request, password)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::FromRawFd;
    use std::process::{Command, Stdio};
    use std::sync::atomic::AtomicU8;
    use zbus::zvariant::OwnedValue;

    #[test]
    fn self_authentication_is_scoped_to_the_bus_uid() {
        let change = Change::Password {
            uid: 1001,
            name: "bob".into(),
        };
        assert_eq!(
            authorization(&change, 1001).0,
            "org.aurora.accounts.password"
        );
        assert_eq!(authorization(&change, 1000).0, "org.aurora.accounts.reset");
        assert_eq!(
            authorization(
                &Change::Profile {
                    uid: 1001,
                    name: "bob".into(),
                    display: "Bob".into(),
                    avatar: 0,
                },
                1001
            )
            .0,
            "org.aurora.accounts.profile"
        );
        assert_eq!(
            authorization(
                &Change::Profile {
                    uid: 1001,
                    name: "bob".into(),
                    display: "Bob".into(),
                    avatar: 0,
                },
                1000
            )
            .0,
            "org.aurora.accounts.edit"
        );
        assert_eq!(
            authorization(
                &Change::Admin {
                    uid: 1000,
                    name: "alice".into(),
                    admin: true
                },
                1000
            )
            .0,
            "org.aurora.accounts.role"
        );
    }

    #[test]
    fn refuses_unsealed_or_non_regular_password_sources() {
        assert!(read_password(tempfile::tempfile().unwrap().into(), false).is_err());
        assert!(read_password(File::open("/dev/null").unwrap().into(), true).is_err());
    }

    fn sealed_fd(content: &[u8]) -> File {
        let raw = unsafe {
            libc::memfd_create(
                c"aurora-test".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        assert!(raw >= 0);
        let mut file = unsafe { File::from_raw_fd(raw) };
        file.write_all(content).unwrap();
        let seals =
            libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
        assert_eq!(
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) },
            0
        );
        file
    }

    /// 0 = deny, 1 = grant, 2 = polkit error
    static TEST_POLICY_MODE: AtomicU8 = AtomicU8::new(0);
    static LAST_ACTION: Mutex<String> = Mutex::new(String::new());

    type PolicyResult = ((bool, bool, HashMap<String, String>),);

    struct FakePolicy;
    #[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
    impl FakePolicy {
        #[zbus(out_args("result"))]
        fn check_authorization(
            &self,
            subject: (String, HashMap<String, OwnedValue>),
            action: &str,
            _details: HashMap<String, String>,
            flags: u32,
            _id: &str,
        ) -> fdo::Result<PolicyResult> {
            assert_eq!(subject.0, "system-bus-name");
            assert!(subject.1.contains_key("name"));
            assert_eq!(flags, 1);
            *LAST_ACTION.lock().unwrap() = action.to_string();
            match TEST_POLICY_MODE.load(Ordering::SeqCst) {
                0 => Ok(((false, false, HashMap::new()),)),
                1 => Ok(((true, false, HashMap::new()),)),
                _ => Err(fdo::Error::Failed("polkit daemon restarting".into())),
            }
        }
    }

    #[test]
    fn dbus_polkit_denial_failure_and_recovery() {
        let Ok(mut daemon) = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let mut reader = std::io::BufReader::new(daemon.stdout.take().unwrap());
        let mut address = String::new();
        std::io::BufRead::read_line(&mut reader, &mut address).unwrap();
        let address = address.trim().to_string();
        assert!(address.starts_with("unix:"));

        let run_result = std::panic::catch_unwind(|| {
            async_io::block_on(async {
                let _polkit = zbus::connection::Builder::address(address.as_str())
                    .unwrap()
                    .name("org.freedesktop.PolicyKit1")
                    .unwrap()
                    .serve_at("/org/freedesktop/PolicyKit1/Authority", FakePolicy)
                    .unwrap()
                    .build()
                    .await
                    .unwrap();

                let service = AccountService::new_unprivileged_for_test();
                let _srv = zbus::connection::Builder::address(address.as_str())
                    .unwrap()
                    .name(SERVICE_NAME)
                    .unwrap()
                    .serve_at(OBJECT_PATH, service.clone())
                    .unwrap()
                    .build()
                    .await
                    .unwrap();

                let client = zbus::connection::Builder::address(address.as_str())
                    .unwrap()
                    .build()
                    .await
                    .unwrap();

                let req = serde_json::to_string(&Change::Disable {
                    uid: 99999,
                    name: "nobody".into(),
                    disabled: true,
                })
                .unwrap();

                // 1) Polkit denies -> AccessDenied, busy flag stays false.
                TEST_POLICY_MODE.store(0, Ordering::SeqCst);
                let empty = sealed_fd(b"");
                let err = client
                    .call_method(
                        Some(SERVICE_NAME),
                        OBJECT_PATH,
                        Some(INTERFACE),
                        "ChangeAccount",
                        &(req.as_str(), zbus::zvariant::Fd::from(&empty)),
                    )
                    .await
                    .unwrap_err();
                assert!(err.to_string().contains("AccessDenied"), "{err}");
                assert_eq!(*LAST_ACTION.lock().unwrap(), "org.aurora.accounts.disable");
                assert!(!service.inner.busy.load(Ordering::SeqCst));

                // 2) Polkit transiently fails -> AccessDenied, service recovers.
                TEST_POLICY_MODE.store(2, Ordering::SeqCst);
                let empty = sealed_fd(b"");
                let err = client
                    .call_method(
                        Some(SERVICE_NAME),
                        OBJECT_PATH,
                        Some(INTERFACE),
                        "ChangeAccount",
                        &(req.as_str(), zbus::zvariant::Fd::from(&empty)),
                    )
                    .await
                    .unwrap_err();
                assert!(err.to_string().contains("AccessDenied"), "{err}");
                assert!(!service.inner.busy.load(Ordering::SeqCst));

                // 3) Polkit grants -> request reaches accounts::apply and releases busy gate even on error.
                TEST_POLICY_MODE.store(1, Ordering::SeqCst);
                let empty = sealed_fd(b"");
                let reply = client
                    .call_method(
                        Some(SERVICE_NAME),
                        OBJECT_PATH,
                        Some(INTERFACE),
                        "ChangeAccount",
                        &(req.as_str(), zbus::zvariant::Fd::from(&empty)),
                    )
                    .await
                    .unwrap();
                let code: String = reply.body().deserialize().unwrap();
                assert!(
                    account_management::ERRORS.contains(&code.as_str()),
                    "{code}"
                );
                assert!(!service.inner.busy.load(Ordering::SeqCst));

                // 4) Subsequent request still succeeds (recovered cleanly after failure).
                let empty = sealed_fd(b"");
                let bad_reply = client
                    .call_method(
                        Some(SERVICE_NAME),
                        OBJECT_PATH,
                        Some(INTERFACE),
                        "ChangeAccount",
                        &("not-json", zbus::zvariant::Fd::from(&empty)),
                    )
                    .await
                    .unwrap();
                let bad_code: String = bad_reply.body().deserialize().unwrap();
                assert_eq!(bad_code, "invalid");
                assert!(!service.inner.busy.load(Ordering::SeqCst));
            });
        });

        let _ = daemon.kill();
        let _ = daemon.wait();
        run_result.unwrap();
    }
}
