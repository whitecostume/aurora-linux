//! Local shadow accounts managed through the authorized updater interface.
//!
//! The caller serializes mutations and authenticates the D-Bus sender before
//! invoking apply. System tools take the shadow database's own locks.

#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aurora_common::account_management::{Change, Snapshot, User};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    zvariant::OwnedObjectPath,
};

const STATE: &str = "/var/lib/aurora/account-uids";
const LOGIN: &str = "org.freedesktop.login1";
const DISABLED_DAY: u64 = 1;
const AVATAR: &[u8] = b"aurora-avatar=";
const USERADD: &str = "/usr/sbin/useradd";
const USERMOD: &str = "/usr/sbin/usermod";
const USERDEL: &str = "/usr/sbin/userdel";
const CHPASSWD: &str = "/usr/sbin/chpasswd";
const GPASSWD: &str = "/usr/sbin/gpasswd";
const GETENT: &str = "/usr/bin/getent";

type AccountResult<T> = Result<T, &'static str>;
type SessionRow = (String, u32, String, String, OwnedObjectPath);

struct LocalUser {
    uid: u32,
    gid: u32,
    name: String,
    gecos: Vec<u8>,
    admin: bool,
    password_usable: bool,
    expired: bool,
    expiry: Option<u64>,
    password_expired: bool,
}

impl LocalUser {
    fn usable_admin(&self) -> bool {
        self.admin && self.password_usable && !self.expired && !self.password_expired
    }

    fn display(&self) -> String {
        let display =
            String::from_utf8_lossy(self.gecos.split(|b| *b == b',').next().unwrap_or_default());
        let display = display.trim();
        if display.is_empty() || display.chars().any(char::is_control) {
            self.name.clone()
        } else {
            display.to_owned()
        }
    }
}

struct Accounts {
    users: Vec<LocalUser>,
    local_uids: HashSet<u32>,
    local_gids: HashSet<u32>,
    wheel_gid: Option<u32>,
    uid_min: u32,
    uid_max: u32,
    gid_min: u32,
    gid_max: u32,
}

struct Sessions {
    bus: Connection,
    rows: Vec<SessionRow>,
}

impl Sessions {
    fn read() -> AccountResult<Self> {
        let bus = Builder::system()
            .and_then(|b| b.method_timeout(Duration::from_secs(5)).build())
            .map_err(|_| "unavailable")?;
        let rows = login_manager(&bus)?
            .call("ListSessions", &())
            .map_err(|_| "unavailable")?;
        Ok(Self { bus, rows })
    }

    fn interactive(&self, path: &OwnedObjectPath) -> AccountResult<bool> {
        // logind also lists the user manager. It outlives logout briefly and
        // must never be offered as a second desktop to terminate.
        let class = Proxy::new(&self.bus, LOGIN, path, "org.freedesktop.login1.Session")
            .and_then(|p| p.get_property::<String>("Class"))
            .map_err(|_| "stale")?;
        Ok(!matches!(
            class.as_str(),
            "manager" | "manager-early" | "greeter" | "lock-screen"
        ))
    }

