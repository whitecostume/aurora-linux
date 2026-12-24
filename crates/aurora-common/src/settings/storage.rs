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
mod tests {
    use super::*;
    use crate::settings::{DockPosition, DockSettings};
    use serde_json::json;

    #[test]
    fn dock_preferences_default_and_round_trip_independently_of_pins() {
        let (defaults, _) = Settings::decode_document(b"{}").unwrap();
        assert_eq!(
            serde_json::to_value(defaults).unwrap()["dock"],
            json!({"position": "left", "size": 100, "hide_on_maximize": true})
        );
        for position in [
            DockPosition::Left,
            DockPosition::Bottom,
            DockPosition::Right,
        ] {
            let dock = DockSettings {
                position,
                size: 120,
                hide_on_maximize: false,
                ..Default::default()
            };
            let bytes =
                serde_json::to_vec(&json!({"dock": dock, "dock_pins": ["a", "b"]})).unwrap();
            let (settings, _) = Settings::decode_document(&bytes).unwrap();
            assert_eq!(settings.dock, dock);
            assert_eq!(settings.dock_pins.unwrap(), ["a", "b"]);
        }
    }

    #[test]
    fn legacy_dock_switch_moves_only_on_a_successful_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let old = br#"{"hide_dock_on_maximize":false,"dock_pins":["a","b"]}"#;
        fs::write(&path, old).unwrap();
        let (settings, _) = Settings::read_document(&path).unwrap();
        assert!(!settings.dock.hide_on_maximize);
        assert!(!settings.extra.contains_key(LEGACY_DOCK_HIDE));
        assert_eq!(fs::read(&path).unwrap(), old);
        let failed = Settings::edit_at(&path, |settings| {
            settings.dock.hide_on_maximize = true;
            Err::<(), _>(io::Error::other("cancelled"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read(&path).unwrap(), old);
        Settings::edit_at(&path, |settings| {
            settings.dark = false;
            Ok(())
        })
        .unwrap();
        let (reloaded, raw) = Settings::read_document(&path).unwrap();
        assert!(!reloaded.dock.hide_on_maximize);
        assert_eq!(
            raw,
            json!({"dock":{"hide_on_maximize":false},"dock_pins":["a","b"],"dark":false})
        );
    }

    #[test]
    fn dock_migration_respects_explicit_values_and_preserves_future_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for explicit in [false, true] {
            let mut dock = json!({"position":"floating","future":5});
            if explicit {
                dock["hide_on_maximize"] = json!(true);
            }
            let old = json!({"hide_dock_on_maximize":false, "dock":dock});
            fs::write(&path, old.to_string()).unwrap();
            Settings::edit_at(&path, |s| {
                assert_eq!(s.dock.position, DockPosition::Left);
                assert_eq!(s.dock.hide_on_maximize, explicit);
                s.dock.size = 110;
                Ok(())
            })
            .unwrap();
            dock["hide_on_maximize"] = json!(explicit);
            dock["size"] = json!(110);
            assert_eq!(
                Settings::read_document(&path).unwrap().1,
                json!({"dock": dock})
            );
        }
    }

    #[test]
    fn invalid_dock_types_block_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for bad in [
            json!({"hide_dock_on_maximize":"false"}),
            json!({"dock":[], "hide_dock_on_maximize":false}),
            json!({"dock":{"position":1}}),
            json!({"dock":{"size":-1}}),
            json!({"dock":{"hide_on_maximize":null}}),
        ] {
            fs::write(&path, bad.to_string()).unwrap();
            assert!(Settings::edit_at::<()>(&path, |_| panic!("must not run")).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad.to_string());
        }
    }

    #[test]
    fn rollback_preserves_future_fields_enums_and_calendar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut future = json!({"language":"xx","wallpaper":"video","future":{"a":[1,2]},
            "calendar":[{"title":"meeting","color":12}],
            "calendar_series":[{"id":3,"repeat":"hourly","title":"alarm","sound":"bell"}],
            "displays":[{"name":"DP","hdr":true}],"pointer":{"gesture":1}});
        fs::write(&path, future.to_string()).unwrap();
        Settings::edit_at(&path, |settings| {
            assert_eq!(settings.language, Default::default());

            assert!(settings.extra.contains_key("future"));
            settings.displays[0].scale = Some(1.5);
            settings.pointer.speed = 0.5;

            Ok(())
        })
        .unwrap();
        future["displays"][0]["scale"] = json!(1.5);
        future["pointer"]["speed"] = json!(0.5);

        assert_eq!(Settings::read_document(&path).unwrap().1, future);
    }

    #[test]
    fn absent_is_writable_but_corruption_is_preserved_and_blocks_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        Settings::edit_at(&path, |_| Ok(())).unwrap();
        let broken = b"{\"calendar\":[";
        fs::write(&path, broken).unwrap();
        assert!(Settings::read_document(&path).is_err());
        assert!(Settings::edit_at::<()>(&path, |_| panic!("must not run")).is_err());
        assert_eq!(fs::read(&path).unwrap(), broken);
        let copies: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.bad-")
            })
            .collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(copies[0].path()).unwrap(), broken);
    }

    #[test]
    fn concurrent_edits_keep_all_increments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    Settings::edit_at(&path, |s| {
                        s.accent += 1;
                        Ok(())
                    })
                    .unwrap()
                });
            }
        });
        assert_eq!(
            Settings::read_document(&path).unwrap().0.accent,
            Settings::default().accent + 8
        );
    }
}
