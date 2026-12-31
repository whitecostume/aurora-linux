//! File operations: copy, move, rename, create and delete-to-trash.
//!
//! Every operation returns a [`Report`] instead of failing on the first error:
//! a paste of twenty files where three are permission-denied should copy the
//! seventeen and say what happened to the rest, not abort silently.
//!
//! Deleting uses the freedesktop trash specification rather than
//! `unlink`: `~/.local/share/Trash/files/<name>` plus a matching
//! `info/<name>.trashinfo` recording the original path and deletion time. That
//! is what makes a file recoverable from another file manager and what the
//! "restore" path reads.

pub mod drop;

use std::{
    ffi::{CString, OsString},
    fs, io,
    io::Write,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

/// What happened to one or more files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Paths that were handled successfully.
    pub done: Vec<PathBuf>,
    /// `(path, reason)` for everything that failed.
    pub failed: Vec<(PathBuf, String)>,
    /// A one-line summary for the status bar.
    pub message: String,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.failed.is_empty()
    }

    fn single(path: PathBuf, message: impl Into<String>) -> Self {
        Self {
            done: vec![path],
            failed: Vec::new(),
            message: message.into(),
        }
    }

    fn record(&mut self, path: &Path, result: io::Result<()>) {
        match result {
            Ok(()) => self.done.push(path.to_path_buf()),
            Err(err) => self.failed.push((path.to_path_buf(), err.to_string())),
        }
    }

    /// Fill in `message` from the counts, when the caller has not set one.
    fn finish(mut self, verb: &str) -> Self {
        if self.message.is_empty() {
            let count = self.done.len();
            self.message = if self.failed.is_empty() {
                format!("{verb} {count} item{}", if count == 1 { "" } else { "s" })
            } else if count == 0 {
                format!(
                    "Could not {verb} {} item(s): {}",
                    self.failed.len(),
                    self.failed
                        .first()
                        .map(|(_, reason)| reason.as_str())
                        .unwrap_or("unknown error")
                )
            } else {
                format!("{verb} {count}, {} failed", self.failed.len())
            };
        }
        self
    }
}

/// A free name in `dir` for `name`, appending ` (2)`, ` (3)` … before the
/// extension, like every other file manager. Used when a paste collides.
pub fn unique_name(dir: &Path, name: &str) -> String {
    if dir.join(name).symlink_metadata().is_err() {
        return name.to_string();
    }
    let (stem, extension) = split_extension(name);
    for counter in 2..10_000 {
        let candidate = numbered_name(stem, extension, counter);
        if dir.join(&candidate).symlink_metadata().is_err() {
            return candidate;
        }
    }
    // A directory with ten thousand copies of one name is beyond saving; the
    // timestamp keeps the paste from looping forever.
    format!(
        "{stem} ({}){}{extension}",
        std::process::id(),
        if extension.is_empty() { "" } else { "." }
    )
}

fn numbered_name(stem: &str, extension: &str, counter: u32) -> String {
    if extension.is_empty() {
        format!("{stem} ({counter})")
    } else {
        format!("{stem} ({counter}).{extension}")
    }
}

/// `"a.tar.gz"` -> `("a.tar", "gz")`; `"README"` -> `("README", "")`.
fn split_extension(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => (stem, extension),
        _ => (name, ""),
    }
}

/// Copy `sources` into `destination`, renaming collisions instead of
/// overwriting. Directories are copied recursively.
pub fn copy_into(sources: &[PathBuf], destination: &Path) -> Report {
    let mut report = Report::default();
    for source in sources {
        if !source.exists() {
            report
                .failed
                .push((source.clone(), "no longer exists".to_string()));
            continue;
        }
        let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
            report
                .failed
                .push((source.clone(), "name is not valid UTF-8".to_string()));
            continue;
        };
        let target = destination.join(unique_name(destination, name));
        report.record(source, copy_recursive(source, &target));
    }
    report.finish("Copied")
}

