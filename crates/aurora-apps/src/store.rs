//! The application store: `store/index.json`, its cache, and the Flatpak
//! commands the window runs.
//!
//! Three deliberate choices:
//!
//! * the index is a plain JSON document fetched over HTTPS, so the catalogue
//!   changes without shipping a new image; the URL is configurable and the
//!   default is Flathub's popularity ranking. Explicit search queries go to
//!   Flathub's search API when that default is active;
//! * fetching shells out to `curl` rather than linking an HTTP stack. The
//!   image already has curl (the update path uses it), and the store fetches
//!   on a worker so browsing stays responsive. A `file://` index works the
//!   same way, which is what the tests use;
//! * the last successful index is cached, so an offline machine still shows a
//!   catalogue and says it is showing cached data instead of an empty window.
//!
//! Everything except the `curl`/`flatpak` calls is pure and unit tested:
//! parsing, validation, search, category grouping, cache age and the source
//! precedence.

use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

/// Where the catalogue comes from when nothing overrides it.
pub const DEFAULT_INDEX_URL: &str = "https://flathub.org/api/v2/collection/popular";
const FLATHUB_SEARCH_URL: &str = "https://flathub.org/api/v2/search";

/// The catalogue shipped in the image. It is the last fallback when the network
/// is unreachable and no successful fetch has been cached yet — the normal
/// state of a fresh install, since the default URL points at a repository a
/// public build may not be able to read.
pub const BUILTIN_INDEX_PATH: &str = "/usr/share/aurora/store/index.json";

/// The Flathub remote descriptor baked into the image, and the URL to fetch it
/// from when a development build does not carry the file.
pub const FLATHUB_REPO_FILE: &str = "/usr/share/aurora/flathub.flatpakrepo";
pub const FLATHUB_REPO_URL: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

/// A cached catalogue older than this is still shown, but flagged.
pub const CACHE_STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// Which Flatpak installation an app lives in.
///
/// The store installs into the user installation. System-wide installs go
/// through polkit and `flatpak-system-helper`; a desktop with no polkit agent
/// (Aurora has none) cannot complete that prompt, so `flatpak install
/// --system --noninteractive` fails with "operation not allowed for user".
/// User installs need no privileges and work under the session's
/// `NoNewPrivileges`. The default apps are still system-wide: they come from
/// the image's local repository at first boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    User,
    System,
}

impl Scope {
    pub fn flag(self) -> &'static str {
        match self {
            Scope::User => "--user",
            Scope::System => "--system",
        }
    }
}

/// An application Flatpak reports as installed, with its installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledApp {
    pub id: String,
    pub scope: Scope,
    pub reference: String,
    pub name: String,
    pub version: String,
    pub origin: String,
}

/// User-installed AppImages have no Flatpak ref. Preserve the exact file stem
/// because older installers kept case and spacing in the on-disk name.
pub fn appimage_stem(reference: &str) -> Option<&str> {
    let stem = reference.strip_prefix("appimage/")?;
    (!stem.is_empty()
        && stem != "."
        && stem != ".."
        && !stem.starts_with('-')
        && !stem.contains(['/', '\\', '\0']))
    .then_some(stem)
}

pub fn installed_appimages() -> Vec<InstalledApp> {
    let Some(directory) = super::appimage_dir() else {
        return Vec::new();
    };
    let registry = super::Registry::load_from(&[], Some(&directory));
    registry
        .entries()
        .iter()
        .filter_map(|entry| {
            let super::AppSource::AppImage { path } = &entry.source else {
                return None;
            };
            let stem = path.file_stem()?.to_str()?;
            Some(InstalledApp {
                id: entry.id.clone(),
                scope: Scope::User,
                reference: format!("appimage/{stem}"),
                name: entry.name.clone(),
                version: super::read_appimage_manifest(path)
                    .and_then(|manifest| manifest.version)
                    .unwrap_or_default(),
                origin: "AppImage".into(),
            })
        })
        .collect()
}

pub fn can_remove(app: &InstalledApp) -> bool {
    app.scope == Scope::User
        && (app_ref(&app.reference).is_some()
            || appimage_stem(&app.reference).is_some_and(|stem| super::appimage_id(stem) == app.id))
}

/// Normalizes the two forms Flatpak prints in its `ref` columns. Match the
/// whole ref when writing, since installations can share IDs across branches.
pub fn app_ref(value: &str) -> Option<String> {
    let value = value.strip_prefix("app/").unwrap_or(value);
    let mut parts = value.split('/');
    let (id, arch, branch) = (parts.next()?, parts.next()?, parts.next()?);
    let component = |part: &str| {
        !part.is_empty()
            && part.len() <= 255
            && part.as_bytes()[0].is_ascii_alphanumeric()
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    (parts.next().is_none() && super::flatpak::valid_id(id) && component(arch) && component(branch))
        .then(|| format!("app/{value}"))
}

/// Runtime updates must carry an explicit kind. Never let ApplyApp accept
/// a runtime or let a partial ref select an arbitrary branch.
pub fn runtime_ref(value: &str) -> Option<String> {
    let rest = value.strip_prefix("runtime/")?;
    if rest.starts_with("app/") {
        return None;
    }
    app_ref(rest).map(|_| value.to_owned())
}

/// Shared by the Store inventory and the caller-scoped updater. With both
/// kinds enabled, flatpak remote-ls emits app/ or runtime/ on every ref.
pub fn pending_refs(text: &str) -> std::collections::BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let reference = line.trim();
            runtime_ref(reference).or_else(|| app_ref(reference))
        })
        .collect()
}

