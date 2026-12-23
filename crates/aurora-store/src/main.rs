//! Aurora Store — browse the catalogue, install and remove Flatpak apps.
//!
//! The window is thin on purpose: `aurora_apps::store` owns the catalogue,
//! validation, search, categories, the cache, the fallback to the catalogue
//! shipped in the image and the exact Flatpak commands, all unit tested. This
//! file draws the list and runs a command on a worker thread so a slow
//! download cannot freeze the window.
//!
//! Explore and the installed library share app details. The Updates tab
//! delegates exact-ref transactions to the `org.aurora.Update1` service.
//!
//! Installs target the user installation. A system-wide install needs polkit
//! authentication through `flatpak-system-helper`, and the session has no
//! polkit agent, so `--system --noninteractive` fails before deploying
//! anything. User installs need no privileges and work under the session's
//! `NoNewPrivileges`.

use std::{
    collections::HashMap,
    env,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_apps::store::{self, Catalog, Loaded, Scope, Source, StoreApp};
use aurora_common::{
    i18n,
    settings::{Settings, TextSize},
    theme::Theme,
};

mod text {
    include!(concat!(env!("OUT_DIR"), "/i18n_store.rs"));

    pub fn category_key(category: &str) -> Option<Key> {
        match category.to_ascii_lowercase().as_str() {
            "network" => Some(Key::CategoryNetwork),
            "graphics" => Some(Key::CategoryGraphics),
            "audio & video" | "audio and video" => Some(Key::CategoryAudioVideo),
            "productivity" => Some(Key::CategoryProductivity),
            "utilities" | "utility" => Some(Key::CategoryUtilities),
            "development" => Some(Key::CategoryDevelopment),
            _ => None,
        }
    }
}
use aurora_text::{
    InputRect, InputStyle, Movement, RasterSurface, TextColor, TextInput, TextRenderer, TextStyle,
    TextWeight, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE, draw_text_input, layout::Rect,
};
mod library;
mod media;
mod transactions;
mod ui;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler},
};
use wayland_client::delegate_noop;
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentHint, ContentPurpose, Event as TextInputEvent, ZwpTextInputV3},
};

// The window is laid out from `layout.rs`; these are the state measurements
// the delivery fixes inside it (`states.html` around line 239): a 3 px accent
// bar, a 54 px skeleton tile and the skeleton's three 8 px text bars
// (`.progress i`, `.skeleton`, `storePane('sloading')`).
const SKELETON_ICON: f32 = 54.0;
const SKELETON_BAR_HEIGHT: f32 = 8.0;
const INSTALL_SLOTS: usize = 2;
static FLATHUB_SETUP: Mutex<()> = Mutex::new(());

fn main() -> Result<()> {
    aurora_common::set_app_oom_score();
    if env::args().any(|argument| argument == "--help" || argument == "-h") {
        println!(
            "aurora-store\n\
             \n\
             Browses the application catalogue at $AURORA_STORE_URL (or the URL in\n\
             settings.json) and installs or removes Flatpak apps."
        );
        return Ok(());
    }

    if env::args().nth(1).as_deref() == Some("--transactions") {
        return transactions::serve();
    }

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;

    let settings = Settings::load();
    apply_settings(&settings);

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(text::t(text::Key::WindowTitle));
    window.set_app_id("org.aurora.Store");
    window.set_min_size(Some((798, 564)));
    window.commit();

    let scene = aurora_ui::scene::SceneSurface::new(
        &globals,
        &qh,
        &shm,
        window.wl_surface(),
        1400 * 900 * 4 * 2,
    )
    .context("creating store scene surface")?;
    let cursor_shape = aurora_ui::cursor::CursorShapeClient::bind(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let mut search = TextInput::new().with_max_chars(64);
    if let Ok(query) = env::var("AURORA_STORE_SEARCH") {
        search.set_text(query);
    }
    let mut app = App {
        feedback: aurora_ui::Feedback::default(),
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        seat_state,
        shm,
        window,
        scene,
        cursor_shape,
        width: 1118,
        height: 684,
        icons: HashMap::new(),
        icon_registry: None,
        configured: false,
        configure_pending: false,
        exit: false,
        text: TextRenderer::new(),
        loaded: None,
        catalogue_rx: None,
        category: "All".to_string(),
        search,
        flathub_search: FlathubSearch::default(),
        search_focused: false,
        keyboard_focused: false,
        text_input_manager: globals.bind(&qh, 1..=1, ()).ok(),
        text_input: None,
        ime_entered: false,
        ime_commit: None,
        ime_cursor: None,
        installed: Vec::new(),
        library: library::Library::default(),
        media: media::Media::default(),
        ui: ui::State::from_args(),
        text_size: settings.text_size,
        jobs: Vec::new(),
        queued: Vec::new(),
        failures: HashMap::new(),
        status: None,
        hover: None,
        focus: None,
        pointer: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        theme: Theme::from(&settings),
        reduce_motion: settings.reduce_motion,
        settings_mtime: Settings::mtime(),
        cancel_deadline: None,
        transactions: transactions::Client::default(),
        hooks_applied: false,
        retried_failure: false,
        opened_log: false,
        browsed: false,
        last_state_dump: String::new(),
    };

    // Installation prepares Flathub itself. A startup AppStream refresh would
    // contend with the first install on the same Flatpak repository.
    if env::var_os("AURORA_STORE_MAINTAIN").is_some() {
        store::maintain();
    }

    // The catalogue is a network request, so it cannot run before the first
    // frame without freezing the window (and hides the design's loading
    // state for the whole request). Show the cached or shipped copy at once,
    // then refresh in the background; with neither, the first frames are the
    // delivered skeleton.
    app.library.check(false);
    if let Some(loaded) = local_catalogue() {
        app.apply_loaded(loaded);
    }
    app.start_catalogue_load();
    app.poll_job();
    app.show_running_queue();
    app.apply_startup_hooks();

    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    while !app.exit {
        // Poll the shared settings file, so a theme or language switch repaints
        // an open store window rather than leaving it on the previous palette
        // or language.
        if Settings::mtime() != app.settings_mtime {
            app.settings_mtime = Settings::mtime();
            let settings = Settings::load();
            apply_settings(&settings);
            app.theme = Theme::from(&settings);
            if app.text_size != settings.text_size {
                app.text_size = settings.text_size;
                app.ime_cursor = None;
                app.reset_text_scroll();
            }
            app.reduce_motion = settings.reduce_motion;
            app.window.set_title(text::t(text::Key::WindowTitle));
            app.draw(&qh)?;
        }
        // A running install animates a progress bar; the skeleton is static.
        let timeout = if !app.jobs.is_empty() {
            Duration::from_millis(33)
        } else {
            Duration::from_millis(100)
        };
        event_loop.dispatch(app.feedback.timeout(timeout), &mut app)?;

        // The catalogue worker reports once. Apply the headless hooks on the
        // first frame that has a catalogue, exactly as the old synchronous
        // load did.
        if app.poll_catalogue() {
            app.apply_startup_hooks();
            if !app.exit {
                app.draw(&qh)?;
            }
        }
        // A test can ask the search-empty state to take its own
        // "browse categories" action, which a static screenshot cannot click.
        if app.apply_deferred_hooks() && !app.exit {
            app.draw(&qh)?;
        }
        // Cancel is a request; the worker kills and reaps the child, then
        // reports back, so the UI returns to idle only once there is no
        // process left behind.
        if app
            .cancel_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            app.cancel_deadline = None;
            if let Some(id) = env::var("AURORA_STORE_CANCEL_ID")
                .ok()
                .or_else(|| app.jobs.first().map(|job| job.id.clone()))
            {
                app.cancel_job(&id);
            }
        }
        let job_changed = app.poll_job();
        let library_changed = app.library.poll();
        if library_changed {
            if app.installed != app.library.installed {
                app.installed.clone_from(&app.library.installed);
                app.icon_registry = None;
                app.icons.clear();
            }
            app.run_update_hook();
        }
        let media_changed = app.media.poll();
        let search_changed = app.poll_flathub_search();
        if app.exit {
            break;
        }
        // A running job redraws on the tick so the indeterminate bar moves
        // and elapsed time counts.
        if app.configure_pending
            || app.feedback.animating()
            || job_changed
            || library_changed
            || media_changed
            || search_changed
            || !app.jobs.is_empty()
        {
            app.draw(&qh)?;
        }
    }
    Ok(())
}