/// Move `sources` into `destination`. A move inside the same filesystem is a
/// rename; across filesystems it copies then removes the source, and the
/// source is only removed when the copy succeeded.
pub fn move_into(sources: &[PathBuf], destination: &Path) -> Report {
    let mut report = Report::default();
    for source in sources {
        if !source.exists() {
            report
                .failed
                .push((source.clone(), "no longer exists".to_string()));
            continue;
        }
        let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
            report
                .failed
                .push((source.clone(), "name is not valid UTF-8".to_string()));
            continue;
        };
        // Moving a directory into itself would delete the source tree.
        if destination.starts_with(source) && destination != source {
            report.failed.push((
                source.clone(),
                "cannot move a folder into itself".to_string(),
            ));
            continue;
        }
        let target = destination.join(unique_name(destination, name));
        match fs::rename(source, &target) {
            Ok(()) => report.done.push(source.clone()),
            Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
                let copied = copy_recursive(source, &target);
                match copied {
                    Ok(()) => match remove_tree(source) {
                        Ok(()) => report.done.push(source.clone()),
                        Err(err) => report
                            .failed
                            .push((source.clone(), format!("copied but not removed: {err}"))),
                    },
                    Err(err) => report.failed.push((source.clone(), err.to_string())),
                }
            }
            Err(err) => report.failed.push((source.clone(), err.to_string())),
        }
    }
    report.finish("Moved")
}

fn copy_recursive(source: &Path, target: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &target.join(entry.file_name()))?;
        }
        // Preserve the mode so an executable script stays executable.
        let permissions = metadata.permissions();
        let _ = fs::set_permissions(target, permissions);
        Ok(())
    } else if metadata.is_symlink() {
        let link = fs::read_link(source)?;
        std::os::unix::fs::symlink(link, target)
    } else if metadata.is_file() {
        fs::copy(source, target).map(|_| ())
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "cannot copy special files",
        ))
    }
}

fn rename_without_replacing(source: &Path, target: &Path) -> io::Result<()> {
    let source = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: both paths are valid C strings for the duration of the call.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

// Copy into a private staging directory on the destination filesystem. Only
// a complete copy becomes visible. If source cleanup fails, keep the visible
// copy and tell the caller to preserve any metadata needed to recover it.
fn transfer(source: &Path, target: &Path, staging_parent: &Path) -> io::Result<Option<io::Error>> {
    reject_mounts(source)?;
    match rename_without_replacing(source, target) {
        Ok(()) => return Ok(None),
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {}
        Err(err) => return Err(err),
    }
    let staging = tempfile::Builder::new()
        .prefix(".aurora-transfer-")
        .tempdir_in(staging_parent)?;
    let payload = staging.path().join("payload");
    copy_recursive(source, &payload)?;
    rename_without_replacing(&payload, target)?;
    Ok(remove_tree(source).err())
}

// remove_dir_all follows mount points, including bind mounts on the same
// device. Check the namespace's mount table before moving or removing a tree.
fn reject_mounts(source: &Path) -> io::Result<()> {
    if !source.symlink_metadata()?.is_dir() {
        return Ok(());
    }
    let source = fs::canonicalize(source)?;
    let mountinfo = fs::read("/proc/self/mountinfo")?;
    for line in mountinfo.split(|byte| *byte == b'\n') {
        let Some(mount) = line.split(|byte| *byte == b' ').nth(4) else {
            continue;
        };
        if mount.first() == Some(&b'/') && Path::new(&decode_mount_path(mount)).starts_with(&source)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "directory contains or is a mount point",
            ));
        }
    }
    Ok(())
}

fn decode_mount_path(mount: &[u8]) -> OsString {
    let mut decoded = Vec::with_capacity(mount.len());
    let mut parts = mount.split(|byte| *byte == b'\\');
    decoded.extend_from_slice(parts.next().unwrap_or_default());
    for part in parts {
        let (escaped, rest) = part.split_at(3.min(part.len()));
        let byte = match escaped {
            b"040" => b' ',
            b"011" => b'\t',
            b"012" => b'\n',
            b"134" => b'\\',
            _ => {
                decoded.push(b'\\');
                decoded.extend_from_slice(part);
                continue;
            }
        };
        decoded.push(byte);
        decoded.extend_from_slice(rest);
    }
    OsString::from_vec(decoded)
}