pub fn parse_inventory(text: &str, scope: Scope) -> Vec<InstalledApp> {
    text.lines()
        .filter_map(|line| {
            let mut columns = line.trim_end_matches('\r').split('\t');
            let reference = app_ref(columns.next()?)?;
            let id = reference.split('/').nth(1)?.to_string();
            let name = columns
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(&id)
                .to_string();
            Some(InstalledApp {
                id,
                scope,
                reference,
                name,
                version: columns.next().unwrap_or_default().to_string(),
                origin: columns.next().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// Catalogue text for one locale.
///
/// Every field is optional so a publisher can translate only the name, or
/// reuse the base summary. An empty or whitespace-only value is treated as
/// absent and falls back like a missing entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalizedApp {
    pub name: Option<String>,
    pub summary: Option<String>,
    pub description: Option<String>,
}

/// One app in the catalogue.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreApp {
    /// Flatpak application id (`org.gnome.Loupe`). This is what
    /// `flatpak install` takes, so it is the app's identity everywhere.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub categories: Vec<String>,
    /// Remote to install from; `flathub` when absent.
    #[serde(default)]
    pub remote: Option<String>,
    #[serde(default)]
    pub developer: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    /// Download size in bytes, when the publisher knows it.
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    /// Icon name or URL, shown as a letter tile when absent.
    #[serde(default)]
    pub icon: Option<String>,
    /// Optional publisher-supplied screenshots, in display order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<String>,
    /// Per-locale overrides keyed by BCP-47 tag (`de`, `pt-BR`) or bare
    /// language (`pt`). The plain fields above are the final fallback, so an
    /// existing catalogue without this map reads exactly as before. `locale`
    /// is accepted as an alias because the migration plan spells the field
    /// that way.
    #[serde(default, alias = "locale")]
    pub locales: BTreeMap<String, LocalizedApp>,
}

/// Normalize a locale tag for catalogue lookup: `pt_BR` and `pt-br` both
/// become `pt-br`, so a publisher does not have to match the settings file's
/// spelling.
fn normalize_locale(locale: &str) -> String {
    locale.trim().replace('_', "-").to_ascii_lowercase()
}

impl StoreApp {
    pub fn remote(&self) -> &str {
        self.remote.as_deref().unwrap_or("flathub")
    }

    /// Look up one field: the exact locale, then its language subtag, then
    /// English. The caller supplies the unlocalized field as the last
    /// fallback.
    fn localized_value(
        &self,
        locale: &str,
        field: impl Fn(&LocalizedApp) -> Option<&str>,
    ) -> Option<&str> {
        let wanted = normalize_locale(locale);
        if wanted.is_empty() || self.locales.is_empty() {
            return None;
        }
        let language = wanted.split('-').next().unwrap_or("");
        let find = |key: &str| {
            self.locales
                .iter()
                .find(|(candidate, _)| normalize_locale(candidate) == key)
                .map(|(_, entry)| entry)
        };
        // A present but incomplete translation (German name only, say) must
        // not hide the English name: fall through per field, not per entry.
        for key in [wanted.as_str(), language, "en"] {
            if let Some(entry) = find(key)
                && let Some(value) = field(entry).filter(|value| !value.trim().is_empty())
            {
                return Some(value);
            }
        }
        None
    }

    /// The app's display name in `locale`, falling back to the base name.
    pub fn name_in(&self, locale: &str) -> &str {
        self.localized_value(locale, |entry| entry.name.as_deref())
            .unwrap_or(&self.name)
    }

    /// The one-line summary in `locale`, falling back to the base summary.
    pub fn summary_in(&self, locale: &str) -> &str {
        self.localized_value(locale, |entry| entry.summary.as_deref())
            .unwrap_or(&self.summary)
    }

    /// The full description in `locale`, falling back to the base one.
    pub fn description_in(&self, locale: &str) -> &str {
        self.localized_value(locale, |entry| entry.description.as_deref())
            .unwrap_or(&self.description)
    }

    /// The size as a short human string, or empty when unknown.
    pub fn size_label(&self) -> String {
        self.size_label_in("en")
    }

    /// [`Self::size_label`] formatted with ICU4X locale decimal separators.
    pub fn size_label_in(&self, locale: &str) -> String {
        let Some(bytes) = self.size_bytes else {
            return String::new();
        };
        aurora_i18n::format_store_size(aurora_i18n::Language::from_locale(locale), bytes)
    }

    /// The line under the name in a list.
    pub fn subtitle(&self) -> String {
        self.subtitle_in("en")
    }

    /// [`Self::subtitle`] with the localized summary and size.
    pub fn subtitle_in(&self, locale: &str) -> String {
        let mut parts = Vec::new();
        let summary = self.summary_in(locale);
        if !summary.is_empty() {
            parts.push(summary.to_string());
        }
        if let Some(developer) = &self.developer {
            parts.push(developer.clone());
        }
        let size = self.size_label_in(locale);
        if !size.is_empty() {
            parts.push(size);
        }
        parts.join(" · ")
    }

    /// Everything search may match: the base fields plus every translated
    /// field, so a user typing in their own language finds an app even when
    /// the catalogue's base text is English.
    pub fn search_haystack(&self) -> String {
        let mut haystack = format!(
            "{} {} {} {} {}",
            self.name,
            self.id,
            self.summary,
            self.developer.as_deref().unwrap_or(""),
            self.categories.join(" ")
        );
        for entry in self.locales.values() {
            for value in [&entry.name, &entry.summary, &entry.description]
                .into_iter()
                .flatten()
            {
                haystack.push(' ');
                haystack.push_str(value);
            }
        }
        haystack.to_lowercase()
    }
}

/// The whole catalogue document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoreIndex {
    /// Ids in the order the publisher wants them featured.
    pub featured: Vec<String>,
    pub apps: Vec<StoreApp>,
}

impl StoreIndex {
    /// Validate and index the catalogue. Duplicates, ids that cannot be
    /// Flatpak refs and apps with no name are dropped rather than failing the
    /// whole document: one bad entry in a hand-edited JSON file must not
    /// blank the store.
    pub fn catalog(self) -> Result<Catalog, String> {
        let mut apps = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for app in self.apps {
            if app.name.trim().is_empty() {
                continue;
            }
            if !crate::flatpak::valid_id(&app.id) {
                continue;
            }
            if !seen.insert(app.id.clone()) {
                continue;
            }
            apps.push(app);
        }
        if apps.is_empty() {
            return Err("the catalogue contains no usable applications".to_string());
        }
        Ok(Catalog {
            featured: self
                .featured
                .into_iter()
                .filter(|id| seen.contains(id))
                .collect(),
            apps,
        })
    }
}

/// A validated catalogue with the lookups the window needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub featured: Vec<String>,
    pub apps: Vec<StoreApp>,
}

impl Catalog {
    pub fn get(&self, id: &str) -> Option<&StoreApp> {
        self.apps.iter().find(|app| app.id == id)
    }

    /// The featured apps in the publisher's order, with anything unknown
    /// skipped rather than shown as a blank tile.
    pub fn featured_apps(&self) -> Vec<&StoreApp> {
        self.featured.iter().filter_map(|id| self.get(id)).collect()
    }

    /// Categories in catalogue order, de-duplicated case-insensitively, with
    /// "All" always first.
    pub fn categories(&self) -> Vec<String> {
        let mut categories = vec!["All".to_string()];
        let mut seen = std::collections::HashSet::new();
        for app in &self.apps {
            for category in &app.categories {
                let key = category.to_lowercase();
                if seen.insert(key) {
                    categories.push(category.clone());
                }
            }
        }
        categories
    }

    /// Apps in one category (or every app for "All"). An empty category name
    /// means "All", which is what the window's selected tab passes.
    pub fn in_category(&self, category: &str) -> Vec<&StoreApp> {
        if category.is_empty() || category == "All" {
            return self.apps.iter().collect();
        }
        let wanted = category.to_lowercase();
        self.apps
            .iter()
            .filter(|app| {
                app.categories
                    .iter()
                    .any(|candidate| candidate.to_lowercase() == wanted)
            })
            .collect()
    }

    /// Case-insensitive search over the base text and every translated
    /// catalogue field. An empty query returns everything, so the search
    /// field doubles as the filter for the selected category.
    pub fn search(&self, query: &str) -> Vec<&StoreApp> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return self.apps.iter().collect();
        }
        self.apps
            .iter()
            .filter(|app| app.search_haystack().contains(&query))
            .collect()
    }
}