    fn terminate(&self, uid: u32, name: &str, session: &str) -> AccountResult<()> {
        let Some((_, _, _, _, path)) = self
            .rows
            .iter()
            .find(|(id, owner, login, _, _)| id == session && *owner == uid && login == name)
        else {
            return Err("stale");
        };
        if !self.interactive(path)? {
            return Err("protected");
        }
        // Use the exact session object resolved from logind. In particular,
        // "self" and "auto" must never be interpreted as session aliases.
        Proxy::new(&self.bus, LOGIN, path, "org.freedesktop.login1.Session")
            .map_err(|_| "unavailable")?
            .call::<_, _, ()>("Terminate", &())
            .map_err(|error| match error {
                zbus::Error::MethodError(name, _, _)
                    if matches!(
                        name.as_str(),
                        "org.freedesktop.DBus.Error.UnknownObject"
                            | "org.freedesktop.login1.NoSuchSession"
                    ) =>
                {
                    "stale"
                }
                _ => "failed",
            })?;
        // Terminate queues an asynchronous stop. The next Settings refresh
        // must not report success for a session that is still running.
        let manager = login_manager(&self.bus)?;
        for _ in 0..40 {
            let rows: Vec<SessionRow> = manager
                .call("ListSessions", &())
                .map_err(|_| "unavailable")?;
            if !rows.iter().any(|(_, _, _, _, current)| current == path) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("busy")
    }
}

fn login_manager(bus: &Connection) -> AccountResult<Proxy<'_>> {
    Proxy::new(
        bus,
        LOGIN,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .map_err(|_| "unavailable")
}

pub fn snapshot(caller: u32) -> Result<Snapshot, String> {
    let accounts = Accounts::read()?;
    let sessions = Sessions::read()?;
    let mut snapshot = accounts.snapshot(caller, &sessions.rows);
    for (id, uid, name, seat, path) in &sessions.rows {
        if !snapshot
            .users
            .iter()
            .any(|u| u.uid == *uid && u.name == *name)
        {
            continue;
        }
        if !sessions.interactive(path).unwrap_or(false) {
            if let Some(user) = snapshot.users.iter_mut().find(|u| u.uid == *uid) {
                user.sessions.retain(|session| session != id);
            }
            continue;
        }
        let tty = Proxy::new(&sessions.bus, LOGIN, path, "org.freedesktop.login1.Session")
            .and_then(|p| p.get_property::<String>("TTY"))
            .unwrap_or_default();
        let label = [seat.as_str(), tty.as_str(), id.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty() && !part.chars().any(char::is_control))
            .collect::<Vec<_>>()
            .join(" · ");
        snapshot.session_labels.insert(id.clone(), label);
    }
    Ok(snapshot)
}

pub fn has_usable_admin() -> Result<bool, String> {
    Accounts::read()?
        .has_other_usable_admin(None)
        .map_err(str::to_owned)
}

pub fn apply(caller: u32, change: &Change, password: &str) -> Result<(), String> {
    apply_change(
        caller,
        change,
        password,
        Path::new("/home"),
        Path::new(STATE),
    )
    .map_err(str::to_owned)
}

fn apply_change(
    caller: u32,
    change: &Change,
    password: &str,
    home_base: &Path,
    state: &Path,
) -> AccountResult<()> {
    let accounts = Accounts::read()?;
    if let Change::EndSession { uid, name, session } = change {
        accounts.target(*uid, name)?;
        forbid_self(caller, *uid)?;
        if !valid_session_id(session) {
            return Err("invalid");
        }
        return Sessions::read()?.terminate(*uid, name, session);
    }
    accounts.apply(caller, change, password, home_base, state, |uid| {
        Ok(Sessions::read()?
            .rows
            .iter()
            .any(|(_, id, _, _, _)| *id == uid))
    })
}

impl Accounts {
    fn read() -> AccountResult<Self> {
        let defs = fs::read_to_string("/etc/login.defs").map_err(|_| "unavailable")?;
        let passwd = fs::read("/etc/passwd").map_err(|_| "unavailable")?;
        let group = fs::read("/etc/group").map_err(|_| "unavailable")?;
        let shadow = zeroize::Zeroizing::new(fs::read("/etc/shadow").map_err(|_| "unavailable")?);
        let today = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "unavailable")?
            .as_secs()
            / 86_400;
        Self::parse(&defs, &passwd, &group, &shadow, today)
    }