/// Remove a file, or a directory and everything under it.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        reject_mounts(path)?;
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Rename `path` to `new_name` inside the same directory.
///
/// An empty name, a name containing a separator, `.`/`..`, and a name already
/// taken in that directory are rejected before touching the filesystem.
pub fn rename(path: &Path, new_name: &str) -> Report {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Report {
            message: "A name is required".to_string(),
            ..Report::default()
        };
    }
    if new_name.contains('/') || new_name == "." || new_name == ".." {
        return Report {
            message: "A name cannot contain '/' or be '.'/'..'".to_string(),
            ..Report::default()
        };
    }
    let Some(parent) = path.parent() else {
        return Report {
            failed: vec![(path.to_path_buf(), "has no parent directory".to_string())],
            message: "Cannot rename this item".to_string(),
            ..Report::default()
        };
    };
    let target = parent.join(new_name);
    if target == path {
        return Report::single(path.to_path_buf(), "Name unchanged");
    }
    if target.exists() {
        return Report {
            failed: vec![(
                path.to_path_buf(),
                "a file with that name already exists".to_string(),
            )],
            message: format!("{new_name} already exists"),
            ..Report::default()
        };
    }
    match rename_without_replacing(path, &target) {
        Ok(()) => Report::single(target, format!("Renamed to {new_name}")),
        Err(err) => Report {
            failed: vec![(path.to_path_buf(), err.to_string())],
            message: format!("Could not rename: {err}"),
            ..Report::default()
        },
    }
}

/// Create a new folder in `directory`, picking a free name (`New folder`,
/// `New folder (2)`, …).
pub fn create_folder(directory: &Path) -> Report {
    let name = unique_name(directory, "New folder");
    let path = directory.join(&name);
    match fs::create_dir(&path) {
        Ok(()) => Report::single(path, format!("Created {name}")),
        Err(err) => Report {
            failed: vec![(path, err.to_string())],
            message: format!("Could not create a folder: {err}"),
            ..Report::default()
        },
    }
}

/// The user's trash directories, following the freedesktop specification:
/// `$XDG_DATA_HOME/Trash` with `files/` and `info/`.
pub fn trash_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|base| base.join("Trash"))
}

/// Move `path` to the trash.
///
/// The `.trashinfo` file is written **before** the file is moved, so a crash
/// between the two leaves a recoverable record rather than an orphaned file
/// with no original path.
pub fn trash(path: &Path) -> Report {
    let Some(root) = trash_dir() else {
        return Report {
            failed: vec![(path.to_path_buf(), "no home directory".to_string())],
            message: "Could not find the trash".to_string(),
            ..Report::default()
        };
    };
    let files = root.join("files");
    let info = root.join("info");
    // Keep parked content and recorded paths private even with a permissive
    // umask and a home directory that other users can traverse.
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700).recursive(true);
    if let Err(err) = builder.create(&files).and_then(|_| builder.create(&info)) {
        return Report {
            failed: vec![(path.to_path_buf(), err.to_string())],
            message: format!("Could not create the trash: {err}"),
            ..Report::default()
        };
    }
    let Some(name) = path.file_name() else {
        return Report {
            failed: vec![(path.to_path_buf(), "item has no name".to_string())],
            message: "Could not trash this item".to_string(),
            ..Report::default()
        };
    };
    // The readable name is only for the parked copy. Path= preserves the
    // original bytes even when they cannot be displayed as Unicode.
    let name = name.to_string_lossy();
    // The trash name does not have to match the original name, but keeping it
    // makes the directory readable; a collision gets the usual suffix.
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(err) => return trash_failure(path, &name, err.to_string()),
        }
    };
    let body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(absolute.as_os_str().as_bytes()),
        timestamp()
    );
    // Leave room for the record extension and collision suffix on filesystems
    // with a 255-byte name limit.
    let base = &name[..name.floor_char_boundary(230)];
    let (stem, extension) = split_extension(base);
    for counter in 1..10_000 {
        let parked = if counter == 1 {
            base.to_string()
        } else {
            numbered_name(stem, extension, counter)
        };
        let target = files.join(&parked);
        if target.symlink_metadata().is_ok() {
            continue;
        }
        let record = info.join(format!("{parked}.trashinfo"));
        let mut handle = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&record)
        {
            Ok(handle) => handle,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return trash_failure(path, &name, err.to_string()),
        };
        if let Err(err) = handle.write_all(body.as_bytes()) {
            let _ = fs::remove_file(&record);
            return trash_failure(path, &name, err.to_string());
        }
        drop(handle);
        match transfer(path, &target, &root) {
            Ok(None) => {
                return Report::single(path.to_path_buf(), format!("Moved {name} to the trash"));
            }
            Ok(Some(err)) => {
                return trash_failure(
                    path,
                    &name,
                    format!("copied to the trash but could not remove the original: {err}"),
                );
            }
            Err(err) => {
                let _ = fs::remove_file(&record);
                if err.kind() != io::ErrorKind::AlreadyExists {
                    return trash_failure(path, &name, err.to_string());
                }
            }
        }
    }
    trash_failure(path, &name, "could not reserve a free name".to_string())
}

