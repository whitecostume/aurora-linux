//! Aurora's first-run wizard.
//!
//! On the first login of a freshly installed system this walks the user through
//! the three choices that cannot be made for them — language, keyboard layout
//! and appearance — and then records that setup is complete. It is an ordinary
//! Wayland client: the compositor starts it instead of the shell, so nothing
//! else is on screen and no app can receive input until setup finishes.
//!
//! Two modes:
//!
//! - the wizard itself (default), which needs a compositor;
//! - `--apply-plan <file> --destdir <root>`, which writes the machine-wide
//!   parts (`/etc/locale.conf`, `/etc/vconsole.conf`, `/etc/hostname`). The
//!   installer can use it for a staged root; it is also how the integration
//!   test checks the layout without touching the host.
//!
//! The wizard deliberately does not create the user account: on an installed
//! system the account already exists (the one logging in), and the installer
//! creates it with `useradd --root` before the first boot. Writing `useradd`
//! calls from a GUI would be a privilege path with no reason to exist.

use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use aurora_common::settings::Settings;
use aurora_text::{RasterSurface, TextColor, TextRenderer, TextWeight};
use aurora_ui::{
    Region,
    cursor::CursorShapeClient,
    scene::{CursorHint, SceneSurface},
};
use serde::{Deserialize, Serialize};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, QueueHandle, delegate_noop,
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
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

/// Locales the wizard offers. A real image ships every locale in glibc; the
/// wizard only lists the ones we can actually configure end to end.
const LANGUAGES: &[(&str, &str)] = &[
    ("en_US.UTF-8", "English (United States)"),
    ("en_GB.UTF-8", "English (United Kingdom)"),
    ("zh_CN.UTF-8", "Chinese (Simplified)"),
    ("zh_TW.UTF-8", "Chinese (Traditional)"),
    ("ja_JP.UTF-8", "Japanese"),
    ("it_IT.UTF-8", "Italian"),
    ("de_DE.UTF-8", "German"),
    ("fr_FR.UTF-8", "French"),
    ("es_ES.UTF-8", "Spanish"),
    ("ru_RU.UTF-8", "Russian"),
    ("pt_BR.UTF-8", "Portuguese (Brazil)"),
];

/// The interface language a chosen locale selects.
///
/// Regional variants share a catalogue; a locale outside the nine interface
/// languages falls back to English. The locale itself is still written
/// unchanged to `locale.conf`.
fn ui_language(locale: &str) -> aurora_common::i18n::Language {
    aurora_common::i18n::Language::from_locale(locale)
}

/// The `LANGUAGE` priority list the session exports for a language.
fn language_list(language: aurora_common::i18n::Language) -> &'static str {
    use aurora_common::i18n::Language;
    match language {
        Language::ZhCn => "zh_CN:zh",
        Language::En => "en:en_US",
        Language::Ja => "ja:ja_JP",
        Language::It => "it:it_IT",
        Language::De => "de:de_DE",
        Language::Fr => "fr:fr_FR",
        Language::Es => "es:es_ES",
        Language::Ru => "ru:ru_RU",
        Language::PtBr => "pt_BR:pt",
    }
}

/// Keyboard layouts, as xkb layout names.
const KEYBOARDS: &[(&str, &str)] = &[
    ("us", "English (US)"),
    ("gb", "English (UK)"),
    ("cn", "Chinese"),
    ("jp", "Japanese"),
    ("de", "German"),
    ("fr", "French"),
    ("ru", "Russian"),
];

const STEPS: [&str; 4] = ["Language", "Keyboard", "Appearance", "Ready"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Language,
    Keyboard,
    Appearance,
    Ready,
}

impl Step {
    fn index(self) -> usize {
        match self {
            Self::Language => 0,
            Self::Keyboard => 1,
            Self::Appearance => 2,
            Self::Ready => 3,
        }
    }

    fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Language,
            1 => Self::Keyboard,
            2 => Self::Appearance,
            _ => Self::Ready,
        }
    }

    fn next(self) -> Self {
        Self::from_index((self.index() + 1).min(STEPS.len() - 1))
    }

    fn previous(self) -> Self {
        Self::from_index(self.index().saturating_sub(1))
    }
}

/// Everything the wizard collects. Serialized to disk so the installer can
/// apply the machine-wide parts and so a failed run can be resumed.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub language: String,
    pub keyboard: String,
    pub dark: bool,
    pub accent: usize,
    pub reduce_motion: bool,
    /// Optional machine name; the installer applies it to /etc/hostname.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            // The desktop is Chinese-first; the wizard's own chrome stays
            // English, but a fresh install must not silently switch the
            // interface to English just because the user accepted the default.
            language: "zh_CN.UTF-8".to_string(),
            keyboard: KEYBOARDS[0].0.to_string(),
            dark: true,
            accent: 0,
            reduce_motion: false,
            hostname: None,
        }
    }
}