    fn parse(
        defs: &str,
        passwd: &[u8],
        group: &[u8],
        shadow: &[u8],
        today: u64,
    ) -> AccountResult<Self> {
        let uid_min = login_setting(defs, "UID_MIN", 1_000)?;
        let uid_max = login_setting(defs, "UID_MAX", 60_000)?;
        let gid_min = login_setting(defs, "GID_MIN", 1_000)?;
        let gid_max = login_setting(defs, "GID_MAX", 60_000)?;
        let mut local_gids = HashSet::new();
        let mut wheel_gid = None;
        let mut wheel_members = Vec::new();
        for line in group.split(|b| *b == b'\n') {
            let [name, _, gid, members] = fields::<4>(line).unwrap_or_default();
            let Some(gid) = number::<u32>(gid) else {
                continue;
            };
            local_gids.insert(gid);
            if name == b"wheel" {
                if wheel_gid.replace(gid).is_some() || gid == 0 {
                    return Err("unavailable");
                }
                wheel_members.extend(members.split(|b| *b == b','));
            }
        }
        let mut local_uids = HashSet::new();
        let mut duplicate_uids = HashSet::new();
        let mut users = Vec::new();
        for line in passwd.split(|b| *b == b'\n') {
            let [name, _, uid, gid, gecos, _, shell] = fields::<7>(line).unwrap_or_default();
            let Some(uid) = number::<u32>(uid) else {
                continue;
            };
            if !local_uids.insert(uid) {
                duplicate_uids.insert(uid);
            }
            let Some(gid) = number::<u32>(gid) else {
                continue;
            };
            // A private group can be absent from the local group file. The
            // numeric gid still grants access to files owned by that group.
            local_gids.insert(gid);
            let Ok(name) = str::from_utf8(name) else {
                continue;
            };
            if uid < uid_min
                || reserved_id(uid)
                || !valid_existing_name(name)
                || !interactive_shell(shell)
            {
                continue;
            }
            let mut entries = shadow
                .split(|b| *b == b'\n')
                .filter_map(fields::<9>)
                .filter(|entry| entry[0] == name.as_bytes());
            let Some([_, hash, last_changed, _, max_age, _, _, expires, _]) = entries.next() else {
                continue;
            };
            if entries.next().is_some() {
                return Err("unavailable");
            }
            let expiry = shadow_day(expires)?;
            let last_changed = shadow_day(last_changed)?;
            let max_age = shadow_day(max_age)?;
            users.push(LocalUser {
                uid,
                gid,
                name: name.into(),
                gecos: gecos.into(),
                admin: wheel_gid == Some(gid) || wheel_members.contains(&name.as_bytes()),
                password_usable: !hash.is_empty()
                    && !hash.starts_with(b"!")
                    && !hash.starts_with(b"*"),
                expired: expiry.is_some_and(|day| today >= day),
                expiry,
                password_expired: last_changed == Some(0)
                    || last_changed
                        .zip(max_age)
                        .is_some_and(|(last, max)| today > last.saturating_add(max)),
            });
        }
        // Operations identify people by both uid and name. Ambiguous local
        // identities cannot be represented as trustworthy Settings rows.
        users.retain(|user| !duplicate_uids.contains(&user.uid));
        users.sort_unstable_by_key(|user| user.uid);
        Ok(Self {
            users,
            local_uids,
            local_gids,
            wheel_gid,
            uid_min,
            uid_max,
            gid_min,
            gid_max,
        })
    }

    fn snapshot(&self, caller: u32, rows: &[SessionRow]) -> Snapshot {
        let users = self
            .users
            .iter()
            .map(|user| User {
                uid: user.uid,
                name: user.name.clone(),
                display: user.display(),
                avatar: read_avatar(&user.gecos),
                admin: user.admin,
                disabled: user.expired || !user.password_usable,
                sessions: rows
                    .iter()
                    .filter(|(_, uid, name, _, _)| *uid == user.uid && name == &user.name)
                    .map(|(id, _, _, _, _)| id.clone())
                    .collect(),
            })
            .collect();
        Snapshot {
            caller,
            users,
            legacy: false,
            pending: false,
            session_labels: Default::default(),
        }
    }

    fn target(&self, uid: u32, name: &str) -> AccountResult<&LocalUser> {
        if !valid_existing_name(name) {
            return Err("invalid");
        }
        let user = self
            .users
            .iter()
            .find(|user| user.uid == uid && user.name == name)
            .ok_or("stale")?;
        let identity = name.as_bytes();
        if !nss_user_matches(name, identity, uid, user.gid)?
            || !nss_user_matches(&uid.to_string(), identity, uid, user.gid)?
        {
            return Err("stale");
        }
        Ok(user)
    }

    fn protect_last_admin(&self, target: &LocalUser) -> AccountResult<()> {
        if target.admin && !self.has_other_usable_admin(Some(target.uid))? {
            return Err("last_admin");
        }
        Ok(())
    }