fn trash_failure(path: &Path, name: &str, reason: String) -> Report {
    Report {
        message: format!("Could not trash {name}: {reason}"),
        failed: vec![(path.to_path_buf(), reason)],
        ..Report::default()
    }
}

/// Trash several paths, stopping the batch only for a real failure to create
/// the trash.
pub fn trash_all(paths: &[PathBuf]) -> Report {
    let mut report = Report::default();
    for path in paths {
        let result = trash(path);
        report.done.extend(result.done);
        report.failed.extend(result.failed);
        if result.message.starts_with("Could not create the trash") {
            report.message = result.message;
            break;
        }
    }
    report.finish("Trashed")
}

/// The deletion timestamp format the specification requires:
/// `YYYY-MM-DDThh:mm:ss` in local time.
fn timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Percent-encode the characters the trash specification requires to be
/// escaped in `Path=`.
fn percent_encode(value: &[u8]) -> String {
    let mut encoded = String::with_capacity(value.len());
    for &byte in value {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(byte as char)
            }
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}

/// One item parked in the trash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashEntry {
    /// The name in `files/` (which may carry a ` (2)` suffix after a clash).
    pub parked_name: String,
    /// Where the file lives inside the trash directory.
    pub parked: PathBuf,
    /// The path it was deleted from, decoded from `Path=`.
    pub original: PathBuf,
    /// The `DeletionDate=` value, as written.
    pub deleted: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Read the trash directory. Unreadable or malformed records are skipped:
/// another file manager may have written a record this parser does not
/// understand, and one bad record must not hide the rest of the trash.
pub fn list_trash() -> Vec<TrashEntry> {
    let Some(root) = trash_dir() else {
        return Vec::new();
    };
    let files = root.join("files");
    let info = root.join("info");
    let Ok(records) = fs::read_dir(&info) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for record in records.flatten() {
        let path = record.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("trashinfo") {
            continue;
        }
        let Some(parked_name) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Some((original, deleted)) = parse_trashinfo(&text) else {
            continue;
        };
        let parked = files.join(&parked_name);
        // A record without its file is a stale entry; drop it rather than
        // showing a row that cannot be restored or emptied.
        let Ok(metadata) = fs::symlink_metadata(&parked) else {
            continue;
        };
        entries.push(TrashEntry {
            parked_name,
            parked,
            original,
            deleted,
            is_dir: metadata.is_dir(),
            size: if metadata.is_file() {
                metadata.len()
            } else {
                0
            },
        });
    }
    // Newest first: the item someone wants back is usually the last deleted.
    // The date has one-second resolution, so two deletions in the same second
    // tie; the parked name breaks the tie deterministically instead of leaving
    // the order to the filesystem.
    entries.sort_by(|a, b| {
        b.deleted
            .cmp(&a.deleted)
            .then_with(|| b.parked_name.cmp(&a.parked_name))
    });
    entries
}