/// Parse a catalogue document.
pub fn parse_index(text: &str) -> Result<Catalog, String> {
    let index: StoreIndex = serde_json::from_str(text)
        .map_err(|err| format!("the catalogue is not valid JSON: {err}"))?;
    index.catalog()
}

#[derive(Deserialize)]
struct FlathubCollection {
    hits: Vec<FlathubApp>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FlathubCategories {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct FlathubApp {
    app_id: String,
    name: String,
    summary: Option<String>,
    description: Option<String>,
    main_categories: Option<FlathubCategories>,
    developer_name: Option<String>,
    project_license: Option<String>,
    icon: Option<String>,
    #[serde(default)]
    arches: Vec<String>,
}

fn flathub_apps(text: &str) -> Result<Vec<StoreApp>, String> {
    let collection: FlathubCollection =
        serde_json::from_str(text).map_err(|err| format!("invalid Flathub collection: {err}"))?;
    Ok(collection
        .hits
        .into_iter()
        .filter(|app| {
            app.arches.is_empty() || app.arches.iter().any(|arch| arch == env::consts::ARCH)
        })
        .map(|app| StoreApp {
            homepage: Some(format!("https://flathub.org/apps/{}", app.app_id)),
            id: app.app_id,
            name: app.name,
            summary: app.summary.unwrap_or_default(),
            description: app.description.unwrap_or_default().trim().to_string(),
            categories: match app.main_categories {
                Some(FlathubCategories::One(category)) => vec![category],
                Some(FlathubCategories::Many(categories)) => categories,
                None => Vec::new(),
            },
            developer: app.developer_name,
            license: app.project_license,
            icon: app.icon,
            screenshots: Vec::new(),
            remote: None,
            version: None,
            size_bytes: None,
            locales: BTreeMap::new(),
        })
        .collect())
}

fn flathub_index(text: &str) -> Result<StoreIndex, String> {
    let mut catalog = StoreIndex {
        apps: flathub_apps(text)?,
        featured: Vec::new(),
    }
    .catalog()?;
    let featured = catalog
        .apps
        .iter()
        .take(8)
        .map(|app| app.id.clone())
        .collect();
    if let Some(builtin) = load_builtin(None) {
        // Keep the offline catalogue searchable when an app drops out of the
        // popularity ranking. Only the official collection supplies featured IDs.
        catalog.apps.extend(builtin.catalog.apps);
    }
    Ok(StoreIndex {
        apps: catalog.apps,
        featured,
    })
}

/// Search results from the same backend the Flathub website uses. An empty
/// set is a valid answer even when the response only had other architectures.
pub fn search_flathub(query: &str, locale: &str) -> Result<Vec<StoreApp>, String> {
    let request = serde_json::json!({"query": query, "hits_per_page": 48}).to_string();
    let url = format!("{FLATHUB_SEARCH_URL}?locale={locale}");
    let text = fetch(&url, Some(&request))?;
    let mut seen = HashSet::new();
    Ok(flathub_apps(&text)?
        .into_iter()
        .filter(|app| super::flatpak::valid_id(&app.id) && !app.name.trim().is_empty())
        .filter(|app| seen.insert(app.id.clone()))
        .collect())
}

/// Where the index is fetched from.
///
/// Precedence: `AURORA_STORE_URL` (the test and an operator override) beats
/// the settings file's `store.url`, which beats [`DEFAULT_INDEX_URL`]. The
/// settings file is read directly rather than through `aurora_common` so a
/// store run does not need the appearance settings to be valid.
pub fn index_url() -> String {
    if let Ok(url) = env::var("AURORA_STORE_URL")
        && !url.trim().is_empty()
    {
        return url;
    }
    settings_store_url().unwrap_or_else(|| DEFAULT_INDEX_URL.to_string())
}

fn settings_store_url() -> Option<String> {
    let path = aurora_common_settings_path()?;
    let text = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value
        .get("store")?
        .get("url")?
        .as_str()
        .map(str::to_string)
        .filter(|url| !url.trim().is_empty())
}

fn aurora_common_settings_path() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("aurora").join("settings.json"))
}

