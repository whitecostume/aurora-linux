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
use aurora_common::{settings::Settings, theme::Theme};
use aurora_text::{TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE};
use aurora_ui::{
    Region,
    app::{
        AppConfig, AppContext, AppKeysym, AppPointerKind, AuroraApp, KeyInput, PointerInput,
        run_app,
    },
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_at_scale},
    scene::{CursorHint, HitInfo, IdGen, PresentBackend, SceneLabel, SceneNode, TextAlign},
    widgets::{ControlOpts, switch},
};
use serde::{Deserialize, Serialize};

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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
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

    let app = App {
        width: 900,
        height: 620,
        exit: false,
        text: TextRenderer::new(),
        plan: installed_plan.unwrap_or_default(),
        step: start_step,
        scroll_steps: Default::default(),
        language_scroll: 0,
        regions: Vec::new(),
        finished: false,
        status: String::new(),
        step_transition: aurora_ui::widgets::motion::ViewTransition::default(),
    };

    let mut config = AppConfig::new("org.aurora.FirstRun", "Aurora Setup", 900, 620);
    config.min_size = Some((720, 440));
    config.backend = PresentBackend::Auto;
    config.tick_interval = Duration::from_millis(100);
    config.watch_settings = false;

    let app = run_app(config, app)?;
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
    width: u32,
    height: u32,
    exit: bool,
    text: TextRenderer,
    plan: Plan,
    step: Step,
    scroll_steps: aurora_ui::app::ScrollSteps,
    language_scroll: usize,
    regions: Vec<(Region, Action)>,
    /// Set once the plan has been written; the process then exits cleanly so
    /// the session can start the desktop.
    finished: bool,
    status: String,
    step_transition: aurora_ui::widgets::motion::ViewTransition<Step>,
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

