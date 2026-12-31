//! The launcher's data model: categories, recent items, and filtering.
//!
//! The design asks the launcher to be driven by the registry alone — no
//! hardcoded entry list — with five category chips and four recent items read
//! from the session's own records. Both of those are filesystem-and-string
//! work, so they live here and are unit-tested, while the shell only paints
//! what this module returns.
//!
//! Recent items come from the freedesktop recent-files store
//! (`$XDG_DATA_HOME/recently-used.xbel`), which every GTK app and the file
//! manager already write. That is deliberately not a private Aurora format:
//! a user's recent files should be the same list whatever opens them.

use std::path::{Path, PathBuf};

use crate::AppEntry;

/// The design's category chips, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    All,
    Frequent,
    Productivity,
    Creative,
    System,
}

impl Category {
    pub const CHOICES: [Category; 5] = [
        Category::All,
        Category::Frequent,
        Category::Productivity,
        Category::Creative,
        Category::System,
    ];

    pub fn label(self) -> String {
        use aurora_i18n::common::{self, Key};
        common::t(match self {
            Category::All => Key::CatAll,
            Category::Frequent => Key::CatFrequent,
            Category::Productivity => Key::CatProductivity,
            Category::Creative => Key::CatCreative,
            Category::System => Key::CatSystem,
        })
    }
}

/// Which chip an application belongs to.
///
/// The freedesktop main categories are far more numerous than the design's
/// four content chips, so they fold down: `Office`/`Development` are work,
/// `Graphics`/`AudioVideo`/`Game` are creative, and anything about running the
/// machine (`Settings`, `System`, `Utility`) is system. An entry that lists
/// several categories uses the first one that maps, because desktop files put
/// the most specific category first.
///
/// `All` and `Frequent` are not returned: they are views, not classifications.
pub fn category_of(entry: &AppEntry) -> Category {
    for category in &entry.categories {
        match category.as_str() {
            "Office" | "Development" | "Education" | "Science" => {
                return Category::Productivity;
            }
            "Graphics" | "AudioVideo" | "Game" | "Photography" | "Publishing" => {
                return Category::Creative;
            }
            "Settings" | "System" | "Utility" | "Network" => return Category::System,
            _ => {}
        }
    }
    // No usable category: the desktop's own tools are system, anything else
    // most likely wants to be found rather than filed, so it goes to work.
    Category::System
}

/// One entry of `recently-used.xbel`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentItem {
    /// The document's title as the writing application recorded it, falling
    /// back to the file name.
    pub title: String,
    /// The absolute path, decoded from the `file://` URI.
    pub path: PathBuf,
    /// The recorded MIME type; empty when the writer did not set one.
    pub mime: String,
    /// Last visit, when the writer recorded an XBEL timestamp.
    pub opened: Option<u64>,
}

impl RecentItem {
    /// The folder the item lives in, for the card's second line.
    ///
    /// The design allows "time or location"; location needs no clock and no
    /// date formatting, and it is what helps pick between two files with the
    /// same name.
    pub fn location(&self) -> String {
        self.path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| self.path.display().to_string())
    }

    /// The application's name for the card: the file's stem.
    pub fn display_name(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("?")
            .to_string()
    }
}

/// `$XDG_DATA_HOME/recently-used.xbel`, or `~/.local/share/...`.
pub fn recent_file_path() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|base| base.join("recently-used.xbel"))
}

/// Read at most `limit` recent items, newest first.
///
/// A missing or unreadable store is not an error: a fresh account has no
/// `recently-used.xbel` and the launcher simply shows no recent section.
pub fn load_recent(limit: usize) -> Vec<RecentItem> {
    let Some(path) = recent_file_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut items = parse_recent_xbel(&text);
    items.truncate(limit);
    items
}