/// Where the cached catalogue lives.
pub fn cache_path() -> Option<PathBuf> {
    if let Some(path) = env::var_os("AURORA_STORE_CACHE") {
        return Some(PathBuf::from(path));
    }
    let base = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("aurora").join("store-index.json"))
}

/// How the catalogue was obtained, for the window's status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Network,
    Cache {
        age: Duration,
    },
    /// The copy shipped in the image, used when neither the network nor the
    /// cache answered.
    Builtin,
}

/// The outcome of loading the catalogue.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub catalog: Catalog,
    pub source: Source,
    /// The fetch error, when the cache answered instead of the network.
    pub error: Option<String>,
}

impl Loaded {
    /// Whether the catalogue answered from the network, the cache or the
    /// copy in the image. The store window turns this into a localized line;
    /// the data model stays language-neutral so `aurora-apps` does not need
    /// the interface catalogue.
    pub fn source(&self) -> Source {
        self.source
    }
}

/// Fetch the catalogue, falling back to the cache and then to the copy in the
/// image.
///
/// A successful fetch rewrites the cache; a failed one leaves it untouched and
/// reports the error next to the cached age, which is what the offline banner
/// shows. With no cache (a fresh install) the built-in catalogue answers;
/// without that too, fetching is a hard error.
pub fn load(url: &str) -> Result<Loaded, String> {
    let fetched = fetch(url, None)
        .and_then(|text| {
            if url == DEFAULT_INDEX_URL {
                let index = flathub_index(&text)?;
                serde_json::to_string(&index).map_err(|err| err.to_string())
            } else {
                Ok(text)
            }
        })
        .and_then(|text| {
            let catalog = parse_index(&text)?;
            write_cache(&text);
            Ok(catalog)
        });
    match fetched {
        Ok(catalog) => Ok(Loaded {
            catalog,
            source: Source::Network,
            error: None,
        }),
        Err(err) => load_cache()
            .map(|loaded| Loaded {
                error: Some(err.clone()),
                ..loaded
            })
            .or_else(|| load_builtin(Some(err.clone())))
            .ok_or(err),
    }
}

/// The built-in catalogue's path: `AURORA_STORE_BUILTIN` overrides the image
/// location, which the tests use.
pub fn builtin_path() -> Option<PathBuf> {
    if let Some(path) = env::var_os("AURORA_STORE_BUILTIN")
        && !path.is_empty()
    {
        return Some(PathBuf::from(path));
    }
    let path = PathBuf::from(BUILTIN_INDEX_PATH);
    path.is_file().then_some(path)
}

fn load_builtin(error: Option<String>) -> Option<Loaded> {
    let path = builtin_path()?;
    let text = fs::read_to_string(path).ok()?;
    let catalog = parse_index(&text).ok()?;
    Some(Loaded {
        catalog,
        source: Source::Builtin,
        error,
    })
}

fn load_cache() -> Option<Loaded> {
    let path = cache_path()?;
    let text = fs::read_to_string(&path).ok()?;
    let age = fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .unwrap_or_default();
    let catalog = parse_index(&text).ok()?;
    Some(Loaded {
        catalog,
        source: Source::Cache { age },
        error: None,
    })
}

fn write_cache(text: &str) {
    let Some(path) = cache_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    // Best effort: a read-only cache directory must not fail a working fetch.
    let _ = fs::write(path, text);
}

/// Fetch `url` with curl. `file://` URLs work too, which is how the test
/// avoids the network.
fn fetch(url: &str, request: Option<&str>) -> Result<String, String> {
    let mut command = Command::new("curl");
    command.args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--compressed",
        // The window is created before the first frame and the catalogue
        // is fetched first, so a blackholed connection must not hold the
        // store blank for the full transfer budget.
        "--max-filesize",
        "8388608",
        "--connect-timeout",
        "5",
        "--max-time",
        "20",
    ]);
    if let Some(request) = request {
        command.args([
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            request,
        ]);
    }
    let output = command
        .arg(url)
        .output()
        .map_err(|err| format!("could not run curl: {err}"))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if message.is_empty() {
            format!("fetching the catalogue failed ({})", output.status)
        } else {
            message
        });
    }
    String::from_utf8(output.stdout).map_err(|_| "the catalogue is not UTF-8".to_string())
}

/// Whether the cached catalogue is old enough to be worth flagging.
pub fn cache_is_stale(age: Duration) -> bool {
    age > CACHE_STALE_AFTER
}

/// The Flatpak command that installs an app.
///
/// It targets the user installation on purpose: a system-wide install goes
/// through polkit and `flatpak-system-helper`, and with no polkit agent in the
/// session (Aurora has none) `--noninteractive` fails before deploying
/// anything. A user install needs no privileges and works under
/// `NoNewPrivileges`, which the session service sets.
pub fn install_command(app: &StoreApp) -> (String, Vec<String>) {
    let reference = if app.remote() == "flathub" {
        format!("app/{}/{}/stable", app.id, env::consts::ARCH)
    } else {
        app.id.clone()
    };
    (
        "flatpak".to_string(),
        vec![
            Scope::User.flag().to_string(),
            "install".to_string(),
            "-y".to_string(),
            "--noninteractive".to_string(),
            "--or-update".to_string(),
            app.remote().to_string(),
            reference,
        ],
    )
}

/// The Flatpak command that removes an app from the installation it lives in.
///
/// Pruning runtimes is a separate transaction: Flatpak rejects `--unused`
/// together with a ref ("Must not specify REFs when using --unused"), so
/// [`unused_command`] runs after a successful removal.
pub fn uninstall_command(app: &StoreApp, scope: Scope) -> (String, Vec<String>) {
    (
        "flatpak".to_string(),
        vec![
            scope.flag().to_string(),
            "uninstall".to_string(),
            "-y".to_string(),
            "--noninteractive".to_string(),
            app.id.clone(),
        ],
    )
}

/// The command that drops runtimes nothing uses any more. `--unused` takes no
/// refs, which is why removal is two commands rather than one.
pub fn unused_command(scope: Scope) -> (String, Vec<String>) {
    (
        "flatpak".to_string(),
        vec![
            scope.flag().to_string(),
            "uninstall".to_string(),
            "-y".to_string(),
            "--noninteractive".to_string(),
            "--unused".to_string(),
        ],
    )
}

