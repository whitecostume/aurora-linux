//! Aurora's application registry.
//!
//! One place that answers "what applications exist, how do I draw them, how do
//! I start them, and what opens this file?". The sources are the ordinary
//! freedesktop ones, so the same code covers system packages, Flatpak exports
//! and AppImages:
//!
//! * `$XDG_DATA_HOME/applications`, then each `$XDG_DATA_DIRS/.../applications`
//! * the Flatpak export directories, which a session may not have in
//!   `XDG_DATA_DIRS` even though Flatpak put them there
//! * `~/.local/share/aurora/appimages` (N11's install location)
//!
//! Precedence follows the XDG base directory spec: the first directory that
//! defines an id wins, and a later `Hidden=true` entry removes an earlier one.
//!
//! Everything here is filesystem-and-string work, so it is unit-tested against
//! fixture trees; the launcher, the file manager and the portal all consume the
//! same registry instead of each parsing `.desktop` files themselves.

use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub mod appimage;
pub mod autostart;
pub mod compatibility;
mod desktop;
pub mod flatpak;
pub mod launcher;
pub mod steam;
pub use desktop::desktop_dir;
pub mod store;
pub use flatpak::{FlatpakRef, Permission, Risk};

/// Fixed first-party handlers for downloaded application packages.
#[derive(Clone, Copy)]
pub enum PackageInstaller {
    AppImage,
    Flatpak,
}

impl PackageInstaller {
    pub fn for_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?;
        if extension.eq_ignore_ascii_case("appimage") {
            Some(Self::AppImage)
        } else if extension.eq_ignore_ascii_case("flatpak")
            || extension.eq_ignore_ascii_case("flatpakref")
        {
            Some(Self::Flatpak)
        } else {
            None
        }
    }

    pub fn desktop_id(self) -> &'static str {
        match self {
            Self::AppImage => "aurora-appimage-install",
            Self::Flatpak => "aurora-flatpak-install",
        }
    }
}

pub const FONT_INSTALLER_ID: &str = "aurora-font-install";

pub fn is_truetype_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ttf"))
}

/// Where an entry came from. The launcher uses it for the subtitle and the
/// launcher/portal use it to choose how to start the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppSource {
    /// A `.desktop` file installed by the distribution or the user.
    System {
        desktop_file: PathBuf,
    },
    /// A Flatpak export; the app id is what `flatpak run` takes.
    Flatpak {
        app_id: String,
    },
    SteamGame {
        game: u64,
    },
    /// An AppImage in `~/.local/share/aurora/appimages`.
    AppImage {
        path: PathBuf,
    },
}

impl AppSource {
    pub fn label(&self) -> &'static str {
        match self {
            Self::System { .. } => "System",
            Self::Flatpak { .. } => "Flatpak",
            Self::SteamGame { .. } => "Steam",
            Self::AppImage { .. } => "AppImage",
        }
    }
}

/// How to draw an entry's icon. A named icon is resolved through the theme
/// directories by [`Registry::icon_path`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    Named(String),
    /// An absolute path (`Icon=/opt/Foo/foo.png`). Relative names are not
    /// paths per the spec and are treated as named icons.
    Path(PathBuf),
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    /// Desktop-file id: the file stem (`org.gnome.Loupe`).
    pub id: String,
    pub name: String,
    pub comment: String,
    pub icon: Icon,
    /// WM_CLASS advertised by X11 apps and by some Wayland ports.
    pub startup_wm_class: Option<String>,
    /// The `Exec` line after removing field codes, ready to spawn.
    pub exec: Vec<String>,
    /// Command-line prefix that starts the app (e.g. `flatpak run <id>`).
    pub source: AppSource,
    pub categories: Vec<String>,
    /// MIME types the app claims to open.
    pub mime_types: Vec<String>,
    pub terminal: bool,
}

impl AppEntry {
    pub fn matches_window_id(&self, id: &str) -> bool {
        let id = id.strip_suffix(".desktop").unwrap_or(id);
        self.id.eq_ignore_ascii_case(id)
            || self
                .startup_wm_class
                .as_deref()
                .is_some_and(|class| class.eq_ignore_ascii_case(id))
            || matches!(&self.source, AppSource::Flatpak { app_id } if app_id.eq_ignore_ascii_case(id))
    }

    /// A stable colour index for the fallback tile, derived from the id so the
    /// same app always gets the same colour.
    pub fn tile_index(&self) -> u8 {
        let mut hash: u32 = 0x811c_9dc5;
        for byte in self.id.as_bytes() {
            hash ^= u32::from(*byte);
            hash = hash.wrapping_mul(0x0100_0193);
        }
        (hash % 8) as u8
    }

    /// First character of the display name, upper-cased, for the fallback tile.
    pub fn initial(&self) -> String {
        self.name
            .chars()
            .next()
            .map(|character| character.to_uppercase().to_string())
            .filter(|initial| !initial.is_empty())
            .unwrap_or_else(|| "?".to_string())
    }

    /// The program name shown in the subtitle (`firefox`, `flatpak`, ...).
    pub fn program(&self) -> String {
        match &self.source {
            AppSource::Flatpak { app_id } => app_id.clone(),
            AppSource::SteamGame { .. } => "Steam".into(),
            AppSource::AppImage { path } => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("appimage")
                .to_string(),
            AppSource::System { .. } => self
                .exec
                .first()
                .and_then(|program| Path::new(program).file_name())
                .and_then(|name| name.to_str())
                .unwrap_or("executable")
                .to_string(),
        }
    }

    /// Command prefix for a launch without a file argument.
    pub fn launch_parts(&self) -> Vec<String> {
        self.exec.clone()
    }
}

/// The PNG size directories icon themes use, largest first.
const ICON_SIZES: [&str; 9] = [
    "512x512", "256x256", "128x128", "96x96", "64x64", "48x48", "32x32", "24x24", "16x16",
];
/// The themes searched, most specific first.
const ICON_THEMES: [&str; 4] = ["Aurora", "hicolor", "Adwaita", "breeze"];
/// Subdirectories an icon can live in. `status` is where the asset installer
/// puts the system/UI icons, since they are not application icons.
const ICON_SUBDIRS: [&str; 4] = ["apps", "applications", "mimetypes", "status"];

