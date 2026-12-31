//! Global search: applications, settings pages and files.
//!
//! The launcher shows applications as a grid while the query is empty, but a
//! query is allowed to reach the other two things a desktop search is expected
//! to find. This crate owns the index and the ranking so the shell only paints
//! what it returns; every rule here is unit-tested without a Wayland
//! connection.
//!
//! Files are deliberately a bounded scan of the XDG user directories, not a
//! recursive crawl of `$HOME`: the launcher must stay responsive on a home
//! directory with a source tree in it. `FileIndex::load` is called lazily on
//! the first multi-character query, and an unreadable directory is skipped
//! rather than failing the search.

use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
};

use aurora_apps::{
    AppEntry,
    launcher::{Category, RecentItem, category_of},
};

/// How many rows of each kind a result page shows.
pub const MAX_APPS: usize = 4;
pub const MAX_SETTINGS: usize = 4;
pub const MAX_FILES: usize = 5;

/// The most files an index keeps, and the deepest directory it descends into.
const MAX_INDEXED_FILES: usize = 2000;
const MAX_DEPTH: usize = 3;

/// Which part of the desktop a hit belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    App,
    Setting,
    File,
}

impl Source {
    /// The section heading the launcher paints above this group.
    pub fn label(self) -> String {
        use aurora_i18n::common::{self, Key};
        common::t(match self {
            Self::App => Key::SearchSourceApp,
            Self::Setting => Key::SearchSourceSetting,
            Self::File => Key::SearchSourceFile,
        })
    }
}

/// What activating a hit does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Index into the registry's entries.
    App(usize),
    /// Index into `aurora_common::pages::PAGES`.
    Setting(usize),
    File(PathBuf),
}

/// One row in a search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub title: String,
    pub subtitle: String,
    pub target: Target,
}

/// One section of results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub source: Source,
    pub hits: Vec<Hit>,
}

/// Search `apps`, the settings pages and `files` for `query`.
///
/// `category` is the launcher's active chip and only narrows applications:
/// choosing 创作 should not hide the 声音 settings page that also matched.
/// `files` is `None` until the shell has built its index; settings and apps
/// still answer without it.
pub fn search(
    apps: &[AppEntry],
    launches: &HashMap<String, u32>,
    query: &str,
    category: Category,
    recents: &[RecentItem],
    files: Option<&FileIndex>,
) -> Vec<Group> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }

    let mut groups = Vec::new();
    let app_hits = app_hits(apps, launches, &needle, category);
    if !app_hits.is_empty() {
        groups.push(Group {
            source: Source::App,
            hits: app_hits,
        });
    }
    let setting_hits = setting_hits(&needle);
    if !setting_hits.is_empty() {
        groups.push(Group {
            source: Source::Setting,
            hits: setting_hits,
        });
    }
    let file_hits = file_hits(&needle, recents, files);
    if !file_hits.is_empty() {
        groups.push(Group {
            source: Source::File,
            hits: file_hits,
        });
    }
    groups
}

fn app_hits(
    apps: &[AppEntry],
    launches: &HashMap<String, u32>,
    needle: &str,
    category: Category,
) -> Vec<Hit> {
    let mut matches: Vec<(u8, usize, &AppEntry)> = apps
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.id != "aurora-test-client")
        .filter(|(_, entry)| match category {
            Category::All | Category::Frequent => true,
            other => category_of(entry) == other,
        })
        .filter_map(|(index, entry)| app_score(entry, needle).map(|score| (score, index, entry)))
        .collect();
    matches.sort_by(|(a_score, a_index, a), (b_score, b_index, b)| {
        let weight = |entry: &AppEntry| launches.get(&entry.id).copied().unwrap_or(0);
        a_score
            .cmp(b_score)
            // Within the same match quality, the app the user launches most
            // comes first; the registry order is the final tie-break so the
            // list does not reshuffle between frames.
            .then_with(|| weight(b).cmp(&weight(a)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a_index.cmp(b_index))
    });
    matches
        .into_iter()
        .take(MAX_APPS)
        .map(|(_, index, entry)| Hit {
            title: entry.name.clone(),
            subtitle: if entry.comment.is_empty() {
                entry.program()
            } else {
                entry.comment.clone()
            },
            target: Target::App(index),
        })
        .collect()
}

/// True when `needle` contains ≥ 2 whitespace-separated tokens and every token
/// appears in at least one of the provided lowercased fields.
fn all_tokens_match(needle: &str, fields: &[&str]) -> bool {
    let mut tokens = needle.split_whitespace();
    let Some(first) = tokens.next() else {
        return false;
    };
    let Some(second) = tokens.next() else {
        return false;
    };
    std::iter::once(first)
        .chain(std::iter::once(second))
        .chain(tokens)
        .all(|token| fields.iter().any(|field| field.contains(token)))
}

