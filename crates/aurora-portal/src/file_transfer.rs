//! `org.freedesktop.portal.FileTransfer` backend for Aurora's portal.
//!
//! When `xdg-document-portal` (`org.freedesktop.portal.Documents`) is running on
//! the host, Flatpak applications use it directly. Exporting the matching
//! `org.freedesktop.portal.FileTransfer` interface on `aurora-portal` as well
//! provides full `application/vnd.portal.filetransfer` support for `aurora-appd`
//! sandboxes and isolated sessions without `xdg-document-portal`.

use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File},
    os::fd::{AsRawFd, OwnedFd},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aurora_appd::{AppId, AuditLog};
use zbus::{
    fdo,
    message::Header,
    zvariant::{OwnedFd as ZOwnedFd, OwnedValue},
};

use crate::{caller_app_scope, caller_is_sandboxed, docs};

const MAX_TRANSFERS: usize = 32;
const MAX_FILES_PER_TRANSFER: usize = 1024;
const TRANSFER_TTL: Duration = Duration::from_secs(60);

struct TransferFile {
    file: File,
    name: OsString,
    host_path: Option<PathBuf>,
}

struct TransferEntry {
    owner: String,
    autostop: bool,
    created: Instant,
    files: Vec<TransferFile>,
}

#[derive(Clone)]
pub struct FileTransferBackend {
    docs: Option<docs::DocStore>,
    transfers: Arc<Mutex<HashMap<String, TransferEntry>>>,
}

impl FileTransferBackend {
    pub fn new(docs: Option<docs::DocStore>) -> Self {
        Self {
            docs,
            transfers: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn generate_key() -> fdo::Result<String> {
        let mut bytes = [0u8; 16];
        let mut dev = File::open("/dev/urandom")
            .map_err(|err| fdo::Error::Failed(format!("urandom open failed: {err}")))?;
        use std::io::Read as _;
        dev.read_exact(&mut bytes)
            .map_err(|err| fdo::Error::Failed(format!("urandom read failed: {err}")))?;
        let mut key = String::with_capacity(32);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(key, "{b:02x}");
        }
        Ok(key)
    }

    fn prune_expired(map: &mut HashMap<String, TransferEntry>) {
        let now = Instant::now();
        map.retain(|_, entry| now.saturating_duration_since(entry.created) < TRANSFER_TTL);
    }
}

#[zbus::interface(name = "org.freedesktop.portal.FileTransfer")]
impl FileTransferBackend {
    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    async fn start_transfer(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        options: HashMap<String, OwnedValue>,
    ) -> fdo::Result<String> {
        if caller_is_sandboxed(&header, conn).await {
            return Err(fdo::Error::AccessDenied(
                "sandboxed clients cannot start host file transfers".into(),
            ));
        }
        let owner = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let autostop = options
            .get("autostop")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(true);
        let key = Self::generate_key()?;
        let mut guard = self
            .transfers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        Self::prune_expired(&mut guard);
        if guard.len() >= MAX_TRANSFERS {
            return Err(fdo::Error::LimitsExceeded(
                "too many active file transfers".into(),
            ));
        }
        guard.insert(
            key.clone(),
            TransferEntry {
                owner,
                autostop,
                created: Instant::now(),
                files: Vec::new(),
            },
        );
        Ok(key)
    }

    async fn add_files(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        key: String,
        fds: Vec<ZOwnedFd>,
        _options: HashMap<String, OwnedValue>,
    ) -> fdo::Result<()> {
        if caller_is_sandboxed(&header, conn).await {
            return Err(fdo::Error::AccessDenied(
                "sandboxed clients cannot add host files".into(),
            ));
        }
        let caller = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let mut guard = self
            .transfers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        Self::prune_expired(&mut guard);
        let Some(entry) = guard.get_mut(&key) else {
            return Err(fdo::Error::InvalidArgs("unknown file transfer key".into()));
        };
        if entry.owner != caller {
            return Err(fdo::Error::AccessDenied(
                "only the transfer owner may add files".into(),
            ));
        }
        for zfd in fds {
            if entry.files.len() >= MAX_FILES_PER_TRANSFER {
                break;
            }
            let owned: OwnedFd = zfd.into();
            let raw = owned.as_raw_fd();
            let resolved = fs::read_link(format!("/proc/self/fd/{raw}")).ok();
            let file = File::from(owned);
            let Ok(meta) = file.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let name = resolved
                .as_ref()
                .and_then(|p| p.file_name())
                .map(OsString::from)
                .unwrap_or_else(|| OsString::from("file"));
            entry.files.push(TransferFile {
                file,
                name,
                host_path: resolved,
            });
        }
        Ok(())
    }