/// Search the theme directories for an icon name. Returns the first readable
/// PNG/SVG path. Prefer raster files where the icon theme supplies them.
///
/// `Aurora` is searched first: it is the design's own theme and carries the
/// first-party application icons under both their design names (`files`) and
/// the legacy `Icon=` aliases (`system-file-manager`) the desktop files use.
/// Falling through to `hicolor`/`Adwaita`/`breeze` keeps third-party apps
/// working — those ship their brand icons in the system themes.
///
/// This answers "is there any icon for this name"; it does not consider the
/// size the caller needs. Use [`icon_for_size`] when the answer is going to be
/// scaled: picking the largest master and shrinking it to 38 px with a
/// nearest-neighbour resample destroys thin strokes.
pub fn find_icon(name: &str, data_dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in data_dirs {
        let icons = dir.join("icons");
        // Skip the per-size, context and extension probes for absent themes.
        for theme in ICON_THEMES {
            if !icons.join(theme).is_dir() {
                continue;
            }
            for size in ICON_SIZES {
                for subdir in ICON_SUBDIRS {
                    for extension in ["png", "svg", "xpm"] {
                        let candidate = icons
                            .join(theme)
                            .join(size)
                            .join(subdir)
                            .join(format!("{name}.{extension}"));
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
            // `scalable` is common for Flatpak applications with no PNG master.
            for subdir in ICON_SUBDIRS {
                let candidate = icons
                    .join(theme)
                    .join("scalable")
                    .join(subdir)
                    .join(format!("{name}.svg"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            // Some themes flatten the size directory.
            let candidate = icons.join(theme).join(format!("{name}.png"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The best raster for `target` pixels: the smallest size that is at least
/// `target`, else the largest available.
///
/// Downscaling by a few pixels is far kinder than downscaling from 512 to 38,
/// and upscaling is only chosen when the theme has nothing big enough. Both
/// callers that draw icons (`aurora-shell`'s launcher and Dock) resize with a
/// nearest-neighbour filter, so the source size is what decides the quality.
pub fn icon_for_size(name: &str, data_dirs: &[PathBuf], target: i32) -> Option<PathBuf> {
    let target = target.max(1);
    let mut sizes: Vec<(i32, &str)> = ICON_SIZES
        .iter()
        .filter_map(|size| {
            let pixels = size.split('x').next()?.parse::<i32>().ok()?;
            Some((pixels, *size))
        })
        .collect();
    sizes.sort_by_key(|(pixels, _)| *pixels);

    // At least `target`, smallest first; then below `target`, largest first.
    let mut order: Vec<&str> = sizes
        .iter()
        .filter(|(pixels, _)| *pixels >= target)
        .map(|(_, size)| *size)
        .collect();
    order.extend(
        sizes
            .iter()
            .filter(|(pixels, _)| *pixels < target)
            .rev()
            .map(|(_, size)| *size),
    );

    for dir in data_dirs {
        let icons = dir.join("icons");
        // Skip the per-size, context and extension probes for absent themes.
        for theme in ICON_THEMES {
            if !icons.join(theme).is_dir() {
                continue;
            }
            for size in &order {
                for subdir in ICON_SUBDIRS {
                    let candidate = icons
                        .join(theme)
                        .join(size)
                        .join(subdir)
                        .join(format!("{name}.png"));
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    // Nothing raster: fall back so a theme that only ships SVG still answers.
    find_icon(name, data_dirs)
}

/// The order the XDG spec gives desktop files, most specific first.
pub fn application_dirs() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    let user_data = user_data_dir();
    if let Some(base) = &user_data {
        directories.push(base.join("applications"));
    }
    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .map(|dirs| dirs.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for base in data_dirs.split(':') {
        if !base.is_empty() {
            directories.push(PathBuf::from(base).join("applications"));
        }
    }
    // Flatpak writes its exports here; a compositor-started session may not
    // have inherited the export directory in XDG_DATA_DIRS.
    if let Some(base) = user_data {
        directories.push(base.join("flatpak/exports/share/applications"));
    }
    directories.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    directories
}

/// Where AppImage installers put their payload (N11).
pub fn appimage_dir() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|base| base.join("aurora/appimages"))
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    entries: Vec<AppEntry>,
    /// MIME type -> entry indices, in registry order.
    by_mime: HashMap<String, Vec<usize>>,
    /// Icon search directories, captured at load time so `icon_path` does not
    /// re-read the environment per frame.
    data_dirs: Vec<PathBuf>,
}

impl Registry {
    /// Load every application visible to this session.
    pub fn load() -> Self {
        let data_dirs = data_dirs();
        let mut registry = Self {
            entries: Vec::new(),
            by_mime: HashMap::new(),
            data_dirs,
        };
        registry.scan(application_dirs(), appimage_dir());
        steam::scan(&mut registry.entries);
        registry.finish_scan();
        registry
    }

    /// Load from explicit directories. The tests use this with fixture trees.
    pub fn load_from(application_dirs: &[PathBuf], appimages: Option<&Path>) -> Self {
        let mut registry = Self {
            entries: Vec::new(),
            by_mime: HashMap::new(),
            data_dirs: data_dirs(),
        };
        registry.scan(application_dirs.to_vec(), appimages.map(Path::to_path_buf));
        registry.finish_scan();
        registry
    }

    fn scan(&mut self, directories: Vec<PathBuf>, appimages: Option<PathBuf>) {
        if let Some(directory) = appimages {
            self.scan_appimages(&directory);
        }
        // Earlier directories win, so remember which ids were already decided
        // (including ids hidden by `Hidden=true`).
        let mut decided: HashMap<String, ()> = HashMap::new();
        for directory in directories {
            let Ok(entries) = fs::read_dir(&directory) else {
                continue;
            };
            let mut paths: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension().and_then(|extension| extension.to_str()) == Some("desktop")
                })
                .collect();
            paths.sort();
            for path in paths {
                let Some(id) = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_string)
                else {
                    continue;
                };
                if decided.contains_key(&id) {
                    continue;
                }
                let Some(parsed) = fs::read_to_string(&path)
                    .ok()
                    .map(|text| parse_desktop_entry(&text, &id, &path))
                else {
                    continue;
                };
                decided.insert(id.clone(), ());
                match parsed {
                    Parsed::Show(entry) => self.push(*entry),
                    // `Hidden=true` masks an earlier definition; `NoDisplay`
                    // or a non-Application type simply is not a launcher entry.
                    Parsed::Hidden | Parsed::Skip => {}
                }
            }
        }
    }

    fn finish_scan(&mut self) {
        self.entries.sort_by_key(|entry| entry.name.to_lowercase());
        self.rebuild_mime_index();
    }

    fn scan_appimages(&mut self, directory: &Path) {
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect();
        paths.sort();
        for path in paths {
            // Manifests live next to their image and are not apps themselves.
            if path.extension().and_then(|extension| extension.to_str()) != Some("AppImage") {
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let display = strip_appimage_suffix(name).to_string();
            let id = appimage_id(&display);
            if self.entries.iter().any(|entry| entry.id == id) {
                continue;
            }
            // The installer writes `<stem>.json` beside the image with the
            // metadata it extracted from the payload; without one the filename
            // is all there is.
            let manifest = read_appimage_manifest(&path);
            if !is_executable(&path) && manifest.is_none() {
                continue;
            }
            let metadata = manifest.unwrap_or_default();
            // Earlier manifests saved only the package's name. It is the
            // best available match for Electron's unqualified window ID.
            let startup_wm_class = metadata.startup_wm_class.or_else(|| metadata.name.clone());
            let name = metadata.name.unwrap_or(display);
            let icon = metadata
                .icon
                .map(|icon| {
                    // A relative icon path is relative to the image.
                    if Path::new(&icon).is_absolute() {
                        PathBuf::from(icon)
                    } else {
                        path.with_file_name(icon)
                    }
                })
                .map(Icon::Path)
                .unwrap_or(Icon::None);
            self.push(AppEntry {
                id,
                name,
                comment: metadata.comment.unwrap_or_else(|| "AppImage".to_string()),
                icon,
                startup_wm_class,
                exec: vec![
                    path.to_string_lossy().into_owned(),
                    "--appimage-extract-and-run".to_string(),
                ],
                source: AppSource::AppImage { path: path.clone() },
                categories: metadata.categories,
                mime_types: metadata.mime_types,
                terminal: false,
            });
        }
    }

    fn push(&mut self, entry: AppEntry) {
        self.entries.push(entry);
    }

    fn rebuild_mime_index(&mut self) {
        self.by_mime.clear();
        for (index, entry) in self.entries.iter().enumerate() {
            for mime in &entry.mime_types {
                self.by_mime.entry(mime.clone()).or_default().push(index);
            }
        }
    }

    pub fn entries(&self) -> &[AppEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&AppEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Case-insensitive substring search over the name, id and categories.
    pub fn search(&self, query: &str) -> Vec<&AppEntry> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return self.entries.iter().collect();
        }
        self.entries
            .iter()
            .filter(|entry| {
                entry.name.to_lowercase().contains(&query)
                    || entry.id.to_lowercase().contains(&query)
                    || entry
                        .categories
                        .iter()
                        .any(|category| category.to_lowercase().contains(&query))
            })
            .collect()
    }

    /// Entries that claim `mime`, most recently installed first is not
    /// meaningful here; the order is the registry order.
    pub fn for_mime(&self, mime: &str) -> Vec<&AppEntry> {
        self.by_mime
            .get(mime)
            .map(|indices| {
                indices
                    .iter()
                    .filter_map(|index| self.entries.get(*index))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Resolve a drawable icon for an entry.
    pub fn icon_path(&self, entry: &AppEntry) -> Option<PathBuf> {
        match &entry.icon {
            Icon::Path(path) => path.is_file().then(|| path.clone()),
            Icon::Named(name) => find_icon(name, &self.data_dirs),
            Icon::None => None,
        }
    }

    /// Resolve the app's export before theme aliases, including sessions that
    /// did not add Flatpak's directories to XDG_DATA_DIRS.
    pub fn app_icon_path(&self, entry: &AppEntry, size: i32) -> Option<PathBuf> {
        let names: Vec<&str> = match (&entry.icon, &entry.source) {
            (Icon::Path(path), _) => return path.is_file().then(|| path.clone()),
            (Icon::Named(name), AppSource::Flatpak { app_id }) => vec![name, app_id],
            (Icon::Named(name), _) => vec![name],
            (Icon::None, AppSource::Flatpak { app_id }) => vec![app_id],
            (Icon::None, _) => return None,
        };
        let mut directories = Vec::new();
        if matches!(entry.source, AppSource::Flatpak { .. }) {
            if let Some(base) = user_data_dir() {
                directories.push(base.join("flatpak/exports/share"));
            }
            directories.push(PathBuf::from("/var/lib/flatpak/exports/share"));
        }
        directories.extend(self.data_dirs.iter().cloned());
        directories.iter().find_map(|dir| {
            names.iter().find_map(|name| {
                icon_for_size(name, std::slice::from_ref(dir), size)
                    .filter(|path| {
                        path.extension()
                            .is_some_and(|ext| matches!(ext.to_str(), Some("png" | "svg")))
                    })
                    .or_else(|| {
                        let path = dir.join("pixmaps").join(format!("{name}.png"));
                        path.is_file().then_some(path)
                    })
            })
        })
    }

    /// The application the user has explicitly chosen for `mime`, or `None`.
    ///
    /// Unlike [`Registry::default_app`] this never falls back to "the first
    /// entry that claims the type": callers that need a decision from the user
    /// (the file manager's Open With dialog) must be able to tell "configured"
    /// from "merely plausible".
    pub fn configured_default_app(&self, mime: &str) -> Option<&AppEntry> {
        // `mimeapps.list` stores desktop-file names (`org.gnome.Editor.desktop`)
        // while `AppEntry::id` is the stem. Walk every configured file and
        // semicolon-separated fallback id in spec order so an uninstalled user
        // preference does not shadow the image's system defaults.
        for id in configured_defaults(mime) {
            let Some(entry) = self
                .get(&id)
                .or_else(|| self.get(id.strip_suffix(".desktop").unwrap_or(&id)))
            else {
                continue;
            };
            if entry.mime_types.iter().any(|claimed| claimed == mime) {
                return Some(entry);
            }
        }
        None
    }

    /// The application that should open `mime`, following
    /// `mimeapps.list` `[Default Applications]` before the registry order.
    pub fn default_app(&self, mime: &str) -> Option<&AppEntry> {
        if let Some(entry) = self.configured_default_app(mime) {
            return Some(entry);
        }
        self.for_mime(mime).first().copied()
    }

    /// The MIME type of a file, from the `shared-mime-info` magic database
    /// when the system has it and the extension as a fallback.
    ///
    /// `aurora-open` and the file manager both need this before they can pick
    /// an application, and guessing from the extension alone gets `.png`,
    /// `.desktop`, `.tar.gz` and extensionless binaries wrong.
    pub fn mime_of(path: &Path) -> String {
        // `xdg-mime query filetype` is the reference implementation and reads
        // the real magic bytes; it is optional because a minimal image may not
        // ship it.
        if let Ok(output) = std::process::Command::new("xdg-mime")
            .args(["query", "filetype"])
            .arg(path)
            .output()
            && output.status.success()
        {
            let raw = String::from_utf8_lossy(&output.stdout);
            if let Some(resolved) = refine_detected_mime(path, &raw) {
                return resolved;
            }
        }
        mime_from_extension(path)
    }

    /// Every application that can open `mime`, for the Open With dialog.
    /// Includes entries that claim the type but are not the default.
    pub fn open_with_candidates(&self, mime: &str) -> Vec<&AppEntry> {
        self.for_mime(mime)
    }

    /// Remember `app_id` as the default for `mime` and return the path that
    /// was written. The write goes to `$XDG_CONFIG_HOME/mimeapps.list`,
    /// preserving every other section and association.
    pub fn set_default(mime: &str, app_id: &str) -> std::io::Result<PathBuf> {
        // MIME keys can originate in a portal request. Neither field may
        // introduce a second association, section or desktop ID.
        let valid_part = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
        };
        if !mime
            .split_once('/')
            .is_some_and(|(kind, sub)| valid_part(kind) && valid_part(sub))
            || app_id.is_empty()
            || app_id.contains([';', '/', '\\'])
            || app_id.chars().any(char::is_control)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid MIME association",
            ));
        }
        let path = user_mimeapps_path().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no XDG_CONFIG_HOME or HOME to write mimeapps.list",
            )
        })?;
        let existing = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        // The spec's value is the desktop file's name, including `.desktop`;
        // a bare stem would be invisible to every other desktop and to
        // `xdg-mime`.
        let updated = rewritten_mimeapps(&existing, mime, &desktop_file_id(app_id));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Write through a temporary file so a crash cannot truncate the user's
        // associations.
        let temporary = path.with_extension("list.tmp");
        fs::write(&temporary, updated)?;
        fs::rename(&temporary, &path)?;
        Ok(path)
    }
}

/// The `mimeapps.list` form of an application id: a desktop file name.
fn desktop_file_id(id: &str) -> String {
    if id.ends_with(".desktop") {
        id.to_string()
    } else {
        format!("{id}.desktop")
    }
}

/// Where the user's `mimeapps.list` lives.
pub fn user_mimeapps_path() -> Option<PathBuf> {
    if let Some(path) = env::var_os("AURORA_MIMEAPPS") {
        return Some(PathBuf::from(path));
    }
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|base| base.join("mimeapps.list"))
}

/// Replace (or insert) one `[Default Applications]` key, leaving the rest of
/// the file byte-for-byte intact.
fn rewritten_mimeapps(text: &str, mime: &str, app_id: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let section = lines
        .iter()
        .position(|line| line.trim() == "[Default Applications]");
    match section {
        Some(start) => {
            // Find the end of that section.
            let end = lines
                .iter()
                .skip(start + 1)
                .position(|line| line.trim_start().starts_with('['))
                .map(|offset| start + 1 + offset)
                .unwrap_or(lines.len());
            let existing = lines[start + 1..end].iter().position(|line| {
                line.split_once('=')
                    .is_some_and(|(key, _)| key.trim() == mime)
            });
            let replacement = format!("{mime}={app_id};");
            match existing {
                Some(offset) => lines[start + 1 + offset] = replacement,
                None => lines.insert(start + 1, replacement),
            }
        }
        None => {
            if !lines.is_empty() && !lines.last().is_some_and(String::is_empty) {
                lines.push(String::new());
            }
            lines.push("[Default Applications]".to_string());
            lines.push(format!("{mime}={app_id};"));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Extension-based MIME guess, used when `xdg-mime` is unavailable.
pub fn mime_from_extension(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_lowercase();
    // Compound archives first: `a.tar.gz` must not be `application/gzip`.
    for (suffix, mime) in [
        (".tar.gz", "application/x-compressed-tar"),
        (".tar.xz", "application/x-xz-compressed-tar"),
        (".tar.zst", "application/zstd-compressed-tar"),
        (".tar.bz2", "application/x-bzip-compressed-tar"),
    ] {
        if name.ends_with(suffix) {
            return mime.to_string();
        }
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    let mime = match extension {
        "txt" | "log" | "md" | "conf" | "cfg" | "ini" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "pdf" => "application/pdf",
        "rtf" => "application/rtf",
        "doc" | "dot" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" | "xlt" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" | "pps" | "pot" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/x-wav",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "xz" => "application/x-xz",
        "zst" => "application/zstd",
        "bz2" => "application/x-bzip",
        "tar" => "application/x-tar",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "rs" => "text/rust",
        "py" => "text/x-python",
        "c" => "text/x-csrc",
        "h" => "text/x-chdr",
        "cpp" | "cc" | "cxx" => "text/x-c++src",
        "hpp" | "hh" | "hxx" => "text/x-c++hdr",
        "java" => "text/x-java",
        "sh" => "application/x-shellscript",
        "desktop" => "application/x-desktop",
        "appimage" => "application/vnd.appimage",
        "deb" => "application/vnd.debian.binary-package",
        "rpm" => "application/x-rpm",
        "flatpakref" => "application/vnd.flatpak.ref",
        "flatpak" => "application/vnd.flatpak",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    };
    mime.to_string()
}

/// The XDG data directories, in precedence order. Public because the shell
/// resolves its own icons (Dock status icons at exact sizes) with the same
/// list the registry used.
pub fn data_dirs() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Some(base) = user_data_dir() {
        directories.push(base);
    }
    let dirs = env::var_os("XDG_DATA_DIRS")
        .map(|dirs| dirs.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for base in dirs.split(':') {
        if !base.is_empty() {
            directories.push(PathBuf::from(base));
        }
    }
    directories
}

fn user_data_dir() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
}

/// Refine a MIME type returned by `xdg-mime query filetype`.
///
/// Empty files have no magic bytes, so `shared-mime-info` reports
/// `application/x-zerosize` (and `file --mime-type` reports `inode/x-empty`).
/// Legacy encodings like GBK or UTF-16LE with NUL bytes can also be reported as
/// `application/octet-stream`. In those generic cases, prefer a specific
/// extension-derived type (e.g. `3.txt` -> `text/plain`) while leaving unknown
/// extensions untouched so unhandled files still surface the Open With flow.
fn refine_detected_mime(path: &Path, raw: &str) -> Option<String> {
    let mime = raw.split(';').next().unwrap_or("").trim();
    if mime.is_empty() || !mime.contains('/') {
        return None;
    }
    if matches!(
        mime,
        "application/x-zerosize" | "inode/x-empty" | "application/octet-stream"
    ) {
        let by_ext = mime_from_extension(path);
        if by_ext != "application/octet-stream" {
            return Some(by_ext);
        }
    }
    Some(mime.to_string())
}

/// `[Default Applications]` from the user's `mimeapps.list`, then the system
/// one. `AURORA_MIMEAPPS` points at a fixture in tests.
pub fn configured_default(mime: &str) -> Option<String> {
    configured_defaults(mime).into_iter().next()
}

fn configured_defaults(mime: &str) -> Vec<String> {
    let mut files = Vec::new();
    if let Some(path) = env::var_os("AURORA_MIMEAPPS") {
        files.push(PathBuf::from(path));
    } else {
        if let Some(config) = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        {
            files.push(config.join("mimeapps.list"));
        }
        files.push(PathBuf::from("/etc/xdg/aurora-mimeapps.list"));
        files.push(PathBuf::from("/usr/share/applications/mimeapps.list"));
        files.push(PathBuf::from("/usr/local/share/applications/mimeapps.list"));
    }
    let mut ids = Vec::new();
    for file in files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        ids.extend(defaults_from_mimeapps(&text, mime));
    }
    ids
}

/// Pick the default id for `mime` out of a `mimeapps.list` body.
pub fn default_from_mimeapps(text: &str, mime: &str) -> Option<String> {
    defaults_from_mimeapps(text, mime).into_iter().next()
}

fn defaults_from_mimeapps(text: &str, mime: &str) -> Vec<String> {
    let mut in_defaults = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_defaults = line == "[Default Applications]";
            continue;
        }
        if !in_defaults {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != mime {
            continue;
        }
        // `id1;id2;` — try each entry in order per the mimeapps spec.
        return value
            .split(';')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect();
    }
    Vec::new()
}

enum Parsed {
    // Boxed: the entry is much larger than the other two variants, and this
    // value never survives the scan loop.
    Show(Box<AppEntry>),
    Hidden,
    Skip,
}

fn parse_desktop_entry(text: &str, id: &str, path: &Path) -> Parsed {
    parse_desktop_entry_with_visibility(text, id, path, false)
}

fn parse_desktop_entry_with_visibility(
    text: &str,
    id: &str,
    path: &Path,
    autostart: bool,
) -> Parsed {
    let mut in_entry = false;
    let mut entry = RawEntry::default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let key = key.trim();
        // `Name[zh_CN]` etc.: keep the plain key, look localized variants up
        // afterwards.
        let (base, locale) = match key.split_once('[') {
            Some((base, rest)) => (base, rest.trim_end_matches(']')),
            None => (key, ""),
        };
        match base {
            "Name" => entry.name.push((locale.to_string(), value.to_string())),
            "Comment" => entry.comment.push((locale.to_string(), value.to_string())),
            "Exec" => entry.exec = Some(value.to_string()),
            "Icon" => entry.icon = Some(value.to_string()),
            "StartupWMClass" if !value.is_empty() => {
                entry.startup_wm_class = Some(value.to_string());
            }
            "Type" => entry.kind = Some(value.to_string()),
            "Terminal" => entry.terminal = value == "true",
            "NoDisplay" => entry.no_display = value == "true",
            "Hidden" => entry.hidden = value == "true",
            "X-GNOME-Autostart-enabled" if autostart && value == "false" => {
                entry.disabled_autostart = true;
            }
            "TryExec" => entry.try_exec = Some(value.to_string()),
            "Categories" => entry.categories = split_list(value),
            "MimeType" => entry.mime_types = split_list(value),
            "OnlyShowIn" => entry.only_show_in = split_list(value),
            "NotShowIn" => entry.not_show_in = split_list(value),
            "X-Flatpak" => entry.flatpak = Some(value.to_string()),
            _ => {}
        }
    }
    if entry.hidden || entry.disabled_autostart {
        return Parsed::Hidden;
    }
    if entry.kind.as_deref() != Some("Application") || (!autostart && entry.no_display) {
        return Parsed::Skip;
    }
    if !shows_in_current_desktop(&entry) {
        return Parsed::Skip;
    }
    let Some(exec) = entry.exec.as_deref() else {
        return Parsed::Skip;
    };
    let exec = split_exec(exec);
    if exec.is_empty() {
        return Parsed::Skip;
    }
    // `TryExec` names a program that must exist; without it the entry is a
    // leftover from a removed package.
    if let Some(try_exec) = entry.try_exec.as_deref()
        && !program_exists(try_exec, if autostart { &[] } else { &exec })
    {
        return Parsed::Skip;
    }
    let Some(name) = localized(&entry.name) else {
        return Parsed::Skip;
    };
    let comment = localized(&entry.comment).unwrap_or_default();
    let icon = match entry.icon.as_deref() {
        Some("") => Icon::None,
        Some(value) if value.starts_with('/') => Icon::Path(PathBuf::from(value)),
        Some(value) => Icon::Named(value.to_string()),
        None => Icon::None,
    };
    let flatpak = entry
        .flatpak
        .filter(|app_id| valid_id(app_id))
        .or_else(|| flatpak_app_id(&exec));
    let source = match flatpak {
        Some(app_id) => AppSource::Flatpak { app_id },
        None => AppSource::System {
            desktop_file: path.to_path_buf(),
        },
    };
    Parsed::Show(Box::new(AppEntry {
        id: id.to_string(),
        name,
        comment,
        icon,
        startup_wm_class: entry.startup_wm_class,
        exec,
        source,
        categories: entry.categories,
        mime_types: entry.mime_types,
        terminal: entry.terminal,
    }))
}

#[derive(Default)]
struct RawEntry {
    /// `(locale, value)` pairs; `""` is the unlocalized value.
    name: Vec<(String, String)>,
    comment: Vec<(String, String)>,
    exec: Option<String>,
    icon: Option<String>,
    startup_wm_class: Option<String>,
    kind: Option<String>,
    terminal: bool,
    no_display: bool,
    hidden: bool,
    disabled_autostart: bool,
    try_exec: Option<String>,
    categories: Vec<String>,
    mime_types: Vec<String>,
    only_show_in: Vec<String>,
    not_show_in: Vec<String>,
    flatpak: Option<String>,
}

/// Pick the best localized value: the exact locale, then its language, then
/// the unlocalized string.
fn localized(values: &[(String, String)]) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    let locale = env::var("LC_MESSAGES")
        .or_else(|_| env::var("LANG"))
        .unwrap_or_default();
    // `zh_CN.UTF-8@euro` -> `zh_CN`, `zh`
    let base = locale.split(['.', '@']).next().unwrap_or("");
    let language = base.split('_').next().unwrap_or("");
    let mut best: Option<(u8, &str)> = None;
    for (key, value) in values {
        let rank = if key == base && !key.is_empty() {
            3
        } else if key == language && !key.is_empty() {
            2
        } else if key.is_empty() {
            1
        } else {
            0
        };
        // A specific locale beats a less specific one; equal ranks keep the
        // first (unlocalized values are listed first by convention).
        if best.is_none_or(|(current, _)| rank > current) {
            best = Some((rank, value));
        }
    }
    best.map(|(_, value)| value.to_string())
}

/// `OnlyShowIn`/`NotShowIn` against `XDG_CURRENT_DESKTOP` (colon-separated).
fn shows_in_current_desktop(entry: &RawEntry) -> bool {
    let desktops = env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "Aurora".to_string());
    let current: Vec<&str> = desktops
        .split(':')
        .filter(|part| !part.is_empty())
        .collect();
    if !entry.only_show_in.is_empty()
        && !entry
            .only_show_in
            .iter()
            .any(|wanted| current.iter().any(|have| have == wanted))
    {
        return false;
    }
    if entry
        .not_show_in
        .iter()
        .any(|excluded| current.iter().any(|have| have == excluded))
    {
        return false;
    }
    true
}

fn program_exists(program: &str, exec: &[String]) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    let path = env::var_os("PATH").unwrap_or_default();
    path.to_string_lossy()
        .split(':')
        .filter(|dir| !dir.is_empty())
        .any(|dir| Path::new(dir).join(program).is_file())
        || exec.first().is_some_and(|first| Path::new(first).is_file())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_".contains(character))
}

/// `a;b;c;` -> `["a", "b", "c"]`.
pub fn split_list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// Split an `Exec=` line into argv, dropping the field codes (`%f`, `%U`, ...).
///
/// A `%f`/`%F`/`%u`/`%U` placeholder is *not* replaced here: the caller that
/// launches with a file appends it explicitly, and a launch without a file must
/// not pass a literal `%f` to the program.
pub fn split_exec(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut characters = input.chars().peekable();
    while let Some(character) = characters.next() {
        if let Some(active) = quote {
            if character == active {
                quote = None;
            } else if character == '\\' {
                if let Some(next) = characters.next() {
                    current.push(next);
                }
            } else {
                current.push(character);
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '\\' => {
                if let Some(next) = characters.next() {
                    current.push(next);
                }
            }
            character if character.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            character => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
        .into_iter()
        .filter(|token| !is_field_code(token))
        .collect()
}

/// `%f`, `%F`, `%u`, `%U`, `%i`, `%c`, `%k`, `%d`, `%D`, `%n`, `%N`, `%v`,
/// `%m` and the escaped `%%`.
fn is_field_code(token: &str) -> bool {
    let mut characters = token.chars();
    matches!(characters.next(), Some('%'))
        && matches!(
            characters.next(),
            Some('f' | 'F' | 'u' | 'U' | 'i' | 'c' | 'k' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm')
        )
        && characters.next().is_none()
}

fn flatpak_app_id(exec: &[String]) -> Option<String> {
    let program = Path::new(exec.first()?).file_name()?.to_str()?;
    if program != "flatpak" {
        return None;
    }
    let run = exec.iter().position(|argument| argument == "run")?;
    exec[run + 1..]
        .iter()
        .find(|argument| !argument.starts_with('-') && argument.contains('.'))
        .filter(|argument| valid_id(argument))
        .cloned()
}

/// Metadata the AppImage installer extracts from a payload and stores beside
/// the image. Everything is optional: an AppImage that carries no desktop file
/// still installs, it just keeps its filename.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppImageManifest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// File name of the extracted icon, relative to the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_wm_class: Option<String>,
    /// Absent in manifests written before the installer read AppRun options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_run_no_sandbox: Option<bool>,
    /// Older installations need a structural probe at launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_system_wrapper: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mime_types: Vec<String>,
    /// File stem of the payload's `.desktop` entry (e.g. `org.kde.kdenlive`),
    /// used to scope per-app D-Bus ownership without widening `org.kde.*`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_id: Option<String>,
    /// `Version=` from the payload's desktop file, for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Where an AppImage's manifest lives: `<stem>.json` next to the image.
pub fn appimage_manifest_path(image: &Path) -> PathBuf {
    image.with_extension("json")
}

/// Read `<stem>.json` beside `image`, if it exists and parses.
pub fn read_appimage_manifest(image: &Path) -> Option<AppImageManifest> {
    let text = fs::read_to_string(appimage_manifest_path(image)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write the manifest atomically.
pub fn write_appimage_manifest(image: &Path, manifest: &AppImageManifest) -> std::io::Result<()> {
    let path = appimage_manifest_path(image);
    let text = serde_json::to_string_pretty(manifest)
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, format!("{text}\n"))?;
    fs::rename(&temporary, &path)
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn strip_appimage_suffix(name: &str) -> &str {
    for suffix in [".AppImage", ".appimage", ".AppImage.AppImage"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            return stripped;
        }
    }
    name
}

/// Stable registry ID derived from an installed AppImage file stem.
pub fn appimage_id(name: &str) -> String {
    let mut id = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
            id.push(character.to_ascii_lowercase());
        } else if character == '.' {
            id.push('.');
        } else if character.is_whitespace() && !id.ends_with('-') {
            id.push('-');
        }
    }
    if id.is_empty() {
        "appimage".to_string()
    } else {
        id
    }
}

/// One row of the default-applications page: a file type people recognise, the
/// MIME type behind it, and which application currently opens it.
///
/// The list is curated rather than derived from the registry. Every installed
/// application claims dozens of MIME types (`image/png`, `image/x-png`,
/// `image/vnd.microsoft.icon`, …); listing all of them would be an unusable
/// wall of `image/*` variants. These are the types where "which app opens
/// this?" is a question someone actually asks.
pub const DEFAULT_TYPES: [(&str, &str); 14] = [
    ("Web pages", "text/html"),
    ("Plain text", "text/plain"),
    ("PDF", "application/pdf"),
    ("Images", "image/png"),
    ("Photos (JPEG)", "image/jpeg"),
    ("Audio", "audio/mpeg"),
    ("Video", "video/mp4"),
    ("Archives", "application/zip"),
    ("JSON", "application/json"),
    ("Fonts", "font/ttf"),
    ("Folders", "inode/directory"),
    ("Scripts", "application/x-shellscript"),
    ("Torrents", "application/x-bittorrent"),
    ("Unknown files", "application/octet-stream"),
];

/// The page row that covers `mime`, if the page offers a setting for it.
///
/// MIME catalogues give the same thing several names (`image/png` and
/// `image/x-png`, `image/jpeg` and `image/pjpeg`); a caller that has a file
/// should get the row that covers it rather than being told there is none.
pub fn default_type_for_mime(mime: &str) -> Option<(&'static str, &'static str)> {
    let canonical = match mime {
        "application/xhtml+xml" => "text/html",
        "image/x-png" => "image/png",
        "image/jpg" | "image/pjpeg" => "image/jpeg",
        "audio/mp3" => "audio/mpeg",
        "video/x-m4v" => "video/mp4",
        "application/x-zip-compressed" => "application/zip",
        "application/x-font-ttf" => "font/ttf",
        "text/x-shellscript" => "application/x-shellscript",
        other => other,
    };
    DEFAULT_TYPES
        .iter()
        .find(|(_, candidate)| *candidate == canonical)
        .map(|(label, mime)| (*label, *mime))
}

/// A row as the page renders it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultRow {
    pub label: &'static str,
    pub mime: &'static str,
    /// The configured default's display name, if one is set.
    pub current: Option<String>,
    /// Every application that claims the type, in registry order.
    pub candidates: Vec<String>,
}

impl DefaultRow {
    /// What the row says when nothing is configured: the first candidate is
    /// still what would open the file, so say so rather than "None".
    pub fn description(&self) -> String {
        use aurora_i18n::common::{self, Key};
        match &self.current {
            Some(name) => name.clone(),
            None if self.candidates.is_empty() => common::t(Key::DefaultAppNone),
            None => common::default_app_first_match(&self.candidates[0]),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.current.is_some()
    }
}

/// One of the four default-application categories delivered in
/// `aurora-studio/settings.html:356-365`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultCategory {
    pub id: &'static str,
    pub label: &'static str,
    pub primary_mime: &'static str,
    pub mimes: &'static [&'static str],
    pub hint: &'static str,
    pub fallback_icon: &'static str,
}

/// The four user-facing default-application categories from `settings.html`.
pub const DEFAULT_CATEGORIES: [DefaultCategory; 4] = [
    DefaultCategory {
        id: "markdown",
        label: "Markdown",
        primary_mime: "text/plain",
        mimes: &["text/markdown", "text/plain"],
        hint: ".md · text/markdown",
        fallback_icon: "editor",
    },
    DefaultCategory {
        id: "images",
        label: "Images",
        primary_mime: "image/png",
        mimes: &["image/png", "image/jpeg", "image/webp"],
        hint: ".png .jpg · image/*",
        fallback_icon: "photos",
    },
    DefaultCategory {
        id: "web",
        label: "Web pages",
        primary_mime: "text/html",
        mimes: &[
            "text/html",
            "x-scheme-handler/http",
            "x-scheme-handler/https",
        ],
        hint: "http/https",
        fallback_icon: "browser",
    },
    DefaultCategory {
        id: "mail",
        label: "Mail",
        primary_mime: "x-scheme-handler/mailto",
        mimes: &["x-scheme-handler/mailto"],
        hint: "mailto",
        fallback_icon: "mail",
    },
];

/// One candidate handler for a [`DefaultCategoryRow`], carrying its resolved
/// icon path (third-party brand icon first, falling back to Aurora's theme).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultCandidate {
    pub id: String,
    pub name: String,
    pub icon_path: Option<PathBuf>,
}

/// A rendered row for the 4-row Default Apps table (`settings.html:356-365`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultCategoryRow {
    pub category: &'static DefaultCategory,
    pub current_id: Option<String>,
    pub current_name: Option<String>,
    pub current_icon: Option<PathBuf>,
    pub fallback_icon_path: Option<PathBuf>,
    pub candidates: Vec<DefaultCandidate>,
}

impl DefaultCategoryRow {
    pub fn is_configured(&self) -> bool {
        self.current_name.is_some()
    }

    pub fn display_name(&self) -> String {
        use aurora_i18n::common::{self, Key};
        match &self.current_name {
            Some(name) => name.clone(),
            None if self.candidates.is_empty() => common::t(Key::DefaultAppNone),
            None => common::default_app_first_match(&self.candidates[0].name),
        }
    }

    pub fn display_icon(&self) -> Option<&Path> {
        self.current_icon
            .as_deref()
            .or_else(|| self.candidates.first().and_then(|c| c.icon_path.as_deref()))
            .or(self.fallback_icon_path.as_deref())
    }
}

/// Build the four design-aligned category rows from a registry.
pub fn default_category_rows(registry: &Registry) -> Vec<DefaultCategoryRow> {
    DEFAULT_CATEGORIES
        .iter()
        .map(|category| {
            let mut seen = Vec::<String>::new();
            let mut candidates = Vec::new();
            for &mime in category.mimes {
                for entry in registry.for_mime(mime) {
                    if !seen.iter().any(|id| id == &entry.id) {
                        seen.push(entry.id.clone());
                        candidates.push(DefaultCandidate {
                            id: entry.id.clone(),
                            name: entry.name.clone(),
                            icon_path: registry.app_icon_path(entry, 24),
                        });
                    }
                }
            }
            let current_entry = category
                .mimes
                .iter()
                .find_map(|mime| registry.configured_default_app(mime));
            let fallback_icon_path = icon_for_size(category.fallback_icon, &registry.data_dirs, 24);
            DefaultCategoryRow {
                category,
                current_id: current_entry.map(|entry| entry.id.clone()),
                current_name: current_entry.map(|entry| entry.name.clone()),
                current_icon: current_entry.and_then(|entry| registry.app_icon_path(entry, 24)),
                fallback_icon_path,
                candidates,
            }
        })
        .collect()
}

/// Set `app_id` as the default handler for every MIME type belonging to
/// `category` in `$XDG_CONFIG_HOME/mimeapps.list`.
pub fn set_default_category(category: &DefaultCategory, app_id: &str) -> std::io::Result<PathBuf> {
    let mut path = None;
    for &mime in category.mimes {
        path = Some(Registry::set_default(mime, app_id)?);
    }
    path.ok_or_else(|| std::io::Error::other("category has no MIME types"))
}

/// Remove user overrides for all [`DEFAULT_CATEGORIES`] MIME types from
/// `$XDG_CONFIG_HOME/mimeapps.list` so the image's system defaults apply again.
/// Preserves every other section and unrelated association byte-for-byte.
pub fn restore_default_categories() -> std::io::Result<PathBuf> {
    let path = user_mimeapps_path().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no XDG_CONFIG_HOME or HOME to write mimeapps.list",
        )
    })?;
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mimes: Vec<&str> = DEFAULT_CATEGORIES
        .iter()
        .flat_map(|category| category.mimes.iter().copied())
        .collect();
    let updated = removed_from_mimeapps(&existing, &mimes);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("list.tmp");
    fs::write(&temporary, updated)?;
    fs::rename(&temporary, &path)?;
    Ok(path)
}

