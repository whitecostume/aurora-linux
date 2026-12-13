//! The bus supplies the actor. The request may only identify the target.
use super::{
    BusKind, Connection, Header, Inner, accounts, caller_uid, effective_uid, fdo, migration,
};
use aurora_common::account_management::Change;
use std::{
    fs::File,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::FileExt,
    },
    path::Path,
    sync::{Arc, Mutex, atomic::Ordering},
};
use zeroize::Zeroizing;

static DIRECTORY: Mutex<()> = Mutex::new(());

fn authorization(change: &Change, caller: u32) -> (&'static str, Option<u32>) {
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

struct Gate(Arc<Inner>);
impl Drop for Gate {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

impl Inner {
    async fn actor(&self, connection: &Connection, header: &Header<'_>) -> fdo::Result<u32> {
        if self.bus != BusKind::System || effective_uid() != 0 {
            return Err(fdo::Error::AccessDenied(
                "system account service required".into(),
            ));
        }
        caller_uid(connection, header).await
    }

    pub(super) async fn list_accounts(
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

    pub(super) async fn change_account(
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
        // Never route account writes through the update development override.
        if let Err(error) = Self::check_policy(connection, header, action, "account change").await {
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