/// Read `Path=` and `DeletionDate=` out of a `.trashinfo` body.
pub fn parse_trashinfo(text: &str) -> Option<(PathBuf, String)> {
    let mut path = None;
    let mut deleted = None;
    let mut in_trash = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_trash = line == "[Trash Info]";
            continue;
        }
        if !in_trash {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Path" => {
                path = Some(PathBuf::from(OsString::from_vec(decode_path_bytes(
                    value.trim(),
                ))))
            }
            "DeletionDate" => deleted = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let path = path?;
    (path.is_absolute() && path.file_name().is_some()).then_some((path, deleted?))
}

/// Restore one trash entry to its original path.
///
/// The parent directory is recreated when it is gone (a file deleted from a
/// removed `/tmp/...` tree), and a name that has since been taken is restored
/// as a free name rather than overwriting whatever is there now.
pub fn restore(entry: &TrashEntry) -> Report {
    let Some(parent) = entry.original.parent() else {
        return Report {
            failed: vec![(entry.parked.clone(), "no original path".to_string())],
            message: "Cannot restore this item".to_string(),
            ..Report::default()
        };
    };
    if let Err(err) = fs::create_dir_all(parent) {
        return Report {
            failed: vec![(entry.original.clone(), err.to_string())],
            message: format!("Could not recreate {}: {err}", parent.display()),
            ..Report::default()
        };
    }
    let target = if entry.original.symlink_metadata().is_ok() {
        let name = entry
            .original
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| entry.parked_name.as_str().into());
        parent.join(unique_name(parent, &name))
    } else {
        entry.original.clone()
    };
    let reason = match transfer(&entry.parked, &target, parent) {
        Ok(None) => {
            // The record describes a move that no longer applies.
            if let Some(root) = trash_dir() {
                let _ = fs::remove_file(
                    root.join("info")
                        .join(format!("{}.trashinfo", entry.parked_name)),
                );
            }
            return Report::single(target.clone(), format!("Restored to {}", target.display()));
        }
        Ok(Some(err)) => format!(
            "copied to {} but could not remove the trash entry: {err}",
            target.display()
        ),
        Err(err) => err.to_string(),
    };
    Report {
        message: format!("Could not restore: {reason}"),
        failed: vec![(entry.parked.clone(), reason)],
        ..Report::default()
    }
}

/// Permanently delete everything in the trash.
pub fn empty_trash() -> Report {
    let Some(root) = trash_dir() else {
        return Report {
            message: "No trash".to_string(),
            ..Report::default()
        };
    };
    let mut report = Report::default();
    let files = root.join("files");
    let entries = match fs::read_dir(&files) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return report.finish("Deleted"),
        Err(err) => {
            report.record(&files, Err(err));
            return report.finish("Deleted");
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                report.record(&files, Err(err));
                continue;
            }
        };
        let path = entry.path();
        let result = remove_tree(&path);
        if result.is_ok() {
            let mut name = entry.file_name();
            name.push(".trashinfo");
            let _ = fs::remove_file(root.join("info").join(name));
        }
        report.record(&path, result);
    }
    report.finish("Deleted")
}

/// Remove one entry from the trash for good.
pub fn delete_permanently(entry: &TrashEntry) -> Report {
    let mut report = Report::default();
    match remove_tree(&entry.parked) {
        Ok(()) => {
            report.done.push(entry.parked.clone());
            if let Some(root) = trash_dir() {
                let _ = fs::remove_file(
                    root.join("info")
                        .join(format!("{}.trashinfo", entry.parked_name)),
                );
            }
            report.message = format!("Deleted {}", entry.parked_name);
        }
        Err(err) => {
            report.failed.push((entry.parked.clone(), err.to_string()));
            report.message = format!("Could not delete {}: {err}", entry.parked_name);
        }
    }
    report
}

/// Percent-decode a `.trashinfo` `Path=` value (the restore path).
pub fn percent_decode(value: &str) -> String {
    String::from_utf8_lossy(&decode_path_bytes(value)).into_owned()
}

fn decode_path_bytes(value: &str) -> Vec<u8> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(hex) = bytes.get(index + 1..index + 3)
            && let Ok(hex) = std::str::from_utf8(hex)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    decoded
}

#[cfg(test)]
mod tests;
