//! FUSE document portal.
//!
//! The trusted portal process mounts one `aurora-doc` filesystem per user under
//! `$XDG_RUNTIME_DIR/aurora/doc`. Every application directory in it is a
//! virtual view of files the user explicitly picked for that application.
//!
//! The original host file is opened once, with `O_NOFOLLOW`, when the document
//! is shared; that descriptor is held by the portal. FUSE reads and writes use
//! `pread`/`pwrite` at the requested offset, so multi-gigabyte files are served
//! on demand and edits go straight to the original inode. The sandbox never
//! receives the host path and never gets a copy.

use std::{
    collections::{BTreeMap, HashMap},
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io,
    os::fd::AsRawFd,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use aurora_appd::AppId;
use fuser::{
    BackgroundSession, BsdFileFlags, Config, Errno, FileAttr, FileHandle, FileType as FuseFileType,
    Filesystem, FopenFlags, Generation, INodeNo, LockOwner, MountOption, OpenFlags, ReplyAttr,
    ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyWrite, Request, Session,
    SessionACL, TimeOrNow, WriteFlags,
};

const ROOT_INO: u64 = 1;
const TTL: Duration = Duration::from_secs(1);
const MAX_NAME_BYTES: usize = 200;
const MAX_DOCUMENTS: usize = 1024;

/// Shared, cloneable handle to the document table.
///
/// The D-Bus file chooser calls [`DocStore::share`]; the FUSE session reads the
/// same table. One mutex covers both because FUSE operations are short.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Binding {
    /// The sandbox was started with the current FUSE mount.
    Current,
    /// The sandbox holds a bind from a previous portal instance.
    Stale,
    /// The app was not launched with a document-portal bind.
    Absent,
}

#[derive(Clone)]
pub struct DocStore {
    inner: Arc<Mutex<Inner>>,
    mount_id: String,
    bindings: PathBuf,
    notifier: Arc<Mutex<Option<fuser::Notifier>>>,
}

struct Inner {
    next_ino: u64,
    next_fh: u64,
    apps: BTreeMap<String, AppEntry>,
    nodes: HashMap<u64, Node>,
    handles: HashMap<u64, OpenFile>,
}

struct AppEntry {
    ino: u64,
    docs: BTreeMap<OsString, Document>,
}

struct Document {
    ino: u64,
    /// Opened once at share time. The descriptor pins the original inode, so a
    /// later rename/symlink swap in the host directory cannot redirect I/O.
    file: File,
    writable: bool,
    dev: u64,
    file_ino: u64,
}

enum Node {
    App(String),
    File(String, OsString),
}

struct OpenFile {
    file: File,
    ino: u64,
    writable: bool,
}

impl Inner {
    fn new() -> Self {
        Self {
            next_ino: ROOT_INO + 1,
            next_fh: 1,
            apps: BTreeMap::new(),
            nodes: HashMap::new(),
            handles: HashMap::new(),
        }
    }

    fn alloc_ino(&mut self) -> u64 {
        let ino = self.next_ino;
        self.next_ino += 1;
        ino
    }

    fn app(&self, ino: INodeNo) -> Option<&AppEntry> {
        match self.nodes.get(&ino.0)? {
            Node::App(id) => self.apps.get(id),
            Node::File(..) => None,
        }
    }

    fn doc(&self, ino: INodeNo) -> Option<&Document> {
        match self.nodes.get(&ino.0)? {
            Node::File(id, name) => self.apps.get(id)?.docs.get(name),
            Node::App(_) => None,
        }
    }
}

