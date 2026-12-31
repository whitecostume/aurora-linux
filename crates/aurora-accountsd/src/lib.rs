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
mod tests;