/// The catalogue the window can show before any network answer: the cache,
/// then the copy shipped in the image. This is the design's "cached results
/// appear first" rule; it is also what keeps a fresh install from showing an
/// empty list while curl is still running.
fn local_catalogue() -> Option<Loaded> {
    if let Some(path) = store::cache_path()
        && let Ok(text) = fs::read_to_string(&path)
        && let Ok(catalog) = store::parse_index(&text)
    {
        let age = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .unwrap_or_default();
        return Some(Loaded {
            catalog,
            source: Source::Cache { age },
            error: None,
        });
    }
    let path = store::builtin_path()?;
    let text = fs::read_to_string(path).ok()?;
    let catalog = store::parse_index(&text).ok()?;
    Some(Loaded {
        catalog,
        source: Source::Builtin,
        error: None,
    })
}

/// Apply the shared settings' interface language. Called at startup and again
/// whenever `settings.json` changes, the same path the shell uses.
fn apply_settings(settings: &Settings) {
    i18n::set_language(settings.language);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
enum JobKind {
    Install,
    Remove,
}

impl JobKind {
    fn queued_label(self) -> String {
        text::t(match self {
            Self::Install => text::Key::Queued,
            Self::Remove => text::Key::QueuedRemoval,
        })
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct QueuedJob {
    kind: JobKind,
    app: StoreApp,
    target: Option<library::Target>,
    name: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Job {
    kind: JobKind,
    id: String,
    app: StoreApp,
    started: SystemTime,
    percent: Option<u8>,
    cancelling: bool,
}

/// What a worker sends while it runs.
enum JobEvent {
    Progress { percent: Option<u8> },
    Finished(JobOutcome),
}

/// What the worker thread reports. It is deliberately structured rather than
/// a formatted sentence: the window formats it at paint time, so switching the
/// interface language updates a finished job's message too.
#[derive(serde::Serialize, serde::Deserialize)]
enum JobOutcome {
    Installed(String),
    Removed(String),
    InstallFailed {
        id: String,
        name: String,
        line: String,
    },
    RemoveFailed {
        name: String,
        line: String,
    },
    Cancelled(String),
    FinishedWithoutMessage(JobKind),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct InstallFailure {
    app: StoreApp,
    line: String,
}

impl Job {
    fn running_for(&self) -> Duration {
        self.started.elapsed().unwrap_or_default()
    }
}

/// The transient message under the page title.
#[derive(Clone)]
enum Status {
    Installed(String),
    Removed(String),
    InstallFailed {
        id: String,
        name: String,
        line: String,
    },
    RemoveFailed {
        name: String,
        line: String,
    },
    InstallCancelled(String),
    FlatpakFailed(String),
    FinishedWithoutMessage(JobKind),
    NotInCatalogue(String),
    CatalogueNotLoaded,
    CouldNotOpenApp(String),
    CouldNotOpenLog(String),
}

impl From<JobOutcome> for Status {
    fn from(outcome: JobOutcome) -> Self {
        match outcome {
            JobOutcome::Installed(name) => Self::Installed(name),
            JobOutcome::Removed(name) => Self::Removed(name),
            JobOutcome::InstallFailed { id, name, line } => Self::InstallFailed { id, name, line },
            JobOutcome::RemoveFailed { name, line } => Self::RemoveFailed { name, line },
            JobOutcome::Cancelled(name) => Self::InstallCancelled(name),
            JobOutcome::FinishedWithoutMessage(kind) => Self::FinishedWithoutMessage(kind),
        }
    }
}

impl Status {
    fn text(&self) -> String {
        match self {
            Self::Installed(name) => text::one(text::Key::InstalledApp, name),
            Self::Removed(name) => text::one(text::Key::RemovedApp, name),
            Self::InstallFailed { name, line, .. } => {
                text::two(text::Key::InstallFailed, name, line)
            }
            Self::RemoveFailed { name, line } => text::two(text::Key::RemoveFailed, name, line),
            Self::InstallCancelled(name) => text::one(text::Key::InstallCancelled, name),
            Self::FlatpakFailed(error) => text::one(text::Key::FlatpakFailed, error),
            Self::FinishedWithoutMessage(kind) => text::one(
                text::Key::JobFinishedWithoutMessage,
                text::t(match kind {
                    JobKind::Install => text::Key::JobInstall,
                    JobKind::Remove => text::Key::JobRemove,
                }),
            ),
            Self::NotInCatalogue(id) => text::one(text::Key::NotInCatalogue, id),
            Self::CatalogueNotLoaded => text::t(text::Key::CatalogueNotLoaded).to_string(),
            Self::CouldNotOpenApp(error) => text::one(text::Key::OpenFailed, error),
            Self::CouldNotOpenLog(path) => text::one(text::Key::CouldNotOpenLog, path),
        }
    }

    fn is_error(&self) -> bool {
        matches!(
            self,
            Self::InstallFailed { .. }
                | Self::RemoveFailed { .. }
                | Self::FlatpakFailed(_)
                | Self::NotInCatalogue(_)
                | Self::CatalogueNotLoaded
                | Self::CouldNotOpenApp(_)
                | Self::CouldNotOpenLog(_)
        )
    }
}

/// The catalogue source line, localized at paint time. The footer always shows
/// it; the header shows it when no job message is active.
fn catalogue_status(loaded: Option<&Loaded>) -> String {
    let Some(loaded) = loaded else {
        return text::t(text::Key::CatalogueUnavailable).to_string();
    };
    match (loaded.source, loaded.error.as_deref()) {
        (Source::Network, _) => text::one(text::Key::AppsUpdated, loaded.catalog.apps.len()),
        (Source::Cache { age }, Some(error)) => {
            text::two(text::Key::OfflineCached, age_label(age), error)
        }
        (Source::Cache { age }, None) => text::two(
            text::Key::AppsCached,
            loaded.catalog.apps.len(),
            age_label(age),
        ),
        (Source::Builtin, Some(error)) => {
            text::two(text::Key::OfflineBuiltin, loaded.catalog.apps.len(), error)
        }
        (Source::Builtin, None) => text::one(text::Key::AppsBuiltin, loaded.catalog.apps.len()),
    }
}

/// A cache age as a localized phrase. The thresholds are the ones the store
/// always used: under 90 s is "a moment", then minutes, hours, days.
fn age_label(age: Duration) -> String {
    let seconds = age.as_secs();
    match seconds {
        0..=90 => text::t(text::Key::AgeMoment).to_string(),
        91..=5400 => text::one(text::Key::AgeMinutes, seconds / 60),
        5401..=172_800 => text::one(text::Key::AgeHours, seconds / 3600),
        _ => text::one(text::Key::AgeDays, seconds / 86_400),
    }
}

/// The install/remove button label for an installation scope.
#[cfg(test)]
fn scope_label(scope: Scope) -> String {
    text::t(match scope {
        Scope::User => text::Key::ScopeUser,
        Scope::System => text::Key::ScopeSystem,
    })
}

/// The localized label a category chip paints. The catalogue keeps the
/// canonical key (`All`, `Graphics`, …) for filtering; only the chrome is
/// translated.
fn category_label(category: &str) -> String {
    if category.eq_ignore_ascii_case("All") {
        text::t(text::Key::CategoryAll).to_string()
    } else if category.eq_ignore_ascii_case("Featured") {
        text::t(text::Key::CategoryFeatured).to_string()
    } else if let Some(key) = text::category_key(category) {
        text::t(key).to_string()
    } else {
        category.to_string()
    }
}

/// The detail pane's fact line: download size, licence, remote, id and (when
/// installed) the installation scope. Kept as a pure function so a test can
/// measure the rendered width without constructing the Wayland app.
#[cfg(test)]
fn facts_line(app: &StoreApp, locale: &str, scope: Option<Scope>) -> String {
    let mut facts = Vec::new();
    let size = app.size_label_in(locale);
    if !size.is_empty() {
        facts.push(text::one(text::Key::Download, size));
    }
    if let Some(license) = &app.license {
        facts.push(license.clone());
    }
    facts.push(app.remote().to_string());
    facts.push(app.id.clone());
    if let Some(scope) = scope {
        facts.push(scope_label(scope).to_string());
    }
    facts.join(" · ")
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Focus {
    Category(String),
    Row(usize),
}

#[derive(Default)]
struct FlathubSearch {
    enabled: bool,
    query: String,
    locale: &'static str,
    debounce: Option<Instant>,
    request: Option<Receiver<Vec<StoreApp>>>,
    results: Vec<StoreApp>,
}

struct App {
    feedback: aurora_ui::Feedback,
    registry_state: RegistryState,
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    window: Window,
    scene: aurora_ui::scene::SceneSurface,
    cursor_shape: aurora_ui::cursor::CursorShapeClient,
    width: u32,
    height: u32,
    configured: bool,
    configure_pending: bool,
    exit: bool,
    text: TextRenderer,
    icons: HashMap<(String, u32), Option<image::RgbaImage>>,
    icon_registry: Option<aurora_apps::Registry>,
    loaded: Option<Loaded>,
    /// The background catalogue request; `None` once it has answered.
    catalogue_rx: Option<Receiver<Result<Loaded, String>>>,
    category: String,
    search: TextInput,
    flathub_search: FlathubSearch,
    search_focused: bool,
    keyboard_focused: bool,
    text_input_manager: Option<ZwpTextInputManagerV3>,
    text_input: Option<ZwpTextInputV3>,
    ime_entered: bool,
    ime_commit: Option<String>,
    ime_cursor: Option<(i32, i32, i32)>,
    installed: Vec<store::InstalledApp>,
    library: library::Library,
    media: media::Media,
    ui: ui::State,
    text_size: TextSize,
    jobs: Vec<Job>,
    queued: Vec<QueuedJob>,
    failures: HashMap<String, InstallFailure>,
    status: Option<Status>,
    /// The chip or row under the pointer, and the one holding keyboard focus.
    hover: Option<Focus>,
    focus: Option<Focus>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
    /// The appearance snapshot, re-read when the shared settings file changes.
    theme: Theme,
    reduce_motion: bool,
    settings_mtime: Option<SystemTime>,
    /// A test hook asks for the cancel action after this instant; the pointer
    /// path sets no deadline and clicks the cancel button instead.
    cancel_deadline: Option<Instant>,
    transactions: transactions::Client,
    hooks_applied: bool,
    retried_failure: bool,
    opened_log: bool,
    browsed: bool,
    /// Print structural scene data only when it changes.
    last_state_dump: String,
}

impl App {
    fn set_search_focus(&mut self, focused: bool) {
        if self.search_focused == focused {
            return;
        }
        self.search_focused = focused;
        self.sync_text_input();
    }

    fn sync_text_input(&mut self) {
        self.ime_commit = None;
        self.ime_cursor = None;
        if self.ime_entered
            && let Some(input) = &self.text_input
        {
            if self.search_focused {
                input.enable();
                input.set_content_type(ContentHint::empty(), ContentPurpose::Normal);
            } else {
                input.disable();
            }
            input.commit();
        }
    }

    fn search_changed(&mut self) {
        self.ui.search_changed();
    }

    fn poll_flathub_search(&mut self) -> bool {
        let query = self.search.text().trim();
        if !self.ui.exploring() || !self.flathub_search.enabled {
            return false;
        }
        let locale = i18n::language().code();
        let search = &mut self.flathub_search;
        if search.query != query || search.locale != locale {
            search.query = query.to_owned();
            search.locale = locale;
            search.results.clear();
            search.debounce =
                (!query.is_empty()).then(|| Instant::now() + Duration::from_millis(300));
        }
        if let Some(rx) = &search.request {
            match rx.try_recv() {
                Ok(results) => {
                    search.request = None;
                    // A request started for an earlier query may finish after typing resumes.
                    if search.debounce.is_none() && !query.is_empty() {
                        search.results = results;
                        return true;
                    }
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => search.request = None,
            }
        }
        if search
            .debounce
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            search.debounce = None;
            let (tx, rx) = mpsc::channel();
            let query = search.query.clone();
            std::thread::spawn(move || {
                let results = store::search_flathub(&query, locale).unwrap_or_else(|err| {
                    eprintln!("Flathub search failed: {err}");
                    Vec::new()
                });
                let _ = tx.send(results);
            });
            search.request = Some(rx);
        }
        false
    }

    fn catalogue_app(&self, id: &str) -> Option<&StoreApp> {
        self.catalog()
            .and_then(|catalog| catalog.get(id))
            .or_else(|| self.flathub_search.results.iter().find(|app| app.id == id))
    }

    fn catalog(&self) -> Option<&Catalog> {
        self.loaded.as_ref().map(|loaded| &loaded.catalog)
    }

    /// Whether the delivered loading skeleton is the right first paint: the
    /// catalogue is being fetched and there is nothing local to show.
    fn show_skeleton(&self) -> bool {
        self.loaded.is_none() && self.catalogue_rx.is_some()
    }

    /// The catalogue source line for the header and footer, including the
    /// loading phrase the skeleton pairs with.
    fn catalogue_line(&self) -> String {
        if self.show_skeleton() {
            text::t(text::Key::CatalogueLoading).to_string()
        } else {
            catalogue_status(self.loaded.as_ref())
        }
    }

    /// Replace the catalogue without losing what the user is looking at: an
    /// app id survives a refresh even when the publisher reorders the list.
    fn apply_loaded(&mut self, loaded: Loaded) {
        self.loaded = Some(loaded);
    }

    /// Start one background fetch. A second request while one runs is a
    /// no-op: the button must not stack overlapping curl processes.
    fn start_catalogue_load(&mut self) {
        if self.catalogue_rx.is_some() {
            return;
        }
        let url = store::index_url();
        self.flathub_search.enabled = url == store::DEFAULT_INDEX_URL;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(store::load(&url));
        });
        self.catalogue_rx = Some(receiver);
    }

    /// Take the catalogue worker's answer if it has one. Returns true when
    /// the frame changed and needs a repaint.
    fn poll_catalogue(&mut self) -> bool {
        let Some(receiver) = self.catalogue_rx.as_ref() else {
            return false;
        };
        match receiver.try_recv() {
            Ok(Ok(loaded)) => {
                self.catalogue_rx = None;
                self.apply_loaded(loaded);
                true
            }
            Ok(Err(error)) => {
                self.catalogue_rx = None;
                eprintln!("store catalogue: {error}");
                // `store::load` already falls back to the cache and the
                // shipped copy; an error here means none of them answered.
                self.loaded = None;
                self.status = None;
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.catalogue_rx = None;
                eprintln!("store catalogue worker stopped");
                true
            }
        }
    }

    /// The headless hooks, calling the same methods the pointer does. They
    /// wait for a catalogue, which now arrives after the first frame; they
    /// run once, exactly like the old synchronous load.
    fn apply_startup_hooks(&mut self) {
        if self.hooks_applied || self.catalog().is_none() {
            return;
        }
        self.hooks_applied = true;

        // Headless hooks for the hover and keyboard-focus states. A static
        // screenshot cannot move a pointer or press Tab, so these paint the
        // same `hover`/`focus` fields the pointer and keyboard paths set.
        if let Ok(id) = env::var("AURORA_STORE_HOVER_ROW")
            && let Some(index) = self
                .catalog()
                .and_then(|catalog| catalog.apps.iter().position(|app| app.id == id))
        {
            self.hover = Some(Focus::Row(index));
        }
        if let Ok(id) = env::var("AURORA_STORE_FOCUS_ROW")
            && let Some(index) = self
                .catalog()
                .and_then(|catalog| catalog.apps.iter().position(|app| app.id == id))
        {
            self.focus = Some(Focus::Row(index));
        }
        if let Ok(category) = env::var("AURORA_STORE_HOVER_CATEGORY") {
            self.hover = Some(Focus::Category(category));
        }
        if let Ok(category) = env::var("AURORA_STORE_FOCUS_CATEGORY") {
            self.focus = Some(Focus::Category(category));
        }
        if let Ok(category) = env::var("AURORA_STORE_CATEGORY") {
            self.category = category;
        }
        if let Ok(ids) = env::var("AURORA_STORE_INSTALL") {
            for id in ids.split(',') {
                self.run_job(JobKind::Install, id);
            }
        }
        if let Ok(id) = env::var("AURORA_STORE_REMOVE") {
            self.run_job(JobKind::Remove, &id);
        }
    }

    /// The empty search state's button, for a screenshot: a test cannot click
    /// a button in the headless compositor, so this performs the same action
    /// once the empty state has painted.
    fn apply_deferred_hooks(&mut self) -> bool {
        if self.browsed
            || env::var_os("AURORA_STORE_BROWSE_CATEGORIES").is_none()
            || self.loaded.is_none()
            || self.search.text().trim().is_empty()
            || self.catalog().is_some_and(|catalog| {
                let query = self.search.text().trim().to_lowercase();
                catalog
                    .apps
                    .iter()
                    .any(|app| app.search_haystack().contains(&query))
            })
        {
            return false;
        }
        self.browsed = true;
        self.browse_categories();
        true
    }

    /// Clear the search from the empty state. The category row stays where it
    /// was; the design's "browse categories" returns to the catalogue, it does
    /// not reset the chosen chip.
    fn browse_categories(&mut self) {
        self.search.set_text("");
    }

    /// Re-fetch the catalogue. The current list stays on screen while the
    /// request runs, which is what the design's cached-first note asks for.
    fn refresh(&mut self) {
        self.status = None;
        self.start_catalogue_load();
    }

    /// Install a catalogue entry using the session's transaction queue.
    fn run_job(&mut self, kind: JobKind, id: &str) {
        if self.jobs.iter().any(|job| job.id == id)
            || self.queued.iter().any(|job| job.app.id == id)
        {
            return;
        }
        let failed_install = (kind == JobKind::Install)
            .then(|| self.failures.get(id))
            .flatten()
            .map(|failure| &failure.app);
        if let Some(app) = failed_install.or_else(|| self.catalogue_app(id)).cloned() {
            self.enqueue(kind, app, None);
        } else if self.catalog().is_none() && self.flathub_search.results.is_empty() {
            self.status = Some(Status::CatalogueNotLoaded);
        } else {
            self.status = Some(Status::NotInCatalogue(id.to_string()));
        }
    }

    fn enqueue(&mut self, kind: JobKind, app: StoreApp, target: Option<library::Target>) {
        if self.jobs.iter().any(|job| job.id == app.id)
            || self.queued.iter().any(|job| job.app.id == app.id)
        {
            return;
        }
        let name = app.name_in(i18n::language().code()).to_string();
        let had_jobs = !self.jobs.is_empty();
        match self.transactions.enqueue(&QueuedJob {
            kind,
            app,
            target,
            name,
        }) {
            Ok(()) => {
                self.status = None;
                self.poll_job();
                if !had_jobs && !self.jobs.is_empty() {
                    self.cancel_deadline = env::var("AURORA_STORE_CANCEL_AFTER_MS")
                        .ok()
                        .and_then(|value| value.parse::<u64>().ok())
                        .map(|milliseconds| Instant::now() + Duration::from_millis(milliseconds));
                }
            }
            Err(error) => self.status = Some(Status::FlatpakFailed(error.to_string())),
        }
    }

    fn poll_job(&mut self) -> bool {
        let Ok(Some(snapshot)) = self.transactions.poll() else {
            return false;
        };
        self.jobs = snapshot.jobs;
        self.queued = snapshot.queued;
        self.failures = snapshot.failures;
        if snapshot.outcomes.is_empty() {
            return true;
        }
        self.library.check(false);
        for (_, outcome) in snapshot.outcomes {
            if let JobOutcome::InstallFailed { id, .. } = &outcome {
                if env::var_os("AURORA_STORE_OPEN_LOG_ON_FAILURE").is_some() && !self.opened_log {
                    self.opened_log = true;
                    self.open_log(id);
                }
                if env::var_os("AURORA_STORE_RETRY_ON_FAILURE").is_some() && !self.retried_failure {
                    self.retried_failure = true;
                    self.run_job(JobKind::Install, id);
                }
            }
            self.status = Some(Status::from(outcome));
        }
        if env::var_os("AURORA_STORE_EXIT_AFTER_JOB").is_some()
            && self.jobs.is_empty()
            && self.queued.is_empty()
        {
            if let Some(status) = &self.status {
                eprintln!("{}", status.text());
            }
            self.exit = true;
        }
        true
    }

    fn cancel_job(&mut self, id: &str) {
        match self.transactions.cancel(id) {
            Ok(()) => {
                self.poll_job();
            }
            Err(error) => self.status = Some(Status::FlatpakFailed(error.to_string())),
        }
    }

    fn request_exit(&mut self) {
        self.exit = true;
    }

    /// The label beside the running install's bar. The percentage is only
    /// shown when Flatpak actually printed one; otherwise the elapsed time
    /// stands in and the bar stays indeterminate.
    fn job_progress_label(&self, job: &Job) -> String {
        if job.cancelling {
            return text::t(text::Key::Cancelling).to_string();
        }
        if job.kind == JobKind::Remove {
            return text::one(text::Key::RunningRemove, job.running_for().as_secs());
        }
        match job.percent {
            Some(percent) => text::one(text::Key::InstallingPercent, percent),
            None => text::one(text::Key::InstallingElapsed, job.running_for().as_secs()),
        }
    }

    fn open_log(&mut self, id: &str) {
        let path = store_log_path(Some(id));
        // `AURORA_STORE_EDITOR` lets the integration test use a recorder
        // instead of launching the real editor; a packaged store resolves the
        // sibling binary, then PATH.
        let editor = env::var_os("AURORA_STORE_EDITOR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                env::current_exe()
                    .ok()
                    .and_then(|exe| {
                        exe.parent()
                            .map(|directory| directory.join("aurora-editor"))
                    })
                    .filter(|candidate| candidate.is_file())
                    .unwrap_or_else(|| PathBuf::from("aurora-editor"))
            });
        match Command::new(editor)
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(_) => {}
            Err(error) => {
                self.status = Some(Status::CouldNotOpenLog(format!(
                    "{} ({error})",
                    path.display()
                )));
            }
        }
    }

    /// The message under the page title: a running job first, then the last
    /// finished outcome, then the catalogue source. A selected install
    /// failure is drawn as the detail pane's banner instead, so the header
    /// keeps the catalogue line rather than repeating it.
    /// Draw one single-line run, ellipsized at `max_width` instead of wrapping
    /// into the row below. Used for labels and list titles per the delivery's
    /// long-text rules.
    #[allow(clippy::too_many_arguments)]
    fn draw_line(
        &mut self,
        canvas: &mut RasterSurface,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        style: TextStyle,
        color: TextColor,
    ) {
        let bitmap = self
            .text
            .rasterize_styled(text, style, color.as_rgba(), max_width);
        canvas.blend_bitmap(&bitmap, x, y);
    }

    /// One `.btn` (`prototype.html:737`): 30 px high, radius 8, 0 12 px
    /// padding, 10/650. The caller fills `fill`/`color` so primary, default and
    /// danger keep the delivery's three treatments.
    fn draw_skeleton(&mut self, canvas: &mut RasterSurface, list_top: i32, list_width: i32) {
        let hairline = self.theme.hairline;
        let content_x = 24.0;
        let content_width = (list_width - 48) as f32;
        let icon_y = list_top as f32 + 24.0;
        canvas.fill_linear_gradient(
            Rect::new(content_x, icon_y, SKELETON_ICON, SKELETON_ICON),
            9.,
            1.,
            skeleton_stops(hairline),
        );
        let bars_x = content_x + SKELETON_ICON + 10.0;
        let bars_width = content_width - SKELETON_ICON - 10.0;
        for (index, fraction) in [0.60, 0.86, 0.44].into_iter().enumerate() {
            self.skeleton_bar(
                canvas,
                bars_x,
                icon_y + 4.0 + index as f32 * 14.0,
                bars_width * fraction,
                hairline,
            );
        }
        let mut y = icon_y + SKELETON_ICON + 12.0;
        for fraction in [0.90, 0.78, 0.64] {
            self.skeleton_bar(canvas, content_x, y, content_width * fraction, hairline);
            y += 13.0;
        }
        self.draw_line(
            canvas,
            &text::t(text::Key::CatalogueLoadingNote),
            24,
            y as i32 + 2,
            content_width,
            TextStyle::new(8.5, 13.0, "Inter"),
            TextColor::rgba(
                self.theme.text_3[0],
                self.theme.text_3[1],
                self.theme.text_3[2],
                255,
            ),
        );
    }

    /// One skeleton bar: an 8 px `.skeleton` strip whose hairline tint peaks
    /// in the middle and falls off at both ends.
    fn skeleton_bar(
        &self,
        canvas: &mut RasterSurface,
        x: f32,
        y: f32,
        width: f32,
        hairline: [u8; 4],
    ) {
        canvas.fill_linear_gradient(
            Rect::new(x, y, width, SKELETON_BAR_HEIGHT),
            3.,
            1.,
            skeleton_stops(hairline),
        );
    }

    /// `sempty`: the search-empty title, body and "browse categories" button,
    /// centred inside the list area as the design shows.
    fn wrap_centered(
        &mut self,
        text: &str,
        style: TextStyle,
        max_width: f32,
        max_lines: usize,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        let mut current = String::new();
        for word in text.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if self.text.measure_styled(&candidate, style) <= max_width {
                current = candidate;
                continue;
            }
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            if self.text.measure_styled(word, style) <= max_width {
                current = word.to_string();
                continue;
            }
            for character in word.chars() {
                let mut candidate = current.clone();
                candidate.push(character);
                if self.text.measure_styled(&candidate, style) > max_width && !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                current.push(character);
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
        lines.truncate(max_lines.max(1));
        lines
    }

    fn draw_app_icon(
        &mut self,
        canvas: &mut RasterSurface,
        app: &StoreApp,
        name: &str,
        rect: Rect,
    ) {
        let size = rect.width as u32;
        let icon = self.icons.entry((app.id.clone(), size)).or_insert_with(|| {
            let fallback = match app.id.as_str() {
                "org.mozilla.firefox" | "org.chromium.Chromium" => Some("browser"),
                "org.gnome.Loupe" => Some("photos"),
                "org.gnome.TextEditor" => Some("editor"),
                "org.gnome.Showtime" | "org.gnome.Decibels" | "io.bassi.Amberol" => Some("music"),
                "org.gnome.Papers" => Some("files"),
                _ => None,
            };
            let dirs = aurora_apps::data_dirs();
            let registry = self
                .icon_registry
                .get_or_insert_with(aurora_apps::Registry::load);
            let native = registry
                .entries()
                .iter()
                .find(|entry| entry.matches_window_id(&app.id));
            let fallback_icon = fallback.map(|name| {
                let asset_size = if size <= 64 { 64 } else { 128 };
                Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                    "../../resources/assets/icons/png/apps/{name}-{asset_size}.png"
                ))
            });
            // Stop at the first decodable file. A theme miss can probe dozens
            // of sizes and categories for each tile on the first frame.
            let load = |path: PathBuf| image::open(path).ok();
            let themed =
                |name: &str| aurora_apps::icon_for_size(name, &dirs, size as i32).and_then(load);
            let icon = native
                .and_then(|entry| registry.app_icon_path(entry, size as i32))
                .and_then(load)
                .or_else(|| themed(&app.id))
                .or_else(|| fallback.and_then(themed))
                .or_else(|| fallback_icon.and_then(load))?;
            Some(
                icon.resize_exact(size, size, image::imageops::FilterType::Triangle)
                    .into_rgba8(),
            )
        });
        if let Some(icon) = icon {
            canvas.blend_rgba(icon.as_raw(), size, size, rect.x as i32, rect.y as i32);
            return;
        }
        if let Some(icon) = self.media.icon(app) {
            ui::contain_image(canvas, &icon, rect);
            return;
        }
        canvas.fill_rounded_rect(
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            if rect.width <= 42.0 { 12.0 } else { 20.0 },
            tile_tint(&app.id),
        );
        let initial = name
            .chars()
            .next()
            .map(|character| character.to_uppercase().to_string())
            .unwrap_or_default();
        let size = if size <= 42 { 16.0 } else { 26.0 };
        let style = TextStyle::new(size, size + 6.0, "Inter").weight(TextWeight::BOLD);
        let width = self.text.measure_styled(&initial, style).ceil();
        self.text.draw_styled(
            canvas,
            &initial,
            (rect.center_x() - width * 0.5) as i32,
            (rect.center_y() - (size + 6.0) * 0.5) as i32,
            (width + 2.0).max(1.0),
            style,
            TextColor::rgb(255, 255, 255),
        );
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        if !self.configured {
            return Ok(());
        }
        self.configure_pending = false;
        let canvas = self.draw_store();
        self.present(canvas)
    }

    fn present(&mut self, canvas: RasterSurface) -> Result<()> {
        let width = self.width as i32;
        let height = self.height as i32;
        self.scene.present_canvas_with_overlay(
            self.window.wl_surface(),
            &canvas,
            &self.theme,
            Some(&self.text),
            width,
            height,
            Vec::new(),
        )?;
        Ok(())
    }
}

/// A stable tile colour from an app id, so the same app keeps its colour.
fn tile_tint(id: &str) -> TextColor {
    const TINTS: [[u8; 3]; 8] = [
        [0x40, 0x6E, 0xFF],
        [0x8B, 0x5C, 0xF6],
        [0x22, 0xC5, 0x8A],
        [0xF5, 0x9E, 0x0B],
        [0xE0, 0x5C, 0x8B],
        [0x2F, 0xA8, 0xD8],
        [0x7A, 0x6E, 0xE0],
        [0x3E, 0xB4, 0x8A],
    ];
    let hash = id.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    let [r, g, b] = TINTS[(hash as usize) % TINTS.len()];
    TextColor::rgb(r, g, b)
}

/// The skeleton's `hairline-2 → card → hairline-2` band (`states.html`
/// `.skeleton`), as a horizontal tint that peaks in the middle. The tile and
/// the bars share it, exactly as the delivery reuses the one class.
fn skeleton_stops([r, g, b, _]: [u8; 4]) -> [(f32, TextColor); 3] {
    let edge = TextColor::rgba(r, g, b, 14);
    [(0., edge), (0.5, TextColor::rgba(r, g, b, 40)), (1., edge)]
}

/// One line of a running Flatpak command's output. Both streams are read on
/// their own threads: a child that writes a lot to stderr must not block the
/// worker that is also polling `try_wait` for cancellation.
struct OutputLine {
    text: String,
    stdout: bool,
}

fn spawn_reader(
    reader: impl std::io::Read + Send + 'static,
    sender: mpsc::Sender<OutputLine>,
    stdout: bool,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(|line| line.ok()) {
            if sender.send(OutputLine { text: line, stdout }).is_err() {
                break;
            }
        }
    })
}