    fn has_other_usable_admin(&self, excluded_uid: Option<u32>) -> AccountResult<bool> {
        for user in &self.users {
            if Some(user.uid) != excluded_uid
                && user.usable_admin()
                && nss_user_matches(&user.name, user.name.as_bytes(), user.uid, user.gid)?
                && nss_user_matches(
                    &user.uid.to_string(),
                    user.name.as_bytes(),
                    user.uid,
                    user.gid,
                )?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn apply(
        &self,
        caller: u32,
        change: &Change,
        password: &str,
        home_base: &Path,
        state: &Path,
        busy: impl Fn(u32) -> AccountResult<bool>,
    ) -> AccountResult<()> {
        match change {
            Change::Create {
                name,
                display,
                admin,
            } => self.create(name, display, *admin, password, home_base, state),
            Change::Profile {
                uid,
                name,
                display,
                avatar,
            } => {
                let user = self.target(*uid, name)?;
                let gecos = update_gecos(&user.gecos, display, *avatar)?;
                run(
                    USERMOD,
                    &[
                        OsStr::new("--comment"),
                        &gecos,
                        OsStr::new("--"),
                        OsStr::new(name),
                    ],
                )
            }
            Change::Password { uid, name } => {
                self.target(*uid, name)?;
                set_password(name, password)
            }
            Change::Admin { uid, name, admin } => {
                let user = self.target(*uid, name)?;
                if user.admin == *admin {
                    return Ok(());
                }
                let wheel = self.wheel_gid.ok_or("unavailable")?;
                if *admin {
                    return run_text(USERMOD, &["--append", "--groups", "wheel", "--", name]);
                }
                forbid_self(caller, *uid)?;
                self.protect_last_admin(user)?;
                if user.gid == wheel {
                    // A legacy primary wheel group requires more than editing
                    // the supplementary group list. Avoid changing file access
                    // unrelated to this feature.
                    return Err("protected");
                }
                forbid_busy(&busy, *uid)?;
                run_text(GPASSWD, &["--delete", name, "wheel"])
            }
            Change::Disable {
                uid,
                name,
                disabled,
            } => {
                let user = self.target(*uid, name)?;
                if *disabled {
                    forbid_self(caller, *uid)?;
                    self.protect_last_admin(user)?;
                    if user.expired {
                        return Ok(());
                    }
                    // Password locks still allow some non-password login
                    // methods. An account expiry is checked in the PAM
                    // account phase independently of authentication.
                    forbid_busy(&busy, *uid)?;
                    return run_text(USERMOD, &["--expiredate", "1970-01-02", "--", name]);
                }
                if !user.expired && user.password_usable {
                    return Ok(());
                }
                // Other dates may be maintained by external administrators.
                // Password-locked accounts first need an explicit reset.
                if user.expiry != Some(DISABLED_DAY) || !user.password_usable {
                    return Err("protected");
                }
                run_text(USERMOD, &["--expiredate", "", "--", name])
            }
            Change::Delete { uid, name } => {
                let user = self.target(*uid, name)?;
                forbid_self(caller, *uid)?;
                self.protect_last_admin(user)?;
                forbid_busy(&busy, *uid)?;
                reserve_ids(state, user.uid, user.gid)?;
                // Omit --remove. Keep the home and all data for recovery.
                run_text(USERDEL, &["--", name])
            }
            Change::EndSession { .. } | Change::Migrate => Err("invalid"),
        }
    }

    fn allocate_ids(&self, state: &Path) -> AccountResult<u32> {
        let start = self.uid_min.max(self.gid_min);
        let last = self.uid_max.min(self.gid_max);
        for id in start..=last {
            if reserved_id(id)
                || self.local_uids.contains(&id)
                || self.local_gids.contains(&id)
                || retired(state, "uid", id)?
                || retired(state, "gid", id)?
            {
                continue;
            }
            let key = id.to_string();
            if nss("passwd", &key)?.is_none() && nss("group", &key)?.is_none() {
                return Ok(id);
            }
        }
        Err("unavailable")
    }

    fn create(
        &self,
        name: &str,
        display: &str,
        admin: bool,
        password: &str,
        home_base: &Path,
        state: &Path,
    ) -> AccountResult<()> {
        if !valid_new_name(name) {
            return Err("invalid");
        }
        validate_password(password)?;
        let gecos = update_gecos(b"", display, 0)?;
        if admin && self.wheel_gid.is_none() {
            return Err("unavailable");
        }
        let home_base = home_base.canonicalize().map_err(|_| "unavailable")?;
        let metadata = home_base.metadata().map_err(|_| "unavailable")?;
        if !metadata.is_dir() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return Err("unavailable");
        }
        let home = home_base.join(name);
        if path_exists(&home)? || nss("passwd", name)?.is_some() || nss("group", name)?.is_some() {
            return Err("exists");
        }
        let id = self.allocate_ids(state)?;
        // bootc can restore an earlier /etc while preserving /var. Reserve
        // newly assigned numbers before the account's files can land in /var.
        reserve_ids(state, id, id)?;
        let uid = id.to_string();
        let mut command = fixed_command(USERADD);
        command
            .args(["--create-home", "--user-group", "--shell", "/bin/bash"])
            .args(["--expiredate", "1970-01-02", "--key", "HOME_MODE=0700"])
            // Use the same free numeric ID for the private group or fail
            // before assigning a retired private group's ID.
            .args([
                "--key",
                &format!("GID_MIN={id}"),
                "--key",
                &format!("GID_MAX={id}"),
            ])
            .args(["--uid", &uid, "--comment"])
            .arg(gecos)
            .arg("--home-dir")
            .arg(&home);
        if admin {
            command.args(["--groups", "wheel"]);
        }
        command.args(["--", name]);
        run_command(&mut command)?;
        // useradd provisions a locked, expired account. Any interruption
        // before the last step must leave it unavailable to PAM.
        if let Err(error) = set_password(name, password) {
            // This home was provisioned by the successful useradd above.
            // Since the account has never been enabled, remove its skeleton
            // with the failed setup so that it can be retried.
            let _ = run_text(USERDEL, &["--remove", "--", name]);
            return Err(error);
        }
        run_text(USERMOD, &["--expiredate", "", "--", name])
    }
}

fn fields<const N: usize>(line: &[u8]) -> Option<[&[u8]; N]> {
    let mut fields = line.split(|b| *b == b':');
    let mut result = [&[][..]; N];
    for field in &mut result {
        *field = fields.next()?;
    }
    fields.next().is_none().then_some(result)
}

fn number<T: std::str::FromStr>(value: &[u8]) -> Option<T> {
    str::from_utf8(value).ok()?.parse().ok()
}

fn login_setting(defs: &str, key: &str, fallback: u32) -> AccountResult<u32> {
    defs.lines()
        .filter_map(|line| {
            let mut parts = line.split('#').next()?.split_ascii_whitespace();
            (parts.next()? == key).then(|| parts.next().and_then(|value| value.parse().ok()))
        })
        .next_back()
        .unwrap_or(Some(fallback))
        .ok_or("unavailable")
}

fn shadow_day(value: &[u8]) -> AccountResult<Option<u64>> {
    if matches!(value, b"" | b"-1") {
        Ok(None)
    } else {
        number(value).map(Some).ok_or("unavailable")
    }
}

fn valid_existing_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b"_.-$".contains(&b))
}

