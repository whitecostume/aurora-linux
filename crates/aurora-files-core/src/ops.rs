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

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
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
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let (stem, extension) = split_extension(name);
    for counter in 2..10_000 {
        let candidate = if extension.is_empty() {
            format!("{stem} ({counter})")
        } else {
            format!("{stem} ({counter}).{extension}")
        };
        if !dir.join(&candidate).exists() {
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
    } else {
        fs::copy(source, target).map(|_| ())
    }
}

/// Remove a file, or a directory and everything under it.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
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
    match fs::rename(path, &target) {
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
    if let Err(err) = fs::create_dir_all(&files).and_then(|_| fs::create_dir_all(&info)) {
        return Report {
            failed: vec![(path.to_path_buf(), err.to_string())],
            message: format!("Could not create the trash: {err}"),
            ..Report::default()
        };
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Report {
            failed: vec![(path.to_path_buf(), "name is not valid UTF-8".to_string())],
            message: "Could not trash this item".to_string(),
            ..Report::default()
        };
    };
    // The trash name does not have to match the original name, but keeping it
    // makes the directory readable; a collision gets the usual suffix.
    let parked = unique_name(&files, name);
    let record = info.join(format!("{parked}.trashinfo"));
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(&absolute.to_string_lossy()),
        timestamp()
    );
    if let Err(err) = fs::write(&record, body) {
        return Report {
            failed: vec![(path.to_path_buf(), err.to_string())],
            message: format!("Could not write the trash record: {err}"),
            ..Report::default()
        };
    }
    match fs::rename(path, files.join(&parked)) {
        Ok(()) => Report::single(path.to_path_buf(), format!("Moved {name} to the trash")),
        Err(err) => {
            // The record describes a move that did not happen.
            let _ = fs::remove_file(&record);
            if err.kind() == io::ErrorKind::CrossesDevices {
                // A different filesystem (a mounted disk): copy then delete.
                let target = files.join(&parked);
                match copy_recursive(path, &target).and_then(|_| remove_tree(path)) {
                    Ok(()) => {
                        return Report::single(
                            path.to_path_buf(),
                            format!("Moved {name} to the trash"),
                        );
                    }
                    Err(copy_err) => {
                        let _ = remove_tree(&target);
                        return Report {
                            failed: vec![(path.to_path_buf(), copy_err.to_string())],
                            message: format!("Could not trash {name}: {copy_err}"),
                            ..Report::default()
                        };
                    }
                }
            }
            Report {
                failed: vec![(path.to_path_buf(), err.to_string())],
                message: format!("Could not trash {name}: {err}"),
                ..Report::default()
            }
        }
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
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    // `chrono` is already a dependency of the shell; avoiding it here keeps
    // this crate dependency-free, and the format is trivial.
    let days = (seconds / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    let hour = (seconds % 86_400) / 3_600;
    let minute = (seconds % 3_600) / 60;
    let second = seconds % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_position = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_position + 2) / 5 + 1;
    let month = if month_position < 10 {
        month_position + 3
    } else {
        month_position - 9
    };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

/// Percent-encode the characters the trash specification requires to be
/// escaped in `Path=`.
fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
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
            "Path" => path = Some(PathBuf::from(percent_decode(value.trim()))),
            "DeletionDate" => deleted = Some(value.trim().to_string()),
            _ => {}
        }
    }
    Some((path?, deleted?))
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
    let name = entry
        .original
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&entry.parked_name);
    let target = parent.join(unique_name(parent, name));
    let result = match fs::rename(&entry.parked, &target) {
        Ok(()) => Ok(()),
        // A different filesystem (the trash and the target can be on separate
        // mounts): copy then remove, and only remove once the copy succeeded.
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            copy_recursive(&entry.parked, &target).and_then(|_| remove_tree(&entry.parked))
        }
        Err(err) => Err(err),
    };
    match result {
        Ok(()) => {
            // The record describes a move that no longer applies.
            if let Some(root) = trash_dir() {
                let _ = fs::remove_file(
                    root.join("info")
                        .join(format!("{}.trashinfo", entry.parked_name)),
                );
            }
            Report::single(target.clone(), format!("Restored to {}", target.display()))
        }
        Err(err) => Report {
            failed: vec![(entry.parked.clone(), err.to_string())],
            message: format!("Could not restore: {err}"),
            ..Report::default()
        },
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
    if let Ok(entries) = fs::read_dir(&files) {
        for entry in entries.flatten() {
            let path = entry.path();
            report.record(&path, remove_tree(&path));
        }
    }
    // Records without files (or ones whose removal failed) are cleared too:
    // an empty trash should leave no stale rows behind.
    if let Ok(records) = fs::read_dir(root.join("info")) {
        for record in records.flatten() {
            if record
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                == Some("trashinfo")
            {
                let _ = fs::remove_file(record.path());
            }
        }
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
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = &value[index + 1..index + 3];
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                decoded.push(byte);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The trash path comes from `XDG_DATA_HOME`, which is process-global, so
    /// the tests that redirect it must not run concurrently with each other.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// Run `body` with `XDG_DATA_HOME` pointed at a private directory.
    fn with_data_home<T>(data: &Path, body: impl FnOnce() -> T) -> T {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = std::env::var_os("XDG_DATA_HOME");
        // SAFETY: guarded by ENV_LOCK, so no other test reads or writes the
        // variable while this closure runs.
        unsafe { std::env::set_var("XDG_DATA_HOME", data) };
        let result = body();
        match previous {
            Some(value) => unsafe { std::env::set_var("XDG_DATA_HOME", value) },
            None => unsafe { std::env::remove_var("XDG_DATA_HOME") },
        }
        result
    }

    fn tempdir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "aurora-files-ops-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn unique_name_appends_a_counter_before_the_extension() {
        let dir = tempdir("unique");
        assert_eq!(
            unique_name(&dir, "a.txt"),
            "a.txt",
            "free name is untouched"
        );
        fs::write(dir.join("a.txt"), b"1").unwrap();
        assert_eq!(unique_name(&dir, "a.txt"), "a (2).txt");
        fs::write(dir.join("a (2).txt"), b"2").unwrap();
        assert_eq!(unique_name(&dir, "a.txt"), "a (3).txt");
        assert_eq!(unique_name(&dir, "README"), "README");
        fs::write(dir.join("README"), b"x").unwrap();
        assert_eq!(unique_name(&dir, "README"), "README (2)");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_copies_files_and_directories_without_overwriting() {
        let root = tempdir("copy");
        let source = root.join("src");
        let destination = root.join("dst");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("a.txt"), b"hello").unwrap();
        fs::write(source.join("nested/b.txt"), b"world").unwrap();

        // A directory copies as a whole under its own name.
        let report = copy_into(std::slice::from_ref(&source), &destination);
        assert!(report.ok(), "{report:?}");
        assert_eq!(
            fs::read_to_string(destination.join("src/a.txt")).unwrap(),
            "hello"
        );
        assert_eq!(
            fs::read_to_string(destination.join("src/nested/b.txt")).unwrap(),
            "world"
        );

        // A second copy of the same directory gets a free name instead of
        // merging into the first one.
        let report = copy_into(std::slice::from_ref(&source), &destination);
        assert!(report.ok(), "{report:?}");
        assert_eq!(
            fs::read_to_string(destination.join("src (2)/nested/b.txt")).unwrap(),
            "world"
        );

        // A file copy collides by name and is renamed, leaving the original
        // alone. `copy_into` reports the path it actually wrote.
        fs::write(destination.join("note.txt"), b"original").unwrap();
        let report = copy_into(&[source.join("a.txt")], &destination);
        assert!(report.ok(), "{report:?}");
        assert_eq!(report.done.len(), 1);
        let copied = report.done[0].clone();
        assert_ne!(copied, destination.join("a.txt"), "the copy was renamed");
        assert_eq!(fs::read_to_string(&copied).unwrap(), "hello");
        assert_eq!(
            fs::read_to_string(destination.join("note.txt")).unwrap(),
            "original",
            "an unrelated file is untouched"
        );
        assert!(report.message.contains("Copied"), "{}", report.message);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_reports_missing_sources_without_aborting_the_batch() {
        let root = tempdir("copy-missing");
        let destination = root.join("dst");
        fs::create_dir_all(&destination).unwrap();
        let present = root.join("present.txt");
        fs::write(&present, b"x").unwrap();
        let missing = root.join("gone.txt");
        let report = copy_into(&[missing.clone(), present.clone()], &destination);
        assert_eq!(report.done.len(), 1);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].0, missing);
        assert!(report.message.contains("1 failed"), "{}", report.message);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_moves_the_source_and_refuses_self_nesting() {
        let root = tempdir("move");
        let source = root.join("a");
        let destination = root.join("dst");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("f.txt"), b"data").unwrap();

        // Moving a folder into itself is refused.
        let report = move_into(std::slice::from_ref(&source), &source.join("inner"));
        assert!(!report.ok());
        assert!(
            report.failed[0].1.contains("into itself"),
            "{:?}",
            report.failed
        );

        let report = move_into(std::slice::from_ref(&source), &destination);
        assert!(report.ok(), "{report:?}");
        assert!(!source.exists(), "the source is gone");
        assert_eq!(
            fs::read_to_string(destination.join("a/f.txt")).unwrap(),
            "data"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_validates_and_reports_collisions() {
        let root = tempdir("rename");
        let path = root.join("old.txt");
        fs::write(&path, b"x").unwrap();

        assert!(
            rename(&path, "").message.contains("required"),
            "an empty name is refused"
        );
        assert!(rename(&path, "a/b").message.contains("cannot contain"));
        assert!(rename(&path, "..").message.contains("cannot contain"));

        fs::write(root.join("taken.txt"), b"y").unwrap();
        let report = rename(&path, "taken.txt");
        assert!(!report.ok());
        assert!(report.message.contains("already exists"));

        let report = rename(&path, "new.txt");
        assert!(report.ok(), "{report:?}");
        assert!(root.join("new.txt").is_file());
        assert!(!path.exists());

        // Renaming to the same name is a no-op, not an error.
        let report = rename(&root.join("new.txt"), "new.txt");
        assert!(report.ok());
        assert_eq!(report.message, "Name unchanged");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_folder_picks_a_free_name() {
        let root = tempdir("mkdir");
        let first = create_folder(&root);
        assert!(first.ok(), "{first:?}");
        assert!(root.join("New folder").is_dir());
        let second = create_folder(&root);
        assert!(root.join("New folder (2)").is_dir(), "{:?}", second.done);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_writes_the_record_and_parts_the_file() {
        let root = tempdir("trash");
        // The trash location is derived from XDG_DATA_HOME; point it at the
        // fixture so the host's real trash is untouched.
        let data = root.join("data");
        let file = root.join("note.txt");
        fs::write(&file, b"content").unwrap();
        let report = with_data_home(&data, || trash(&file));

        assert!(report.ok(), "{report:?}");
        assert!(!file.exists(), "the file left its directory");
        let parked = data.join("Trash/files/note.txt");
        assert_eq!(fs::read_to_string(&parked).unwrap(), "content");
        let record = data.join("Trash/info/note.txt.trashinfo");
        let body = fs::read_to_string(&record).unwrap();
        assert!(body.starts_with("[Trash Info]"), "{body}");
        let path_line = body
            .lines()
            .find(|line| line.starts_with("Path="))
            .expect("a Path= line");
        assert_eq!(
            percent_decode(path_line.trim_start_matches("Path=")),
            file.to_string_lossy(),
            "the original path is recorded"
        );
        assert!(
            body.lines().any(|line| line.starts_with("DeletionDate=")
                && line.len() == "DeletionDate=YYYY-MM-DDThh:mm:ss".len()),
            "the deletion date is well formed: {body}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trashing_two_files_with_the_same_name_keeps_both() {
        let root = tempdir("trash-collide");
        let data = root.join("data");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("same.txt"), b"first").unwrap();
        fs::write(b.join("same.txt"), b"second").unwrap();
        let (first, second) = with_data_home(&data, || {
            (trash(&a.join("same.txt")), trash(&b.join("same.txt")))
        });

        assert!(first.ok() && second.ok());
        assert_eq!(
            fs::read_to_string(data.join("Trash/files/same.txt")).unwrap(),
            "first"
        );
        assert_eq!(
            fs::read_to_string(data.join("Trash/files/same (2).txt")).unwrap(),
            "second",
            "the second one is parked under a free name"
        );
        assert!(data.join("Trash/info/same (2).txt.trashinfo").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trashing_a_directory_removes_the_tree() {
        let root = tempdir("trash-dir");
        let data = root.join("data");
        let directory = root.join("folder");
        fs::create_dir_all(directory.join("inner")).unwrap();
        fs::write(directory.join("inner/f.txt"), b"x").unwrap();
        let report = with_data_home(&data, || trash(&directory));
        assert!(report.ok(), "{report:?}");
        assert!(!directory.exists());
        assert!(data.join("Trash/files/folder/inner/f.txt").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_all_trashes_every_path() {
        let root = tempdir("trash-all");
        let data = root.join("data");
        let one = root.join("one.txt");
        let two = root.join("two.txt");
        fs::write(&one, b"1").unwrap();
        fs::write(&two, b"2").unwrap();
        let report = with_data_home(&data, || trash_all(&[one.clone(), two.clone()]));
        assert!(report.ok(), "{report:?}");
        assert_eq!(report.done.len(), 2);
        assert!(report.message.contains("2 items"), "{}", report.message);
        assert!(!one.exists() && !two.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_records_are_parsed_back_into_the_original_path() {
        let text = "[Trash Info]\nPath=/home/u/a%20b.txt\nDeletionDate=2024-05-01T12:34:56\n";
        let (path, deleted) = parse_trashinfo(text).expect("the record parses");
        assert_eq!(path, PathBuf::from("/home/u/a b.txt"));
        assert_eq!(deleted, "2024-05-01T12:34:56");
        // A record outside `[Trash Info]`, or one missing a key, is rejected.
        assert!(parse_trashinfo("Path=/x\nDeletionDate=y\n").is_none());
        assert!(parse_trashinfo("[Trash Info]\nPath=/x\n").is_none());
    }

    #[test]
    fn the_trash_lists_what_was_deleted_and_restores_it() {
        let root = tempdir("trash-list");
        let data = root.join("data");
        let source = root.join("work");
        fs::create_dir_all(&source).unwrap();
        let file = source.join("report.txt");
        fs::write(&file, b"contents").unwrap();
        let directory = source.join("folder");
        fs::create_dir_all(directory.join("inner")).unwrap();
        fs::write(directory.join("inner/deep.txt"), b"deep").unwrap();

        let (listed_after_file, listed_after_dir) = with_data_home(&data, || {
            trash(&file);
            let after_file = list_trash();
            trash(&directory);
            let after_dir = list_trash();
            (after_file, after_dir)
        });
        assert_eq!(listed_after_file.len(), 1);
        let entry = &listed_after_file[0];
        assert_eq!(entry.original, file, "the original path is recorded");
        assert!(!entry.is_dir);
        assert_eq!(entry.size, 8);
        assert_eq!(entry.parked_name, "report.txt");

        assert_eq!(listed_after_dir.len(), 2);
        // Both entries are present, with the right shapes. The order is by
        // deletion date, which has one-second resolution, so two deletions in
        // the same second are not ordered by which came first.
        let folder = listed_after_dir
            .iter()
            .find(|entry| entry.parked_name == "folder")
            .expect("the folder is listed");
        assert!(folder.is_dir);
        let report_entry = listed_after_dir
            .iter()
            .find(|entry| entry.parked_name == "report.txt")
            .expect("the file is listed");
        assert!(!report_entry.is_dir);

        // Restore both; the files reappear at their original paths and the
        // records go away.
        let report = with_data_home(&data, || {
            let entries = list_trash();
            let mut report = Report::default();
            for entry in &entries {
                let one = restore(entry);
                report.done.extend(one.done);
                report.failed.extend(one.failed);
            }
            report
        });
        assert!(report.ok(), "{report:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "contents");
        assert_eq!(
            fs::read_to_string(directory.join("inner/deep.txt")).unwrap(),
            "deep"
        );
        let remaining = with_data_home(&data, list_trash);
        assert!(remaining.is_empty(), "the records were removed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restoring_recreates_a_vanished_parent() {
        let root = tempdir("trash-restore-parent");
        let data = root.join("data");
        let doomed = root.join("gone");
        fs::create_dir_all(&doomed).unwrap();
        let file = doomed.join("kept.txt");
        fs::write(&file, b"kept").unwrap();
        let entry = with_data_home(&data, || {
            trash(&file);
            fs::remove_dir_all(&doomed).unwrap();
            list_trash().into_iter().next().expect("one entry")
        });
        let report = with_data_home(&data, || restore(&entry));
        assert!(report.ok(), "{report:?}");
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "kept",
            "the parent was recreated"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restoring_onto_an_existing_name_uses_a_free_one() {
        let root = tempdir("trash-restore-collide");
        let data = root.join("data");
        let file = root.join("same.txt");
        fs::write(&file, b"deleted").unwrap();
        let entry = with_data_home(&data, || {
            trash(&file);
            list_trash().into_iter().next().expect("one entry")
        });
        // Something new took the name in the meantime.
        fs::write(&file, b"new").unwrap();
        let report = with_data_home(&data, || restore(&entry));
        assert!(report.ok(), "{report:?}");
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "new",
            "the new file survives"
        );
        let restored = root.join("same (2).txt");
        assert_eq!(fs::read_to_string(&restored).unwrap(), "deleted");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deleting_permanently_and_emptying_remove_files_and_records() {
        let root = tempdir("trash-empty");
        let data = root.join("data");
        let one = root.join("one.txt");
        let two = root.join("two.txt");
        fs::write(&one, b"1").unwrap();
        fs::write(&two, b"2").unwrap();

        // Permanently delete one entry.
        let report = with_data_home(&data, || {
            trash(&one);
            trash(&two);
            let entries = list_trash();
            delete_permanently(&entries[0])
        });
        assert!(report.ok(), "{report:?}");
        let left = with_data_home(&data, list_trash);
        assert_eq!(left.len(), 1, "only one record remains");
        assert_eq!(left[0].parked_name, "one.txt");

        // Empty the rest.
        let report = with_data_home(&data, empty_trash);
        assert!(report.ok(), "{report:?}");
        assert!(with_data_home(&data, list_trash).is_empty());
        // The trash directories still exist but are empty of files.
        let files = data.join("Trash/files");
        assert_eq!(
            fs::read_dir(&files)
                .map(|entries| entries.count())
                .unwrap_or(0),
            0
        );
        assert_eq!(
            fs::read_dir(data.join("Trash/info"))
                .map(|entries| entries.count())
                .unwrap_or(0),
            0
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_empty_trash_lists_nothing() {
        let root = tempdir("trash-empty-list");
        let data = root.join("data");
        let listed = with_data_home(&data, list_trash);
        assert!(listed.is_empty());
        // A stale record with no file behind it is not shown.
        let info = data.join("Trash/info");
        fs::create_dir_all(&info).unwrap();
        fs::write(
            info.join("ghost.txt.trashinfo"),
            "[Trash Info]\nPath=/gone/ghost.txt\nDeletionDate=2024-01-01T00:00:00\n",
        )
        .unwrap();
        assert!(with_data_home(&data, list_trash).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn percent_encoding_round_trips() {
        for value in ["/home/u/a b.txt", "/home/u/中文.rs", "/tmp/a%b#c"] {
            assert_eq!(percent_decode(&percent_encode(value)), value);
        }
        assert_eq!(percent_encode("a b"), "a%20b");
        assert_eq!(percent_encode("/x/y"), "/x/y", "slashes stay readable");
    }

    #[test]
    fn the_timestamp_is_the_specified_shape() {
        let stamp = timestamp();
        assert_eq!(stamp.len(), 19, "{stamp}");
        let (date, time) = stamp.split_once('T').expect("a T separator");
        assert_eq!(date.len(), 10);
        assert_eq!(time.len(), 8);
        assert!(date.starts_with("20"), "a plausible year: {date}");
    }
}