/// The source of the Flathub remote descriptor: the copy in the image, or the
/// URL when a development build has none. A local file registers the remote
/// without the network.
pub fn flathub_source() -> String {
    if let Some(path) = env::var_os("AURORA_FLATHUB_REPO")
        && !path.is_empty()
    {
        return path.to_string_lossy().into_owned();
    }
    if Path::new(FLATHUB_REPO_FILE).is_file() {
        return FLATHUB_REPO_FILE.to_string();
    }
    FLATHUB_REPO_URL.to_string()
}

/// The command that registers a remote in the user installation. Only Flathub
/// has a known descriptor; a catalogue entry naming another remote relies on
/// the operator having configured it.
pub fn remote_add_command(remote: &str) -> (String, Vec<String>) {
    (
        "flatpak".to_string(),
        vec![
            Scope::User.flag().to_string(),
            "remote-add".to_string(),
            "--if-not-exists".to_string(),
            remote.to_string(),
            flathub_source(),
        ],
    )
}

/// The command that refreshes the user installation's appstream metadata.
/// Settings → Updates counts Flatpak updates from the cached metadata (S12),
/// so a store run is what keeps that count current.
pub fn appstream_refresh_command() -> (String, Vec<String>) {
    (
        "flatpak".to_string(),
        vec![
            Scope::User.flag().to_string(),
            "update".to_string(),
            "--appstream".to_string(),
            "--noninteractive".to_string(),
        ],
    )
}