fn draw(app: &mut App, output_scale: f32) -> SceneNode {
    let width = app.width.max(1) as i32;
    let height = app.height.max(1) as i32;
    app.regions.clear();

    let theme = Theme::from(&Settings {
        dark: app.plan.dark,
        reduce_motion: app.plan.reduce_motion,
        accent: app.plan.accent,
        ..Settings::default()
    });
    let (background, card, text, secondary, divider) = if app.plan.dark {
        (
            [0x0D, 0x0F, 0x14, 255],
            [0x18, 0x1B, 0x23, 255],
            [0xF2, 0xF4, 0xFA, 255],
            [0x9A, 0xA1, 0xB2, 255],
            [255, 255, 255, 16],
        )
    } else {
        (
            [0xF6, 0xF7, 0xFB, 255],
            [0xFF, 0xFF, 0xFF, 255],
            [0x1B, 0x1E, 0x26, 255],
            [0x6B, 0x72, 0x80, 255],
            [0x20, 0x28, 0x40, 22],
        )
    };
    let acc_rgb = aurora_common::settings::ACCENTS[app.plan.accent.min(3)];
    let accent = [acc_rgb[0], acc_rgb[1], acc_rgb[2], 255];
    let accent_soft_step = [acc_rgb[0], acc_rgb[1], acc_rgb[2], 38];
    let accent_soft_row = [acc_rgb[0], acc_rgb[1], acc_rgb[2], 48];
    let accent_ring = [acc_rgb[0], acc_rgb[1], acc_rgb[2], 60];
    let on_accent = [0x10, 0x12, 0x18, 255];
    let row_idle = if app.plan.dark {
        [255, 255, 255, 8]
    } else {
        [0, 0, 0, 10]
    };

    let rail_w = (width / 4).clamp(180, 260) as f32;
    let mut step_items = Element::column().w_full().gap(8.0);
    for (index, label) in STEPS.iter().enumerate() {
        let active = index == app.step.index();
        let done = index < app.step.index();
        let badge = Element::row()
            .size(20.0, 20.0)
            .radius(10.0)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .bg(if active || done {
                accent
            } else {
                [255, 255, 255, 14]
            })
            .maybe_child(done.then(|| {
                Element::label(
                    SceneLabel::new(
                        "✓",
                        TextStyle::new(11.0, 14.0, "Inter").weight(WEIGHT_TITLE),
                    )
                    .color(on_accent)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
                )
            }));
        let step_row = Element::row()
            .w_full()
            .h(38.0)
            .px(14.0)
            .gap(12.0)
            .align_items(LayoutAlignItems::CENTER)
            .radius(10.0)
            .bg(if active {
                accent_soft_step
            } else {
                [0, 0, 0, 0]
            })
            .child(badge)
            .child(
                Element::text(
                    *label,
                    TextStyle::new(13.0, 20.0, "Inter").weight(if active {
                        WEIGHT_LABEL
                    } else {
                        WEIGHT_BODY
                    }),
                )
                .text_color(if active { text } else { secondary })
                .single_line()
                .flex_1()
                .min_w(0.0),
            );
        step_items = step_items.child(step_row);
    }

    let rail = Element::column()
        .w(rail_w)
        .h_full()
        .flex_shrink(0.0)
        .bg(card)
        .padding(36.0, 20.0, 28.0, 20.0)
        .child(
            Element::column()
                .px(12.0)
                .gap(2.0)
                .margin(0.0, 0.0, 44.0, 0.0)
                .child(
                    Element::text(
                        "Aurora",
                        TextStyle::new(22.0, 28.0, "Inter").weight(WEIGHT_TITLE),
                    )
                    .text_color(text)
                    .single_line(),
                )
                .child(
                    Element::text("Setup", TextStyle::new(13.0, 18.0, "Inter"))
                        .text_color(accent)
                        .single_line(),
                ),
        )
        .child(step_items);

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

    let mut action_names: Vec<(String, Action)> = Vec::new();
    let body = match app.step {
        Step::Language => {
            let rows = app.language_visible_rows();
            app.language_scroll = app
                .language_scroll
                .min(LANGUAGES.len().saturating_sub(rows));
            let mut list = Element::column().w_full().flex_1().gap(1.0).clip();
            for (index, (locale, label)) in LANGUAGES
                .iter()
                .enumerate()
                .skip(app.language_scroll)
                .take(rows)
            {
                let selected = app.plan.language == *locale;
                let name = format!("firstrun.lang.{index}");
                action_names.push((name.clone(), Action::Language(index)));
                let row = Element::row()
                    .name(name)
                    .w_full()
                    .h(42.0)
                    .px(16.0)
                    .gap(12.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .radius(10.0)
                    .bg(if selected { accent_soft_row } else { row_idle })
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .child(
                        Element::text(
                            *label,
                            TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_LABEL),
                        )
                        .text_color(if selected { text } else { secondary })
                        .single_line()
                        .flex_1()
                        .min_w(0.0),
                    )
                    .child(
                        Element::text(*locale, TextStyle::new(11.0, 16.0, "Inter"))
                            .text_color(secondary)
                            .single_line()
                            .flex_shrink(0.0),
                    );
                list = list.child(row);
            }
            list
        }
        Step::Keyboard => {
            let mut grid = Element::grid_columns(&[1.0, 1.0])
                .w_full()
                .gap_xy(16.0, 8.0);
            for (index, (layout, label)) in KEYBOARDS.iter().enumerate() {
                let selected = app.plan.keyboard == *layout;
                let name = format!("firstrun.kb.{index}");
                action_names.push((name.clone(), Action::Keyboard(index)));
                let cell = Element::row()
                    .name(name)
                    .h(40.0)
                    .px(14.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .radius(10.0)
                    .bg(if selected { accent_soft_row } else { row_idle })
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .child(
                        Element::text(
                            *label,
                            TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_LABEL),
                        )
                        .text_color(if selected { text } else { secondary })
                        .single_line(),
                    );
                grid = grid.child(cell);
            }
            Element::column().w_full().flex_1().child(grid)
        }
        Step::Appearance => {
            action_names.push(("firstrun.dark".into(), Action::ToggleDark));
            action_names.push(("firstrun.motion".into(), Action::ToggleMotion));
            let toggles_card = Element::column()
                .w_full()
                .p(20.0)
                .gap(16.0)
                .radius(14.0)
                .bg(row_idle)
                .child(
                    Element::text(
                        "Appearance",
                        TextStyle::new(14.0, 20.0, "Inter").weight(WEIGHT_TITLE),
                    )
                    .text_color(text)
                    .single_line(),
                )
                .child(
                    Element::row()
                        .w_full()
                        .h(32.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .child(
                            Element::text("Dark mode", TextStyle::new(13.0, 20.0, "Inter"))
                                .text_color(secondary)
                                .single_line()
                                .flex_1(),
                        )
                        .child(switch(
                            &theme,
                            app.plan.dark,
                            "Dark mode",
                            1.25,
                            ControlOpts::named("firstrun.dark"),
                        )),
                )
                .child(
                    Element::row()
                        .w_full()
                        .h(32.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .child(
                            Element::text("Reduce motion", TextStyle::new(13.0, 20.0, "Inter"))
                                .text_color(secondary)
                                .single_line()
                                .flex_1(),
                        )
                        .child(switch(
                            &theme,
                            app.plan.reduce_motion,
                            "Reduce motion",
                            1.25,
                            ControlOpts::named("firstrun.motion"),
                        )),
                );

            let mut swatches = Element::row()
                .gap(10.0)
                .align_items(LayoutAlignItems::CENTER);
            for (index, rgb) in aurora_common::settings::ACCENTS.iter().enumerate() {
                let name = format!("firstrun.accent.{index}");
                action_names.push((name.clone(), Action::Accent(index)));
                let color = [rgb[0], rgb[1], rgb[2], 255];
                let selected = index == app.plan.accent;
                let swatch = Element::row()
                    .name(name)
                    .size(34.0, 34.0)
                    .radius(17.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .bg(if selected { accent_ring } else { [0, 0, 0, 0] })
                    .interactive()
                    .cursor(CursorHint::Pointer)
                    .child(Element::box_().size(28.0, 28.0).radius(14.0).bg(color));
                swatches = swatches.child(swatch);
            }

            Element::column()
                .w_full()
                .flex_1()
                .gap(20.0)
                .child(toggles_card)
                .child(
                    Element::column()
                        .w_full()
                        .gap(10.0)
                        .child(
                            Element::text(
                                "Accent colour",
                                TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
                            )
                            .text_color(text)
                            .single_line(),
                        )
                        .child(swatches),
                )
        }
        Step::Ready => {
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
            let mut summary = Element::column()
                .w_full()
                .p(20.0)
                .gap(16.0)
                .radius(14.0)
                .bg(row_idle);
            for (label, value) in rows {
                summary = summary.child(
                    Element::row()
                        .w_full()
                        .align_items(LayoutAlignItems::CENTER)
                        .gap(20.0)
                        .child(
                            Element::text(
                                label,
                                TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_LABEL),
                            )
                            .text_color(text)
                            .single_line()
                            .w(160.0)
                            .flex_shrink(0.0),
                        )
                        .child(
                            Element::text(value, TextStyle::new(13.0, 20.0, "Inter"))
                                .text_color(secondary)
                                .single_line()
                                .flex_1()
                                .min_w(0.0),
                        ),
                );
            }
            Element::column().w_full().flex_1().child(summary)
        }
    };

    let primary_label = if app.step == Step::Ready {
        "Start desktop"
    } else {
        "Continue"
    };
    let primary_action = if app.step == Step::Ready {
        Action::Finish
    } else {
        Action::Next
    };
    action_names.push(("firstrun.primary".into(), primary_action));
    if app.step != Step::Language {
        action_names.push(("firstrun.back".into(), Action::Back));
    }

    let footer = Element::row()
        .w_full()
        .h(40.0)
        .align_items(LayoutAlignItems::CENTER)
        .maybe_child((app.step != Step::Language).then(|| {
            Element::row()
                .name("firstrun.back")
                .size(96.0, 40.0)
                .radius(10.0)
                .bg([255, 255, 255, 12])
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .child(
                    Element::label(
                        SceneLabel::new(
                            "Back",
                            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
                        )
                        .color(text)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                    )
                    .h_full(),
                )
        }))
        .child(Element::spacer())
        .child(
            Element::row()
                .name("firstrun.primary")
                .size(132.0, 40.0)
                .radius(10.0)
                .bg(accent)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .child(
                    Element::label(
                        SceneLabel::new(
                            primary_label,
                            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
                        )
                        .color(on_accent)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                    )
                    .h_full(),
                ),
        );

    let main_col = Element::column()
        .flex_1()
        .h_full()
        .padding(44.0, 40.0, 28.0, 40.0)
        .child(
            Element::text(
                title,
                TextStyle::new(26.0, 34.0, "Inter").weight(WEIGHT_TITLE),
            )
            .text_color(text)
            .single_line(),
        )
        .child(
            Element::text(subtitle, TextStyle::new(13.0, 18.0, "Inter"))
                .text_color(secondary)
                .single_line()
                .margin(4.0, 0.0, 24.0, 0.0),
        )
        .child(body)
        .maybe_child((!app.status.is_empty()).then(|| {
            Element::text(app.status.clone(), TextStyle::new(12.0, 16.0, "Inter"))
                .text_color([0xF0, 0x7A, 0x7A, 255])
                .single_line()
                .margin(8.0, 0.0, 4.0, 0.0)
        }))
        .child(footer.margin(12.0, 0.0, 0.0, 0.0));

    let root = Element::row()
        .size(width as f32, height as f32)
        .bg(background)
        .child(rail)
        .child(Element::box_().w(1.0).h_full().bg(divider))
        .child(main_col);

    let out = layout_at_scale(
        root,
        width,
        height,
        Some(&app.text),
        &mut IdGen::new(1),
        output_scale,
    );
    for (name, action) in action_names {
        if let Some(r) = out.rect(&name) {
            app.regions
                .push((Region::new(r.left, r.top, r.width(), r.height()), action));
        }
    }
    out.root
}

impl AuroraApp for App {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        self.width = ctx.width().max(1) as u32;
        self.height = ctx.height().max(1) as u32;
        let mut root = draw(self, ctx.scale_factor());
        // UF36: in-place step cross-fade on wizard content (header/footer chrome stays steady).
        let (step_gen, _) = self.step_transition.observe_ord(self.step);
        if step_gen > 0 {
            let surface = Theme::from(&Settings {
                dark: self.plan.dark,
                accent: self.plan.accent,
                reduce_motion: self.plan.reduce_motion,
                ..Settings::default()
            })
            .surface;
            aurora_ui::widgets::motion::apply_content_crossfade(
                &mut root,
                ctx.animator(),
                "firstrun.step",
                step_gen,
                aurora_ui::scene::SceneRect::xywh(
                    0,
                    92,
                    self.width as i32,
                    (self.height as i32 - 160).max(0),
                ),
                surface,
            );
        }
        root
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        let hovered = self
            .regions
            .iter()
            .rev()
            .find(|(region, _)| region.contains(event.x, event.y))
            .map(|(_, action)| *action);
        if let AppPointerKind::Axis { vertical, .. } = &event.kind
            && self.step == Step::Language
            && event.y >= 124.0
            && event.y < f64::from(self.height) - 68.0
        {
            let max_scroll = LANGUAGES.len().saturating_sub(self.language_visible_rows());
            let rows = self.scroll_steps.rows(*vertical, 1);
            self.language_scroll = self
                .language_scroll
                .saturating_add_signed(rows as isize)
                .min(max_scroll);
            ctx.request_redraw();
            return;
        }
        let AppPointerKind::Press { button: 0x110, .. } = event.kind else {
            return;
        };
        if let Some(action) = hovered {
            self.activate(action);
            if self.exit {
                ctx.request_exit();
            } else {
                ctx.request_redraw();
            }
        }
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        // Enter advances, Escape goes back; a first-run wizard must be
        // keyboard-drivable because a pointer may not be configured yet. On
        // the last page Enter must actually finish, not request a no-op next.
        match event.keysym {
            AppKeysym::Return | AppKeysym::KP_Enter => {
                self.activate(return_action(self.step));
            }
            AppKeysym::Escape => self.activate(Action::Back),
            _ => {}
        }
        if self.exit {
            ctx.request_exit();
        } else {
            ctx.request_redraw();
        }
    }

    fn cursor_hint_at(&self, _hit: Option<&HitInfo>, x: f64, y: f64) -> CursorHint {
        if self.regions.iter().any(|(r, _)| r.contains(x, y)) {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        }
    }
}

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