impl Plan {
    /// Reject nonsense before it reaches /etc.
    fn validate(&self) -> Result<()> {
        if !LANGUAGES.iter().any(|(locale, _)| *locale == self.language) {
            bail!("unsupported language {}", self.language);
        }
        if !KEYBOARDS.iter().any(|(layout, _)| *layout == self.keyboard) {
            bail!("unsupported keyboard layout {}", self.keyboard);
        }
        if self.accent >= aurora_common::settings::ACCENTS.len() {
            bail!("accent {} is out of range", self.accent);
        }
        if let Some(hostname) = &self.hostname {
            let valid = !hostname.is_empty()
                && hostname.len() <= 63
                && hostname
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
                && !hostname.starts_with('-')
                && !hostname.ends_with('-');
            if !valid {
                bail!("invalid hostname {hostname:?}");
            }
        }
        Ok(())
    }

    /// Apply the machine-wide parts into `destdir`.
    ///
    /// With `destdir == "/"` on an installed system this is the real thing;
    /// any other root is a staged image or a test. Account creation belongs to
    /// the installer, which runs as root before the first boot.
    fn apply(&self, destdir: &Path) -> Result<Applied> {
        self.validate()?;
        // The installer starts from an empty root, so the target need not
        // exist yet; an existing non-directory is still an error.
        if destdir.exists() && !destdir.is_dir() {
            bail!("destdir {} is not a directory", destdir.display());
        }
        fs::create_dir_all(destdir).with_context(|| format!("creating {}", destdir.display()))?;
        let mut written = Vec::new();

        let etc = destdir.join("etc");
        fs::create_dir_all(&etc).with_context(|| format!("creating {}", etc.display()))?;

        let locale_conf = etc.join("locale.conf");
        fs::write(&locale_conf, format!("LANG={}\n", self.language))
            .with_context(|| format!("writing {}", locale_conf.display()))?;
        written.push(locale_conf);

        let vconsole = etc.join("vconsole.conf");
        fs::write(&vconsole, format!("KEYMAP={}\n", self.keyboard))
            .with_context(|| format!("writing {}", vconsole.display()))?;
        written.push(vconsole);

        if let Some(hostname) = &self.hostname {
            let path = etc.join("hostname");
            fs::write(&path, format!("{hostname}\n"))
                .with_context(|| format!("writing {}", path.display()))?;
            written.push(path);
        }

        // The session reads the wizard's choices from here; it is the
        // machine-readable record of what was applied.
        let state_dir = destdir.join("var/lib/aurora");
        fs::create_dir_all(&state_dir)
            .with_context(|| format!("creating {}", state_dir.display()))?;
        let state = state_dir.join("firstrun.json");
        fs::write(
            &state,
            serde_json::to_vec_pretty(self).context("serializing the first-run plan")?,
        )
        .with_context(|| format!("writing {}", state.display()))?;
        fs::set_permissions(&state, fs::Permissions::from_mode(0o644)).ok();
        written.push(state);

        Ok(Applied { written })
    }
}

/// What `Plan::apply` did, for logging and for the test to assert on.
#[derive(Debug)]
pub struct Applied {
    pub written: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let arguments: Vec<String> = env::args().collect();
    if let Some(index) = arguments.iter().position(|a| a == "--apply-plan") {
        let path = arguments
            .get(index + 1)
            .context("--apply-plan needs a file")?;
        let destdir = arguments
            .iter()
            .position(|a| a == "--destdir")
            .and_then(|index| arguments.get(index + 1))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let text = fs::read_to_string(path).with_context(|| format!("reading the plan {path}"))?;
        let plan: Plan = serde_json::from_str(&text).context("parsing the plan")?;
        let applied = plan.apply(&destdir)?;
        for written in &applied.written {
            println!("wrote {}", written.display());
        }
        return Ok(());
    }
    if arguments.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "aurora-firstrun [--apply-plan <file> --destdir <root>]\n\
             Without arguments, runs the first-run wizard on the current Wayland session."
        );
        return Ok(());
    }
    run_wizard()
}

fn load_install_plan(path: &Path) -> Option<Plan> {
    let text = fs::read_to_string(path).ok()?;
    let plan: Plan = serde_json::from_str(&text).ok()?;
    plan.validate().ok()?;
    Some(plan)
}