/// Remote names, one per line, from `flatpak --user remote-list
/// --columns=name`.
pub fn parse_remotes(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

fn user_remotes() -> Vec<String> {
    let Ok(output) = Command::new("flatpak")
        .args([Scope::User.flag(), "remote-list", "--columns=name"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_remotes(&String::from_utf8_lossy(&output.stdout))
}

/// Prepare the user installation for installing apps: register Flathub if it
/// is missing, then refresh appstream. Best effort — a failing remote must not
/// stop the store from browsing its catalogue.
pub fn maintain() {
    let _ = ensure_flathub();
    let (program, args) = appstream_refresh_command();
    let _ = Command::new(program)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Installation also calls this so it never depends on startup upkeep winning
/// the race against the first click. Flatpak serializes remote registration.
pub fn ensure_flathub() -> Result<(), String> {
    if user_remotes().iter().any(|remote| remote == "flathub") {
        return Ok(());
    }
    let (program, args) = remote_add_command("flathub");
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|err| format!("could not register Flathub: {err}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!("could not register Flathub: {}", error.trim()));
    }
    Ok(())
}

/// The ids Flatpak reports as installed, from `flatpak list --app
/// --columns=application`.
pub fn parse_installed(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !line.eq_ignore_ascii_case("application"))
        .map(str::to_string)
        .collect()
}

/// What Flatpak has installed, in both installations. A missing `flatpak` is
/// "nothing installed" rather than an error: the store still browses.
pub fn installed_scopes() -> Vec<InstalledApp> {
    let mut installed = Vec::new();
    for scope in [Scope::User, Scope::System] {
        let Ok(output) = Command::new("flatpak")
            .args([
                scope.flag(),
                "list",
                "--app",
                "--columns=ref,name,version,origin",
            ])
            .env("LC_ALL", "C")
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        installed.extend(parse_inventory(
            &String::from_utf8_lossy(&output.stdout),
            scope,
        ));
    }
    installed
}

/// Whether a path exists as a directory, used by the tests for the fixture
/// layout.
#[allow(dead_code)]
fn is_dir(path: &Path) -> bool {
    path.is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn update_kinds_are_distinct_and_exact() {
        let input = "app/org.example.Editor/x86_64/stable\nruntime/org.example.Platform/x86_64/25.08\nruntime/org.example.Platform/x86_64/25.08\n";
        assert_eq!(pending_refs(input).len(), 2);
        for bad in [
            "app/org.example.Editor/x86_64/stable",
            "runtime/--help/x86_64/stable",
            "runtime/org.example.Platform",
            "runtime/app/foo/bar",
            "runtime/org.example.Platform/x86_64/../other",
        ] {
            assert!(runtime_ref(bad).is_none());
        }
        assert!(app_ref("runtime/org.example.Platform/x86_64/25.08").is_none());
    }

    /// Tests that change process-wide environment variables take this lock:
    /// the store reads `AURORA_STORE_URL`, `AURORA_STORE_CACHE`,
    /// `AURORA_STORE_BUILTIN` and `XDG_CONFIG_HOME` from the environment, and
    /// Rust runs the tests in one process in parallel.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    const INDEX: &str = r#"{
      "featured": ["org.gnome.Loupe", "org.mozilla.firefox"],
      "apps": [
        {
          "id": "org.gnome.Loupe",
          "name": "Loupe",
          "summary": "View images",
          "categories": ["Graphics", "Utility"],
          "developer": "GNOME",
          "size_bytes": 25165824
        },
        {
          "id": "org.mozilla.firefox",
          "name": "Firefox",
          "summary": "Browse the web",
          "categories": ["Network"],
          "size_bytes": 268435456
        },
        {
          "id": "org.gnome.TextEditor",
          "name": "Text Editor",
          "summary": "Write text",
          "categories": ["Utility"],
          "size_bytes": 10485760
        }
      ]
    }"#;

    fn catalog() -> Catalog {
        parse_index(INDEX).expect("the fixture parses")
    }

    #[test]
    fn the_catalogue_parses_and_keeps_the_featured_order() {
        let catalog = catalog();
        assert_eq!(catalog.apps.len(), 3);
        assert_eq!(
            catalog
                .featured_apps()
                .iter()
                .map(|app| app.id.as_str())
                .collect::<Vec<_>>(),
            ["org.gnome.Loupe", "org.mozilla.firefox"]
        );
        assert_eq!(catalog.get("org.gnome.Loupe").unwrap().name, "Loupe");
        assert!(catalog.get("org.example.Absent").is_none());
    }

    #[test]
    fn a_featured_id_that_is_not_in_the_catalogue_is_skipped() {
        let catalog = parse_index(
            r#"{"featured":["org.example.Gone","org.example.Here"],
                "apps":[{"id":"org.example.Here","name":"Here"}]}"#,
        )
        .unwrap();
        assert_eq!(catalog.featured_apps().len(), 1);
        assert_eq!(catalog.featured_apps()[0].id, "org.example.Here");
    }

    #[test]
    fn invalid_duplicate_and_nameless_apps_are_dropped_not_fatal() {
        let catalog = parse_index(
            r#"{"apps":[
                {"id":"org.example.Good","name":"Good"},
                {"id":"not a ref","name":"Bad id"},
                {"id":"org.example.Good","name":"Duplicate"},
                {"id":"org.example.Nameless","name":"   "}
            ]}"#,
        )
        .expect("one good entry is enough");
        assert_eq!(catalog.apps.len(), 1);
        assert_eq!(catalog.apps[0].name, "Good");
    }

    #[test]
    fn a_catalogue_with_nothing_usable_is_an_error() {
        assert!(parse_index(r#"{"apps":[]}"#).is_err());
        assert!(parse_index("not json").is_err());
        assert!(parse_index(r#"{"apps":[{"id":"nope","name":""}]}"#).is_err());
    }

    #[test]
    fn categories_are_deduplicated_with_all_first() {
        let catalog = catalog();
        let categories = catalog.categories();
        assert_eq!(categories[0], "All");
        // "Utility" appears on two apps but is listed once.
        assert_eq!(
            categories.iter().filter(|c| *c == "Utility").count(),
            1,
            "{categories:?}"
        );
        assert_eq!(categories.len(), 4, "{categories:?}");
    }

    #[test]
    fn filtering_by_category_and_searching_compose() {
        let catalog = catalog();
        assert_eq!(catalog.in_category("").len(), 3, "empty means all");
        assert_eq!(catalog.in_category("All").len(), 3);
        assert_eq!(catalog.in_category("utility").len(), 2, "case-insensitive");
        assert_eq!(catalog.in_category("Network").len(), 1);

        // Search covers name, id, summary, developer and categories.
        for query in ["fire", "browse", "Mozilla", "network"] {
            let found = catalog.search(query);
            assert_eq!(
                found.iter().map(|app| app.id.as_str()).collect::<Vec<_>>(),
                ["org.mozilla.firefox"],
                "{query:?} should find Firefox"
            );
        }
        assert_eq!(catalog.search("").len(), 3);
        assert!(catalog.search("nothing matches this").is_empty());
    }

    #[test]
    fn sizes_and_subtitles_read_like_a_store() {
        let app = &catalog().apps[0];
        assert_eq!(app.size_label(), "24 MB", "whole megabytes lose the .0");
        assert_eq!(app.remote(), "flathub");
        assert!(app.subtitle().contains("View images"));
        assert!(app.subtitle().contains("GNOME"));

        let big = StoreApp {
            id: "org.example.Big".to_string(),
            name: "Big".to_string(),
            summary: String::new(),
            description: String::new(),
            categories: Vec::new(),
            remote: Some("aurora-local".to_string()),
            developer: None,
            version: None,
            size_bytes: Some(2 * 1024 * 1024 * 1024),
            homepage: None,
            license: None,
            icon: None,
            screenshots: Vec::new(),
            locales: BTreeMap::new(),
        };
        assert_eq!(big.size_label(), "2.0 GB");
        assert_eq!(big.remote(), "aurora-local");

        let unknown = StoreApp {
            size_bytes: None,
            ..big.clone()
        };
        assert_eq!(unknown.size_label(), "");
    }

    #[test]
    fn catalogue_text_follows_the_requested_locale_with_fallback() {
        let catalog = parse_index(
            r#"{"apps":[{
                "id":"org.example.Paint","name":"Paint","summary":"Draw",
                "description":"A drawing app.",
                "locales":{
                    "pt-BR":{"name":"Pintura","summary":"Desenhar"},
                    "pt":{"summary":"Desenhar em português"},
                    "de":{"name":"Farbe"},
                    "en":{"name":"Paint (English)","description":"An English drawing app."}
                }
            }]}"#,
        )
        .expect("the localized catalogue parses");
        let app = &catalog.apps[0];

        // The exact tag wins over its language.
        assert_eq!(app.name_in("pt-BR"), "Pintura");
        assert_eq!(app.summary_in("pt-BR"), "Desenhar");
        assert_eq!(app.description_in("pt-BR"), "An English drawing app.");

        // A regional variant falls back to the language, then English, then
        // the unlocalized field. A missing translation does not blank a field.
        assert_eq!(app.name_in("pt-PT"), "Paint (English)");
        assert_eq!(app.summary_in("pt-PT"), "Desenhar em português");
        assert_eq!(app.name_in("de-AT"), "Farbe");
        assert_eq!(
            app.summary_in("de-AT"),
            "Draw",
            "base summary is the last fallback"
        );
        assert_eq!(app.description_in("de"), "An English drawing app.");

        // The publisher's spelling (`pt_BR`) needs no special case in the
        // settings file's BCP-47 tag.
        assert_eq!(app.name_in("pt_br"), "Pintura");
    }

    #[test]
    fn catalogue_text_without_locales_reads_as_before() {
        let app = &catalog().apps[0];
        assert_eq!(app.name_in("de"), "Loupe");
        assert_eq!(app.summary_in("de"), "View images");
        assert_eq!(app.description_in("de"), app.description);
        assert!(app.locales.is_empty());
    }

    /// The migration plan spells the map `locale`; both spellings must parse
    /// so an older publisher document does not lose its translations.
    #[test]
    fn the_singular_locale_alias_is_accepted() {
        let catalog = parse_index(
            r#"{"apps":[{
                "id":"org.example.Paint","name":"Paint",
                "locale":{"de":{"name":"Farbe"}}
            }]}"#,
        )
        .unwrap();
        assert_eq!(catalog.apps[0].name_in("de"), "Farbe");
    }

    #[test]
    fn sizes_use_the_locales_decimal_separator_and_subtitles_follow_it() {
        let app = StoreApp {
            size_bytes: Some(2 * 1024 * 1024 * 1024),
            summary: "Draw".to_string(),
            developer: Some("Example".to_string()),
            ..catalog().apps[0].clone()
        };
        assert_eq!(app.size_label_in("en"), "2.0 GB");
        assert_eq!(app.size_label_in("de"), "2,0 GB");
        assert_eq!(app.size_label_in("ru"), "2,0 GB");
        assert_eq!(app.size_label_in("pt-BR"), "2,0 GB");
        assert_eq!(app.size_label_in("fr"), "2,0 GB");
        assert_eq!(app.size_label_in("ja"), "2.0 GB");
        assert!(app.subtitle_in("de").contains("2,0 GB"));

        let small = StoreApp {
            size_bytes: Some(12 * 1024 * 1024),
            ..app
        };
        assert_eq!(
            small.size_label_in("en"),
            "12 MB",
            "whole MB has no decimal"
        );
    }

    #[test]
    fn search_also_matches_translated_catalogue_fields() {
        let catalog = parse_index(
            r#"{"apps":[{
                "id":"org.example.Paint","name":"Paint","summary":"Draw",
                "locales":{"de":{"name":"Farbe","summary":"Zeichnen"}}
            }]}"#,
        )
        .unwrap();
        for query in ["Farbe", "Zeichnen", "paint", "draw"] {
            assert_eq!(catalog.search(query).len(), 1, "{query:?}");
        }
        assert!(catalog.search("nichts").is_empty());
    }

    #[test]
    fn the_flatpak_commands_are_what_an_install_needs() {
        let app = &catalog().apps[1];
        let (program, args) = install_command(app);
        assert_eq!(program, "flatpak");
        assert_eq!(
            args,
            [
                "--user",
                "install",
                "-y",
                "--noninteractive",
                "--or-update",
                "flathub",
                &format!("app/org.mozilla.firefox/{}/stable", env::consts::ARCH)
            ]
        );
    }

    #[test]
    fn removal_targets_the_installation_the_app_lives_in() {
        let app = &catalog().apps[1];
        let (program, args) = uninstall_command(app, Scope::User);
        assert_eq!(program, "flatpak");
        assert_eq!(
            args,
            [
                "--user",
                "uninstall",
                "-y",
                "--noninteractive",
                "org.mozilla.firefox"
            ],
            "the ref-removal command must not carry --unused"
        );
        // A default app installed by the image belongs to the system
        // installation; removal must name that one or Flatpak reports it as
        // missing.
        let (_, args) = uninstall_command(app, Scope::System);
        assert_eq!(args[0], "--system");
        assert_eq!(args[1], "uninstall");

        // `--unused` takes no refs: it is the second, separate transaction.
        let (_, args) = unused_command(Scope::User);
        assert_eq!(
            args,
            ["--user", "uninstall", "-y", "--noninteractive", "--unused"]
        );
        let (_, args) = unused_command(Scope::System);
        assert_eq!(
            args,
            [
                "--system",
                "uninstall",
                "-y",
                "--noninteractive",
                "--unused"
            ]
        );
    }

    #[test]
    fn the_flathub_remote_and_the_appstream_refresh_are_user_scoped() {
        let (program, args) = remote_add_command("flathub");
        assert_eq!(program, "flatpak");
        assert_eq!(args[0], "--user");
        assert_eq!(args[1], "remote-add");
        assert_eq!(args[2], "--if-not-exists");
        assert_eq!(args[3], "flathub");
        assert!(
            args[4].ends_with("flathub.flatpakrepo"),
            "the source is a descriptor, not a bare URL: {:?}",
            args[4]
        );

        let (program, args) = appstream_refresh_command();
        assert_eq!(program, "flatpak");
        assert_eq!(
            args,
            ["--user", "update", "--appstream", "--noninteractive"]
        );
    }

    #[test]
    fn remote_listing_ignores_blanks() {
        assert_eq!(
            parse_remotes("flathub\n\n  aurora-local  \n"),
            ["flathub", "aurora-local"]
        );
        assert!(parse_remotes("").is_empty());
    }

    #[test]
    fn installed_parsing_ignores_blanks_and_the_header() {
        assert_eq!(
            parse_installed("Application\norg.gnome.Loupe\n\norg.mozilla.firefox\n"),
            ["org.gnome.Loupe", "org.mozilla.firefox"]
        );
        assert!(parse_installed("").is_empty());
    }

    #[test]
    fn inventory_preserves_scope_refs_and_empty_versions() {
        let apps = parse_inventory(
            "Ref\tName\tVersion\tOrigin\norg.example.Paint/x86_64/beta\tPaint\t\tflathub\napp/org.example.Paint/x86_64/stable\t\t1.1\tremote\n",
            Scope::System,
        );
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].reference, "app/org.example.Paint/x86_64/beta");
        assert_eq!(apps[0].version, "");
        assert_eq!(apps[1].name, "org.example.Paint");
        assert_eq!(apps[1].version, "1.1");
        assert_eq!(apps[1].origin, "remote");
        assert_eq!(apps[1].scope, Scope::System);
        for reference in [
            "--all",
            "runtime/org.example.Platform/x86_64/stable",
            "app/org.example.Paint/x86_64/../stable",
            "org.example.Paint/x86_64/--reinstall",
        ] {
            assert_eq!(app_ref(reference), None);
        }
    }

    #[test]
    fn the_loaded_catalogue_keeps_its_source_and_error_for_the_window() {
        let catalog = catalog();
        let network = Loaded {
            catalog: catalog.clone(),
            source: Source::Network,
            error: None,
        };
        assert_eq!(network.source(), Source::Network);
        assert!(network.error.is_none());

        let cached = Loaded {
            catalog: catalog.clone(),
            source: Source::Cache {
                age: Duration::from_secs(3 * 3600),
            },
            error: Some("Could not resolve host".to_string()),
        };
        assert_eq!(
            cached.source(),
            Source::Cache {
                age: Duration::from_secs(3 * 3600)
            }
        );
        assert_eq!(cached.error.as_deref(), Some("Could not resolve host"));

        let builtin = Loaded {
            catalog,
            source: Source::Builtin,
            error: Some("404 Not Found".to_string()),
        };
        assert_eq!(builtin.source(), Source::Builtin);
        assert_eq!(builtin.error.as_deref(), Some("404 Not Found"));
    }

    #[test]
    fn the_cache_goes_stale_after_a_day() {
        assert!(!cache_is_stale(Duration::from_secs(23 * 3600)));
        assert!(cache_is_stale(Duration::from_secs(25 * 3600)));
    }

    #[test]
    fn the_url_precedence_is_env_then_settings_then_default() {
        let _guard = ENV_LOCK.lock().unwrap();
        // This test owns the two environment variables it touches.
        let previous_url = env::var_os("AURORA_STORE_URL");
        let previous_config = env::var_os("XDG_CONFIG_HOME");
        let root = std::env::temp_dir().join(format!(
            "aurora-store-url-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("aurora")).unwrap();

        // SAFETY: this test is the only one touching these variables.
        unsafe { env::remove_var("AURORA_STORE_URL") };
        unsafe { env::set_var("XDG_CONFIG_HOME", &root) };
        assert_eq!(
            index_url(),
            DEFAULT_INDEX_URL,
            "default when nothing is set"
        );

        fs::write(
            root.join("aurora/settings.json"),
            r#"{"dark":true,"store":{"url":"https://example.com/own.json"}}"#,
        )
        .unwrap();
        assert_eq!(index_url(), "https://example.com/own.json");

        unsafe { env::set_var("AURORA_STORE_URL", "file:///tmp/test-index.json") };
        assert_eq!(index_url(), "file:///tmp/test-index.json", "env wins");

        unsafe { env::remove_var("AURORA_STORE_URL") };
        match previous_url {
            Some(value) => unsafe { env::set_var("AURORA_STORE_URL", value) },
            None => unsafe { env::remove_var("AURORA_STORE_URL") },
        }
        match previous_config {
            Some(value) => unsafe { env::set_var("XDG_CONFIG_HOME", value) },
            None => unsafe { env::remove_var("XDG_CONFIG_HOME") },
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_url_loads_and_writes_the_cache() {
        let _guard = ENV_LOCK.lock().unwrap();
        // `curl file://` is how the integration test avoids the network, so
        // this checks the same path without needing the binary.
        let root = std::env::temp_dir().join(format!(
            "aurora-store-load-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let source = root.join("index.json");
        fs::write(&source, INDEX).unwrap();
        let cache = root.join("cache.json");

        let previous_cache = env::var_os("AURORA_STORE_CACHE");
        // SAFETY: the environment lock serialises this test with the others.
        unsafe { env::set_var("AURORA_STORE_CACHE", &cache) };
        let result = load(&format!("file://{}", source.display()));
        match previous_cache {
            Some(value) => unsafe { env::set_var("AURORA_STORE_CACHE", value) },
            None => unsafe { env::remove_var("AURORA_STORE_CACHE") },
        }

        let loaded = result.expect("a file:// catalogue loads");
        assert_eq!(loaded.source, Source::Network);
        assert_eq!(loaded.catalog.apps.len(), 3);
        assert!(cache.is_file(), "the successful fetch was cached");
        let _ = fs::remove_dir_all(&root);
    }

    /// A fresh install has no cache, and the default URL may be unreadable
    /// (the repository is private). The copy in the image must still produce
    /// a usable catalogue instead of an empty window.
    #[test]
    fn an_unreachable_catalogue_falls_back_to_the_built_in_copy() {
        let _guard = ENV_LOCK.lock().unwrap();
        let root = std::env::temp_dir().join(format!(
            "aurora-store-builtin-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let builtin = root.join("index.json");
        fs::write(&builtin, INDEX).unwrap();

        let previous_builtin = env::var_os("AURORA_STORE_BUILTIN");
        let previous_cache = env::var_os("AURORA_STORE_CACHE");
        // SAFETY: the environment lock serialises this test with the others.
        unsafe { env::set_var("AURORA_STORE_BUILTIN", &builtin) };
        unsafe { env::set_var("AURORA_STORE_CACHE", root.join("absent-cache.json")) };
        let result = load(&format!("file://{}", root.join("missing.json").display()));
        match previous_builtin {
            Some(value) => unsafe { env::set_var("AURORA_STORE_BUILTIN", value) },
            None => unsafe { env::remove_var("AURORA_STORE_BUILTIN") },
        }
        match previous_cache {
            Some(value) => unsafe { env::set_var("AURORA_STORE_CACHE", value) },
            None => unsafe { env::remove_var("AURORA_STORE_CACHE") },
        }

        let loaded = result.expect("the built-in catalogue answers a failed fetch");
        assert_eq!(loaded.source, Source::Builtin);
        assert_eq!(loaded.catalog.apps.len(), 3);
        assert!(loaded.error.is_some(), "the fetch error is still reported");
        assert!(!root.join("absent-cache.json").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
#[test]
fn flathub_rankings_accept_single_and_multiple_categories() {
    let index = flathub_index(
            r#"{"hits":[
                {"app_id":"org.example.Web","name":"Browser","main_categories":"network"},
                {"app_id":"org.example.Notes","name":"Notes","main_categories":["office","utility"]},
                {"app_id":"org.example.OtherArch","name":"Other","arches":["unsupported"]}
            ]}"#,
        )
        .unwrap();
    let catalog = index.catalog().unwrap();
    assert_eq!(catalog.featured, ["org.example.Web", "org.example.Notes"]);
    assert_eq!(
        catalog.get("org.example.Web").unwrap().categories,
        ["network"]
    );
    assert_eq!(
        catalog.get("org.example.Notes").unwrap().categories,
        ["office", "utility"],
    );
    assert!(catalog.get("org.example.OtherArch").is_none());
}