fn removed_from_mimeapps(text: &str, mimes: &[&str]) -> String {
    let mut in_defaults = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_defaults = trimmed == "[Default Applications]";
            out.push(line.to_string());
            continue;
        }
        if in_defaults
            && let Some((key, _)) = line.split_once('=')
            && mimes.iter().any(|mime| *mime == key.trim())
        {
            continue;
        }
        out.push(line.to_string());
    }
    if out.is_empty() {
        return String::new();
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// Build the page's rows from a registry.
pub fn default_rows(registry: &Registry) -> Vec<DefaultRow> {
    DEFAULT_TYPES
        .iter()
        .map(|(label, mime)| {
            let current = registry
                .configured_default_app(mime)
                .map(|entry| entry.name.clone());
            let candidates = registry
                .for_mime(mime)
                .into_iter()
                .map(|entry| entry.name.clone())
                .collect();
            DefaultRow {
                label,
                mime,
                current,
                candidates,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn tempdir(tag: &str) -> PathBuf {
        let path = env::temp_dir().join(format!(
            "aurora-apps-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn isolated_mimeapps(test_name: &str) -> Option<PathBuf> {
        const FIXTURE_DIR: &str = "AURORA_APPS_TEST_MIMEAPPS_DIR";
        if let Some(root) = env::var_os(FIXTURE_DIR) {
            return Some(root.into());
        }

        // Set the override at process startup so parallel tests cannot see it.
        let root = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(env::current_exe().unwrap())
            .args(["--exact", test_name])
            .env(FIXTURE_DIR, root.path())
            .env("AURORA_MIMEAPPS", root.path().join("mimeapps.list"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{test_name} in isolated environment:\n{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        None
    }

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    #[test]
    fn exec_splitting_drops_field_codes_and_keeps_quotes() {
        assert_eq!(
            split_exec("firefox %u"),
            vec!["firefox".to_string()],
            "%u is a placeholder, not an argument"
        );
        assert_eq!(
            split_exec("env FOO=bar /usr/bin/app --flag %F"),
            vec![
                "env".to_string(),
                "FOO=bar".to_string(),
                "/usr/bin/app".to_string(),
                "--flag".to_string()
            ]
        );
        assert_eq!(
            split_exec(r#""/opt/My App/run" --name "hello world""#),
            vec![
                "/opt/My App/run".to_string(),
                "--name".to_string(),
                "hello world".to_string()
            ]
        );
        assert!(
            split_exec("%U").is_empty(),
            "a line of placeholders is empty"
        );
    }

    #[test]
    fn parsing_extracts_the_launcher_fields() {
        let dir = tempdir("parse");
        let path = dir.join("org.example.App.desktop");
        write(
            &path,
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Example\n\
             Comment=Does example things\n\
             Exec=/usr/bin/example %U\n\
             Icon=example\n\
             Categories=Utility;Development;\n\
             MimeType=text/plain;text/x-example;\n",
        );
        let text = fs::read_to_string(&path).unwrap();
        let Parsed::Show(entry) = parse_desktop_entry(&text, "org.example.App", &path) else {
            panic!("the entry should be shown");
        };
        assert_eq!(entry.name, "Example");
        assert_eq!(entry.comment, "Does example things");
        assert_eq!(entry.exec, vec!["/usr/bin/example".to_string()]);
        assert_eq!(entry.icon, Icon::Named("example".to_string()));
        assert_eq!(entry.categories, vec!["Utility", "Development"]);
        assert_eq!(entry.mime_types, vec!["text/plain", "text/x-example"]);
        assert_eq!(entry.program(), "example");
        assert!(matches!(entry.source, AppSource::System { .. }));
    }

    #[test]
    fn hidden_no_display_and_non_application_entries_are_not_shown() {
        let dir = tempdir("hidden");
        let cases = [
            (
                "hidden.desktop",
                "Type=Application\nHidden=true\nName=X\nExec=x\n",
                "hidden",
            ),
            (
                "nodisplay.desktop",
                "Type=Application\nNoDisplay=true\nName=X\nExec=x\n",
                "nodisplay",
            ),
            (
                "link.desktop",
                "Type=Link\nName=X\nURL=https://example.com\n",
                "link",
            ),
            ("noexec.desktop", "Type=Application\nName=X\n", "noexec"),
        ];
        for (name, body, tag) in cases {
            let path = dir.join(name);
            write(&path, &format!("[Desktop Entry]\n{body}"));
            let text = fs::read_to_string(&path).unwrap();
            match parse_desktop_entry(&text, tag, &path) {
                Parsed::Show(_) => panic!("{name} must not be shown"),
                Parsed::Hidden | Parsed::Skip => {}
            }
        }
    }

    #[test]
    fn a_flatpak_exec_line_is_recognised() {
        let dir = tempdir("flatpak");
        let path = dir.join("com.example.App.desktop");
        write(
            &path,
            "[Desktop Entry]\nType=Application\nName=Flat\nExec=/usr/bin/flatpak run --branch=stable com.example.App\n",
        );
        let text = fs::read_to_string(&path).unwrap();
        let Parsed::Show(entry) = parse_desktop_entry(&text, "com.example.App", &path) else {
            panic!("the entry should be shown");
        };
        assert_eq!(
            entry.source,
            AppSource::Flatpak {
                app_id: "com.example.App".to_string()
            }
        );
        assert_eq!(entry.program(), "com.example.App");
    }

    #[test]
    fn the_first_application_directory_wins_and_hidden_masks() {
        let root = tempdir("precedence");
        let system = root.join("system");
        let user = root.join("user");
        write(
            &system.join("dup.desktop"),
            "[Desktop Entry]\nType=Application\nName=System Copy\nExec=/usr/bin/dup\n",
        );
        write(
            &user.join("dup.desktop"),
            "[Desktop Entry]\nType=Application\nName=User Copy\nExec=/home/u/dup\n",
        );
        write(
            &user.join("removed.desktop"),
            "[Desktop Entry]\nHidden=true\n",
        );
        write(
            &system.join("removed.desktop"),
            "[Desktop Entry]\nType=Application\nName=Removed\nExec=/usr/bin/removed\n",
        );
        let registry = Registry::load_from(&[user, system], None);
        let entry = registry.get("dup").expect("the user copy wins");
        assert_eq!(entry.name, "User Copy");
        assert!(
            registry.get("removed").is_none(),
            "Hidden=true in the user directory removes the system entry"
        );
    }

    #[test]
    fn search_matches_name_id_and_category() {
        let root = tempdir("search");
        write(
            &root.join("apps/org.mozilla.firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox\nCategories=Network;WebBrowser;\n",
        );
        write(
            &root.join("apps/org.gnome.TextEditor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Text Editor\nExec=gnome-text-editor\nCategories=Utility;TextEditor;\n",
        );
        let registry = Registry::load_from(&[root.join("apps")], None);
        assert_eq!(registry.len(), 2);
        assert_eq!(registry.search("fire").len(), 1);
        assert_eq!(registry.search("TEXT EDITOR").len(), 1);
        assert_eq!(registry.search("browser").len(), 1, "category search");
        assert_eq!(
            registry.search("").len(),
            2,
            "an empty query lists everything"
        );
        assert_eq!(registry.search("nothing-matches").len(), 0);
    }

    #[test]
    fn mime_lookup_and_the_configured_default() {
        let Some(root) = isolated_mimeapps("tests::mime_lookup_and_the_configured_default") else {
            return;
        };
        write(
            &root.join("apps/org.example.Plain.desktop"),
            "[Desktop Entry]\nType=Application\nName=Plain\nExec=/usr/bin/plain\nMimeType=text/plain;\n",
        );
        write(
            &root.join("apps/org.example.Fancy.desktop"),
            "[Desktop Entry]\nType=Application\nName=Fancy\nExec=/usr/bin/fancy\nMimeType=text/plain;text/markdown;\n",
        );
        let mimeapps = root.join("mimeapps.list");
        write(
            &mimeapps,
            "[Default Applications]\ntext/plain=org.example.Plain.desktop;\n\n[Added Associations]\ntext/plain=org.example.Fancy.desktop;\n",
        );
        let registry = Registry::load_from(&[root.join("apps")], None);
        assert_eq!(registry.for_mime("text/plain").len(), 2);
        assert_eq!(
            registry
                .default_app("text/plain")
                .map(|entry| entry.id.as_str()),
            Some("org.example.Plain"),
            "mimeapps.list takes precedence over the first registry entry"
        );
        // Without a configured default the first registry entry is used.
        assert_eq!(
            registry
                .default_app("text/markdown")
                .map(|entry| entry.id.as_str()),
            Some("org.example.Fancy")
        );
        assert!(registry.default_app("image/png").is_none());
    }

    #[test]
    fn mimeapps_parsing_ignores_other_sections() {
        let text = "[Added Associations]\ntext/plain=bad.desktop;\n[Default Applications]\ntext/plain=good.desktop;other.desktop;\n";
        assert_eq!(
            default_from_mimeapps(text, "text/plain").as_deref(),
            Some("good.desktop")
        );
        assert_eq!(
            default_from_mimeapps("[Default Applications]\ntext/plain=\n", "text/plain"),
            None
        );
        assert_eq!(default_from_mimeapps("", "text/plain"), None);
    }

    #[test]
    fn appimages_are_discovered_from_the_install_directory() {
        let root = tempdir("appimage");
        let apps = root.join("apps");
        write(
            &apps.join("keep.desktop"),
            "[Desktop Entry]\nType=Application\nName=Keep\nExec=/usr/bin/keep\n",
        );
        let appimages = root.join("appimages");
        fs::create_dir_all(&appimages).unwrap();
        let image = appimages.join("Fancy Tool.AppImage");
        fs::write(&image, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
        // A non-executable file in the directory is not an application.
        fs::write(appimages.join("notes.txt"), b"hi").unwrap();
        let registry = Registry::load_from(&[apps], Some(&appimages));
        assert_eq!(registry.len(), 2);
        let entry = registry
            .get("fancy-tool")
            .expect("the AppImage is registered");
        assert_eq!(entry.name, "Fancy Tool");
        assert_eq!(
            entry.exec,
            vec![
                image.to_string_lossy().into_owned(),
                "--appimage-extract-and-run".to_string()
            ]
        );
        assert!(matches!(entry.source, AppSource::AppImage { .. }));
    }

    #[test]
    fn a_manifest_supplies_the_appimage_name_icon_and_mime_types() {
        let root = tempdir("appimage-manifest");
        let appimages = root.join("appimages");
        fs::create_dir_all(&appimages).unwrap();
        let image = appimages.join("tool-1.2.AppImage");
        fs::write(&image, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
        // The installer extracts an icon next to the image and records the
        // payload's own metadata.
        fs::write(appimages.join("tool-1.2.png"), b"icon").unwrap();
        let manifest = AppImageManifest {
            name: Some("Fancy Tool".to_string()),
            comment: Some("A fancy tool".to_string()),
            icon: Some("tool-1.2.png".to_string()),
            categories: vec!["Utility".to_string()],
            mime_types: vec!["text/plain".to_string()],
            version: Some("1.2".to_string()),
            ..Default::default()
        };
        write_appimage_manifest(&image, &manifest).unwrap();
        assert_eq!(
            appimage_manifest_path(&image),
            appimages.join("tool-1.2.json")
        );

        let registry = Registry::load_from(&[], Some(&appimages));
        assert_eq!(registry.len(), 1, "the manifest itself is not an app");
        let entry = registry
            .get("tool-1.2")
            .expect("registered from the image name");
        assert!(entry.matches_window_id("Fancy Tool"));
        assert_eq!(entry.name, "Fancy Tool", "the manifest name wins");
        assert_eq!(entry.comment, "A fancy tool");
        assert_eq!(
            entry.icon,
            Icon::Path(appimages.join("tool-1.2.png")),
            "a relative icon resolves beside the image"
        );
        assert_eq!(entry.categories, vec!["Utility"]);
        assert_eq!(entry.mime_types, vec!["text/plain"]);
        assert_eq!(registry.for_mime("text/plain").len(), 1);
    }

    #[test]
    fn a_corrupt_manifest_falls_back_to_the_filename() {
        let root = tempdir("appimage-bad-manifest");
        let appimages = root.join("appimages");
        fs::create_dir_all(&appimages).unwrap();
        let image = appimages.join("Broken App.AppImage");
        fs::write(&image, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(appimages.join("Broken App.json"), b"not json").unwrap();
        let registry = Registry::load_from(&[], Some(&appimages));
        let entry = registry.get("broken-app").expect("still registered");
        assert_eq!(entry.name, "Broken App");
        assert_eq!(entry.comment, "AppImage");
        assert_eq!(entry.icon, Icon::None);
    }

    #[test]
    fn localized_names_prefer_the_language_then_fall_back() {
        let values = vec![
            ("".to_string(), "Files".to_string()),
            ("zh_CN".to_string(), "文件".to_string()),
        ];
        // The test process' own locale decides; both answers are valid, but a
        // localized hit must never be the empty string.
        let chosen = localized(&values).unwrap();
        assert!(chosen == "Files" || chosen == "文件");
        assert_eq!(
            localized(&[("".to_string(), "Only".to_string())]).as_deref(),
            Some("Only")
        );
        assert_eq!(localized(&[]), None);
    }

    #[test]
    fn tile_colour_and_initial_are_stable() {
        let root = tempdir("tile");
        write(
            &root.join("apps/org.example.Zebra.desktop"),
            "[Desktop Entry]\nType=Application\nName=zebra\nExec=/usr/bin/zebra\n",
        );
        let registry = Registry::load_from(&[root.join("apps")], None);
        let entry = &registry.entries()[0];
        assert_eq!(entry.initial(), "Z");
        assert_eq!(entry.tile_index(), entry.tile_index());
        assert!(entry.tile_index() < 8);
    }

    #[test]
    fn icons_are_resolved_through_the_theme_directories() {
        let root = tempdir("icons");
        let png = root.join("share/icons/hicolor/128x128/apps/example.png");
        write(&png, "not really a png");
        let found = find_icon("example", &[root.join("share")]).expect("the icon is found");
        assert_eq!(found, png);
        assert!(find_icon("missing", &[root.join("share")]).is_none());
    }

    #[test]
    fn the_aurora_theme_wins_over_the_system_themes() {
        // P0 installs the design's icon theme at icons/Aurora. A first-party
        // icon must come from there even when hicolor also has a file with the
        // same legacy name, or the redesign would never show up.
        let root = tempdir("aurora-icons");
        let share = root.join("share");
        let legacy = share.join("icons/hicolor/48x48/apps/system-file-manager.png");
        write(&legacy, "hicolor copy");
        let design = share.join("icons/Aurora/48x48/apps/system-file-manager.png");
        write(&design, "aurora copy");

        let found = find_icon("system-file-manager", std::slice::from_ref(&share)).unwrap();
        assert_eq!(found, design, "the Aurora theme must be searched first");
    }

    #[test]
    fn status_icons_are_found_too() {
        // The system/UI icons (wifi, battery, ...) live in a `status`
        // subdirectory; the shell looks them up by plain name.
        let root = tempdir("status-icons");
        let share = root.join("share");
        let icontheme = share.join("icons/Aurora");
        let icon = icontheme.join("24x24/status/wifi.png");
        write(&icon, "png");
        let found = find_icon("wifi", std::slice::from_ref(&share)).expect("status icon found");
        assert_eq!(found, icon);
    }

    #[test]
    fn a_larger_size_beats_the_scalable_directory() {
        // The launcher draws 56 px icons: a 512 px PNG looks better than an
        // SVG the caller cannot decode. The order is a contract, not taste.
        let root = tempdir("icon-sizes");
        let share = root.join("share");
        let theme = share.join("icons/Aurora");
        let scalable = theme.join("scalable/apps/files.svg");
        write(&scalable, "svg");
        let large = theme.join("512x512/apps/files.png");
        write(&large, "png");
        let found = find_icon("files", std::slice::from_ref(&share)).unwrap();
        assert_eq!(found, large);
    }

    #[test]
    fn a_size_request_picks_the_nearest_raster_that_is_not_smaller() {
        // The Dock draws 38 px cells and the launcher 56 px tiles. Selecting
        // the 512 px master and shrinking it nearest-neighbour destroys thin
        // strokes, so the pick must be the next size up from the request.
        let root = tempdir("icon-for-size");
        let share = root.join("share");
        for size in [16, 24, 32, 48, 64, 128, 256, 512] {
            let path = share
                .join("icons/Aurora")
                .join(format!("{size}x{size}/apps/files.png"));
            write(&path, "png");
        }
        let dirs = std::slice::from_ref(&share);
        assert_eq!(
            icon_for_size("files", dirs, 38),
            Some(share.join("icons/Aurora/48x48/apps/files.png")),
            "38 px must come from the 48 px master, not the 512 px one"
        );
        assert_eq!(
            icon_for_size("files", dirs, 56),
            Some(share.join("icons/Aurora/64x64/apps/files.png")),
            "56 px must come from the 64 px master"
        );
        assert_eq!(
            icon_for_size("files", dirs, 16),
            Some(share.join("icons/Aurora/16x16/apps/files.png")),
            "an exact size wins outright"
        );
        assert_eq!(
            icon_for_size("files", dirs, 14),
            Some(share.join("icons/Aurora/16x16/apps/files.png")),
            "below the smallest size, the smallest is used"
        );
        assert_eq!(
            icon_for_size("files", dirs, 1024),
            Some(share.join("icons/Aurora/512x512/apps/files.png")),
            "above the largest size, the largest is used"
        );
    }

    #[test]
    fn a_size_request_falls_back_to_whatever_the_theme_has() {
        let root = tempdir("icon-for-size-fallback");
        let share = root.join("share");
        let scalable = share.join("icons/hicolor/scalable/apps/third.svg");
        write(&scalable, "svg");
        assert_eq!(
            icon_for_size("third", std::slice::from_ref(&share), 38),
            Some(scalable),
            "a PNG-less theme must still answer through the SVG fallback"
        );
        assert_eq!(
            icon_for_size("missing", std::slice::from_ref(&share), 38),
            None
        );
    }

    #[test]
    fn extensions_map_to_mime_types() {
        let cases = [
            ("notes.txt", "text/plain"),
            ("README.md", "text/plain"),
            ("photo.PNG", "image/png"),
            (
                "document.DOCX",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            ),
            (
                "sheet.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ),
            (
                "slides.pptx",
                "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            ),
            ("report.odt", "application/vnd.oasis.opendocument.text"),
            ("archive.tar.gz", "application/x-compressed-tar"),
            ("archive.tar", "application/x-tar"),
            ("song.flac", "audio/flac"),
            ("clip.mp4", "video/mp4"),
            ("tool.AppImage", "application/vnd.appimage"),
            ("tool.bin", "application/octet-stream"),
            ("app.desktop", "application/x-desktop"),
            ("no-extension", "application/octet-stream"),
        ];
        for (name, expected) in cases {
            assert_eq!(
                mime_from_extension(Path::new(name)),
                expected,
                "{name} should be {expected}"
            );
        }
    }

    #[test]
    fn writing_a_default_preserves_other_sections() {
        let original = "[Added Associations]\ntext/plain=old.desktop;\n\n[Default Applications]\nimage/png=viewer.desktop;\n";
        let updated = rewritten_mimeapps(original, "text/plain", "org.example.Editor");
        assert!(updated.contains("[Added Associations]\ntext/plain=old.desktop;"));
        assert!(updated.contains("image/png=viewer.desktop;"));
        assert!(updated.contains("text/plain=org.example.Editor;"));
        // Replacing an existing key keeps one line.
        let replaced = rewritten_mimeapps(&updated, "image/png", "org.example.Viewer");
        assert_eq!(replaced.matches("image/png=").count(), 1);
        assert!(replaced.contains("image/png=org.example.Viewer;"));
    }

    #[test]
    fn writing_a_default_creates_the_section_when_missing() {
        let updated = rewritten_mimeapps("", "text/plain", "org.example.Editor.desktop");
        assert_eq!(
            updated,
            "[Default Applications]\ntext/plain=org.example.Editor.desktop;\n"
        );
        let from_other =
            rewritten_mimeapps("[Added Associations]\na/b=x.desktop;\n", "c/d", "y.desktop");
        assert!(from_other.starts_with("[Added Associations]"));
        assert!(from_other.contains("[Default Applications]\nc/d=y.desktop;"));
    }

    #[test]
    fn the_configured_default_round_trips_through_the_file() {
        let Some(root) =
            isolated_mimeapps("tests::the_configured_default_round_trips_through_the_file")
        else {
            return;
        };
        let mimeapps = root.join("mimeapps.list");
        write(
            &root.join("apps/org.example.Editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Editor\nExec=/usr/bin/editor\nMimeType=text/plain;\n",
        );
        let registry = Registry::load_from(&[root.join("apps")], None);
        assert!(registry.default_app("text/plain").is_some());
        let path = Registry::set_default("text/plain", "org.example.Editor").unwrap();
        let before = fs::read(&path).unwrap();
        for (mime, id) in [
            ("text/plain\nimage/png", "org.example.Other"),
            ("text/plain", "other.desktop;forged"),
            ("text/plain=other", "org.example.Other"),
        ] {
            assert_eq!(
                Registry::set_default(mime, id).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            desktop_file_id("org.example.Editor.desktop"),
            "org.example.Editor.desktop"
        );
        assert_eq!(path, mimeapps);
        let text = fs::read_to_string(&mimeapps).unwrap();
        // The spec's form is the desktop file name, so other desktops and
        // `xdg-mime` can read what Aurora wrote.
        assert!(text.contains("text/plain=org.example.Editor.desktop;"));
        assert_eq!(
            default_from_mimeapps(&text, "text/plain").as_deref(),
            Some("org.example.Editor.desktop")
        );
        assert_eq!(
            registry
                .configured_default_app("text/plain")
                .map(|entry| entry.id.as_str()),
            Some("org.example.Editor"),
            "a spec-form default resolves to the entry"
        );
    }

    #[test]
    fn a_default_written_by_another_desktop_is_honoured() {
        let Some(root) =
            isolated_mimeapps("tests::a_default_written_by_another_desktop_is_honoured")
        else {
            return;
        };
        // GNOME and Xfce write the desktop file name; a registry whose ids are
        // stems must still find that entry.
        write(
            &root.join("apps/org.example.Viewer.desktop"),
            "[Desktop Entry]\nType=Application\nName=Viewer\nExec=/usr/bin/viewer\nMimeType=text/plain;\n",
        );
        write(
            &root.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=org.example.Viewer.desktop;\n",
        );
        let registry = Registry::load_from(&[root.join("apps")], None);
        assert_eq!(
            registry
                .configured_default_app("text/plain")
                .map(|entry| entry.id.as_str()),
            Some("org.example.Viewer")
        );
    }

    #[test]
    fn open_with_lists_every_claiming_app() {
        let root = tempdir("open-with");
        write(
            &root.join("apps/one.desktop"),
            "[Desktop Entry]\nType=Application\nName=One\nExec=/usr/bin/one\nMimeType=text/plain;\n",
        );
        write(
            &root.join("apps/two.desktop"),
            "[Desktop Entry]\nType=Application\nName=Two\nExec=/usr/bin/two\nMimeType=text/plain;image/png;\n",
        );
        let registry = Registry::load_from(&[root.join("apps")], None);
        let candidates = registry.open_with_candidates("text/plain");
        assert_eq!(candidates.len(), 2);
        assert_eq!(registry.open_with_candidates("image/png").len(), 1);
        assert!(registry.open_with_candidates("audio/mpeg").is_empty());
    }

    #[test]
    fn a_claiming_entry_is_not_a_configured_default() {
        let Some(root) = isolated_mimeapps("tests::a_claiming_entry_is_not_a_configured_default")
        else {
            return;
        };
        // The file manager must be able to tell "the user chose this" from
        // "this app merely claims the type", otherwise its Open With dialog is
        // unreachable.
        write(
            &root.join("apps/only.desktop"),
            "[Desktop Entry]\nType=Application\nName=Only\nExec=/usr/bin/only\nMimeType=text/plain;\n",
        );
        let registry = Registry::load_from(&[root.join("apps")], None);
        assert!(registry.default_app("text/plain").is_some(), "fallback");
        assert!(
            registry.configured_default_app("text/plain").is_none(),
            "nothing was configured yet"
        );
    }

    #[test]
    fn mime_aliases_resolve_to_the_page_row() {
        // The same type under catalogue aliases must land on one row, or the
        // page would offer two settings for the same thing.
        assert_eq!(
            default_type_for_mime("image/x-png"),
            Some(("Images", "image/png"))
        );
        assert_eq!(
            default_type_for_mime("image/pjpeg"),
            Some(("Photos (JPEG)", "image/jpeg"))
        );
        assert_eq!(
            default_type_for_mime("application/xhtml+xml"),
            Some(("Web pages", "text/html"))
        );
        assert_eq!(
            default_type_for_mime("text/x-shellscript"),
            Some(("Scripts", "application/x-shellscript"))
        );
        // An exact hit works, and a type the page does not offer is None.
        assert_eq!(
            default_type_for_mime("application/pdf"),
            Some(("PDF", "application/pdf"))
        );
        assert_eq!(default_type_for_mime("inode/blockdevice"), None);
        assert_eq!(default_type_for_mime("application/x-nonsense"), None);
    }

    #[test]
    fn every_page_row_has_a_unique_mime_and_label() {
        let mut mimes = std::collections::HashSet::new();
        let mut labels = std::collections::HashSet::new();
        for (label, mime) in DEFAULT_TYPES {
            assert!(mimes.insert(mime), "duplicate mime {mime}");
            assert!(labels.insert(label), "duplicate label {label}");
            assert!(!label.is_empty());
            // A row whose type cannot be found again is dead weight.
            assert_eq!(
                default_type_for_mime(mime).map(|(_, found)| found),
                Some(mime),
                "{mime} does not resolve back to its own row"
            );
        }
    }

    #[test]
    fn a_row_says_what_would_actually_open_the_file() {
        let configured = DefaultRow {
            label: "Plain text",
            mime: "text/plain",
            current: Some("Editor".to_string()),
            candidates: vec!["Editor".to_string(), "Viewer".to_string()],
        };
        assert_eq!(configured.description(), "Editor");
        assert!(configured.is_configured());

        // Nothing configured: the first claimant still opens it, and saying
        // "None" would be a lie.
        let fallback = DefaultRow {
            label: "Plain text",
            mime: "text/plain",
            current: None,
            candidates: vec!["First".to_string(), "Second".to_string()],
        };
        assert_eq!(fallback.description(), "First（第一个匹配）");
        assert!(!fallback.is_configured());

        let nothing = DefaultRow {
            label: "Fonts",
            mime: "font/ttf",
            current: None,
            candidates: Vec::new(),
        };
        assert_eq!(nothing.description(), "没有应用");
    }

    #[test]
    fn the_page_rows_come_from_the_registry() {
        let Some(dir) = isolated_mimeapps("tests::the_page_rows_come_from_the_registry") else {
            return;
        };
        let apps = dir.join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        write_entry(
            &apps,
            "org.example.Editor",
            "Type=Application\nName=Editor\nExec=editor %f\nMimeType=text/plain;\n",
        );
        write_entry(
            &apps,
            "org.example.Viewer",
            "Type=Application\nName=Viewer\nExec=viewer %f\nMimeType=text/plain;\n",
        );
        let registry = Registry::load_from(&[apps], None);
        let rows = default_rows(&registry);
        assert_eq!(rows.len(), DEFAULT_TYPES.len());
        let text = rows
            .iter()
            .find(|row| row.mime == "text/plain")
            .expect("the plain-text row exists");
        assert_eq!(
            text.candidates,
            vec!["Editor".to_string(), "Viewer".to_string()]
        );
        assert!(text.current.is_none(), "nothing is configured yet");
        // A type nobody claims still gets a row, so the page is a stable list.
        let fonts = rows
            .iter()
            .find(|row| row.mime == "font/ttf")
            .expect("the font row exists");
        assert!(fonts.candidates.is_empty());
        assert_eq!(fonts.description(), "没有应用");
    }

    #[test]
    fn default_categories_set_and_restore_preserve_unrelated_entries() {
        let Some(dir) = isolated_mimeapps(
            "tests::default_categories_set_and_restore_preserve_unrelated_entries",
        ) else {
            return;
        };
        let apps = dir.join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        write_entry(
            &apps,
            "org.example.Editor",
            "Type=Application\nName=Editor\nExec=editor %f\nMimeType=text/plain;text/markdown;\n",
        );
        write_entry(
            &apps,
            "org.example.Viewer",
            "Type=Application\nName=Viewer\nExec=viewer %f\nMimeType=text/plain;text/markdown;\n",
        );
        let mimeapps = dir.join("mimeapps.list");
        std::fs::write(
            &mimeapps,
            "[Default Applications]\napplication/pdf=org.example.Pdf.desktop;\n\n[Added Associations]\ntext/plain=org.example.Editor.desktop;\n",
        )
        .unwrap();

        let registry = Registry::load_from(std::slice::from_ref(&apps), None);
        let rows = default_category_rows(&registry);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].category.id, "markdown");
        assert_eq!(rows[0].candidates.len(), 2);

        set_default_category(&DEFAULT_CATEGORIES[0], "org.example.Viewer").unwrap();
        let after_set = Registry::load_from(std::slice::from_ref(&apps), None);
        let rows_set = default_category_rows(&after_set);
        assert_eq!(rows_set[0].current_name.as_deref(), Some("Viewer"));
        assert_eq!(
            after_set
                .configured_default_app("text/markdown")
                .map(|e| e.id.as_str()),
            Some("org.example.Viewer")
        );
        assert_eq!(
            after_set
                .configured_default_app("text/plain")
                .map(|e| e.id.as_str()),
            Some("org.example.Viewer")
        );

        restore_default_categories().unwrap();
        let content = std::fs::read_to_string(&mimeapps).unwrap();
        assert!(
            !content.contains("text/markdown="),
            "markdown override should be removed: {content}"
        );
        assert!(
            content.contains("application/pdf=org.example.Pdf.desktop;"),
            "unrelated defaults must be preserved: {content}"
        );
        assert!(
            content.contains("[Added Associations]\ntext/plain=org.example.Editor.desktop;"),
            "other sections must be preserved: {content}"
        );
    }

    #[test]
    fn empty_txt_file_refines_zerosize_to_text_plain() {
        assert_eq!(
            refine_detected_mime(
                Path::new("/home/u/Desktop/3.txt"),
                "application/x-zerosize\n"
            ),
            Some("text/plain".to_string())
        );
        assert_eq!(
            refine_detected_mime(Path::new("/home/u/Desktop/3.txt"), "inode/x-empty"),
            Some("text/plain".to_string())
        );
        assert_eq!(
            refine_detected_mime(
                Path::new("/home/u/Desktop/gbk.txt"),
                "application/octet-stream"
            ),
            Some("text/plain".to_string())
        );
        assert_eq!(
            refine_detected_mime(
                Path::new("/home/u/Desktop/3.txt"),
                "text/plain; charset=utf-8"
            ),
            Some("text/plain".to_string())
        );
        // Unknown empty files must stay unhandled so the Open With dialog still opens.
        assert_eq!(
            refine_detected_mime(
                Path::new("/home/u/Desktop/B.aurora-unknown"),
                "application/x-zerosize"
            ),
            Some("application/x-zerosize".to_string())
        );
    }

    #[test]
    fn configured_default_app_falls_through_missing_entries() {
        let Some(dir) =
            isolated_mimeapps("tests::configured_default_app_falls_through_missing_entries")
        else {
            return;
        };
        let apps = dir.join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        write_entry(
            &apps,
            "aurora-editor",
            "Type=Application\nName=Text Editor\nExec=/usr/bin/aurora-editor %f\nMimeType=text/plain;\n",
        );
        let mimeapps = dir.join("mimeapps.list");
        std::fs::write(
            &mimeapps,
            "[Default Applications]\ntext/plain=missing.app.desktop;aurora-editor.desktop;\n",
        )
        .unwrap();
        let registry = Registry::load_from(&[apps], None);
        assert_eq!(
            registry
                .configured_default_app("text/plain")
                .map(|entry| entry.id.as_str()),
            Some("aurora-editor")
        );
    }

    /// Write one desktop entry, creating the directory.
    fn write_entry(directory: &std::path::Path, id: &str, body: &str) {
        std::fs::write(
            directory.join(format!("{id}.desktop")),
            format!("[Desktop Entry]\n{body}"),
        )
        .unwrap();
    }
}