fn run_wizard() -> Result<()> {
    // The installer can leave its answers in /var (0644) before first boot.
    // A valid plan pre-fills the wizard and opens on the confirmation step;
    // without one the user starts at the language step.
    let plan_path = env::var_os("AURORA_INSTALL_PLAN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/aurora/install-plan.json"));
    let installed_plan = load_install_plan(&plan_path);
    // Test hook: open on a specific step so a screenshot test can capture each
    // one without clicking through.
    let start_step = env::var("AURORA_FIRSTRUN_STEP")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .map(Step::from_index)
        .unwrap_or(if installed_plan.is_some() {
            Step::Ready
        } else {
            Step::Language
        });

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Aurora Setup");
    window.set_app_id("org.aurora.FirstRun");
    window.set_min_size(Some((720, 440)));
    window.commit();

    let scene = SceneSurface::new(&globals, &qh, &shm, window.wl_surface(), 1000 * 700 * 4)
        .context("creating wizard scene surface")?;
    let cursor_shape = CursorShapeClient::bind(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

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
        width: 900,
        height: 620,
        configured: false,
        exit: false,
        text: TextRenderer::new(),
        plan: installed_plan.unwrap_or_default(),
        step: start_step,
        language_scroll: 0,
        regions: Vec::new(),
        pointer: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        finished: false,
        status: String::new(),
    };

    while !app.exit {
        event_loop.dispatch(app.feedback.timeout(Duration::from_millis(100)), &mut app)?;
        if !app.exit && app.feedback.animating() {
            draw(&mut app)?;
        }
    }
    if app.finished {
        println!("firstrun finished");
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Language(usize),
    Keyboard(usize),
    Accent(usize),
    ToggleDark,
    ToggleMotion,
    Next,
    Back,
    Finish,
}

/// What a Return key press does on the current page.
fn return_action(step: Step) -> Action {
    if step == Step::Ready {
        Action::Finish
    } else {
        Action::Next
    }
}

struct App {
    feedback: aurora_ui::Feedback,
    registry_state: RegistryState,
    /// Kept alive for the surface.
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    window: Window,
    scene: SceneSurface,
    cursor_shape: CursorShapeClient,
    width: u32,
    height: u32,
    configured: bool,
    exit: bool,
    text: TextRenderer,
    plan: Plan,
    step: Step,
    language_scroll: usize,
    regions: Vec<(Region, Action)>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
    /// Set once the plan has been written; the process then exits cleanly so
    /// the session can start the desktop.
    finished: bool,
    status: String,
}

/// Where the wizard records its own completion, so a second login goes
/// straight to the desktop.
fn done_marker() -> Option<PathBuf> {
    if let Some(path) = env::var_os("AURORA_FIRSTRUN_MARKER") {
        return Some(PathBuf::from(path));
    }
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|base| base.join("aurora").join("firstrun.json"))
}

/// Per-user input preference, read by the session launcher.
fn input_path() -> Option<PathBuf> {
    done_marker().map(|path| path.with_file_name("input.json"))
}

impl App {
    fn language_visible_rows(&self) -> usize {
        // wizard.html .list scrolls before the footer. Its .row height is 42
        // with a 1 px row gap, even after new locale choices have been added.
        ((self.height as i32 - 68 - 14 - 124) / 43).max(1) as usize
    }

    fn finish(&mut self) {
        self.status.clear();
        if let Err(err) = self.plan.validate() {
            self.status = format!("{err}");
            return;
        }
        if let Err(err) = self.persist() {
            self.status = format!("could not save settings: {err:#}");
            return;
        }
        self.finished = true;
        self.exit = true;
    }

