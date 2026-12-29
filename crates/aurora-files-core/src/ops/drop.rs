//! Local URI transfers. The sender owns source deletion. A receiver must
//! never unlink a path merely because a foreign client put it in a URI list.
use super::*;
use std::collections::BTreeSet;

/// Files can rename its own selection on a verified desktop drop. Other
/// clients only exchange standard URI lists and never authorize a rename.
pub const DESKTOP_TRANSFER: &str = "application/x-aurora-desktop-transfer";
pub const PORTAL_FILETRANSFER: &str = "application/vnd.portal.filetransfer";
pub const URI_LIST: &str = "text/uri-list";
pub const MAX_BYTES: u64 = 256 * 1024;

pub fn uris(paths: &[PathBuf]) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    for path in paths {
        let Ok(path) = std::path::absolute(path) else {
            continue;
        };
        result.push_str("file://");
        for &b in path.as_os_str().as_bytes() {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                result.push(char::from(b));
            } else {
                let _ = write!(result, "%{b:02X}");
            }
        }
        result.push_str("\r\n");
    }
    result
}

fn local_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .get(..7)?
        .eq_ignore_ascii_case("file://")
        .then(|| &uri[7..])?;
    let (host, path) = rest.split_once('/')?;
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let bytes = path.split(['?', '#']).next()?.as_bytes();
    let mut decoded = vec![b'/'];
    let mut i = 0;
    while i < bytes.len() {
        let b = if bytes[i] == b'%' {
            let digit = |v: u8| char::from(v).to_digit(16).map(|d| d as u8);
            let b = digit(*bytes.get(i + 1)?)? * 16 + digit(*bytes.get(i + 2)?)?;
            if b == b'/' {
                return None;
            }
            i += 2;
            b
        } else {
            bytes[i]
        };
        if b == 0 {
            return None;
        }
        decoded.push(b);
        i += 1;
    }
    let path = PathBuf::from(OsString::from_vec(decoded));
    if path.file_name().is_none()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    Some(path)
}

pub fn paths(text: &str) -> io::Result<Vec<PathBuf>> {
    let mut seen = BTreeSet::new();
    let mut list = Vec::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let path = local_uri(line).ok_or_else(|| io::Error::other("expected a local file URI"))?;
        if seen.insert(path.clone()) {
            list.push(path);
        }
        if list.len() > 1024 {
            return Err(io::Error::other("too many drop entries"));
        }
    }
    if list.is_empty() {
        return Err(io::Error::other("empty drop"));
    }
    Ok(list)
}

/// Both clipboard and drag offers are untrusted streams. Require EOF before
/// copying anything so a truncated last URI cannot name a different file.
pub fn read_list(mut stream: std::os::unix::net::UnixStream) -> io::Result<Vec<PathBuf>> {
    use std::{
        io::Read,
        time::{Duration, Instant},
    };
    let mut data = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buf = [0; 8192];
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
        stream.set_read_timeout(Some(remaining))?;
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if (data.len() + n) as u64 > MAX_BYTES {
            return Err(io::Error::other("oversized URI list"));
        }
        data.extend_from_slice(&buf[..n]);
    }
    paths(std::str::from_utf8(&data).map_err(io::Error::other)?)
}