fn app_score(entry: &AppEntry, needle: &str) -> Option<u8> {
    let name = entry.name.to_lowercase();
    let id = entry.id.to_lowercase();
    let comment = entry.comment.to_lowercase();
    let cats: String = entry
        .categories
        .iter()
        .map(|c| c.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    if name == needle {
        Some(0)
    } else if name.starts_with(needle) {
        Some(1)
    } else if name.contains(needle) {
        Some(2)
    } else if id.contains(needle) || comment.contains(needle) || cats.contains(needle) {
        Some(3)
    } else if all_tokens_match(needle, &[&name, &id, &comment, &cats]) {
        Some(4)
    } else {
        None
    }
}

fn setting_hits(needle: &str) -> Vec<Hit> {
    let mut matches: Vec<(u8, usize)> = aurora_common::pages::PAGES
        .iter()
        .enumerate()
        .filter_map(|(index, page)| setting_score(page, needle).map(|score| (score, index)))
        .collect();
    matches.sort_by_key(|(score, index)| (*score, *index));
    matches
        .into_iter()
        .take(MAX_SETTINGS)
        .map(|(_, index)| {
            let page = &aurora_common::pages::PAGES[index];
            Hit {
                title: aurora_i18n::page_label(page.id),
                subtitle: aurora_i18n::group_label(page.group),
                target: Target::Setting(index),
            }
        })
        .collect()
}

fn setting_score(page: &aurora_common::pages::Page, needle: &str) -> Option<u8> {
    let label = aurora_i18n::page_label(page.id).to_lowercase();
    let group = aurora_i18n::group_label(page.group).to_lowercase();
    if label == needle {
        Some(0)
    } else if label.starts_with(needle) {
        Some(1)
    } else if label.contains(needle) {
        Some(2)
    } else if aurora_i18n::page_matches(page, needle) {
        Some(3)
    } else if needle.contains(char::is_whitespace)
        && needle.split_whitespace().all(|tok| {
            label.contains(tok) || group.contains(tok) || aurora_i18n::page_matches(page, tok)
        })
    {
        Some(4)
    } else {
        None
    }
}

/// One file candidate, before the groups are assembled.
struct FileCandidate {
    score: u8,
    recent: bool,
    title: String,
    path: PathBuf,
}

fn file_hits(needle: &str, recents: &[RecentItem], files: Option<&FileIndex>) -> Vec<Hit> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for item in recents {
        let name = item.display_name();
        // The bookmark's title can differ from the file name ("Q3 review" for
        // `report.pdf`), so match either; the row still opens the path.
        let file_name = item
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let parent = item
            .path
            .parent()
            .map(shorten_home)
            .unwrap_or_default()
            .to_lowercase();
        let Some(score) = file_score_with_parent(&name, &parent, needle)
            .or_else(|| file_score_with_parent(file_name, &parent, needle))
        else {
            continue;
        };
        // The recent store can point at the same path twice if the writing
        // application updated its bookmark instead of adding one.
        if !seen.insert(item.path.clone()) {
            continue;
        }
        candidates.push(FileCandidate {
            score,
            recent: true,
            title: name,
            path: item.path.clone(),
        });
    }
    if let Some(files) = files {
        for entry in files.entries() {
            let parent = entry
                .path
                .parent()
                .map(shorten_home)
                .unwrap_or_default()
                .to_lowercase();
            let Some(score) = file_score_with_parent(&entry.name, &parent, needle) else {
                continue;
            };
            if !seen.insert(entry.path.clone()) {
                continue;
            }
            candidates.push(FileCandidate {
                score,
                recent: false,
                title: entry.name.clone(),
                path: entry.path.clone(),
            });
        }
    }
    candidates.sort_by(|a, b| {
        a.score
            .cmp(&b.score)
            // A recent file outranks an equally good older hit: it is the one
            // the user is more likely to mean.
            .then_with(|| b.recent.cmp(&a.recent))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    candidates
        .into_iter()
        .take(MAX_FILES)
        .map(|candidate| {
            let parent = candidate
                .path
                .parent()
                .map(shorten_home)
                .unwrap_or_default();
            Hit {
                title: candidate.title,
                subtitle: if candidate.recent {
                    aurora_i18n::common::search_recent_parent(&parent)
                } else {
                    parent
                },
                target: Target::File(candidate.path),
            }
        })
        .collect()
}

fn file_score_with_parent(name: &str, parent_lower: &str, needle: &str) -> Option<u8> {
    let name = name.to_lowercase();
    if name == needle {
        Some(0)
    } else if name.starts_with(needle) {
        Some(1)
    } else if name.contains(needle) {
        Some(2)
    } else if all_tokens_match(needle, &[&name, parent_lower]) {
        Some(4)
    } else {
        None
    }
}

/// A file the index knows about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name: String,
}

/// The bounded file index the launcher builds on its first query.
#[derive(Clone, Debug, Default)]
pub struct FileIndex {
    entries: Vec<FileEntry>,
}

impl FileIndex {
    /// Scan the user's document directories.
    pub fn load() -> Self {
        Self::from_roots(&search_roots())
    }

    /// Scan explicit roots. Exposed for tests and for a caller that wants to
    /// keep the index out of `$HOME` (a kiosk or a test fixture).
    pub fn from_roots(roots: &[PathBuf]) -> Self {
        let mut entries = Vec::new();
        for root in roots {
            walk(root, 0, &mut entries);
            if entries.len() >= MAX_INDEXED_FILES {
                break;
            }
        }
        entries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.path.cmp(&b.path))
        });
        entries.dedup_by(|a, b| a.path == b.path);
        entries.truncate(MAX_INDEXED_FILES);
        Self { entries }
    }

    pub fn entries(&self) -> &[FileEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<FileEntry>) {
    if out.len() >= MAX_INDEXED_FILES {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<_> = read_dir.filter_map(Result::ok).collect();
    // `read_dir` order is filesystem-dependent; sorting makes the index's
    // contents reproducible when it hits the cap.
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        if out.len() >= MAX_INDEXED_FILES {
            return;
        }
        let Some(name) = child.file_name().to_str().map(str::to_string) else {
            continue;
        };
        // Dot files are configuration, not documents; a source tree's
        // `node_modules` and `.git` are also hidden and stay out.
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = child.file_type() else {
            continue;
        };
        // Do not follow symlinks: a link back into a parent directory would
        // loop, and a link outside the user directory is outside the scope
        // this search promises.
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_file() {
            out.push(FileEntry {
                path: child.path(),
                name,
            });
        } else if file_type.is_dir() && depth < MAX_DEPTH {
            walk(&child.path(), depth + 1, out);
        }
    }
}