    fn persist(&self) -> Result<()> {
        // Appearance goes into the shared settings file so shell, compositor
        // and lock screen pick it up on their next poll.
        Settings::edit(|settings| {
            settings.dark = self.plan.dark;
            settings.accent = self.plan.accent;
            settings.reduce_motion = self.plan.reduce_motion;
            settings.language = ui_language(&self.plan.language);
            Ok(())
        })?;

        // Make the choice visible to applications the user manager starts
        // before the next login. The session script writes the same file; this
        // is the first-run case, where the session is already running.
        if let Some(config) = Settings::path().and_then(|path| {
            path.parent()
                .and_then(|aurora| aurora.parent())
                .map(Path::to_path_buf)
        }) {
            let environment_dir = config.join("environment.d");
            let priority = language_list(ui_language(&self.plan.language));
            if let Err(error) = fs::create_dir_all(&environment_dir) {
                eprintln!("could not create environment.d: {error}");
            } else if let Err(error) = fs::write(
                environment_dir.join("50-aurora-locale.conf"),
                format!("LANG={}\nLANGUAGE={priority}\n", self.plan.language),
            ) {
                eprintln!("could not write the session language: {error}");
            }
        }

        if let Some(path) = input_path() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            #[derive(Serialize)]
            struct Input {
                language: String,
                keyboard: String,
            }
            let text = serde_json::to_string_pretty(&Input {
                language: self.plan.language.clone(),
                keyboard: self.plan.keyboard.clone(),
            })?;
            fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).ok();
        }

        if let Some(path) = done_marker() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            fs::write(&path, serde_json::to_vec_pretty(&self.plan)?)
                .with_context(|| format!("writing {}", path.display()))?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).ok();
        }
        Ok(())
    }

    fn activate(&mut self, action: Action) {
        match action {
            Action::Language(index) => {
                if let Some((locale, _)) = LANGUAGES.get(index) {
                    self.plan.language = (*locale).to_string();
                }
            }
            Action::Keyboard(index) => {
                if let Some((layout, _)) = KEYBOARDS.get(index) {
                    self.plan.keyboard = (*layout).to_string();
                }
            }
            Action::Accent(index) => self.plan.accent = index,
            Action::ToggleDark => self.plan.dark = !self.plan.dark,
            Action::ToggleMotion => self.plan.reduce_motion = !self.plan.reduce_motion,
            Action::Next => self.step = self.step.next(),
            Action::Back => self.step = self.step.previous(),
            Action::Finish => self.finish(),
        }
    }
}