/// Bound both the number of outstanding receivers and the time a slow
/// receiver can retain a worker. Drop the pipe on rejection.
pub fn send(fd: std::os::fd::OwnedFd, payload: impl FnOnce() -> String + Send + 'static) {
    use std::{
        os::fd::AsRawFd,
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    if WRITES.fetch_add(1, Ordering::Relaxed) >= 4 {
        WRITES.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    std::thread::spawn(move || {
        let mut pipe = fs::File::from(fd);
        let text = payload();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut bytes = text.as_bytes();
        // The consumer may stop reading. Never block the event loop or
        // retain a worker indefinitely on a full pipe.
        let fd = pipe.as_raw_fd();
        // SAFETY: pipe owns the descriptor throughout both calls.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if text.len() as u64 <= MAX_BYTES
            && flags >= 0
            && unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == 0
        {
            while !bytes.is_empty() && Instant::now() < deadline {
                match pipe.write(bytes) {
                    Ok(0) => break,
                    Ok(n) => bytes = &bytes[n..],
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
        }
        WRITES.fetch_sub(1, Ordering::Relaxed);
    });
}

fn target(source: &Path, destination: &Path) -> io::Result<Option<(PathBuf, bool)>> {
    let name = source
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|n| !n.starts_with('.'))
        .ok_or_else(|| io::Error::other("not a visible desktop basename"))?;
    let dir = fs::canonicalize(destination)?;
    let parent = fs::canonicalize(
        source
            .parent()
            .ok_or_else(|| io::Error::other("missing parent"))?,
    )?;
    let meta = source.symlink_metadata()?;
    if !meta.is_file() && !meta.is_dir() && !meta.is_symlink() {
        return Err(io::Error::other("special file"));
    }
    if parent == dir {
        return Ok(None);
    }
    if meta.is_dir() && dir.starts_with(parent.join(name)) {
        return Err(io::Error::other("recursive drop"));
    }
    reject_mounts(source)?;
    let target = destination.join(unique_name(destination, name));
    let writable = !meta.permissions().readonly() && !parent.metadata()?.permissions().readonly();
    Ok(Some((target, writable)))
}

/// Only the source can rename. For a read-only or cross-device transfer
/// return the original URI so the recipient can copy it on its own worker.
pub fn move_or_defer(source: &Path, destination: &Path) -> io::Result<PathBuf> {
    let Some((target, writable)) = target(source, destination)? else {
        return Ok(source.to_owned());
    };
    if writable {
        match rename_without_replacing(source, &target) {
            Ok(()) => return Ok(target),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::CrossesDevices
                        | io::ErrorKind::PermissionDenied
                        | io::ErrorKind::ReadOnlyFilesystem
                ) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(source.to_owned())
}

/// Stage on the destination volume and publish only the finished copy.
/// An already moved path is idempotent, including its collision suffix.
pub fn copy(source: &Path, destination: &Path) -> io::Result<PathBuf> {
    let Some((target, _)) = target(source, destination)? else {
        return Ok(destination.join(source.file_name().unwrap()));
    };
    stage_copy(source, destination, &target)?;
    Ok(target)
}

/// Unlike the desktop's move receipt, pasting into the same directory
/// requests a new, collision-safe duplicate.
pub fn paste(paths: Vec<PathBuf>, destination: &Path) -> Report {
    let mut report = Report::default();
    for path in paths {
        let result = target(&path, destination).and_then(|choice| {
            let dest = match choice {
                Some((dest, _)) => dest,
                None => {
                    // target already validated the visible UTF-8 basename.
                    let name = path.file_name().unwrap().to_str().unwrap();
                    destination.join(unique_name(destination, name))
                }
            };
            stage_copy(&path, destination, &dest)
        });
        report.record(&path, result);
    }
    report
}

fn stage_copy(source: &Path, destination: &Path, target: &Path) -> io::Result<()> {
    let staging = tempfile::Builder::new()
        .prefix(".aurora-transfer-")
        .tempdir_in(destination)?;
    let payload = staging.path().join("payload");
    copy_recursive(source, &payload)?;
    rename_without_replacing(&payload, target)
}

/// System roots that must never be moved to the user's trash via drag-and-drop.
const PROTECTED_SYSTEM_ROOTS: &[&str] = &[
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/opt", "/proc", "/sbin", "/sys", "/usr",
];

fn is_protected_system_path(path: &Path) -> bool {
    if path == Path::new("/") || path == Path::new("/home") || path == Path::new("/var/home") {
        return true;
    }
    if PROTECTED_SYSTEM_ROOTS
        .iter()
        .any(|root| path == Path::new(root) || path.starts_with(root))
    {
        return true;
    }
    // On bootc / ostree systems `/home` is a symlink to `/var/home`, so
    // canonicalized user paths live under `/var/home/<user>/...`. Keep every
    // other `/var` subtree (and `/var/home` itself, above) protected.
    if path == Path::new("/var") || (path.starts_with("/var") && !path.starts_with("/var/home")) {
        return true;
    }
    if path == Path::new("/run") || (path.starts_with("/run") && !path.starts_with("/run/media")) {
        return true;
    }
    false
}

/// Validate a local path dropped onto the Dock trash before moving it.
///
/// Rejects relative paths, `..` traversal, filesystem/system roots, the user's
/// home directory itself, anything already inside the trash, mount points, and
/// symlinked parent directories whose canonical target escapes into a protected
/// root or trash directory. Trashing a symlink itself is allowed — `ops::trash`
/// moves the symlink entry without following its target.
pub fn validate_trash_target(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path.file_name().is_none()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid trash drop path",
        ));
    }
    if is_protected_system_path(path) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to trash a protected system path",
        ));
    }
    // Check existence without dereferencing a symlink target.
    let meta = path.symlink_metadata()?;
    if !meta.is_file() && !meta.is_dir() && !meta.is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cannot trash special file",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing parent directory"))?;
    let canonical_parent = fs::canonicalize(parent)?;
    if is_protected_system_path(&canonical_parent) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to trash a path inside a protected system directory",
        ));
    }
    let normalized = canonical_parent.join(path.file_name().unwrap());
    if is_protected_system_path(&normalized) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to trash a protected system path",
        ));
    }
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|p| fs::canonicalize(&p).ok().or(Some(p)))
        && normalized == home
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to trash home directory",
        ));
    }
    if let Some(trash) = super::trash_dir() {
        let trash_canon = fs::canonicalize(&trash).unwrap_or(trash);
        if normalized == trash_canon
            || normalized.starts_with(&trash_canon)
            || canonical_parent.starts_with(&trash_canon)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is already inside the trash",
            ));
        }
    }
    reject_mounts(&normalized)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drop_uri_round_trip_and_rejections() {
        let files = [
            PathBuf::from("/dir/a #%?\n.txt"),
            PathBuf::from(OsString::from_vec(b"/raw\xff".to_vec())),
        ];
        assert_eq!(paths(&uris(&files)).unwrap(), files);
        assert_eq!(
            paths("# comment\nfile://localhost/a%20b\nfile:///a%20b").unwrap(),
            [PathBuf::from("/a b")]
        );
        for line in [
            "file:///",
            "file://remote/document",
            "file:///a/%2E%2e/b",
            "file:///a%00",
            "file:///a%0Z",
            "file:///a%2fb",
            "/plain",
            "https://example.org",
        ] {
            assert!(paths(line).is_err(), "{line}");
        }
    }
    #[test]
    fn clipboard_paste_duplicates_in_place_and_rejects_recursive_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("notes.txt");
        fs::write(&file, b"notes").unwrap();
        let report = paste(vec![file.clone(), tmp.path().to_owned()], tmp.path());
        assert_eq!(report.done, [file]);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(
            fs::read(tmp.path().join("notes (2).txt")).unwrap(),
            b"notes"
        );
    }

    #[test]
    fn drop_cross_device_defers_to_copy_and_preserves_source() {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir().unwrap();
        let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        if tmp.path().metadata().unwrap().dev() == other.path().metadata().unwrap().dev() {
            return;
        }
        let path = tmp.path().join("cross.txt");
        fs::write(&path, b"cross volume").unwrap();
        assert_eq!(move_or_defer(&path, other.path()).unwrap(), path);
        let dest = copy(&path, other.path()).unwrap();
        assert_eq!(fs::read(dest).unwrap(), fs::read(&path).unwrap());
    }

    #[test]
    fn drop_copies_without_clobbering_and_moves_only_with_consent() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("desk");
        fs::create_dir(&dir).unwrap();
        let a = tmp.path().join("a.txt");
        fs::write(&a, b"abc").unwrap();
        std::os::unix::fs::symlink("missing", dir.join("a.txt")).unwrap();
        assert_eq!(copy(&a, &dir).unwrap(), dir.join("a (2).txt"));
        assert!(a.exists() && dir.join("a.txt").is_symlink());
        assert!(move_or_defer(tmp.path(), &dir).is_err());
        assert_eq!(move_or_defer(&a, &dir).unwrap(), dir.join("a (3).txt"));
        assert!(!a.exists());
        fs::write(&a, b"read only").unwrap();
        let mut mode = a.metadata().unwrap().permissions();
        mode.set_readonly(true);
        fs::set_permissions(&a, mode).unwrap();
        assert_eq!(
            fs::read(copy(&move_or_defer(&a, &dir).unwrap(), &dir).unwrap()).unwrap(),
            b"read only"
        );
        assert!(a.exists());
    }

    #[test]
    fn validate_trash_target_blocks_escapes_and_allows_safe_files_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("safe.txt");
        fs::write(&file, b"ok").unwrap();
        assert!(validate_trash_target(&file).is_ok());

        // Symlink inside a safe dir pointing at /etc/passwd: trashing moves
        // the symlink itself, not /etc/passwd, so validating the link succeeds.
        let link = tmp.path().join("link-to-etc");
        std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
        assert!(validate_trash_target(&link).is_ok());

        // A symlinked parent directory escaping into /etc must be rejected.
        let escape_dir = tmp.path().join("etc-alias");
        std::os::unix::fs::symlink("/etc", &escape_dir).unwrap();
        assert!(validate_trash_target(&escape_dir.join("hosts")).is_err());

        // Direct system roots, parent traversal, and relative paths fail.
        for bad in [
            Path::new("/"),
            Path::new("/home"),
            Path::new("/var/home"),
            Path::new("/var/log"),
            Path::new("/etc/hosts"),
            Path::new("/usr/bin"),
            Path::new("relative.txt"),
            &tmp.path().join("../safe.txt"),
        ] {
            assert!(validate_trash_target(bad).is_err(), "{}", bad.display());
        }

        // On bootc systems `/home` symlinks to `/var/home`: files inside
        // `/var/home/<user>/...` must not be rejected as protected `/var` paths,
        // while `/var`, `/var/home` itself, and `/var/log/...` remain blocked.
        assert!(!is_protected_system_path(Path::new(
            "/var/home/alice/Desktop/3.txt"
        )));
        assert!(is_protected_system_path(Path::new("/var")));
        assert!(is_protected_system_path(Path::new("/var/home")));
        assert!(is_protected_system_path(Path::new("/home")));
        assert!(is_protected_system_path(Path::new("/var/log/messages")));
    }
}