impl DocStore {
    fn new(mount_id: String, bindings: PathBuf) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::new())),
            mount_id,
            bindings,
            notifier: Arc::new(Mutex::new(None)),
        }
    }

    fn set_notifier(&self, notifier: fuser::Notifier) {
        *self
            .notifier
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(notifier);
    }

    fn invalidate(&self, parent: u64, ino: u64, name: &OsStr) {
        let notifier = self
            .notifier
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(notifier) = notifier.as_ref() else {
            return;
        };
        let _ = notifier.inval_entry(INodeNo(parent), name);
        let _ = notifier.inval_inode(INodeNo(ino), 0, 0);
    }

    /// How `app_id` relates to the current mount. The binding marker is
    /// written by `aurora-appd` outside the sandbox and contains the mount id
    /// the sandbox was started with.
    pub fn binding(&self, app_id: &str) -> Binding {
        if AppId::parse(app_id).is_err() {
            return Binding::Absent;
        }
        match fs::read_to_string(self.bindings.join(app_id)) {
            Ok(value) if value.lines().next().unwrap_or("").trim() == self.mount_id => {
                Binding::Current
            }
            // The app is still bound to a dead mount from a previous portal
            // instance. A new copy would be hidden under that bind, so report
            // the stale state instead of returning an unusable path.
            Ok(_) => Binding::Stale,
            Err(_) => Binding::Absent,
        }
    }

    /// Publish `source` to `app_id` and return the file name the sandbox sees
    /// under `/app/home/portal`.
    pub fn share(&self, app_id: &str, source: &Path) -> Result<OsString> {
        self.share_with_access(app_id, source, true)
    }

    /// Publish `source` to `app_id` read-only (used for drag-and-drop drops
    /// into sandboxed applications so dropping a file grants read access
    /// without silent host write access).
    pub fn share_readonly(&self, app_id: &str, source: &Path) -> Result<OsString> {
        self.share_with_access(app_id, source, false)
    }

    fn share_with_access(
        &self,
        app_id: &str,
        source: &Path,
        allow_write: bool,
    ) -> Result<OsString> {
        let app = AppId::parse(app_id)?;
        let app = app.as_str().to_string();
        let source = source
            .canonicalize()
            .with_context(|| format!("resolving {}", source.display()))?;
        let metadata = fs::symlink_metadata(&source)
            .with_context(|| format!("reading metadata of {}", source.display()))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            bail!("document is not a regular file");
        }

        // Prefer a read-write descriptor when `allow_write` is true so edits
        // are written through. Read-only shares and files the user may only
        // read stay readable, and write opens are refused later in `open`.
        // O_NOFOLLOW makes the final resolution explicit even though the path
        // was canonicalized above.
        let flags = libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let (file, writable) = if allow_write {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(flags)
                .open(&source)
            {
                Ok(file) => (file, true),
                Err(err)
                    if err.kind() == io::ErrorKind::PermissionDenied
                        || err.raw_os_error() == Some(libc::EROFS) =>
                {
                    let file = OpenOptions::new()
                        .read(true)
                        .custom_flags(flags)
                        .open(&source)
                        .with_context(|| format!("opening {}", source.display()))?;
                    (file, false)
                }
                Err(err) => {
                    return Err(err).with_context(|| format!("opening {}", source.display()));
                }
            }
        } else {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(flags)
                .open(&source)
                .with_context(|| format!("opening {}", source.display()))?;
            (file, false)
        };
        let metadata = file.metadata().context("reading document metadata")?;
        if !metadata.is_file() {
            bail!("document is not a regular file");
        }
        let (dev, file_ino) = (metadata.dev(), metadata.ino());
        let base = source
            .file_name()
            .map(sanitize_name)
            .unwrap_or_else(|| OsString::from("file"));
        self.insert_shared(&app, file, writable, dev, file_ino, base)
    }

    /// Publish an already-opened regular file descriptor read-only to `app_id`.
    pub fn share_fd_readonly(
        &self,
        app_id: &str,
        file: File,
        display_name: &OsStr,
    ) -> Result<OsString> {
        let app = AppId::parse(app_id)?;
        let app = app.as_str().to_string();
        let metadata = file.metadata().context("reading document metadata")?;
        if !metadata.is_file() {
            bail!("document is not a regular file");
        }
        let (dev, file_ino) = (metadata.dev(), metadata.ino());
        let base = sanitize_name(display_name);
        self.insert_shared(&app, file, false, dev, file_ino, base)
    }

    /// Create (or truncate) a host file chosen through SaveFile and publish it
    /// as a writable document. The file is created by the trusted portal, so
    /// the app can write to it without ever seeing the host path.
    pub fn share_save(&self, app_id: &str, target: &Path) -> Result<OsString> {
        let app = AppId::parse(app_id)?;
        let name = target.file_name().context("save target has no file name")?;
        if name == OsStr::new(".") || name == OsStr::new("..") || name.as_bytes().contains(&b'/') {
            bail!("invalid save file name");
        }
        let parent = target
            .parent()
            .context("save target has no parent directory")?
            .canonicalize()
            .with_context(|| format!("resolving {}", target.display()))?;
        if !parent.is_dir() {
            bail!("save target directory is not a directory");
        }
        let target = parent.join(name);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&target)
            .with_context(|| format!("creating {}", target.display()))?;
        let metadata = file.metadata().context("reading saved file metadata")?;
        if !metadata.is_file() {
            bail!("save target is not a regular file");
        }
        let (dev, file_ino) = (metadata.dev(), metadata.ino());
        self.insert_shared(app.as_str(), file, true, dev, file_ino, sanitize_name(name))
    }

    fn insert_shared(
        &self,
        app: &str,
        file: File,
        writable: bool,
        dev: u64,
        file_ino: u64,
        base: OsString,
    ) -> Result<OsString> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !inner.apps.contains_key(app) {
            let ino = inner.alloc_ino();
            inner.apps.insert(
                app.to_string(),
                AppEntry {
                    ino,
                    docs: BTreeMap::new(),
                },
            );
            inner.nodes.insert(ino, Node::App(app.to_string()));
        }

        // Selecting the same original twice returns the same document name.
        let existing = inner.apps.get(app).and_then(|entry| {
            entry
                .docs
                .iter()
                .find(|(_, document)| document.dev == dev && document.file_ino == file_ino)
                .map(|(name, _)| name.clone())
        });
        if let Some(name) = existing {
            return Ok(name);
        }
        let total: usize = inner.apps.values().map(|entry| entry.docs.len()).sum();
        if total >= MAX_DOCUMENTS {
            bail!("document portal reached its limit of {MAX_DOCUMENTS} documents");
        }

        let ino = inner.alloc_ino();
        let name = {
            let entry = inner.apps.get(app).expect("app entry was just inserted");
            unique_name(&entry.docs, &base)
        };
        let entry = inner.apps.get_mut(app).expect("app entry exists");
        entry.docs.insert(
            name.clone(),
            Document {
                ino,
                file,
                writable,
                dev,
                file_ino,
            },
        );
        inner
            .nodes
            .insert(ino, Node::File(app.to_string(), name.clone()));
        Ok(name)
    }

    /// Revoke one document. The host file is untouched; the pinned descriptor
    /// and all open handles are closed, so new lookups fail and open handles
    /// return EBADF.
    pub fn revoke(&self, app_id: &str, name: &OsStr) -> bool {
        let Ok(app) = AppId::parse(app_id) else {
            return false;
        };
        let app = app.as_str();
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(entry) = inner.apps.get_mut(app) else {
            return false;
        };
        let Some(document) = entry.docs.remove(name) else {
            return false;
        };
        let ino = document.ino;
        let app_ino = entry.ino;
        let empty = entry.docs.is_empty();
        if empty {
            inner.apps.remove(app);
            inner.nodes.remove(&app_ino);
        }
        inner.handles.retain(|_, handle| handle.ino != ino);
        inner.nodes.remove(&ino);
        drop(inner);
        self.invalidate(app_ino, ino, name);
        true
    }

    /// Close every document belonging to an application (used when the app
    /// exits or its sandbox binding disappears).
    pub fn close_app(&self, app_id: &str) -> usize {
        let Ok(app) = AppId::parse(app_id) else {
            return 0;
        };
        let app = app.as_str();
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(entry) = inner.apps.remove(app) else {
            return 0;
        };
        let count = entry.docs.len();
        let app_ino = entry.ino;
        let docs = entry
            .docs
            .iter()
            .map(|(name, document)| (name.clone(), document.ino))
            .collect::<Vec<_>>();
        let inodes = docs.iter().map(|(_, ino)| *ino).collect::<Vec<_>>();
        inner
            .handles
            .retain(|_, handle| !inodes.contains(&handle.ino));
        for ino in &inodes {
            inner.nodes.remove(ino);
        }
        inner.nodes.remove(&app_ino);
        drop(inner);
        for (name, ino) in docs {
            self.invalidate(app_ino, ino, &name);
        }
        count
    }

    pub fn list(&self) -> Vec<(String, String)> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner
            .apps
            .iter()
            .flat_map(|(app, entry)| {
                entry
                    .docs
                    .keys()
                    .map(move |name| (app.clone(), name.to_string_lossy().into_owned()))
            })
            .collect()
    }

    fn apps_with_docs(&self) -> Vec<String> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner
            .apps
            .iter()
            .filter(|(_, entry)| !entry.docs.is_empty())
            .map(|(app, _)| app.clone())
            .collect()
    }

    fn binding_alive(&self, app_id: &str) -> bool {
        let Ok(contents) = fs::read_to_string(self.bindings.join(app_id)) else {
            return false;
        };
        let mut lines = contents.lines();
        if lines.next().unwrap_or("").trim() != self.mount_id {
            return false;
        }
        let Some(pid) = lines
            .next()
            .and_then(|line| line.trim().parse::<i32>().ok())
        else {
            return true;
        };
        if pid <= 0 {
            return false;
        }
        if unsafe { libc::kill(pid, 0) } == 0 {
            return true;
        }
        io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

fn sanitize_name(name: &OsStr) -> OsString {
    let mut bytes = name
        .as_bytes()
        .iter()
        .map(|&byte| {
            if byte == b'/' || byte < 0x20 || byte == 0x7f {
                b'_'
            } else {
                byte
            }
        })
        .collect::<Vec<_>>();
    bytes.truncate(MAX_NAME_BYTES);
    if bytes.is_empty() || bytes == b"." || bytes == b".." {
        bytes = b"file".to_vec();
    }
    OsString::from_vec(bytes)
}

fn unique_name(docs: &BTreeMap<OsString, Document>, base: &OsStr) -> OsString {
    if !docs.contains_key(base) {
        return base.to_os_string();
    }
    let base = base.to_string_lossy();
    for suffix in 1..10_000 {
        let candidate = OsString::from(format!("{base} ({suffix})"));
        if !docs.contains_key(&candidate) {
            return candidate;
        }
    }
    OsString::from(format!("{base} (many)"))
}

/// A mounted document filesystem plus the shared table used by the backend.
pub struct DocService {
    store: DocStore,
    session: Option<BackgroundSession>,
    ready: PathBuf,
    stop_lifecycle: Arc<AtomicBool>,
    lifecycle: Option<JoinHandle<()>>,
    /// Held for the life of the daemon so a second portal cannot unmount the
    /// live filesystem while trying to start.
    _lock: File,
}

impl DocService {
    /// Mount the per-user document filesystem. Failure is recoverable: the
    /// caller falls back to the copy-based delivery path.
    pub fn start(runtime: &Path) -> Result<Self> {
        if env::var_os("AURORA_DOCPORTAL").as_deref() == Some(OsStr::new("0")) {
            bail!("FUSE document portal disabled by AURORA_DOCPORTAL=0");
        }
        let base = runtime.join("aurora");
        let root = base.join("doc");
        let ready = base.join("doc-ready");
        ensure_private_dir(&base)?;

        let lock_path = base.join("doc-portal.lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)
            .with_context(|| format!("creating {}", lock_path.display()))?;
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            bail!(
                "another document portal is running ({})",
                io::Error::last_os_error()
            );
        }

        // A previous portal may have been killed without unmounting. FUSE
        // leaves the mountpoint behind with ENOTCONN, which blocks even a
        // stat of the directory; detect it through mountinfo and detach it
        // before touching the path.
        if mounted_at(&root) {
            stale_unmount(&root);
        }
        ensure_private_dir(&root)?;
        let _ = fs::remove_file(&ready);

        let mount_id = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        let store = DocStore::new(mount_id.clone(), base.join("doc-bindings"));

        let mut config = Config::default();
        config.mount_options = vec![
            MountOption::FSName("aurora-doc".to_string()),
            MountOption::Subtype("aurora-doc".to_string()),
            MountOption::DefaultPermissions,
            MountOption::NoDev,
            MountOption::NoSuid,
            MountOption::NoExec,
            MountOption::NoAtime,
        ];
        config.acl = SessionACL::Owner;

        let mount = |store: DocStore| -> io::Result<BackgroundSession> {
            let filesystem = DocFilesystem { store };
            let session = Session::new(filesystem, &root, &config)?;
            session.spawn()
        };
        let session = match mount(store.clone()) {
            Ok(session) => {
                store.set_notifier(session.notifier());
                session
            }
            Err(err) => {
                // Retry once after cleaning up a mount that appeared between
                // the check above and the mount attempt.
                let _ = err;
                stale_unmount(&root);
                mount(store.clone()).context("mounting the FUSE document portal")?
            }
        };

        let mut ready_file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&ready)
            .with_context(|| format!("creating {}", ready.display()))?;
        use std::io::Write as _;
        ready_file
            .write_all(mount_id.as_bytes())
            .with_context(|| format!("writing {}", ready.display()))?;
        ready_file.sync_all().ok();

        eprintln!(
            "aurora-portal: FUSE document portal mounted at {} ({mount_id})",
            root.display()
        );
        let stop_lifecycle = Arc::new(AtomicBool::new(false));
        let lifecycle = spawn_lifecycle(store.clone(), stop_lifecycle.clone());
        Ok(Self {
            store,
            session: Some(session),
            ready,
            stop_lifecycle,
            lifecycle: Some(lifecycle),
            _lock: lock,
        })
    }

    pub fn store(&self) -> DocStore {
        self.store.clone()
    }
}