fn draw(app: &mut App) -> Result<()> {
    let width = app.width.max(1) as i32;
    let height = app.height.max(1) as i32;
    app.regions.clear();

    let (background, card, text, secondary, divider) = if app.plan.dark {
        (
            TextColor::rgb(0x0D, 0x0F, 0x14),
            TextColor::rgb(0x18, 0x1B, 0x23),
            TextColor::rgb(0xF2, 0xF4, 0xFA),
            TextColor::rgb(0x9A, 0xA1, 0xB2),
            TextColor::rgba(255, 255, 255, 16),
        )
    } else {
        (
            TextColor::rgb(0xF6, 0xF7, 0xFB),
            TextColor::rgb(0xFF, 0xFF, 0xFF),
            TextColor::rgb(0x1B, 0x1E, 0x26),
            TextColor::rgb(0x6B, 0x72, 0x80),
            TextColor::rgba(0x20, 0x28, 0x40, 22),
        )
    };
    let accent = TextColor::rgb(
        aurora_common::settings::ACCENTS[app.plan.accent.min(3)][0],
        aurora_common::settings::ACCENTS[app.plan.accent.min(3)][1],
        aurora_common::settings::ACCENTS[app.plan.accent.min(3)][2],
    );

    let mut canvas = RasterSurface::new_transparent(width, height);
    canvas.fill_rect(0, 0, width, height, background);

    // Left rail with the step list: the wizard is linear, so showing progress
    // matters more than navigation.
    let rail = (width / 4).clamp(180, 260);
    canvas.fill_rect(0, 0, rail, height, card);
    canvas.fill_rect(rail, 0, 1, height, divider);
    app.text.draw(
        &mut canvas,
        "Aurora",
        32,
        36,
        200.0,
        22.0,
        28.0,
        "Inter",
        TextWeight::BOLD,
        text,
    );
    app.text.draw(
        &mut canvas,
        "Setup",
        32,
        66,
        200.0,
        13.0,
        18.0,
        "Inter",
        TextWeight::NORMAL,
        accent,
    );
    for (index, label) in STEPS.iter().enumerate() {
        let y = 128 + index as i32 * 46;
        let active = index == app.step.index();
        let done = index < app.step.index();
        if active {
            canvas.fill_rounded_rect(
                20.0,
                y as f32,
                (rail - 40) as f32,
                38.0,
                10.0,
                TextColor::rgba(accent.r(), accent.g(), accent.b(), 38),
            );
        }
        canvas.fill_rounded_rect(
            34.0,
            (y + 9) as f32,
            20.0,
            20.0,
            10.0,
            if active || done {
                accent
            } else {
                TextColor::rgba(255, 255, 255, 14)
            },
        );
        if done {
            // A check mark, drawn as two line segments: a letter that happens
            // to look like one ("v") differs in weight and baseline between
            // fonts, and this badge is the only progress signal on screen.
            for (from, to) in [
                ((41.0, y as f32 + 19.0), (43.5, y as f32 + 22.0)),
                ((43.5, y as f32 + 22.0), (48.0, y as f32 + 15.5)),
            ] {
                let steps = 6;
                for step in 0..=steps {
                    let t = step as f32 / steps as f32;
                    let x = from.0 + (to.0 - from.0) * t;
                    let py = from.1 + (to.1 - from.1) * t;
                    canvas.fill_rect(x as i32, py as i32, 2, 2, TextColor::rgb(0x10, 0x12, 0x18));
                }
            }
        }
        app.text.draw(
            &mut canvas,
            label,
            66,
            y + 9,
            160.0,
            13.0,
            20.0,
            "Inter",
            if active {
                TextWeight::MEDIUM
            } else {
                TextWeight::NORMAL
            },
            if active { text } else { secondary },
        );
    }

    let content_x = rail + 40;
    let content_w = width - content_x - 40;
    let (title, subtitle) = match app.step {
        Step::Language => ("Choose your language", "This sets the session locale."),
        Step::Keyboard => (
            "Choose your keyboard layout",
            "Used for typing and for the login screen.",
        ),
        Step::Appearance => (
            "Make it yours",
            "Aurora follows the system palette; you can change it later in Settings.",
        ),
        Step::Ready => (
            "You're all set",
            "Aurora will start your desktop next time you log in.",
        ),
    };
    app.text.draw(
        &mut canvas,
        title,
        content_x,
        44,
        content_w as f32,
        26.0,
        34.0,
        "Inter",
        TextWeight::BOLD,
        text,
    );
    app.text.draw(
        &mut canvas,
        subtitle,
        content_x,
        82,
        content_w as f32,
        13.0,
        18.0,
        "Inter",
        TextWeight::NORMAL,
        secondary,
    );

    let mut y = 124;
    match app.step {
        Step::Language => {
            let rows = app.language_visible_rows();
            app.language_scroll = app
                .language_scroll
                .min(LANGUAGES.len().saturating_sub(rows));
            for (index, (locale, label)) in LANGUAGES
                .iter()
                .enumerate()
                .skip(app.language_scroll)
                .take(rows)
            {
                let selected = app.plan.language == *locale;
                canvas.fill_rounded_rect(
                    content_x as f32,
                    y as f32,
                    content_w as f32,
                    42.0,
                    10.0,
                    if selected {
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 48)
                    } else {
                        TextColor::rgba(255, 255, 255, 8)
                    },
                );
                app.text.draw(
                    &mut canvas,
                    label,
                    content_x + 16,
                    y + 10,
                    (content_w - 200) as f32,
                    13.0,
                    20.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    if selected { text } else { secondary },
                );
                app.text.draw(
                    &mut canvas,
                    locale,
                    content_x + content_w - 170,
                    y + 12,
                    (170 - 16) as f32,
                    11.0,
                    16.0,
                    "Inter",
                    TextWeight::NORMAL,
                    secondary,
                );
                app.regions.push((
                    Region::new(content_x, y, content_w, 42),
                    Action::Language(index),
                ));
                y += 43;
            }
        }
        Step::Keyboard => {
            for (index, (layout, label)) in KEYBOARDS.iter().enumerate() {
                let selected = app.plan.keyboard == *layout;
                let x = content_x + (index % 2) as i32 * (content_w / 2 + 8);
                let row = index / 2;
                let top = 124 + row as i32 * 48;
                canvas.fill_rounded_rect(
                    x as f32,
                    top as f32,
                    (content_w / 2 - 8) as f32,
                    40.0,
                    10.0,
                    if selected {
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 48)
                    } else {
                        TextColor::rgba(255, 255, 255, 8)
                    },
                );
                app.text.draw(
                    &mut canvas,
                    label,
                    x + 14,
                    top + 10,
                    (content_w / 2 - 40) as f32,
                    13.0,
                    20.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    if selected { text } else { secondary },
                );
                app.regions.push((
                    Region::new(x, top, content_w / 2 - 8, 40),
                    Action::Keyboard(index),
                ));
            }
        }
        Step::Appearance => {
            canvas.fill_rounded_rect(
                content_x as f32,
                y as f32,
                content_w as f32,
                148.0,
                14.0,
                TextColor::rgba(255, 255, 255, 8),
            );
            app.text.draw(
                &mut canvas,
                "Appearance",
                content_x + 20,
                y + 16,
                (content_w - 40) as f32,
                14.0,
                20.0,
                "Inter",
                TextWeight::BOLD,
                text,
            );
            let toggles = [
                ("Dark mode", app.plan.dark, Action::ToggleDark),
                (
                    "Reduce motion",
                    app.plan.reduce_motion,
                    Action::ToggleMotion,
                ),
            ];
            for (index, (label, on, action)) in toggles.iter().enumerate() {
                let top = y + 46 + index as i32 * 40;
                app.text.draw(
                    &mut canvas,
                    label,
                    content_x + 20,
                    top + 4,
                    (content_w - 120) as f32,
                    13.0,
                    20.0,
                    "Inter",
                    TextWeight::NORMAL,
                    secondary,
                );
                draw_switch(&mut canvas, content_x + content_w - 76, top, *on, accent);
                app.regions.push((
                    Region::new(content_x + content_w - 84, top - 4, 72, 32),
                    *action,
                ));
            }
            y += 168;
            app.text.draw(
                &mut canvas,
                "Accent colour",
                content_x,
                y,
                content_w as f32,
                13.0,
                18.0,
                "Inter",
                TextWeight::MEDIUM,
                text,
            );
            for (index, rgb) in aurora_common::settings::ACCENTS.iter().enumerate() {
                let x = content_x + index as i32 * 44;
                let color = TextColor::rgb(rgb[0], rgb[1], rgb[2]);
                canvas.fill_rounded_rect(x as f32, (y + 26) as f32, 28.0, 28.0, 14.0, color);
                if index == app.plan.accent {
                    canvas.fill_rounded_rect(
                        (x - 3) as f32,
                        (y + 23) as f32,
                        34.0,
                        34.0,
                        17.0,
                        TextColor::rgba(accent.r(), accent.g(), accent.b(), 60),
                    );
                    canvas.fill_rounded_rect(x as f32, (y + 26) as f32, 28.0, 28.0, 14.0, color);
                }
                app.regions
                    .push((Region::new(x - 4, y + 22, 36, 36), Action::Accent(index)));
            }
        }
        Step::Ready => {
            canvas.fill_rounded_rect(
                content_x as f32,
                y as f32,
                content_w as f32,
                200.0,
                14.0,
                TextColor::rgba(255, 255, 255, 8),
            );
            let rows = [
                ("Language", app.plan.language.clone()),
                ("Keyboard", app.plan.keyboard.clone()),
                (
                    "Theme",
                    if app.plan.dark { "Dark" } else { "Light" }.to_string(),
                ),
                (
                    "Motion",
                    if app.plan.reduce_motion {
                        "Reduced"
                    } else {
                        "Full"
                    }
                    .to_string(),
                ),
            ];
            for (index, (label, value)) in rows.iter().enumerate() {
                let top = y + 20 + index as i32 * 40;
                app.text.draw(
                    &mut canvas,
                    label,
                    content_x + 20,
                    top,
                    160.0,
                    13.0,
                    20.0,
                    "Inter",
                    TextWeight::MEDIUM,
                    text,
                );
                app.text.draw(
                    &mut canvas,
                    value,
                    content_x + 200,
                    top,
                    (content_w - 220) as f32,
                    13.0,
                    20.0,
                    "Inter",
                    TextWeight::NORMAL,
                    secondary,
                );
            }
        }
    }

    if !app.status.is_empty() {
        app.text.draw(
            &mut canvas,
            &app.status,
            content_x,
            height - 96,
            content_w as f32,
            12.0,
            16.0,
            "Inter",
            TextWeight::NORMAL,
            TextColor::rgb(0xF0, 0x7A, 0x7A),
        );
    }

    // Footer: Back on the left, Next/Finish on the right.
    let footer_y = height - 68;
    if app.step != Step::Language {
        let width_back = 96;
        canvas.fill_rounded_rect(
            content_x as f32,
            footer_y as f32,
            width_back as f32,
            40.0,
            10.0,
            TextColor::rgba(255, 255, 255, 12),
        );
        app.text.draw(
            &mut canvas,
            "Back",
            content_x + 28,
            footer_y + 11,
            60.0,
            13.0,
            18.0,
            "Inter",
            TextWeight::MEDIUM,
            text,
        );
        app.regions.push((
            Region::new(content_x, footer_y, width_back, 40),
            Action::Back,
        ));
    }
    let primary_w = 132;
    let primary_x = content_x + content_w - primary_w;
    let primary_label = if app.step == Step::Ready {
        "Start desktop"
    } else {
        "Continue"
    };
    canvas.fill_rounded_rect(
        primary_x as f32,
        footer_y as f32,
        primary_w as f32,
        40.0,
        10.0,
        accent,
    );
    app.text.draw(
        &mut canvas,
        primary_label,
        primary_x + 20,
        footer_y + 11,
        (primary_w - 32) as f32,
        13.0,
        18.0,
        "Inter",
        TextWeight::BOLD,
        TextColor::rgb(0x10, 0x12, 0x18),
    );
    app.regions.push((
        Region::new(primary_x, footer_y, primary_w, 40),
        if app.step == Step::Ready {
            Action::Finish
        } else {
            Action::Next
        },
    ));

    let theme = aurora_common::theme::Theme::from(&Settings {
        dark: app.plan.dark,
        reduce_motion: app.plan.reduce_motion,
        accent: app.plan.accent,
        ..Settings::default()
    });
    app.feedback.paint(
        &mut canvas,
        &theme,
        app.regions.iter().rev().map(|(r, _)| r.rounded(8.)),
    );
    app.scene
        .present_canvas_with_overlay(
            app.window.wl_surface(),
            &canvas,
            &theme,
            Some(&app.text),
            width,
            height,
            Vec::new(),
        )
        .context("presenting wizard frame")?;
    Ok(())
}

