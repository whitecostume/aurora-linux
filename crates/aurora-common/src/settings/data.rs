//! Each document has a single owning application. Readers never trigger a migration.
//! Lock the destination first, then preferences only while draining legacy keys.
use super::{
    CalendarEdit, CalendarEvent, CalendarRepeat, CalendarSeries, FilePlaces, RecentFile, Settings,
    storage::*,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub fn directory() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|p| p.join("aurora"))
}

trait Document: Serialize + DeserializeOwned + Default {
    const FILE: &'static str;
    const KEYS: &'static [&'static str];
    const PLACES: bool = false;
    fn path() -> io::Result<PathBuf> {
        directory()
            .map(|p| p.join(Self::FILE))
            .ok_or_else(|| io::Error::other("missing user data directory"))
    }
    fn read(path: &Path) -> io::Result<Option<Value>> {
        match fs::read(path) {
            Ok(bytes) => {
                let value: Value = serde_json::from_slice(&bytes)?;
                if !value.is_object() {
                    return Err(io::Error::other("expected data object"));
                }
                Ok(Some(value))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn extract(source: &mut Value) -> Value {
        let mut data = json!({});
        let parent = if Self::PLACES {
            source.get_mut("file_places")
        } else {
            Some(&mut *source)
        };
        if let Some(map) = parent.and_then(Value::as_object_mut) {
            for &k in Self::KEYS {
                if let Some(v) = map.remove(k) {
                    data[k] = v
                }
            }
            if Self::PLACES && map.is_empty() {
                source.as_object_mut().unwrap().remove("file_places");
            }
        }
        data
    }
    fn load_at(path: &Path, settings: &Path) -> io::Result<Self> {
        if let Some(raw) = Self::read(path)? {
            return Ok(serde_json::from_value(raw)?);
        }
        if Self::KEYS.is_empty() {
            return Ok(Self::default());
        }
        let mut old = Self::read(settings)?.unwrap_or(json!({}));
        // A migration could have completed between the two reads.
        Ok(serde_json::from_value(
            Self::read(path)?.unwrap_or_else(|| Self::extract(&mut old)),
        )?)
    }
    fn load() -> Self {
        Self::path()
            .and_then(|p| Self::load_at(&p, &Settings::required_path()?))
            .unwrap_or_else(|e| {
                eprintln!("cannot load {}: {e}", Self::FILE);
                Self::default()
            })
    }
    fn edit<T>(change: impl FnOnce(&mut Self) -> io::Result<T>) -> io::Result<T> {
        Self::edit_at(&Self::path()?, &Settings::required_path()?, change)
    }
    fn edit_at<T>(
        path: &Path,
        settings: &Path,
        change: impl FnOnce(&mut Self) -> io::Result<T>,
    ) -> io::Result<T> {
        let _data = lock_document(path)?;
        let mut existing = Self::read(path)?;
        // Documents born after the split never read or create preferences.
        if !Self::KEYS.is_empty()
            && (existing.is_none()
                || Self::read(settings)
                    .is_ok_and(|v| v.is_some_and(|mut v| Self::extract(&mut v) != json!({}))))
        {
            let _prefs = lock_document(settings)?;
            let (_, mut prefs) = Settings::read_document(settings)?;
            let old = Self::extract(&mut prefs);
            if old != json!({}) {
                // A crash after persisting data but before cleanup leaves two identical copies.
                // Divergent copies need reconciliation and must never silently overwrite each other.
                if let Some(ref v) = existing
                    && Self::KEYS
                        .iter()
                        .any(|&k| old.get(k).is_some() && old.get(k) != v.get(k))
                {
                    return Err(io::Error::other(format!(
                        "conflicting legacy data for {}",
                        Self::FILE
                    )));
                }
                if existing.is_none() {
                    serde_json::from_value::<Self>(old.clone())?;
                    replace_document(path, &old)?;
                    existing = Some(old);
                }
                replace_document(settings, &prefs)?;
            }
        }
        let mut raw = existing.unwrap_or(json!({}));
        let mut value: Self = serde_json::from_value(raw.clone())?;
        let before = serde_json::to_value(&value)?;
        let result = change(&mut value)?;
        let after = serde_json::to_value(value)?;
        if before != after {
            merge_changes(&mut raw, &before, &after);
            replace_document(path, &raw)?;
        }
        Ok(result)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Calendar {
    pub calendar: Vec<CalendarEvent>,
    pub calendar_series: Vec<CalendarSeries>,
}
impl Document for Calendar {
    const FILE: &str = "calendar.json";
    const KEYS: &[&str] = &["calendar", "calendar_series"];
}
impl Calendar {
    pub fn snapshot() -> Self {
        Self::load()
    }
    pub fn save_calendar_series(
        edit: &CalendarEdit,
        event: CalendarEvent,
        zone: String,
        repeat: CalendarRepeat,
    ) -> io::Result<()> {
        Self::edit(|settings| settings.write_calendar_series(edit, event, zone, repeat))
    }

    fn write_calendar_series(
        &mut self,
        edit: &CalendarEdit,
        event: CalendarEvent,
        zone: String,
        repeat: CalendarRepeat,
    ) -> io::Result<()> {
        let changed = || io::Error::other("the calendar event changed in another window");
        if let CalendarEdit::Series(original) = edit {
            let current = self
                .calendar_series
                .iter_mut()
                .find(|item| *item == original);
            let current = current.ok_or_else(changed)?;
            *current = CalendarSeries {
                id: original.id,
                event,
                zone,
                repeat,
            };
            return Ok(());
        }
        let id = self
            .calendar_series
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| io::Error::other("calendar event IDs exhausted"))?;
        if let CalendarEdit::Legacy(original) = edit {
            let index = self
                .calendar
                .iter()
                .position(|item| item == original)
                .ok_or_else(changed)?;
            self.calendar.remove(index);
        }
        self.calendar_series.push(CalendarSeries {
            id,
            event,
            zone,
            repeat,
        });
        Ok(())
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stars {
    starred: Vec<PathBuf>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Visits {
    recent: Vec<RecentFile>,
}
impl Document for Stars {
    const FILE: &str = "starred.json";
    const KEYS: &[&str] = &["starred"];
    const PLACES: bool = true;
}
impl Document for Visits {
    const FILE: &str = "recent.json";
    const KEYS: &[&str] = &["recent"];
    const PLACES: bool = true;
}
impl FilePlaces {
    pub fn load() -> Self {
        Self {
            starred: Stars::load().starred,
            recent: Visits::load().recent,
        }
    }
    pub fn set_file_starred(path: &Path, starred: bool) -> io::Result<()> {
        Stars::edit(|settings| {
            let paths = &mut settings.starred;
            paths.retain(|existing| existing != path);
            if starred {
                paths.push(path.to_owned());
            }
            Ok(())
        })
    }

    pub fn record_recent_file(path: &Path) -> io::Result<()> {
        Visits::edit(|settings| {
            let paths = &mut settings.recent;
            paths.retain(|existing| existing.path != path);
            paths.insert(
                0,
                RecentFile {
                    path: path.to_owned(),
                    opened: SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs(),
                },
            );
            paths.truncate(200);
            Ok(())
        })
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Counts {
    launches: HashMap<String, u32>,
}
impl Document for Counts {
    const FILE: &str = "launches.json";
    const KEYS: &[&str] = &["launches"];
}
pub fn launches() -> HashMap<String, u32> {
    Counts::load().launches
}
pub fn record_launch(id: &str) -> io::Result<()> {
    Counts::edit(|s| {
        let n = s.launches.entry(id.to_owned()).or_default();
        *n = n.saturating_add(1);
        Ok(())
    })
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub unfinished_sessions: u8,
    pub safe_mode_next: bool,
}
impl Document for Session {
    const FILE: &str = "session.json";
    const KEYS: &[&str] = &["unfinished_sessions", "safe_mode_next"];
}
pub fn edit_session<T>(change: impl FnOnce(&mut Session) -> io::Result<T>) -> io::Result<T> {
    Session::edit(change)
}
/// Shell owns custom desktop cells. Keys encode raw Unix basenames so
/// two names that display the same replacement character remain distinct.
#[derive(Default, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct DesktopLayout {
    pub cells: std::collections::BTreeMap<String, [u32; 2]>,
    pub offsets: std::collections::BTreeMap<String, [i32; 2]>,
    pub align_left: bool,
    pub free: bool,
    pub sort: DesktopSort,
}

#[derive(Default, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DesktopSort {
    #[default]
    Name,
    Type,
    Modified,
    Size,
}

impl Document for DesktopLayout {
    const FILE: &str = "desktop-layout.json";
    const KEYS: &[&str] = &[];
}

impl DesktopLayout {
    pub fn snapshot() -> Self {
        Self::load()
    }

    pub fn save(&self) -> io::Result<()> {
        Self::edit(|stored| {
            stored.clone_from(self);
            Ok(())
        })
    }

    pub fn key(name: &std::ffi::OsStr) -> String {
        use std::os::unix::ffi::OsStrExt;
        hex::encode(name.as_bytes())
    }
}

pub const MIN_WORKSPACES: usize = 1;
pub const MAX_WORKSPACES: usize = 9;
pub const DEFAULT_WORKSPACES: usize = 4;
pub const MAX_WORKSPACE_NAME_CHARS: usize = 24;

/// Normalize a user-provided workspace name: strip control characters, trim
/// surrounding whitespace, and cap at [`MAX_WORKSPACE_NAME_CHARS`] scalars.
pub fn normalize_workspace_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    cleaned
        .trim()
        .chars()
        .take(MAX_WORKSPACE_NAME_CHARS)
        .collect()
}

/// Global workspace list and optional names, persisted in
/// `$XDG_DATA_HOME/aurora/workspaces.json` (`aurora-comp` is the sole writer).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceList {
    pub names: Vec<String>,
}

impl Default for WorkspaceList {
    fn default() -> Self {
        Self {
            names: vec![String::new(); DEFAULT_WORKSPACES],
        }
    }
}

impl Document for WorkspaceList {
    const FILE: &str = "workspaces.json";
    const KEYS: &[&str] = &[];
}

impl WorkspaceList {
    pub fn normalized_names(&self) -> Vec<String> {
        if self.names.is_empty() {
            return vec![String::new(); DEFAULT_WORKSPACES];
        }
        self.names
            .iter()
            .take(MAX_WORKSPACES)
            .map(|name| normalize_workspace_name(name))
            .collect()
    }

    pub fn snapshot() -> Self {
        let loaded = Self::load();
        Self {
            names: loaded.normalized_names(),
        }
    }

    pub fn save_names(names: &[String]) -> io::Result<()> {
        let normalized: Vec<String> = if names.is_empty() {
            vec![String::new(); MIN_WORKSPACES]
        } else {
            names
                .iter()
                .take(MAX_WORKSPACES)
                .map(|name| normalize_workspace_name(name))
                .collect()
        };
        Self::edit(|stored| {
            stored.names = normalized;
            Ok(())
        })
    }
}

#[test]
fn workspace_list_normalizes_and_preserves_unknown_fields() {
    let temp = tempfile::tempdir().unwrap();
    let prefs = temp.path().join("settings.json");
    let data = temp.path().join(WorkspaceList::FILE);
    assert_eq!(
        WorkspaceList::load_at(&data, &prefs)
            .unwrap()
            .normalized_names(),
        vec![String::new(); DEFAULT_WORKSPACES]
    );
    fs::write(&data, r#"{"names":["  Dev\t",""],"future":42}"#).unwrap();
    let loaded = WorkspaceList::load_at(&data, &prefs).unwrap();
    assert_eq!(loaded.normalized_names(), vec!["Dev", ""]);
    WorkspaceList::edit_at(&data, &prefs, |stored| {
        stored.names = vec![
            normalize_workspace_name("  Design  "),
            normalize_workspace_name(&"a".repeat(40)),
        ];
        Ok(())
    })
    .unwrap();
    let raw = WorkspaceList::read(&data).unwrap().unwrap();
    assert_eq!(raw["future"], 42);
    let saved = WorkspaceList::load_at(&data, &prefs).unwrap();
    assert_eq!(saved.names.len(), 2);
    assert_eq!(saved.names[0], "Design");
    assert_eq!(saved.names[1].chars().count(), MAX_WORKSPACE_NAME_CHARS);
}

#[test]
fn desktop_layout_is_independent_and_preserves_unknown_fields() {
    let temp = tempfile::tempdir().unwrap();
    let prefs = temp.path().join("settings.json");
    let data = temp.path().join(DesktopLayout::FILE);
    let change = |layout: &mut DesktopLayout| {
        layout.cells.insert("61".into(), [1, 2]);
        Ok(())
    };
    DesktopLayout::edit_at(&data, &prefs, change).unwrap();
    assert!(!prefs.exists());
    assert_eq!(
        DesktopLayout::load_at(&data, &prefs).unwrap().cells["61"],
        [1, 2]
    );
    fs::write(&prefs, "{").unwrap();
    fs::write(&data, r#"{"future":42}"#).unwrap();
    DesktopLayout::edit_at(&data, &prefs, change).unwrap();
    assert_eq!(DesktopLayout::read(&data).unwrap().unwrap()["future"], 42);
    fs::write(&data, "{").unwrap();
    assert!(DesktopLayout::edit_at(&data, &prefs, change).is_err());
    assert_eq!(fs::read_to_string(&data).unwrap(), "{");
}

/// Drain dormant documents at login. A broken domain must not block safe mode.
pub fn migrate() {
    for result in [
        Calendar::edit(|_| Ok(())),
        Stars::edit(|_| Ok(())),
        Visits::edit(|_| Ok(())),
        Counts::edit(|_| Ok(())),
    ] {
        if let Err(e) = result {
            eprintln!("user data migration: {e}")
        }
    }
}

/// Watch the directory because a successful save replaces the file inode.
/// Filter unrelated writes before reloading an open collection.
pub struct Watch {
    fd: Option<std::os::fd::OwnedFd>,
    paths: Vec<PathBuf>,
    stamps: Vec<Option<(u64, SystemTime)>>,
}
impl Watch {
    pub fn new(names: &[&str]) -> Self {
        let dir = directory();
        let paths: Vec<_> = dir
            .iter()
            .flat_map(|p| names.iter().map(move |n| p.join(n)))
            .collect();
        let fd = dir.and_then(|p| {
            fs::create_dir_all(&p).ok()?;
            crate::wake::directories([p]).ok()
        });
        let stamps = Self::stamps(&paths);
        Self { fd, paths, stamps }
    }
    fn stamps(paths: &[PathBuf]) -> Vec<Option<(u64, SystemTime)>> {
        // Consecutive atomic saves can share a timestamp on coarse clocks.
        paths
            .iter()
            .map(|p| {
                let meta = fs::metadata(p).ok()?;
                Some((meta.ino(), meta.modified().ok()?))
            })
            .collect()
    }
    pub fn source(&self) -> Option<&std::os::fd::OwnedFd> {
        self.fd.as_ref()
    }
    pub fn changed(&mut self) -> bool {
        if self
            .fd
            .as_ref()
            .is_some_and(|fd| !crate::wake::drain_changes(fd).unwrap_or(true))
        {
            return false;
        }
        let now = Self::stamps(&self.paths);
        if now == self.stamps {
            return false;
        }
        self.stamps = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watch_detects_same_timestamp_replacement_and_filters_other_documents() {
        let tmp = tempfile::tempdir().unwrap();
        let live = tmp.path().join("calendar.json");
        let staged = tmp.path().join(".new");
        fs::write(&live, b"{}").unwrap();
        let paths = vec![live.clone()];
        let mut watch = Watch {
            fd: Some(crate::wake::directories([tmp.path()]).unwrap()),
            stamps: Watch::stamps(&paths),
            paths,
        };
        fs::write(tmp.path().join("launches.json"), b"{}").unwrap();
        assert!(!watch.changed());
        fs::write(&staged, br#"{"calendar":[]}"#).unwrap();
        fs::File::options()
            .write(true)
            .open(&staged)
            .unwrap()
            .set_modified(fs::metadata(&live).unwrap().modified().unwrap())
            .unwrap();
        fs::rename(staged, &live).unwrap();
        assert!(watch.changed());
        assert!(!watch.changed());
        fs::remove_file(live).unwrap();
        assert!(watch.changed());
    }

    #[test]
    fn migration_is_restartable_and_preserves_unknown_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let prefs = tmp.path().join("settings.json");
        let data = tmp.path().join("data/recent.json");
        let old = json!({"file_places":{"recent":[{"path":"/a","opened":2,"future":7}],"starred":["/a"],"other":1},"accent":1});
        fs::write(&prefs, old.to_string()).unwrap();
        assert_eq!(Visits::load_at(&data, &prefs).unwrap().recent.len(), 1);
        assert!(!data.exists());
        Visits::edit_at(&data, &prefs, |_| Ok(())).unwrap();
        fs::write(&prefs, old.to_string()).unwrap();
        Visits::edit_at(&data, &prefs, |v| {
            v.recent[0].opened = 3;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            Visits::read(&data).unwrap().unwrap()["recent"][0]["future"],
            7
        );
        assert_eq!(
            Visits::read(&prefs).unwrap().unwrap(),
            json!({"file_places":{"starred":["/a"],"other":1},"accent":1})
        );
        for bad in ["{", "null", r#"{"recent":[]}"#] {
            fs::write(&prefs, old.to_string()).unwrap();
            fs::write(&data, bad).unwrap();
            assert!(Visits::edit_at(&data, &prefs, |_| Ok(())).is_err());
            assert_eq!(fs::read_to_string(&data).unwrap(), bad);
            assert_eq!(Visits::read(&prefs).unwrap().unwrap(), old);
        }
    }
    #[test]
    fn damaged_preferences_do_not_block_migrated_data() {
        let tmp = tempfile::tempdir().unwrap();
        let prefs = tmp.path().join("settings.json");
        let data = tmp.path().join("data/recent.json");
        fs::write(&prefs, "{").unwrap();
        assert!(Visits::edit_at(&data, &prefs, |_| Ok(())).is_err());
        fs::write(&data, r#"{"recent":[{"path":"/a","opened":1}]}"#).unwrap();
        Visits::edit_at(&data, &prefs, |v| {
            v.recent.clear();
            Ok(())
        })
        .unwrap();
        assert!(Visits::load_at(&data, &prefs).unwrap().recent.is_empty());
        assert_eq!(fs::read_to_string(prefs).unwrap(), "{");
    }
    #[test]
    fn concurrent_first_writes_do_not_lose_legacy_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let prefs = tmp.path().join("settings.json");
        let data = tmp.path().join("data/launches.json");
        fs::write(&prefs, r#"{"launches":{"app":2}}"#).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    Counts::edit_at(&data, &prefs, |v| {
                        *v.launches.get_mut("app").unwrap() += 1;
                        Ok(())
                    })
                    .unwrap()
                });
            }
        });
        assert_eq!(Counts::load_at(&data, &prefs).unwrap().launches["app"], 10);
    }
}
