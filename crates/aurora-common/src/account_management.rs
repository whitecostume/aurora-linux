//! Settings and the privileged `org.aurora.Accounts1` service share a closed
//! set of changes. Passwords are carried separately on a sealed anonymous file
//! descriptor.
use serde::{Deserialize, Serialize};

pub const SERVICE_NAME: &str = "org.aurora.Accounts1";
pub const OBJECT_PATH: &str = "/org/aurora/Accounts1";
pub const INTERFACE: &str = "org.aurora.Accounts1";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub caller: u32,
    pub users: Vec<User>,
    pub legacy: bool,
    pub pending: bool,
    #[serde(default)]
    pub session_labels: std::collections::BTreeMap<String, String>,
}

impl Snapshot {
    pub fn session_label<'a>(&'a self, id: &'a str) -> &'a str {
        self.session_labels.get(id).map_or(id, String::as_str)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub uid: u32,
    pub name: String,
    pub display: String,
    pub avatar: u8,
    pub admin: bool,
    pub disabled: bool,
    pub sessions: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Change {
    Create {
        name: String,
        display: String,
        admin: bool,
    },
    Profile {
        uid: u32,
        name: String,
        display: String,
        avatar: u8,
    },
    Password {
        uid: u32,
        name: String,
    },
    Admin {
        uid: u32,
        name: String,
        admin: bool,
    },
    Disable {
        uid: u32,
        name: String,
        disabled: bool,
    },
    Delete {
        uid: u32,
        name: String,
    },
    EndSession {
        uid: u32,
        name: String,
        session: String,
    },
    Migrate,
}

/// Stable error identifiers for localized feedback. Never display daemon stderr.
pub const ERRORS: &[&str] = &[
    "invalid",
    "exists",
    "protected",
    "busy",
    "last_admin",
    "unavailable",
    "failed",
    "password",
    "stale",
    "denied",
];

#[cfg(feature = "account-client")]
pub use client::{apply, fetch};

#[cfg(feature = "account-client")]
mod client {
    use super::*;
    use std::{
        fs::File,
        io::Write,
        os::fd::{AsRawFd, FromRawFd},
        time::Duration,
    };
    use zbus::{blocking::connection::Builder, zvariant::Fd};

    fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(
        method: &str,
        body: &B,
    ) -> Result<String, String> {
        let connection = Builder::system()
            .and_then(|b| b.method_timeout(Duration::from_secs(150)).build())
            .map_err(|_| "unavailable")?;
        let reply = connection
            .call_method(
                Some(SERVICE_NAME),
                OBJECT_PATH,
                Some(INTERFACE),
                method,
                body,
            )
            .map_err(|e| match e {
                zbus::Error::MethodError(name, _, _)
                    if name.as_str() == "org.freedesktop.DBus.Error.AccessDenied" =>
                {
                    "denied"
                }
                _ => "unavailable",
            })?;
        let result: String = reply.body().deserialize().map_err(|_| "failed")?;
        if ERRORS.contains(&result.as_str()) {
            Err(result)
        } else {
            Ok(result)
        }
    }

    pub fn fetch() -> Result<Snapshot, String> {
        serde_json::from_str(&call("ListAccounts", &())?).map_err(|_| "failed".into())
    }

    pub fn apply(change: Change, password: &str) -> Result<(), String> {
        if password.len() > 512 {
            return Err("password".into());
        }
        let request = serde_json::to_string(&change).map_err(|_| "invalid")?;
        let raw = unsafe {
            libc::memfd_create(
                c"aurora".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if raw < 0 {
            return Err("failed".into());
        }
        let mut file = unsafe { File::from_raw_fd(raw) };
        file.write_all(password.as_bytes()).map_err(|_| "failed")?;
        let seals =
            libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) } != 0 {
            return Err("failed".into());
        }
        match call("ChangeAccount", &(request, Fd::from(&file)))?.as_str() {
            "ok" => Ok(()),
            _ => Err("failed".into()),
        }
    }
}