fn draw_switch(canvas: &mut RasterSurface, x: i32, y: i32, on: bool, accent: TextColor) {
    let track = if on {
        TextColor::rgba(accent.r(), accent.g(), accent.b(), 200)
    } else {
        TextColor::rgba(255, 255, 255, 26)
    };
    canvas.fill_rounded_rect(x as f32, y as f32, 48.0, 24.0, 12.0, track);
    let knob_x = if on { x + 26 } else { x + 2 };
    canvas.fill_rounded_rect(
        knob_x as f32,
        (y + 2) as f32,
        20.0,
        20.0,
        10.0,
        TextColor::rgb(0xFF, 0xFF, 0xFF),
    );
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            self.feedback.pointer(&event.kind, event.position);
            let (x, y) = event.position;
            let hovered = self
                .regions
                .iter()
                .rev()
                .find(|(region, _)| region.contains(x, y))
                .map(|(_, action)| *action);
            self.cursor_shape.sync_pointer(
                &event.kind,
                if hovered.is_some() {
                    CursorHint::Pointer
                } else {
                    CursorHint::Default
                },
            );
            if let PointerEventKind::Axis { vertical, .. } = &event.kind
                && self.step == Step::Language
                && event.position.1 >= 124.0
                && event.position.1 < f64::from(self.height) - 68.0
                && vertical.absolute != 0.0
            {
                let max_scroll = LANGUAGES.len().saturating_sub(self.language_visible_rows());
                self.language_scroll = if vertical.absolute > 0.0 {
                    (self.language_scroll + 1).min(max_scroll)
                } else {
                    self.language_scroll.saturating_sub(1)
                };
                if let Err(err) = draw(self) {
                    eprintln!("firstrun redraw failed: {err:?}");
                }
                continue;
            }
            let PointerEventKind::Press { button, .. } = event.kind else {
                continue;
            };
            if button != 0x110 {
                continue;
            }
            if let Some(action) = hovered {
                self.activate(action);
                if let Err(err) = draw(self) {
                    eprintln!("firstrun redraw failed: {err:?}");
                }
            }
            let _ = qh;
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        // Enter advances, Escape goes back; a first-run wizard must be
        // keyboard-drivable because a pointer may not be configured yet. On
        // the last page Enter must actually finish, not request a no-op next.
        match event.keysym {
            Keysym::Return | Keysym::KP_Enter => {
                self.activate(return_action(self.step));
            }
            Keysym::Escape => self.activate(Action::Back),
            _ => {}
        }
        if let Err(err) = draw(self) {
            eprintln!("firstrun redraw failed: {err:?}");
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

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if self.scene.set_integer_scale(new_factor) && self.configured {
            let _ = draw(self);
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

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        // Closing the wizard is the same as "not now": the session starts and
        // the marker stays absent, so the next login offers it again.
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        if let (Some(width), Some(height)) = (configure.new_size.0, configure.new_size.1) {
            self.width = u32::from(width).max(1);
            self.height = u32::from(height).max(1);
        } else if !self.configured
            && let Some((width, height)) = self
                .output_state
                .outputs()
                .filter_map(|output| self.output_state.info(&output)?.logical_size)
                .next()
        {
            self.width = self.width.min((width - 2).max(1) as u32);
            self.height = self.height.min((height - 68).max(1) as u32);
        }
        self.configured = true;
        if let Err(err) = draw(self) {
            eprintln!("firstrun draw failed: {err:?}");
        }
        let _ = qh;
    }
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
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = self.pointer.as_ref() {
                self.cursor_shape.attach_pointer(pointer, qh);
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
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
        }
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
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

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && state.scene.set_preferred_scale(scale)
            && state.configured
        {
            let _ = draw(state);
        }
    }
}