impl Drop for DocService {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.ready);
        self.stop_lifecycle.store(true, Ordering::Relaxed);
        if let Some(lifecycle) = self.lifecycle.take() {
            let _ = lifecycle.join();
        }
        if let Some(session) = self.session.take() {
            let _ = session.umount_and_join();
        }
    }
}

/// Close documents whose sandbox binding vanished or whose appd process died.
/// appd removes the marker on normal exit; the PID check covers SIGKILL.
fn spawn_lifecycle(store: DocStore, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(250));
            for app in store.apps_with_docs() {
                if store.binding_alive(&app) {
                    continue;
                }
                let closed = store.close_app(&app);
                if closed > 0 {
                    eprintln!("aurora-portal: closed {closed} document(s) for exited {app}");
                }
            }
        }
    })
}

fn ensure_private_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                bail!("refusing symlinked document portal path {}", path.display());
            }
            if !metadata.is_dir() {
                bail!(
                    "document portal path is not a directory: {}",
                    path.display()
                );
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
        }
        Err(err) => return Err(err).with_context(|| format!("inspecting {}", path.display())),
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("securing {}", path.display()))?;
    Ok(())
}

/// Check mountinfo instead of `stat`, because a dead FUSE mount fails to
/// stat with ENOTCONN.
fn mounted_at(path: &Path) -> bool {
    let Ok(mountinfo) = fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    let wanted = path.to_string_lossy();
    mountinfo.lines().any(|line| {
        line.split_whitespace()
            .nth(4)
            .map(|mountpoint| mountpoint == wanted || unescape_mountinfo(mountpoint) == wanted)
            .unwrap_or(false)
    })
}