    async fn retrieve_files(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
        key: String,
        options: HashMap<String, OwnedValue>,
    ) -> fdo::Result<Vec<String>> {
        let scope_app_id = caller_app_scope(&header, conn).await;
        let entry = {
            let mut guard = self
                .transfers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            Self::prune_expired(&mut guard);
            if guard.get(&key).is_some_and(|e| e.autostop) {
                guard.remove(&key)
            } else {
                // Non-autostop transfers still consume on retrieve only if caller
                // explicitly stops; duplicate file handles so multiple retrieves work.
                let Some(existing) = guard.get(&key) else {
                    return Err(fdo::Error::InvalidArgs("unknown file transfer key".into()));
                };
                let mut duped = Vec::with_capacity(existing.files.len());
                for item in &existing.files {
                    if let Ok(clone) = item.file.try_clone() {
                        duped.push(TransferFile {
                            file: clone,
                            name: item.name.clone(),
                            host_path: item.host_path.clone(),
                        });
                    }
                }
                Some(TransferEntry {
                    owner: existing.owner.clone(),
                    autostop: false,
                    created: existing.created,
                    files: duped,
                })
            }
        };

        let Some(entry) = entry else {
            return Err(fdo::Error::InvalidArgs("unknown file transfer key".into()));
        };

        // Determine sandbox app_id from the caller's cgroup scope (unforgeable),
        // falling back to an explicit app_id option ONLY for unsandboxed callers
        // (such as integration tests or compositor helpers).
        let requested_app_id = if scope_app_id.is_some() {
            scope_app_id
        } else {
            options
                .get("app_id")
                .and_then(|v| String::try_from(v.clone()).ok())
                .filter(|s| !s.is_empty())
        };

        if let Some(app_id) = requested_app_id {
            let parsed_id = AppId::parse(&app_id)
                .map_err(|err| fdo::Error::InvalidArgs(format!("invalid app_id: {err}")))?;
            let mut exposed = Vec::new();
            let mut names = Vec::new();
            let mut mode = "copy";
            for item in entry.files {
                if let Some(docs) = &self.docs
                    && docs.binding(parsed_id.as_str()) == docs::Binding::Current
                {
                    mode = "fuse";
                    if let Ok(shared_name) =
                        docs.share_fd_readonly(parsed_id.as_str(), item.file, &item.name)
                    {
                        let text = shared_name.to_string_lossy().into_owned();
                        names.push(text.clone());
                        exposed.push(format!("/app/home/portal/{text}"));
                    }
                } else if let Some(host_path) = item.host_path
                    && let Ok(shared_name) =
                        crate::copy_readonly_drop_into_appspace(&parsed_id, &host_path)
                {
                    let text = shared_name.to_string_lossy().into_owned();
                    names.push(text.clone());
                    exposed.push(format!("/app/home/portal/{text}"));
                }
            }
            if !names.is_empty()
                && let Err(err) = AuditLog::record_dnd_share(&parsed_id, mode, &names)
            {
                eprintln!("aurora-portal: audit log write failed: {err:#}");
            }
            return Ok(exposed);
        }

        // Unsandboxed host receiver: return the canonical host paths.
        let mut out = Vec::new();
        for item in entry.files {
            if let Some(path) = item.host_path {
                out.push(path.to_string_lossy().into_owned());
            }
        }
        Ok(out)
    }

    fn stop_transfer(&self, #[zbus(header)] header: Header<'_>, key: String) -> fdo::Result<()> {
        let caller = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let mut guard = self
            .transfers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if guard.get(&key).is_some_and(|e| e.owner == caller) {
            guard.remove(&key);
        }
        Ok(())
    }
}