/// Parse the bookmarks out of a `recently-used.xbel` document.
///
/// A full XML parser is not worth a dependency for one document with a fixed
/// shape, but the shape still has to be respected: attributes are double
/// quoted, the bookmark element can span lines, and the title is XML-escaped
/// text. Anything malformed is skipped rather than aborting the parse, so one
/// bad entry left by a crashing application cannot empty the user's list.
///
/// The document lists items in the order they were added, which for this
/// consumer is oldest first; the result is therefore reversed to newest first.
pub fn parse_recent_xbel(text: &str) -> Vec<RecentItem> {
    let mut items = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<bookmark") {
        let after = &rest[start..];
        let Some(end) = after.find("</bookmark>") else {
            break;
        };
        let block = &after[..end];
        rest = &after[end + "</bookmark>".len()..];

        let Some(href) = attribute(block, "href") else {
            continue;
        };
        let Some(path) = file_uri_to_path(&href) else {
            continue;
        };
        // A deleted file must not appear as a card that does nothing.
        if !path.exists() {
            continue;
        }
        let title = element_text(block, "title").unwrap_or_default();
        let mime = block
            .find("mime:mime-type")
            .and_then(|index| attribute(&block[index..], "type"))
            .unwrap_or_default();
        let header = block.split_once('>').map_or(block, |(header, _)| header);
        let opened = ["visited", "modified", "added"]
            .into_iter()
            .find_map(|key| {
                let date = chrono::DateTime::parse_from_rfc3339(&attribute(header, key)?).ok()?;
                u64::try_from(date.timestamp()).ok()
            });
        items.push(RecentItem {
            title: unescape_xml(&title).trim().to_string(),
            path,
            mime,
            opened,
        });
    }
    items.reverse();
    items
}

/// One XML attribute's value from `text`, e.g. `attribute(s, "href")`.
fn attribute(text: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let start = text.find(&key)? + key.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    Some(unescape_xml(&rest[..end]))
}

/// The text content of the first `<tag>...</tag>` in `text`.
fn element_text(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let rest = &text[start..];
    let end = rest.find(&close)?;
    Some(rest[..end].to_string())
}

/// Turn a `file://` URI into a path.
///
/// This is not a general URI parser: `recently-used.xbel` only ever holds
/// absolute `file://` URIs, so percent-decoding and dropping the empty
/// authority is all that is needed. A non-`file` scheme (a bookmark to an
/// `ftp://` or `smb://` location) is rejected — the launcher can only open
/// paths.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') || rest.contains(['?', '#']) {
        return None;
    }
    let decoded = percent_decode(rest);
    (!decoded.contains(&0)).then(|| PathBuf::from(std::ffi::OsString::from_vec(decoded)))
}

/// Decode `%XX` escapes. Invalid escapes are kept literally, which is what
/// every other implementation does with a malformed URI.
fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
            if let Some(value) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

/// The five XML entities a document title can contain. `&apos;` and numeric
/// references are handled too, because writers use all of them.
fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            other => other.strip_prefix('#').and_then(|number| {
                let code = match number
                    .strip_prefix('x')
                    .or_else(|| number.strip_prefix('X'))
                {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)
            }),
        };
        match decoded {
            Some(character) => {
                out.push(character);
                rest = &tail[end + 1..];
            }
            None => {
                // Not an entity we know: keep the `&` and keep looking.
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// How often each application has been started, keyed by desktop id.
///
/// Kept in `Settings` rather than a private file so the settings app and the
/// shell share one store, and so `serde(default)` makes an older settings file
/// load unchanged. A missing id simply has no weight.
pub type LaunchCounts = std::collections::HashMap<String, u32>;

/// Record one launch of `id`.
pub fn record_launch(counts: &mut LaunchCounts, id: &str) {
    let counter = counts.entry(id.to_string()).or_insert(0);
    *counter = counter.saturating_add(1);
}

/// Most-launched first, ties broken by desktop id so the order is stable
/// between runs and does not jitter when two apps have the same count.
pub fn sort_by_frequency(entries: &mut [&AppEntry], counts: &LaunchCounts) {
    entries.sort_by(|a, b| {
        let weight = |entry: &AppEntry| counts.get(&entry.id).copied().unwrap_or(0);
        weight(b).cmp(&weight(a)).then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod tests;
