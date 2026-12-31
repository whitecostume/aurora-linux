//! The clipboard history: a bounded, private list of recently copied content.
//!
//! So this crate is the store and its rules, not the Wayland plumbing: it knows
//! how many entries to keep, when an entry is too old or too large, and where
//! the file lives. The shell owns the `zwlr_data_control_v1` side and calls in
//! here with whatever it receives.
//!
//! Where it lives: `$XDG_STATE_HOME/aurora/clipboard.json`, mode 0600. State
//! rather than data because it is a rolling log, not something the user curates
//! — and because a clipboard is one of the most private files on a machine, so
//! it belongs somewhere a backup tool excludes by default.

use std::{
    env, fs, io,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// Entries kept. The design's popover shows four; the plan says fifty.
pub const MAX_ENTRIES: usize = 50;
/// Entries older than this many seconds are dropped, both when an entry is
/// added and when the file is read.
pub const MAX_AGE_SECONDS: u64 = 7 * 24 * 60 * 60;
/// The largest entry kept. A 256 KiB paste is a document, not a clip.
pub const MAX_BYTES: usize = 256 * 1024;
pub const MAX_PNG_BYTES: usize = 8 * 1024 * 1024;
const MAX_HISTORY_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Png(Vec<u8>),
}

impl Content {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Png(png) => png,
        }
    }
}

/// One copied string.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    /// The copied text, exactly as received.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "png_encoding")]
    png: Vec<u8>,
    /// Unix seconds when it was copied.
    pub at: u64,
}

impl Entry {
    pub fn content(&self) -> Content {
        if self.png.is_empty() {
            Content::Text(self.text.clone())
        } else {
            Content::Png(self.png.clone())
        }
    }

    fn is_valid(&self) -> bool {
        if self.png.is_empty() {
            !self.text.trim().is_empty() && self.text.len() <= MAX_BYTES
        } else {
            self.text.is_empty()
                && self.png.len() <= MAX_PNG_BYTES
                && self.png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        }
    }

    /// "刚刚", "N 分钟前", "N 小时前", "N 天前" — the design's second line.
    ///
    /// A relative label rather than a clock time because the list is ordered
    /// newest-first and the only question it answers is "how old is this".
    pub fn age_label(&self, now: u64) -> String {
        aurora_i18n::relative_time(now.saturating_sub(self.at))
    }

    /// What kind of content this is, for the row's icon and its second line.
    ///
    /// The design shows a terminal glyph, a browser glyph, a calendar glyph and
    /// an image glyph; this classifies on content, which is what the glyph is
    /// supposed to mean. It is a hint for the UI, not a security decision.
    pub fn kind(&self) -> Kind {
        if !self.png.is_empty() {
            return Kind::Image;
        }
        let trimmed = self.text.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            return Kind::Link;
        }
        if trimmed.starts_with('/') || trimmed.starts_with("~/") {
            return Kind::Path;
        }
        // A shell command is the design's first row: a prompt and a command.
        if trimmed.contains(" $ ") || trimmed.starts_with("$ ") || trimmed.starts_with("aurora@") {
            return Kind::Command;
        }
        Kind::Text
    }

    /// The one-line preview the row shows.
    ///
    /// Newlines become a middle dot: a multi-line paste in a 52 px row has to
    /// look like one line, and the alternative — showing the first line only —
    /// hides that there is more.
    pub fn preview(&self) -> String {
        if !self.png.is_empty() {
            return "PNG".to_owned();
        }
        self.text
            .split(['\n', '\r'])
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// The content class a row's glyph stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Link,
    Command,
    Path,
    Image,
}

impl Kind {
    /// The word the design puts on the row's second line ("文本 · 刚刚").
    pub fn label(self) -> String {
        use aurora_i18n::common::{self, Key};
        common::t(match self {
            Kind::Text => Key::ClipKindText,
            Kind::Link => Key::ClipKindLink,
            Kind::Command => Key::ClipKindCommand,
            Kind::Path => Key::ClipKindPath,
            Kind::Image => Key::ClipKindImage,
        })
    }

    /// A single glyph for the row, for the same reason the file manager draws
    /// shapes: no icon theme is loaded here, and a letter that does not exist
    /// in Inter renders as a dot.
    pub fn glyph(self) -> &'static str {
        match self {
            Kind::Text => "≡",
            Kind::Link => "↗",
            Kind::Command => ">",
            Kind::Path => "/",
            Kind::Image => "▧",
        }
    }
}

/// The history, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    entries: Vec<Entry>,
}