/// The directories the file index scans, in the order it scans them.
///
/// `user-dirs.dirs` is authoritative when present (a localized account has
/// `~/下载`, not `~/Downloads`); a missing file falls back to the English
/// names under `$HOME`, and a directory that does not exist is skipped.
pub fn search_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for key in [
        "XDG_DESKTOP_DIR",
        "XDG_DOCUMENTS_DIR",
        "XDG_DOWNLOAD_DIR",
        "XDG_PICTURES_DIR",
    ] {
        if let Some(path) = user_dir(key)
            && path.is_dir()
            && !roots.contains(&path)
        {
            roots.push(path);
        }
    }
    roots
}

/// One XDG user directory, whether or not it exists on disk.
///
/// This is the same `user-dirs.dirs` lookup [`search_roots`] uses, exposed so
/// the AI service does not need a second parser for the localized `~/下载`.
/// The key is the XDG name (`XDG_DOWNLOAD_DIR`, …); a missing file falls back
/// to the English directory name under `$HOME`, and no `$HOME` means `None`.
pub fn user_dir(key: &str) -> Option<PathBuf> {
    let fallback = match key {
        "XDG_DESKTOP_DIR" => return aurora_apps::desktop_dir(),
        "XDG_DOCUMENTS_DIR" => "Documents",
        "XDG_DOWNLOAD_DIR" => "Downloads",
        "XDG_PICTURES_DIR" => "Pictures",
        _ => return None,
    };
    let home = env::var_os("HOME").map(PathBuf::from)?;
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let user_dirs = fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .map(|text| parse_user_dirs(&text, &home))
        .unwrap_or_default();
    Some(
        user_dirs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, path)| path.clone())
            .unwrap_or_else(|| home.join(fallback)),
    )
}

/// Parse the `KEY="value"` lines of `user-dirs.dirs`.
fn parse_user_dirs(text: &str, home: &Path) -> Vec<(String, PathBuf)> {
    let mut dirs = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value
            .trim()
            .trim_matches(|character| character == '"' || character == '\'')
            .replace("$HOME", &home.to_string_lossy());
        if !value.is_empty() {
            dirs.push((key.trim().to_string(), PathBuf::from(value)));
        }
    }
    dirs
}

/// Render a path with `$HOME` shortened to `~`, for a result's subtitle.
pub fn shorten_home(path: &Path) -> String {
    match env::var_os("HOME").map(PathBuf::from) {
        Some(home) => shorten_with_home(path, &home),
        None => path.display().to_string(),
    }
}

fn shorten_with_home(path: &Path, home: &Path) -> String {
    let Ok(rest) = path.strip_prefix(home) else {
        return path.display().to_string();
    };
    if rest.as_os_str().is_empty() {
        "~".to_string()
    } else {
        format!("~/{}", rest.display())
    }
}

#[cfg(test)]
mod tests;