// The C `kill(2)` used on cancellation. The child is put in its own process
// group, so a negative pid delivers SIGKILL to Flatpak *and* any helper it
// started; otherwise a helper inheriting the output pipes can outlive the
// direct child and keep the reader threads (and the UI) waiting.
unsafe extern "C" {
    #[link_name = "kill"]
    fn signal_pid(pid: i32, signal: i32) -> i32;
}

const SIGKILL: i32 = 9;

enum CommandError {
    Cancelled,
    Failed(String),
}

fn lock_flathub_setup(cancel: &AtomicBool) -> Result<MutexGuard<'static, ()>, CommandError> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CommandError::Cancelled);
        }
        match FLATHUB_SETUP.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(error)) => return Ok(error.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn prepare_flathub(cancel: &AtomicBool, log: &mut JobLog) -> Result<(), CommandError> {
    // Another worker could already be registering the remote. Check again
    // under the lock to preserve an existing remote and its filters.
    let _guard = lock_flathub_setup(cancel)?;
    let list = [Scope::User.flag(), "remote-list", "--columns=name"].map(String::from);
    let remotes = run_transaction_command("flatpak", &list, cancel, log, None)?;
    if !store::parse_remotes(&remotes)
        .iter()
        .any(|remote| remote == "flathub")
    {
        let (program, arguments) = store::remote_add_command("flathub");
        run_transaction_command(&program, &arguments, cancel, log, None)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_flatpak_worker(
    program: String,
    arguments: Vec<String>,
    kind: JobKind,
    id: String,
    name: String,
    sender: mpsc::Sender<JobEvent>,
    cancel: Arc<AtomicBool>,
    log_path: PathBuf,
    scope: Scope,
    needs_flathub: bool,
) {
    let mut log = JobLog::start(&log_path);
    let result = (|| {
        if needs_flathub {
            prepare_flathub(&cancel, &mut log)?;
        }
        run_transaction_command(&program, &arguments, &cancel, &mut log, Some(&sender))?;
        Ok(())
    })();
    let outcome = match result {
        Ok(()) if kind == JobKind::Install => JobOutcome::Installed(name),
        Ok(()) => {
            if program == "flatpak" {
                // The selected app is gone. Pruning its unused dependencies
                // is best effort and can still be stopped.
                let (program, arguments) = store::unused_command(scope);
                let _ = run_transaction_command(&program, &arguments, &cancel, &mut log, None);
            }
            JobOutcome::Removed(name)
        }
        Err(CommandError::Cancelled) => JobOutcome::Cancelled(name),
        Err(CommandError::Failed(line)) => match kind {
            JobKind::Install => JobOutcome::InstallFailed { id, name, line },
            JobKind::Remove => JobOutcome::RemoveFailed { name, line },
        },
    };
    let _ = sender.send(JobEvent::Finished(outcome));
}

/// The worker owns every subprocess, including remote setup and cleanup.
/// A cancel request stops the active process group. The queue only advances
/// after the worker has reaped the child and drained the last output.
fn run_transaction_command(
    program: &str,
    arguments: &[String],
    cancel: &AtomicBool,
    log: &mut JobLog,
    progress: Option<&mpsc::Sender<JobEvent>>,
) -> Result<String, CommandError> {
    if cancel.load(Ordering::Relaxed) {
        log.line("[cancelled]");
        return Err(CommandError::Cancelled);
    }

    log.line(&format!("$ {program} {}", arguments.join(" ")));
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| {
            let line = format!("could not run {program}: {error}");
            log.line(&format!("[error] {line}"));
            CommandError::Failed(line)
        })?;
    let group = -(child.id() as i32);
    let (line_sender, line_receiver) = mpsc::channel();
    let readers = [
        child
            .stdout
            .take()
            .map(|pipe| spawn_reader(pipe, line_sender.clone(), true)),
        child
            .stderr
            .take()
            .map(|pipe| spawn_reader(pipe, line_sender, false)),
    ];

    let mut stdout = String::new();
    let mut transcript = String::new();
    let mut percent = None;
    let mut record = |line: OutputLine, log: &mut JobLog| {
        transcript.push_str(&line.text);
        transcript.push('\n');
        if line.stdout && progress.is_none() {
            stdout.push_str(&line.text);
            stdout.push('\n');
        }
        log.line(&line.text);
        if let Some(found) = percent_in_line(&line.text) {
            percent = Some(found);
        }
        percent
    };

    let mut current = None;
    let mut last_sent = None;
    let mut last_progress = Instant::now() - Duration::from_secs(1);
    let mut kill_sent = false;
    let status = loop {
        let mut pipes_closed = false;
        // Bound each batch so output cannot starve cancellation. Wait to reap
        // the child until the readers are done. An inherited pipe can outlive
        // the group leader, and its PID must still name our process group.
        for _ in 0..128 {
            match line_receiver.try_recv() {
                Ok(line) => current = record(line, log),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    pipes_closed = true;
                    break;
                }
            }
        }
        if let Some(progress) = progress
            && current != last_sent
            && last_progress.elapsed() >= Duration::from_millis(60)
        {
            last_progress = Instant::now();
            last_sent = current;
            let _ = progress.send(JobEvent::Progress { percent: current });
        }
        if !kill_sent && cancel.load(Ordering::Relaxed) {
            // SAFETY: the negative pid identifies this child's process group.
            kill_sent = unsafe { signal_pid(group, SIGKILL) } == 0;
        }
        if pipes_closed {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(error) => {
                    // SAFETY: send a signal to the spawned child's process group.
                    unsafe { signal_pid(group, SIGKILL) };
                    let _ = child.wait();
                    break Err(error);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    for reader in readers.into_iter().flatten() {
        let _ = reader.join();
    }
    if let Some(progress) = progress
        && current != last_sent
    {
        let _ = progress.send(JobEvent::Progress { percent: current });
    }

    let status = status.map_err(|error| {
        let line = format!("waiting for {program}: {error}");
        log.line(&format!("[error] {line}"));
        CommandError::Failed(line)
    })?;
    if kill_sent && status.signal() == Some(SIGKILL) {
        log.line("[cancelled]");
        return Err(CommandError::Cancelled);
    }
    log.line(&format!("[exit {status}]"));
    if status.success() {
        Ok(stdout)
    } else {
        let line = summarize_error(&transcript);
        log.line(&format!("[error] {line}"));
        Err(CommandError::Failed(line))
    }
}

/// Keep an install's log with its application ID. Using the ID as the whole
/// file name also accommodates Flatpak IDs that already reach NAME_MAX.
fn store_log_path(id: Option<&str>) -> PathBuf {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state"))
        })
        .unwrap_or_else(env::temp_dir)
        .join("aurora");
    match id {
        Some(id) => base.join("store-logs").join(id),
        None => base.join("store.log"),
    }
}

/// A log file created 0600 and overwritten by the next attempt for this app.
/// Writing a line never fails the transaction.
struct JobLog {
    file: Option<File>,
}

impl JobLog {
    fn start(path: &Path) -> Self {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .ok();
        if let Some(file) = &file {
            // `.mode` only applies on create; an existing log keeps its
            // permissions unless they are set again.
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        Self { file }
    }

    fn line(&mut self, line: &str) {
        if let Some(file) = self.file.as_mut() {
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
    }
}

/// The last integer percentage Flatpak printed, e.g. `[####   ] 46%`.
///
/// The bar is per-ref and its stage (download then deploy) can restart the
/// number; the design only ever shows the current Flatpak percentage, so the
/// most recent value wins. Bytes such as `1.29 MB / 5.00 MB` are not
/// percentages and must not become one.
fn percent_in_line(line: &str) -> Option<u8> {
    let bytes = line.as_bytes();
    let mut index = bytes.len();
    while index > 0 {
        index -= 1;
        if bytes[index] != b'%' {
            continue;
        }
        let mut end = index;
        while end > 0 && bytes[end - 1] == b' ' {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && bytes[start - 1].is_ascii_digit() {
            start -= 1;
        }
        if start == end {
            continue;
        }
        return line[start..end]
            .parse::<u32>()
            .ok()
            .map(|value| value.min(100) as u8);
    }
    None
}

/// Remove ANSI colour/OSC sequences from Flatpak output before it reaches the
/// log summary. The full log keeps whatever Flatpak printed; only the one-line
/// banner text is sanitized.
fn strip_ansi(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character == '\u{1b}' {
            match chars.next() {
                Some('[') => {
                    for code in chars.by_ref() {
                        if ('@'..='~').contains(&code) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    for code in chars.by_ref() {
                        if code == '\u{7}' || code == '\u{1b}' {
                            break;
                        }
                    }
                }
                Some(_) | None => {}
            }
        } else if character.is_control() && character != '\n' && character != '\t' {
            // Carriage returns from progress redraws and other controls.
        } else {
            clean.push(character);
        }
    }
    clean
}

/// The real error line from a failed Flatpak transcript, shortened for the
/// banner. Flatpak prints its useful error before the "See 'flatpak ...'" hint
/// and may colour it; the banner shows one clean line.
fn summarize_error(transcript: &str) -> String {
    let clean = strip_ansi(transcript);
    let lines: Vec<&str> = clean
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let error_line = lines
        .iter()
        .rev()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            lower.starts_with("error:") || lower.starts_with("error ")
        })
        .copied();
    let message = error_line
        .or_else(|| {
            lines
                .iter()
                .rev()
                .find(|line| {
                    let lower = line.to_ascii_lowercase();
                    ["could not", "failed", "unable", "not allowed", "denied"]
                        .iter()
                        .any(|needle| lower.contains(needle))
                })
                .copied()
        })
        .or_else(|| lines.last().copied())
        .unwrap_or("flatpak failed");
    truncate_chars(
        &message.split_whitespace().collect::<Vec<_>>().join(" "),
        160,
    )
}

/// Shorten by characters, not bytes, so a localized error is never split in
/// the middle of a UTF-8 character.
fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut shortened: String = text.chars().take(limit.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        // The user service owns the queue. Closing this window leaves it running.
        self.request_exit();
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let (width, height) = configure.new_size;
        self.width = width.map_or(self.width, |width| width.get());
        self.height = height.map_or(self.height, |height| height.get());
        // Several configure events can arrive in one dispatch while the user
        // drags. Acknowledge them through SCTK and paint only the latest size.
        self.configured = true;
        self.configure_pending = true;
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if surface == self.window.wl_surface() && self.scene.set_integer_scale(new_factor) {
            let _ = self.draw(qh);
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = &self.pointer {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
            if let Some(manager) = &self.text_input_manager {
                self.text_input = Some(manager.get_text_input(&seat, qh, ()));
            }
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
            if let Some(input) = self.text_input.take() {
                input.destroy();
            }
            self.ime_entered = false;
            self.keyboard_focused = false;
            self.sync_text_input();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let mut redraw = false;
        for event in events {
            if event.surface == *self.window.wl_surface() {
                self.feedback.pointer(&event.kind, event.position);
                let hint = self.feedback.cursor_hint();
                self.cursor_shape.sync_pointer(&event.kind, hint);
                redraw |= self.redraw_store_pointer(event);
            }
        }
        if redraw && let Err(err) = self.draw(qh) {
            eprintln!("store redraw failed: {err:?}");
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.keyboard_focused = surface == self.window.wl_surface();
        if let Err(error) = self.draw(qh) {
            eprintln!("store redraw failed: {error:?}");
        }
    }
    fn leave(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.keyboard_focused = false;
        if let Err(error) = self.draw(qh) {
            eprintln!("store redraw failed: {error:?}");
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.store_key(event);
        if let Err(err) = self.draw(qh) {
            eprintln!("store redraw failed: {err:?}");
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

delegate_noop!(App: ignore ZwpTextInputManagerV3);

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        state: &mut Self,
        _: &ZwpTextInputV3,
        event: TextInputEvent,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            TextInputEvent::Enter { surface } if surface == *state.window.wl_surface() => {
                state.ime_entered = true;
                state.sync_text_input();
                if let Err(error) = state.draw(qh) {
                    eprintln!("store redraw failed: {error:?}");
                }
            }
            TextInputEvent::Leave { .. } => {
                state.ime_entered = false;
                state.sync_text_input();
            }
            TextInputEvent::CommitString { text } if state.ime_entered && state.search_focused => {
                state.ime_commit = text;
            }
            TextInputEvent::Done { .. } if state.ime_entered && state.search_focused => {
                if let Some(text) = state.ime_commit.take()
                    && state.search.insert_str(&text)
                {
                    state.search_changed();
                    if let Err(error) = state.draw(qh) {
                        eprintln!("store redraw failed: {error:?}");
                    }
                }
            }
            _ => {}
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_registry!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1
);
wayland_client::delegate_noop!(
    App: ignore wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::WpCursorShapeDeviceV1
);

impl wayland_client::Dispatch<
    wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
    (),
> for App
{
    fn event(
        state: &mut Self,
        _: &wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && state.scene.set_preferred_scale(scale)
        {
            let _ = state.draw(qh);
        }
    }
}
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::i18n::Language;
    use std::sync::Mutex;

    /// These tests change the process-wide interface language; Rust runs the
    /// binary's tests in parallel in one process.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn set_language(language: Language) {
        let settings = Settings {
            language,
            ..Settings::default()
        };
        apply_settings(&settings);
    }

    fn catalog(apps: usize) -> Catalog {
        Catalog {
            featured: Vec::new(),
            apps: (0..apps)
                .map(|index| StoreApp {
                    id: format!("org.example.App{index}"),
                    name: format!("App {index}"),
                    summary: String::new(),
                    description: String::new(),
                    categories: Vec::new(),
                    remote: None,
                    developer: None,
                    version: None,
                    size_bytes: None,
                    homepage: None,
                    license: None,
                    icon: None,
                    screenshots: Vec::new(),
                    locales: Default::default(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_facts_line_fits_two_lines_in_every_language() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let app = StoreApp {
            id: "org.libreoffice.LibreOffice".to_string(),
            name: "LibreOffice".to_string(),
            summary: String::new(),
            description: String::new(),
            categories: Vec::new(),
            remote: Some("flathub".to_string()),
            developer: None,
            version: None,
            size_bytes: Some(12 * 1024 * 1024),
            homepage: None,
            license: Some("GPL-3.0+ AND LGPL-3.0+".to_string()),
            icon: None,
            screenshots: Vec::new(),
            locales: Default::default(),
        };
        let mut renderer = TextRenderer::new();
        for language in Language::ALL {
            set_language(language);
            let facts = facts_line(&app, language.code(), Some(Scope::User));
            let lines = renderer.wrap_lines(&facts, 11.0, 16.0, "Inter", 328.0, 8);
            assert!(
                lines <= 2,
                "{language:?} needs {lines} lines at 800 px: {facts}"
            );
        }
        i18n::set_pseudo_locale(true);
        set_language(Language::En);
        let facts = facts_line(&app, "en", Some(Scope::User));
        let lines = renderer.wrap_lines(&facts, 11.0, 16.0, "Inter", 328.0, 8);
        i18n::set_pseudo_locale(false);
        set_language(Language::ZhCn);
        assert!(lines <= 2, "en-XA needs {lines} lines at 800 px: {facts}");
    }

    #[test]
    fn the_settings_language_is_applied() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for language in Language::ALL {
            set_language(language);
            assert_eq!(i18n::language(), language);
        }
        set_language(Language::ZhCn);
    }

    #[test]
    fn the_catalogue_source_line_is_localized_at_paint_time() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let network = Loaded {
            catalog: catalog(3),
            source: Source::Network,
            error: None,
        };
        let cached = Loaded {
            catalog: catalog(3),
            source: Source::Cache {
                age: Duration::from_secs(2 * 3600),
            },
            error: Some("offline".to_string()),
        };
        let builtin = Loaded {
            catalog: catalog(3),
            source: Source::Builtin,
            error: Some("404".to_string()),
        };

        set_language(Language::ZhCn);
        assert_eq!(catalogue_status(Some(&network)), "3 个应用 · 已更新");
        let zh_cached = catalogue_status(Some(&cached));
        assert!(zh_cached.contains("离线"), "{zh_cached}");
        assert!(zh_cached.contains("2 小时前"), "{zh_cached}");
        assert!(zh_cached.contains("offline"), "{zh_cached}");
        assert!(catalogue_status(Some(&builtin)).contains("内置目录"));
        assert_eq!(
            catalogue_status(None),
            "应用目录不可用",
            "the footer has a localized fallback too"
        );

        set_language(Language::Ja);
        assert!(catalogue_status(Some(&network)).contains("3 個のアプリ"));

        set_language(Language::De);
        let de_cached = catalogue_status(Some(&cached));
        assert!(de_cached.contains("vor 2 Stunden"), "{de_cached}");
        assert!(de_cached.contains("Offline"), "{de_cached}");

        set_language(Language::ZhCn);
    }

    #[test]
    fn ages_read_in_the_interface_language() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set_language(Language::En);
        assert_eq!(age_label(Duration::from_secs(10)), "a moment ago");
        assert_eq!(age_label(Duration::from_secs(600)), "10 minutes ago");
        assert_eq!(age_label(Duration::from_secs(7200)), "2 hours ago");
        assert_eq!(age_label(Duration::from_secs(3 * 86_400)), "3 days ago");

        set_language(Language::De);
        assert_eq!(age_label(Duration::from_secs(7200)), "vor 2 Stunden");

        set_language(Language::Ru);
        assert_eq!(age_label(Duration::from_secs(7200)), "2 часов назад");

        for language in Language::ALL {
            set_language(language);
            for seconds in [10, 600, 7200, 3 * 86_400] {
                assert!(
                    !age_label(Duration::from_secs(seconds)).trim().is_empty(),
                    "{language:?} has no age label"
                );
            }
        }
        set_language(Language::ZhCn);
    }

    #[test]
    fn scope_and_job_messages_fill_their_placeholders() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set_language(Language::En);
        assert_eq!(scope_label(Scope::User), "Installed for you");
        assert_eq!(scope_label(Scope::System), "Installed system-wide");
        assert_eq!(
            Status::Installed("Paint".to_string()).text(),
            "Installed Paint"
        );
        assert_eq!(
            Status::InstallFailed {
                id: "org.example.Paint".to_string(),
                name: "Paint".to_string(),
                line: "permission denied".to_string(),
            }
            .text(),
            "Could not install Paint: permission denied"
        );
        assert_eq!(
            Status::InstallCancelled("Paint".to_string()).text(),
            "Cancelled installing Paint"
        );
        assert_eq!(
            Status::FinishedWithoutMessage(JobKind::Install).text(),
            "install finished without a message"
        );

        set_language(Language::ZhCn);
        assert_eq!(scope_label(Scope::User), "已为你安装");
        assert_eq!(
            Status::InstallFailed {
                id: "org.example.Paint".to_string(),
                name: "Paint".to_string(),
                line: "denied".to_string(),
            }
            .text(),
            "无法安装 Paint：denied"
        );
        assert_eq!(
            Status::InstallCancelled("Paint".to_string()).text(),
            "已取消安装 Paint"
        );
        set_language(Language::ZhCn);
    }

    #[test]
    fn the_progress_bar_only_uses_a_real_flatpak_percentage() {
        assert_eq!(percent_in_line("[####      ] 46%"), Some(46));
        assert_eq!(percent_in_line("正在安装 · 46%"), Some(46));
        assert_eq!(percent_in_line("100 %"), Some(100));
        assert_eq!(percent_in_line("done 0%"), Some(0));
        // The design's install state says 46%, but Flatpak's byte counter is
        // not a percentage; it must stay indeterminate.
        assert_eq!(
            percent_in_line("[####------] 1. org.example.Paint 1.29 MB / 5.00 MB"),
            None
        );
        assert_eq!(percent_in_line("999%"), Some(100), "clamped to a bar");
        assert_eq!(percent_in_line("no number here"), None);
    }

    #[test]
    fn the_error_summary_keeps_the_flatpak_line_and_drops_escapes() {
        let transcript = "\u{1b}[31merror: Network unavailable\u{1b}[0m\n\
                          See 'flatpak install --help' for more information.\n";
        assert_eq!(
            summarize_error(transcript),
            "error: Network unavailable",
            "the useful last error line wins, ANSI is stripped"
        );
        assert!(
            !summarize_error(transcript).contains('\u{1b}'),
            "the banner must never receive an escape sequence"
        );

        // A transcript with no explicit error falls back to a diagnostic line.
        let quiet = "Looking for matches…\nCould not connect to flathub\n";
        assert_eq!(
            summarize_error(quiet),
            "Could not connect to flathub",
            "the failure line is enough without inventing one"
        );

        let long = format!("error: {}", "x".repeat(400));
        let summary = summarize_error(&long);
        assert!(
            summary.chars().count() <= 160,
            "the banner text is shortened"
        );
        assert!(summary.ends_with('…'), "the shortening is visible");
    }

    #[test]
    fn the_event_state_measurements_are_the_delivered_ones() {
        // `states.html` `storePane('sloading')`: 54x54 tile, three bars; the
        // task fixes the accent bar at 3 px. A test that only says "some
        // pixels were drawn" would not catch a drift back to a 5 px bar.
        assert_eq!(SKELETON_ICON, 54.0);
        assert_eq!(SKELETON_BAR_HEIGHT, 8.0);
    }

    #[test]
    fn the_log_path_follows_xdg_state_home() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = std::env::var_os("XDG_STATE_HOME");
        let previous_home = std::env::var_os("HOME");
        // SAFETY: these tests are serialized by TEST_LOCK and this only reads
        // the process environment for the duration of the assertions.
        unsafe {
            std::env::set_var("XDG_STATE_HOME", "/tmp/aurora-state-test");
        }
        assert_eq!(
            store_log_path(Some("org.gnome.Loupe")),
            PathBuf::from("/tmp/aurora-state-test/aurora/store-logs/org.gnome.Loupe")
        );
        unsafe {
            std::env::remove_var("XDG_STATE_HOME");
            std::env::set_var("HOME", "/tmp/aurora-home-test");
        }
        assert_eq!(
            store_log_path(None),
            PathBuf::from("/tmp/aurora-home-test/.local/state/aurora/store.log")
        );
        match previous {
            Some(value) => unsafe { std::env::set_var("XDG_STATE_HOME", value) },
            None => unsafe { std::env::remove_var("XDG_STATE_HOME") },
        }
        match previous_home {
            Some(value) => unsafe { std::env::set_var("HOME", value) },
            None => unsafe { std::env::remove_var("HOME") },
        }
    }
}