impl History {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Record `text` as copied at `now`.
    ///
    /// Returns whether anything changed. Three rules apply, in this order:
    ///
    /// 1. Whitespace-only text is not history; neither is anything over
    ///    [`MAX_BYTES`].
    /// 2. Re-copying the newest entry moves it to the front instead of
    ///    duplicating it — a clipboard manager that shows the same string five
    ///    times is noise, and "copy, copy" is how a user refreshes it.
    /// 3. The list is trimmed to [`MAX_ENTRIES`] and to [`MAX_AGE_SECONDS`].
    ///
    /// The duplicate rule only looks at the *newest* entry, not anywhere in the
    /// list: re-copying something old is a deliberate act (it was in the
    /// history, the user went back to it), and moving it to the front is the
    /// useful response.
    pub fn push(&mut self, text: String, now: u64) -> bool {
        self.push_content(Content::Text(text), now)
    }

    pub fn push_content(&mut self, content: Content, now: u64) -> bool {
        let (text, png) = match content {
            Content::Text(text) => (text, Vec::new()),
            Content::Png(png) => (String::new(), png),
        };
        let entry = Entry { text, png, at: now };
        if !entry.is_valid() {
            return false;
        }
        self.entries
            .retain(|old| old.text != entry.text || old.png != entry.png);
        self.entries.insert(0, entry);
        self.prune(now);
        true
    }

    /// Drop entries that are too old or past the count limit.
    pub fn prune(&mut self, now: u64) {
        self.entries
            .retain(|entry| now.saturating_sub(entry.at) <= MAX_AGE_SECONDS);
        self.entries.truncate(MAX_ENTRIES);
        let mut bytes = 0;
        self.entries.retain(|entry| {
            bytes += entry.text.len() + entry.png.len();
            bytes <= MAX_HISTORY_BYTES
        });
    }

    /// Remove everything. The design's 清空 button.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Drop one entry, which the row's own affordance uses.
    pub fn remove(&mut self, index: usize) {
        if index < self.entries.len() {
            self.entries.remove(index);
        }
    }

    /// The entry at `index`, for a row click that puts it back on the
    /// clipboard.
    pub fn get(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }
}

/// `$XDG_STATE_HOME/aurora/clipboard.json` (or the `~/.local/state` default).
pub fn path() -> Option<PathBuf> {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))?;
    Some(base.join("aurora").join("clipboard.json"))
}

impl History {
    /// Read the history from [`path`], dropping expired entries.
    ///
    /// A missing, unreadable or malformed file is an empty history, not an
    /// error: the clipboard cannot be the thing that stops a session starting,
    /// and a corrupt file is better replaced than repaired.
    pub fn load() -> Self {
        Self::load_at(path().as_deref(), now())
    }

    /// [`Self::load`] against an explicit path and clock, for tests.
    pub fn load_at(path: Option<&std::path::Path>, now: u64) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        // Text escaping can expand a byte to six; reject unbounded state files.
        use std::io::Read as _;
        let Ok(file) = fs::File::open(path) else {
            return Self::default();
        };
        let mut text = String::new();
        if file
            .take(6 * MAX_HISTORY_BYTES as u64 + 4096)
            .read_to_string(&mut text)
            .is_err()
        {
            return Self::default();
        }
        let Ok(with_ages) = serde_json::from_str::<HistoryFile>(&text) else {
            return Self::default();
        };
        let mut history = History {
            entries: with_ages
                .entries
                .into_iter()
                .filter(Entry::is_valid)
                .collect(),
        };
        history.prune(now);
        history
    }

    /// Write the history to [`path`], mode 0600.
    ///
    /// The file is created with its mode in the `open` call rather than
    /// chmod-ed afterwards: a window between creation and chmod is a window in
    /// which another local user can read the clipboard.
    pub fn save(&self) -> io::Result<()> {
        let Some(path) = path() else {
            return Ok(());
        };
        let Some(parent) = path.parent() else {
            return Ok(());
        };
        fs::create_dir_all(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        #[derive(serde::Serialize)]
        struct Snapshot<'a> {
            entries: &'a [Entry],
        }
        serde_json::to_writer(
            &mut file,
            &Snapshot {
                entries: &self.entries,
            },
        )
        .map_err(io::Error::other)?;
        file.persist(&path).map_err(|err| err.error)?;
        Ok(())
    }
}

/// The on-disk shape.
#[derive(serde::Serialize, serde::Deserialize)]
struct HistoryFile {
    entries: Vec<Entry>,
}

mod png_encoding {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        if encoded.len() > super::MAX_PNG_BYTES.div_ceil(3) * 4 {
            return Ok(Vec::new());
        }
        Ok(STANDARD.decode(encoded).unwrap_or_default())
    }
}

/// Unix seconds, saturating at 0 for a clock before the epoch.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