fn valid_new_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 32
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn reserved_id(id: u32) -> bool {
    matches!(id, 0 | 65_534 | 65_535 | u32::MAX)
}

fn interactive_shell(shell: &[u8]) -> bool {
    if !shell.starts_with(b"/") {
        return false;
    }
    shell
        .rsplit(|b| *b == b'/')
        .next()
        .is_some_and(|basename| !matches!(basename, b"" | b"false" | b"nologin"))
}

fn read_avatar(gecos: &[u8]) -> u8 {
    let mut markers = gecos
        .split(|b| *b == b',')
        .skip(4)
        .filter_map(|f| f.strip_prefix(AVATAR));
    let result = match markers.next() {
        Some([b @ b'1'..=b'4']) => b - b'0',
        _ => 0,
    };
    if markers.next().is_some() { 0 } else { result }
}

fn update_gecos(old: &[u8], display: &str, avatar: u8) -> AccountResult<OsString> {
    let display = display.trim();
    if display.len() > 128
        || display
            .chars()
            .any(|c| c.is_control() || matches!(c, ',' | ':'))
        || avatar > 4
    {
        return Err("invalid");
    }
    let mut fields = old.split(|b| *b == b',');
    let _ = fields.next();
    let mut result = display.as_bytes().to_vec();
    let mut slots = 1;
    for (index, field) in fields.enumerate() {
        if index >= 3 && field.starts_with(AVATAR) {
            continue;
        }
        result.push(b',');
        result.extend_from_slice(field);
        slots += 1;
    }
    if avatar != 0 {
        result.extend(std::iter::repeat_n(
            b',',
            5_usize.saturating_sub(slots).max(1),
        ));
        result.extend_from_slice(AVATAR);
        result.push(b'0' + avatar);
    }
    Ok(OsString::from_vec(result))
}

