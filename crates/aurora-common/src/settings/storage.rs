//! Apply only the typed changes to the original document. A rollback must
//! preserve both unfamiliar fields and values represented by local defaults.
use super::Settings;
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::SystemTime,
};
use tempfile::NamedTempFile;

const LEGACY_DOCK_HIDE: &str = "hide_dock_on_maximize";

impl Settings {
    pub fn load() -> Self {
        match Self::try_load() {
            Ok(settings) => settings,
            Err(err) => {
                eprintln!("cannot load Aurora settings, using temporary defaults: {err}");
                Self::default()
            }
        }
    }

    pub fn try_load() -> io::Result<Self> {
        Self::read_document(&Self::required_path()?).map(|(settings, _)| settings)
    }

    pub(super) fn required_path() -> io::Result<std::path::PathBuf> {
        Self::path().ok_or_else(|| io::Error::other("settings path is unavailable"))
    }

    fn decode_document(bytes: &[u8]) -> serde_json::Result<(Self, Value)> {
        let mut settings = serde_json::from_slice::<Self>(bytes)?;
        let raw: Value = serde_json::from_slice(bytes)?;
        // A partial Dock object can coexist with the old switch. Only an
        // explicit nested value overrides it, never a deserializer default.
        if let Some(legacy) = settings.extra.remove(LEGACY_DOCK_HIDE) {
            let hide = serde_json::from_value::<bool>(legacy)?;
            if raw["dock"].get("hide_on_maximize").is_none() {
                settings.dock.hide_on_maximize = hide;
            }
        }
        Ok((settings, raw))
    }

    pub(super) fn read_document(path: &Path) -> io::Result<(Self, Value)> {
        let mut file = match fs::File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
                let settings = Self::default();
                return Ok((settings.clone(), serde_json::to_value(settings)?));
            }
            Err(err) => return Err(err),
        };
        let mut bytes = Vec::new();
        io::Read::read_to_end(&mut file, &mut bytes)?;
        match Self::decode_document(&bytes) {
            Ok(pair) => Ok(pair),
            Err(err) => {
                // All readers of the same broken revision share one private
                // backup, even when the compositor and shell start together.
                let stamp = file
                    .metadata()?
                    .modified()?
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let backup = path.with_file_name(format!("settings.json.bad-{stamp}"));
                if !backup.exists() {
                    let mut temp = NamedTempFile::new_in(path.parent().unwrap())?;
                    temp.write_all(&bytes)?;
                    temp.as_file().sync_all()?;
                    if let Err(e) = temp.persist_noclobber(&backup)
                        && e.error.kind() != io::ErrorKind::AlreadyExists
                    {
                        return Err(e.error);
                    }
                }
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "{}: {err}, refusing overwrite (backup {})",
                        path.display(),
                        backup.display()
                    ),
                ))
            }
        }
    }

    pub fn edit<T>(change: impl FnOnce(&mut Self) -> io::Result<T>) -> io::Result<T> {
        Self::edit_at(&Self::required_path()?, change)
    }

    fn edit_at<T>(path: &Path, change: impl FnOnce(&mut Self) -> io::Result<T>) -> io::Result<T> {
        let _lock = lock_document(path)?;
        let (mut settings, mut document) = Self::read_document(path)?;
        let before = serde_json::to_value(&settings)?;
        let result = change(&mut settings)?;
        let after = serde_json::to_value(settings)?;
        merge_changes(&mut document, &before, &after);
        // The typed delta omits an unchanged switch. Move it in the same
        // atomic replacement as the edit, including for unrelated changes.
        if document
            .as_object_mut()
            .unwrap()
            .remove(LEGACY_DOCK_HIDE)
            .is_some()
        {
            document["dock"]["hide_on_maximize"] = after["dock"]["hide_on_maximize"].clone();
        }
        replace_document(path, &document)?;
        Ok(result)
    }

    /// UI actions can span several fields. Replay their delta under the lock
    /// so an unrelated update from another window cannot be rolled back.
    pub fn save_changes(&self, previous: &Self) -> io::Result<()> {
        let before = serde_json::to_value(previous)?;
        let after = serde_json::to_value(self)?;
        if before == after {
            return Ok(());
        }
        Self::edit(|stored| {
            let mut latest = serde_json::to_value(&*stored)?;
            merge_changes(&mut latest, &before, &after);
            *stored = serde_json::from_value(latest)?;
            Ok(())
        })
    }
}

pub(super) fn lock_document(path: &Path) -> io::Result<fs::File> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing settings directory"))?;
    fs::create_dir_all(parent)?;
    // The JSON inode changes with every atomic replace.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}
pub(super) fn replace_document(path: &Path, document: &Value) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing parent"))?;
    let temp = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(temp.as_file(), &document)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

pub(super) fn merge_changes(raw: &mut Value, before: &Value, after: &Value) {
    if before == after {
        return;
    }
    match (before, after) {
        (Value::Object(old), Value::Object(new)) => {
            if !raw.is_object() {
                *raw = Value::Object(Default::default());
            }
            let target = raw.as_object_mut().unwrap();
            for key in old.keys().filter(|key| !new.contains_key(*key)) {
                target.remove(key);
            }
            for (key, value) in new {
                match old.get(key) {
                    Some(prev) if prev == value => (),
                    Some(prev) => merge_changes(
                        target.entry(key).or_insert_with(|| prev.clone()),
                        prev,
                        value,
                    ),
                    None => {
                        target.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (Value::Array(old), Value::Array(new)) if raw.is_array() => {
            // Display modes, recurring events and recent files have stable
            // identities. Never copy hidden metadata to a different record
            // when an element is removed or moved to the front.
            let original = raw.as_array().unwrap();
            let mut used = vec![false; old.len()];
            let mut rows = Vec::with_capacity(new.len());
            for item in new {
                let key = ["id", "name", "path"]
                    .into_iter()
                    .find(|k| item.get(k).is_some());
                let index = old.iter().enumerate().position(|(i, prev)| {
                    !used[i] && key.map_or(prev == item, |k| prev.get(k) == item.get(k))
                });
                if let Some(i) = index
                    && let Some(source) = original.get(i)
                {
                    used[i] = true;
                    let mut row = source.clone();
                    merge_changes(&mut row, &old[i], item);
                    rows.push(row);
                } else {
                    rows.push(item.clone());
                }
            }
            *raw = Value::Array(rows);
        }
        _ => *raw = after.clone(),
    }
}

#[cfg(test)]
mod tests;