fn unescape_mountinfo(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\'
            && index + 3 < bytes.len()
            && bytes[index + 1..index + 4].iter().all(u8::is_ascii_digit)
        {
            let octal = std::str::from_utf8(&bytes[index + 1..index + 4])
                .ok()
                .and_then(|digits| u8::from_str_radix(digits, 8).ok());
            if let Some(byte) = octal {
                out.push(byte);
                index += 4;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn stale_unmount(path: &Path) {
    for tool in ["fusermount3", "fusermount"] {
        match Command::new(tool).arg("-u").arg("-z").arg(path).status() {
            Ok(status) if status.success() => return,
            _ => continue,
        }
    }
}

struct DocFilesystem {
    store: DocStore,
}

impl DocFilesystem {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn root_attr(&self) -> FileAttr {
        directory_attr(INodeNo(ROOT_INO), self.now())
    }

    fn app_attr(&self, ino: u64) -> FileAttr {
        directory_attr(INodeNo(ino), self.now())
    }

    fn file_attr(&self, ino: u64, metadata: &fs::Metadata) -> FileAttr {
        FileAttr {
            ino: INodeNo(ino),
            size: metadata.len(),
            blocks: metadata.len().div_ceil(512),
            atime: unix_time(metadata.atime(), metadata.atime_nsec()),
            mtime: unix_time(metadata.mtime(), metadata.mtime_nsec()),
            ctime: unix_time(metadata.ctime(), metadata.ctime_nsec()),
            crtime: UNIX_EPOCH,
            kind: FuseFileType::RegularFile,
            perm: (metadata.mode() & 0o7777) as u16,
            nlink: 1,
            uid: metadata.uid(),
            gid: metadata.gid(),
            rdev: 0,
            blksize: 4096,
            flags: 0,
        }
    }
}

fn directory_attr(ino: INodeNo, time: SystemTime) -> FileAttr {
    FileAttr {
        ino,
        size: 0,
        blocks: 0,
        atime: time,
        mtime: time,
        ctime: time,
        crtime: UNIX_EPOCH,
        kind: FuseFileType::Directory,
        perm: 0o700,
        nlink: 2,
        uid: unsafe { libc::getuid() },
        gid: unsafe { libc::getgid() },
        rdev: 0,
        blksize: 4096,
        flags: 0,
    }
}

fn unix_time(seconds: i64, nanos: i64) -> SystemTime {
    if seconds < 0 {
        return UNIX_EPOCH;
    }
    UNIX_EPOCH + Duration::new(seconds as u64, nanos.clamp(0, 999_999_999) as u32)
}

impl Filesystem for DocFilesystem {
    fn lookup(&self, _request: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let mut inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if parent == INodeNo(ROOT_INO) {
            let Some(name) = name.to_str() else {
                return reply.error(Errno::ENOENT);
            };
            if AppId::parse(name).is_err() {
                return reply.error(Errno::ENOENT);
            }
            if !inner.apps.contains_key(name) {
                let ino = inner.alloc_ino();
                inner.apps.insert(
                    name.to_string(),
                    AppEntry {
                        ino,
                        docs: BTreeMap::new(),
                    },
                );
                inner.nodes.insert(ino, Node::App(name.to_string()));
            }
            let ino = inner.apps[name].ino;
            drop(inner);
            return reply.entry(&TTL, &self.app_attr(ino), Generation(0));
        }

        let Some(app) = inner.app(parent) else {
            return reply.error(Errno::ENOTDIR);
        };
        let Some(document) = app.docs.get(name) else {
            return reply.error(Errno::ENOENT);
        };
        let ino = document.ino;
        let metadata = match document.file.metadata() {
            Ok(metadata) => metadata,
            Err(_) => return reply.error(Errno::EIO),
        };
        drop(inner);
        reply.entry(&TTL, &self.file_attr(ino, &metadata), Generation(0));
    }

    fn getattr(&self, _request: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        if ino == INodeNo(ROOT_INO) {
            return reply.attr(&TTL, &self.root_attr());
        }
        let inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(app) = inner.app(ino) {
            let attr = self.app_attr(app.ino);
            drop(inner);
            return reply.attr(&TTL, &attr);
        }
        let Some(document) = inner.doc(ino) else {
            return reply.error(Errno::ENOENT);
        };
        match document.file.metadata() {
            Ok(metadata) => {
                let attr = self.file_attr(ino.0, &metadata);
                drop(inner);
                reply.attr(&TTL, &attr);
            }
            Err(_) => reply.error(Errno::EIO),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn setattr(
        &self,
        _request: &Request,
        ino: INodeNo,
        mode: Option<u32>,
        uid: Option<u32>,
        gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        fh: Option<FileHandle>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<BsdFileFlags>,
        _kill_suid_gid: bool,
        reply: ReplyAttr,
    ) {
        if mode.is_some() || uid.is_some() || gid.is_some() {
            return reply.error(Errno::EPERM);
        }
        let Some(size) = size else {
            return reply.error(Errno::EPERM);
        };
        let inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(document) = inner.doc(ino) else {
            return reply.error(Errno::ENOENT);
        };
        let target = match fh {
            Some(handle) => match inner.handles.get(&handle.0) {
                Some(open) if open.ino == ino.0 => &open.file,
                _ => return reply.error(Errno::EBADF),
            },
            None => &document.file,
        };
        match target.set_len(size) {
            Ok(()) => match document.file.metadata() {
                Ok(metadata) => {
                    let attr = self.file_attr(ino.0, &metadata);
                    drop(inner);
                    reply.attr(&TTL, &attr);
                }
                Err(_) => reply.error(Errno::EIO),
            },
            Err(err) => reply.error(Errno::from(err)),
        }
    }

    fn open(
        &self,
        _request: &Request,
        ino: INodeNo,
        flags: OpenFlags,
        _kill_suid_gid: bool,
        reply: ReplyOpen,
    ) {
        let wants_write = !matches!(flags.acc_mode(), fuser::OpenAccMode::O_RDONLY);
        let mut inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(document) = inner.doc(ino) else {
            return reply.error(Errno::ENOENT);
        };
        if wants_write && !document.writable {
            return reply.error(Errno::EACCES);
        }
        let file = match document.file.try_clone() {
            Ok(file) => file,
            Err(_) => return reply.error(Errno::EIO),
        };
        let handle = inner.next_fh;
        inner.next_fh += 1;
        inner.handles.insert(
            handle,
            OpenFile {
                file,
                ino: ino.0,
                writable: wants_write,
            },
        );
        reply.opened(FileHandle(handle), FopenFlags::empty());
    }

    fn read(
        &self,
        _request: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(handle) = inner.handles.get(&fh.0) else {
            return reply.error(Errno::EBADF);
        };
        if handle.ino != ino.0 {
            return reply.error(Errno::EBADF);
        }
        let mut data = vec![0u8; size as usize];
        match handle.file.read_at(&mut data, offset) {
            Ok(read) => {
                data.truncate(read);
                drop(inner);
                reply.data(&data);
            }
            Err(err) => reply.error(Errno::from(err)),
        }
    }

    fn write(
        &self,
        _request: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        data: &[u8],
        _write_flags: WriteFlags,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(handle) = inner.handles.get(&fh.0) else {
            return reply.error(Errno::EBADF);
        };
        if handle.ino != ino.0 || !handle.writable {
            return reply.error(Errno::EACCES);
        }
        match handle.file.write_at(data, offset) {
            Ok(written) => reply.written(written as u32),
            Err(err) => reply.error(Errno::from(err)),
        }
    }

    fn flush(
        &self,
        _request: &Request,
        _ino: INodeNo,
        _fh: FileHandle,
        _lock_owner: LockOwner,
        reply: ReplyEmpty,
    ) {
        reply.ok();
    }

    fn release(
        &self,
        _request: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        let mut inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner.handles.remove(&fh.0);
        reply.ok();
    }

    fn fsync(
        &self,
        _request: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        datasync: bool,
        reply: ReplyEmpty,
    ) {
        let inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(handle) = inner.handles.get(&fh.0) else {
            return reply.error(Errno::EBADF);
        };
        let result = if datasync {
            handle.file.sync_data()
        } else {
            handle.file.sync_all()
        };
        match result {
            Ok(()) => reply.ok(),
            Err(err) => reply.error(Errno::from(err)),
        }
    }

    fn opendir(&self, _request: &Request, _ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        reply.opened(FileHandle(0), FopenFlags::empty());
    }

    fn readdir(
        &self,
        _request: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let inner = self
            .store
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if ino == INodeNo(ROOT_INO) {
            let mut entries = Vec::with_capacity(inner.apps.len() + 2);
            entries.push((
                INodeNo(ROOT_INO),
                OsString::from("."),
                FuseFileType::Directory,
            ));
            entries.push((
                INodeNo(ROOT_INO),
                OsString::from(".."),
                FuseFileType::Directory,
            ));
            for (name, app) in &inner.apps {
                entries.push((
                    INodeNo(app.ino),
                    OsString::from(name),
                    FuseFileType::Directory,
                ));
            }
            drop(inner);
            for (index, (entry_ino, name, kind)) in
                entries.into_iter().enumerate().skip(offset as usize)
            {
                if reply.add(entry_ino, (index + 1) as u64, kind, name) {
                    break;
                }
            }
            return reply.ok();
        }

        let Some(app) = inner.app(ino) else {
            return reply.error(Errno::ENOTDIR);
        };
        let mut entries = Vec::with_capacity(app.docs.len() + 2);
        entries.push((
            INodeNo(app.ino),
            OsString::from("."),
            FuseFileType::Directory,
        ));
        entries.push((
            INodeNo(ROOT_INO),
            OsString::from(".."),
            FuseFileType::Directory,
        ));
        for (name, document) in &app.docs {
            entries.push((
                INodeNo(document.ino),
                name.clone(),
                FuseFileType::RegularFile,
            ));
        }
        drop(inner);
        for (index, (entry_ino, name, kind)) in
            entries.into_iter().enumerate().skip(offset as usize)
        {
            if reply.add(entry_ino, (index + 1) as u64, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn releasedir(
        &self,
        _request: &Request,
        _ino: INodeNo,
        _fh: FileHandle,
        _flags: OpenFlags,
        reply: ReplyEmpty,
    ) {
        reply.ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static TEST_ID: AtomicU32 = AtomicU32::new(1);

    fn temp_dir() -> PathBuf {
        let path = env::temp_dir().join(format!(
            "aurora-doc-test-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn names_are_sanitized_and_bounded() {
        assert_eq!(sanitize_name(OsStr::new("a/b")), OsString::from("a_b"));
        assert_eq!(sanitize_name(OsStr::new("..")), OsString::from("file"));
        assert_eq!(sanitize_name(OsStr::new("")), OsString::from("file"));
        let long = OsString::from("x".repeat(400));
        assert!(sanitize_name(&long).len() <= MAX_NAME_BYTES);
    }

    #[test]
    fn duplicates_get_unique_names() {
        let dir = temp_dir();
        let store = DocStore::new("test".into(), dir.join("bindings"));
        let first = dir.join("report.txt");
        fs::write(&first, b"one").unwrap();
        let name = store.share("org.example.App", &first).unwrap();
        assert_eq!(name, OsString::from("report.txt"));
        // Sharing the same inode again is idempotent.
        assert_eq!(store.share("org.example.App", &first).unwrap(), name);

        let second = dir.join("other.txt");
        fs::write(&second, b"two").unwrap();
        let other = store.share("org.example.App", &second).unwrap();
        assert_eq!(other, OsString::from("other.txt"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn binding_markers_distinguish_mount_instances() {
        let dir = temp_dir();
        let bindings = dir.join("bindings");
        fs::create_dir_all(&bindings).unwrap();
        let store = DocStore::new("mount-1".into(), bindings.clone());

        assert_eq!(store.binding("org.example.App"), Binding::Absent);
        fs::write(bindings.join("org.example.App"), "mount-1\n").unwrap();
        assert_eq!(store.binding("org.example.App"), Binding::Current);
        // A restart changes the mount id; the old sandbox bind is now dead.
        fs::write(bindings.join("org.example.App"), "mount-0\n").unwrap();
        assert_eq!(store.binding("org.example.App"), Binding::Stale);
        let _ = fs::remove_dir_all(&dir);
    }
}