fn forbid_self(caller: u32, target: u32) -> AccountResult<()> {
    if caller == target {
        Err("protected")
    } else {
        Ok(())
    }
}

fn forbid_busy(busy: &impl Fn(u32) -> AccountResult<bool>, uid: u32) -> AccountResult<()> {
    if busy(uid)? { Err("busy") } else { Ok(()) }
}

fn path_exists(path: &Path) -> AccountResult<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("unavailable"),
    }
}

fn retired(state: &Path, kind: &str, id: u32) -> AccountResult<bool> {
    path_exists(&state.join(format!("{kind}-{id}")))
}

fn reserve_ids(state: &Path, uid: u32, gid: u32) -> AccountResult<()> {
    fs::create_dir_all(state).map_err(|_| "failed")?;
    let parent = state.parent().ok_or("failed")?;
    sync_directory(parent.parent().ok_or("failed")?)?;
    sync_directory(parent)?;
    for (kind, id) in [("uid", uid), ("gid", gid)] {
        let path = state.join(format!("{kind}-{id}"));
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => file.sync_all().map_err(|_| "failed")?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("failed"),
        };
    }
    sync_directory(state)
}

fn sync_directory(dir: &Path) -> AccountResult<()> {
    File::open(dir)
        .and_then(|file| file.sync_all())
        .map_err(|_| "failed")
}

fn nss(database: &str, key: &str) -> AccountResult<Option<Vec<u8>>> {
    let output = fixed_command(GETENT)
        .args(["--", database, key])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "unavailable")?;
    match output.status.code() {
        Some(0) => Ok(Some(output.stdout)),
        Some(2) => Ok(None),
        _ => Err("unavailable"),
    }
}

fn nss_user_matches(key: &str, name: &[u8], uid: u32, gid: u32) -> AccountResult<bool> {
    Ok(nss("passwd", key)?.is_some_and(|passwd| {
        let line = passwd.strip_suffix(b"\n").unwrap_or(&passwd);
        fields::<7>(line).is_some_and(|[actual, _, raw_uid, raw_gid, ..]| {
            actual == name
                && number::<u32>(raw_uid) == Some(uid)
                && number::<u32>(raw_gid) == Some(gid)
        })
    }))
}

fn validate_password(password: &str) -> AccountResult<()> {
    // chpasswd consumes one record per line. PAM cannot accept NUL and may
    // truncate overlong secrets, so reject controls and enforce a byte bound.
    if password.chars().count() < 8
        || password.len() > 512
        || password.chars().any(char::is_control)
    {
        return Err("password");
    }
    Ok(())
}

fn set_password(name: &str, password: &str) -> AccountResult<()> {
    validate_password(password)?;
    let mut child = fixed_command(CHPASSWD)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "unavailable")?;
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut input| writeln!(input, "{name}:{password}").is_ok());
    let status = child.wait().map_err(|_| "failed")?;
    if wrote && status.success() {
        Ok(())
    } else {
        Err("password")
    }
}

fn fixed_command(tool: &str) -> Command {
    let mut cmd = Command::new(tool);
    // The service has a custom HOME for update tooling. Do not pass it or
    // the service manager's environment down to distribution account tools.
    cmd.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin")
        .env("LC_ALL", "C");
    cmd
}

fn run_text(tool: &str, args: &[&str]) -> AccountResult<()> {
    run_command(fixed_command(tool).args(args))
}

fn run(tool: &str, args: &[&OsStr]) -> AccountResult<()> {
    run_command(fixed_command(tool).args(args))
}

fn run_command(command: &mut Command) -> AccountResult<()> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| "unavailable")?;
    if status.success() {
        Ok(())
    } else {
        Err("failed")
    }
}