delegate_noop!(App: ignore WpFractionalScaleManagerV1);
delegate_noop!(App: ignore WpViewporter);
delegate_noop!(App: ignore WpViewport);
delegate_noop!(App: ignore WpCursorShapeManagerV1);
delegate_noop!(App: ignore WpCursorShapeDeviceV1);

delegate_compositor!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let path = env::temp_dir().join(format!("aurora-firstrun-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_locale_selects_the_supported_interface_language() {
        use aurora_common::i18n::Language;
        assert_eq!(ui_language("zh_CN.UTF-8"), Language::ZhCn);
        assert_eq!(ui_language("zh_TW.UTF-8"), Language::ZhCn);
        assert_eq!(ui_language("en_US.UTF-8"), Language::En);
        assert_eq!(ui_language("ja_JP.UTF-8"), Language::Ja);
        assert_eq!(ui_language("it_IT.UTF-8"), Language::It);
        assert_eq!(ui_language("de_DE.UTF-8"), Language::De);
        assert_eq!(ui_language("fr_FR.UTF-8"), Language::Fr);
        assert_eq!(ui_language("es_ES.UTF-8"), Language::Es);
        assert_eq!(ui_language("ru_RU.UTF-8"), Language::Ru);
        assert_eq!(ui_language("pt_BR.UTF-8"), Language::PtBr);
        assert_eq!(
            ui_language("nl_NL.UTF-8"),
            Language::En,
            "an unsupported locale falls back to English"
        );
        assert_eq!(Plan::default().language, "zh_CN.UTF-8");
    }

    #[test]
    fn steps_move_forward_and_back() {
        assert_eq!(Step::Language.next(), Step::Keyboard);
        assert_eq!(Step::Ready.next(), Step::Ready);
        assert_eq!(Step::Language.previous(), Step::Language);
        assert_eq!(Step::Appearance.previous(), Step::Keyboard);
        for (index, _) in STEPS.iter().enumerate() {
            assert_eq!(Step::from_index(index).index(), index);
        }
    }

    #[test]
    fn enter_finishes_on_the_ready_page() {
        assert_eq!(return_action(Step::Language), Action::Next);
        assert_eq!(return_action(Step::Keyboard), Action::Next);
        assert_eq!(return_action(Step::Appearance), Action::Next);
        assert_eq!(return_action(Step::Ready), Action::Finish);
    }

    #[test]
    fn a_valid_plan_writes_locale_keymap_and_state() {
        let root = temp_root("apply");
        let plan = Plan {
            language: "zh_CN.UTF-8".to_string(),
            keyboard: "cn".to_string(),
            dark: false,
            accent: 2,
            reduce_motion: true,
            hostname: Some("aurora-test".to_string()),
        };
        plan.validate().unwrap();
        let applied = plan.apply(&root).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("etc/locale.conf")).unwrap(),
            "LANG=zh_CN.UTF-8\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("etc/vconsole.conf")).unwrap(),
            "KEYMAP=cn\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("etc/hostname")).unwrap(),
            "aurora-test\n"
        );
        let state: Plan = serde_json::from_str(
            &fs::read_to_string(root.join("var/lib/aurora/firstrun.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(state, plan);
        assert_eq!(applied.written.len(), 4);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_choices_are_rejected_before_writing() {
        let root = temp_root("invalid");
        let plan = Plan {
            language: "xx_XX.UTF-8".to_string(),
            ..Plan::default()
        };
        assert!(plan.validate().is_err());
        assert!(plan.apply(&root).is_err());
        assert!(!root.join("etc/locale.conf").exists());

        let plan = Plan {
            keyboard: "not-a-layout".to_string(),
            ..Plan::default()
        };
        assert!(plan.validate().is_err());

        let plan = Plan {
            accent: 99,
            ..Plan::default()
        };
        assert!(plan.validate().is_err());

        for hostname in ["-bad", ""] {
            let plan = Plan {
                hostname: Some(hostname.to_string()),
                ..Plan::default()
            };
            assert!(plan.validate().is_err(), "{hostname} was accepted");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_staged_install_plan_prefills_the_wizard() {
        let root = temp_root("install-plan");
        let path = root.join("install-plan.json");
        let plan = Plan {
            language: "zh_CN.UTF-8".to_string(),
            keyboard: "cn".to_string(),
            dark: false,
            accent: 2,
            reduce_motion: true,
            hostname: Some("aurora-test".to_string()),
        };
        fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        assert_eq!(load_install_plan(&path), Some(plan));

        // A corrupt or unsupported plan must be ignored, not crash the wizard.
        fs::write(&path, b"{ not json").unwrap();
        assert_eq!(load_install_plan(&path), None);
        let invalid = Plan {
            language: "xx_XX.UTF-8".to_string(),
            ..Plan::default()
        };
        fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert_eq!(load_install_plan(&path), None);
        let _ = fs::remove_dir_all(&root);
    }
}
