//! Aurora file picker.
//!
//! A small deterministic file chooser used by the portal backend. It lists one
//! directory at a time, supports keyboard navigation and pointer clicks, and
//! writes the chosen absolute path to `--out`.

mod font;
mod picker_l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_picker.rs"));
}
mod uf3;

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use aurora_common::{i18n, settings::Settings, theme::Theme};
use aurora_text::{
    InputStyle, Movement, TextColor, TextInput, TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL,
    WEIGHT_TITLE,
};
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppKeysym as Keysym, AppPointerKind, AuroraApp, KeyInput,
        PointerInput, run_app,
    },
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_at_scale},
    scene::{CursorHint, HitInfo, IdGen, PresentBackend, SceneLabel, SceneNode, TextAlign},
    widgets::text_input,
};
use clap::Parser;
use picker_l10n::Key as PickerKey;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;
// desktop-followup.html `.picker-content`, `.location`, `.file-columns`,
// `.row`, `.filename` and `.actions`.
const INSET: i32 = 20;
const GAP: i32 = 10;
const HEADING_H: i32 = 26;
const CONTROL_H: i32 = 34;
const ROW_HEIGHT: i32 = 34;
const HEADER_H: i32 = 28;
const BUTTON_W: i32 = 96;
const CONFIRM_BUTTON_W: i32 = 150;
const CONFIRM_BUTTON_H: i32 = 40;
// network-permission.html .network-consent and .network-actions.
const NETWORK_WIDTH: u32 = 448;
const NETWORK_HEIGHT: u32 = 194;
const NETWORK_INSET: i32 = 24;
const NETWORK_BUTTON_X: i32 = 120;
const NETWORK_BUTTON_Y: i32 = 142;
const NETWORK_BUTTON_W: i32 = 96;
const NETWORK_BUTTON_H: i32 = 32;
const NETWORK_BUTTON_GAP: i32 = 8;
const NETWORK_RESULTS: [i32; 3] = [11, 0, 10];

fn permission_button_x(index: usize, count: usize) -> i32 {
    NETWORK_BUTTON_X + (3 + index - count) as i32 * (NETWORK_BUTTON_W + NETWORK_BUTTON_GAP)
}

fn confirm_button_x(index: usize) -> i32 {
    28 + index as i32 * (CONFIRM_BUTTON_W + 18)
}

fn confirm_button_y(height: i32) -> i32 {
    height - 64
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmMode {
    Remote,
    ScreenCast,
    Network,
    Camera,
}

impl ConfirmMode {
    fn title(self) -> String {
        match self {
            Self::Remote => "Remote control request".to_string(),
            Self::ScreenCast => "Screen sharing request".to_string(),
            Self::Network => picker_l10n::t(picker_l10n::Key::PickerPermTitle),
            Self::Camera => picker_l10n::t(picker_l10n::Key::PickerPermTitle),
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Remote => "wants to control your keyboard and pointer.",
            Self::ScreenCast => "wants to share your screen.",
            Self::Network | Self::Camera => "",
        }
    }

    fn permission_actions(self) -> Option<&'static [i32]> {
        match self {
            Self::Network => Some(&NETWORK_RESULTS),
            Self::Camera => Some(&[11, 0]),
            _ => None,
        }
    }
}

fn network_labels() -> [String; 7] {
    use picker_l10n::{Key, t};
    [
        t(Key::PickerPermTitle),
        t(Key::PickerPermNetworkHeading),
        t(Key::PickerPermNetworkRequest),
        t(Key::PickerPermNetworkNote),
        t(Key::PickerPermDeny),
        t(Key::PickerPermOnce),
        t(Key::PickerPermAlways),
    ]
}

fn camera_labels() -> [String; 7] {
    use picker_l10n::{Key, t};
    [
        t(Key::PickerPermTitle),
        t(Key::PickerPermCameraHeading),
        t(Key::PickerPermCameraRequest),
        t(Key::PickerPermCameraNote),
        String::new(),
        t(Key::PickerPermDeny),
        t(Key::PickerPermAllow),
    ]
}

#[derive(Parser)]
#[command(name = "aurora-picker", about = "Choose a file for an application")]
struct Args {
    /// Inspect a TrueType file and offer to install it for this user.
    #[arg(long, conflicts_with_all = ["out", "save", "directory", "confirm_remote", "confirm_screencast", "confirm_network", "confirm_camera"])]
    install_font: Option<PathBuf>,
    /// Directory to show first.
    #[arg(long, default_value = ".")]
    start: PathBuf,
    /// File to write the chosen absolute path into (required unless confirming).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Save mode: choose a destination name instead of an existing file.
    #[arg(long)]
    save: bool,
    /// Choose the currently displayed folder.
    #[arg(long, conflicts_with = "save")]
    directory: bool,
    /// Initial destination name in save mode.
    #[arg(long, default_value = "untitled")]
    name: String,
    /// Show a consent card for a remote-control session instead of files.
    /// Exits 0 when allowed and 1 when denied.
    #[arg(long)]
    confirm_remote: bool,
    /// Show a consent card for a screen-sharing session instead of files.
    #[arg(long)]
    confirm_screencast: bool,
    /// Show the network consent card after an application attempts to connect.
    #[arg(long)]
    confirm_network: bool,
    /// Show the camera permission card for a portal request.
    #[arg(long, conflicts_with = "confirm_network")]
    confirm_camera: bool,
    /// Application id shown on the consent card.
    #[arg(long, default_value = "An application")]
    app: String,
    /// Optional JSON file containing XDG FileChooser `filters` and `current_filter` (UF3).
    #[arg(long)]
    filters_file: Option<PathBuf>,
    /// Optional file path to write the selected filter index upon submission (UF3).
    #[arg(long)]
    filter_out: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusZone {
    PathBar,
    CopyPath,
    Tree,
    List,
    Filter,
    Cancel,
    Primary,
}

struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: Option<u64>,
}

fn chooser_title(save: bool, directory: bool) -> String {
    if save {
        picker_l10n::t(PickerKey::PickerSave)
    } else if directory {
        aurora_i18n::common::files_open_folder()
    } else {
        picker_l10n::t(PickerKey::PickerOpen)
    }
}

fn app_id_for_mode(installing_font: bool, confirm_mode: Option<ConfirmMode>) -> &'static str {
    if installing_font {
        "org.aurora.FontInstaller"
    } else if confirm_mode
        .and_then(ConfirmMode::permission_actions)
        .is_some()
    {
        "org.aurora.PermissionPrompt"
    } else if confirm_mode.is_some() {
        "org.aurora.Consent"
    } else {
        "org.aurora.Picker"
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let confirm_mode = if args.confirm_network {
        Some(ConfirmMode::Network)
    } else if args.confirm_camera {
        Some(ConfirmMode::Camera)
    } else if args.confirm_remote {
        Some(ConfirmMode::Remote)
    } else if args.confirm_screencast {
        Some(ConfirmMode::ScreenCast)
    } else {
        None
    };
    let confirming = confirm_mode.is_some();
    let permission_card = confirm_mode
        .and_then(ConfirmMode::permission_actions)
        .is_some();
    let font_installer = args.install_font.as_deref().map(font::Installer::inspect);
    let installing_font = font_installer.is_some();
    if !confirming && !installing_font && args.out.is_none() {
        bail!("--out is required for the file picker");
    }
    let out = args.out.clone().unwrap_or_default();
    let current_dir = args
        .start
        .canonicalize()
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));
    let tree_root = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|h| h.canonicalize().ok())
        .filter(|h| current_dir.starts_with(h))
        .unwrap_or_else(|| PathBuf::from("/"));
    let mut tree_expanded = BTreeSet::new();
    uf3::expand_ancestors(&tree_root, &current_dir, &mut tree_expanded);
    let tree_rows = if confirming || installing_font {
        Vec::new()
    } else {
        uf3::build_tree_rows(&tree_root, &tree_expanded)
    };
    let payload = args
        .filters_file
        .as_deref()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<uf3::FilterPayload>(&s).ok())
        .unwrap_or_default();
    let (filters, active_filter) = uf3::normalize_filters(
        payload,
        &picker_l10n::t(PickerKey::PickerAllFiles),
        args.directory,
    );
    let entries = if confirming || installing_font {
        Vec::new()
    } else {
        picker_entries(&current_dir, args.directory, filters.get(active_filter))
    };

    let title = if installing_font {
        font::Installer::title()
    } else if let Some(mode) = confirm_mode {
        mode.title()
    } else {
        chooser_title(args.save, args.directory)
    };
    // Keep permission/consent dialogs on separate app_ids so their small
    // geometry in session.json never overwrites the file picker's saved size.
    let app_id = app_id_for_mode(installing_font, confirm_mode);
    let (init_w, init_h) = if installing_font {
        (font::WIDTH as i32, font::HEIGHT as i32)
    } else if permission_card {
        (NETWORK_WIDTH as i32, NETWORK_HEIGHT as i32)
    } else {
        (WIDTH as i32, HEIGHT as i32)
    };
    let mut config = AppConfig::new(app_id, title, init_w, init_h);
    if installing_font {
        config.min_size = Some((font::WIDTH as i32, font::HEIGHT as i32));
        config.max_size = Some((font::WIDTH as i32, font::HEIGHT as i32));
        config.fixed_floating_size = true;
    } else if permission_card {
        config.min_size = Some((NETWORK_WIDTH as i32, NETWORK_HEIGHT as i32));
        config.max_size = Some((NETWORK_WIDTH as i32, NETWORK_HEIGHT as i32));
        config.fixed_floating_size = true;
    } else if confirming {
        config.min_size = Some((420, 240));
    } else {
        config.min_size = Some((420, 320));
        config.max_size = Some((WIDTH as i32, HEIGHT as i32));
        config.max_floating_size = Some((WIDTH as i32, HEIGHT as i32));
    }
    config.backend = PresentBackend::Auto;
    config.tick_interval = Duration::from_millis(100);
    config.watch_settings = false;
    config.enable_clipboard = true;
    config.settings = Some(settings.clone());

    let mut path_input = TextInput::new().with_max_chars(4096);
    path_input.set_text(current_dir.to_string_lossy().into_owned());

    let app = App {
        width: init_w as u32,
        height: init_h as u32,
        exit: false,
        font_installer,
        text: TextRenderer::new(),
        current_dir,
        tree_root,
        tree_expanded,
        tree_rows,
        scroll_steps: Default::default(),
        tree_offset: 0,
        show_tree: true,
        editing_path: false,
        last_path_bar: uf3::BoxRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        },
        path_input,
        breadcrumb_hits: Vec::new(),
        filters,
        active_filter,
        filter_menu_open: false,
        filter_out: args.filter_out,
        focus_zone: FocusZone::List,
        keyboard_focus_visible: false,
        entries,
        selected: 0,
        offset: 0,
        last_click: None,
        out,
        save: args.save,
        directory: args.directory,
        name: args.name,
        confirm: confirm_mode.map(|mode| (mode, args.app.clone())),
        confirm_allowed: false,
        network_result: 1,
        network_focus: 0,
        network_keyboard_focus: false,
        network_theme: Theme::from(&settings),
        dir_transition: aurora_ui::widgets::motion::ViewTransition::default(),
    };

    let app = run_app(config, app)?;
    if permission_card {
        std::process::exit(app.network_result);
    }
    if confirming && !app.confirm_allowed {
        // The portal reads the exit status; a closed window is a denial.
        std::process::exit(1);
    }
    Ok(())
}

struct App {
    width: u32,
    height: u32,
    exit: bool,
    font_installer: Option<font::Installer>,
    text: TextRenderer,
    current_dir: PathBuf,
    tree_root: PathBuf,
    tree_expanded: BTreeSet<PathBuf>,
    tree_rows: Vec<uf3::TreeRow>,
    scroll_steps: aurora_ui::app::ScrollSteps,
    tree_offset: usize,
    show_tree: bool,
    editing_path: bool,
    last_path_bar: uf3::BoxRect,
    path_input: TextInput,
    breadcrumb_hits: Vec<(uf3::BoxRect, PathBuf)>,
    filters: Vec<uf3::FilterSpec>,
    active_filter: usize,
    filter_menu_open: bool,
    filter_out: Option<PathBuf>,
    focus_zone: FocusZone,
    keyboard_focus_visible: bool,
    entries: Vec<Entry>,
    selected: usize,
    offset: usize,
    last_click: Option<(usize, Instant)>,
    out: PathBuf,
    save: bool,
    directory: bool,
    name: String,
    /// `Some(app_id)` in consent-card mode.
    confirm: Option<(ConfirmMode, String)>,
    confirm_allowed: bool,
    network_result: i32,
    network_focus: usize,
    network_keyboard_focus: bool,
    network_theme: Theme,
    dir_transition: aurora_ui::widgets::motion::ViewTransition<PathBuf>,
}

impl App {
    fn current_filter(&self) -> Option<&uf3::FilterSpec> {
        if self.directory {
            None
        } else {
            self.filters.get(self.active_filter)
        }
    }

    fn reload(&mut self) {
        self.entries = picker_entries(&self.current_dir, self.directory, self.current_filter());
        self.selected = 0;
        self.offset = 0;
        self.last_click = None;
        if !self.current_dir.starts_with(&self.tree_root) {
            self.tree_root = PathBuf::from("/");
        }
        uf3::expand_ancestors(&self.tree_root, &self.current_dir, &mut self.tree_expanded);
        self.tree_rows = uf3::build_tree_rows(&self.tree_root, &self.tree_expanded);
        if !self.editing_path {
            self.path_input
                .set_text(self.current_dir.to_string_lossy().into_owned());
        }
    }

    fn navigate_to(&mut self, dir: PathBuf) {
        let target = dir.canonicalize().unwrap_or(dir);
        if target.is_dir() {
            self.current_dir = target;
            self.editing_path = false;
            self.filter_menu_open = false;
            self.reload();
        }
    }

    fn write_filter_choice(&self) {
        if let Some(out) = &self.filter_out {
            let _ = fs::write(out, self.active_filter.to_string());
        }
    }

    fn layout(&mut self) -> uf3::PickerLayout {
        let style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        let cancel_label = aurora_i18n::common::files_cancel();
        let primary_label = self.primary_label();
        let cancel_w =
            (self.text.measure_styled(&cancel_label, style).ceil() as i32 + 24).max(BUTTON_W);
        let primary_w =
            (self.text.measure_styled(&primary_label, style).ceil() as i32 + 24).max(BUTTON_W);
        let show_filter = !self.directory && !self.filters.is_empty();
        let filter_w = if let Some(f) = self.current_filter() {
            (self.text.measure_styled(&f.label, style).ceil() as i32 + 44).clamp(132, 240)
        } else {
            140
        };
        uf3::compute_picker_layout(
            self.width.max(1) as i32,
            self.height.max(1) as i32,
            INSET,
            GAP,
            HEADING_H,
            CONTROL_H,
            self.show_tree,
            self.save,
            show_filter,
            cancel_w,
            primary_w,
            filter_w,
        )
    }

    fn visible_rows(&mut self) -> usize {
        let lay = self.layout();
        ((lay.list_pane.h - HEADER_H) / ROW_HEIGHT).max(1) as usize
    }

    fn up(&mut self) {
        if let Some(parent) = self.current_dir.parent() {
            self.navigate_to(parent.to_path_buf());
        }
    }

    fn choose(&mut self, index: usize) {
        let Some(entry) = self
            .entries
            .get(index)
            .map(|e| (e.is_dir, e.path.clone(), e.name.clone()))
        else {
            return;
        };
        if entry.0 {
            self.navigate_to(entry.1);
            return;
        }
        if self.save {
            self.name = entry.2;
            return;
        }
        if let Some(parent) = self.out.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(&self.out, entry.1.as_os_str().as_encoded_bytes()).is_ok() {
            self.write_filter_choice();
            self.exit = true;
        }
    }

    fn confirm(&mut self) {
        let name = self.name.as_str();
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return;
        }
        let target = self.current_dir.join(name);
        if let Some(parent) = self.out.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(&self.out, target.as_os_str().as_encoded_bytes()).is_ok() {
            self.write_filter_choice();
            self.exit = true;
        }
    }

    fn confirm_directory(&mut self) {
        if fs::write(&self.out, self.current_dir.as_os_str().as_encoded_bytes()).is_ok() {
            self.exit = true;
        }
    }

    fn submit(&mut self) {
        if self.save {
            self.confirm();
        } else if self.directory {
            self.confirm_directory();
        } else {
            self.choose(self.selected);
        }
    }

    fn cycle_filter(&mut self, delta: isize) {
        if self.filters.is_empty() || self.directory {
            return;
        }
        let len = self.filters.len() as isize;
        self.active_filter = ((self.active_filter as isize + delta).rem_euclid(len)) as usize;
        self.entries = picker_entries(&self.current_dir, self.directory, self.current_filter());
        self.selected = 0;
        self.offset = 0;
        self.last_click = None;
    }

    fn copy_current_path(&mut self, ctx: &mut AppContext<'_>, serial: Option<u32>) {
        let full = self.current_dir.to_string_lossy().into_owned();
        ctx.copy_text(&full, serial);
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!("picker-path-copied path={full}");
        }
    }

    fn focus_order(&self) -> Vec<FocusZone> {
        let mut order = vec![FocusZone::PathBar, FocusZone::CopyPath];
        if self.show_tree {
            order.push(FocusZone::Tree);
        }
        order.push(FocusZone::List);
        if !self.directory && !self.filters.is_empty() {
            order.push(FocusZone::Filter);
        }
        order.push(FocusZone::Cancel);
        order.push(FocusZone::Primary);
        order
    }

    fn step_focus(&mut self, delta: isize) {
        let order = self.focus_order();
        let pos = order
            .iter()
            .position(|&z| z == self.focus_zone)
            .unwrap_or(0) as isize;
        let next = (pos + delta).rem_euclid(order.len() as isize) as usize;
        self.focus_zone = order[next];
        self.keyboard_focus_visible = true;
        if self.focus_zone != FocusZone::PathBar {
            self.editing_path = false;
        }
    }

    fn draw(&mut self, output_scale: f32) -> SceneNode {
        if let Some((mode, app)) = self.confirm.clone() {
            return self.draw_confirm(mode, &app, output_scale);
        }
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        if let Some(mut installer) = self.font_installer.take() {
            let root = installer.draw(self, output_scale);
            self.font_installer = Some(installer);
            return root;
        }
        let theme = self.network_theme;
        let lay = self.layout();
        self.last_path_bar = lay.path_bar;
        let dump = aurora_text::layout::LayoutDump::from_env();
        dump.rect(
            "picker.path",
            aurora_text::layout::Rect::new(
                lay.path_bar.x as f32,
                lay.path_bar.y as f32,
                lay.path_bar.w as f32,
                lay.path_bar.h as f32,
            ),
        );
        dump.rect(
            "picker.copy_path",
            aurora_text::layout::Rect::new(
                lay.copy_path_btn.x as f32,
                lay.copy_path_btn.y as f32,
                lay.copy_path_btn.w as f32,
                lay.copy_path_btn.h as f32,
            ),
        );
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            let tree_synced = self.tree_rows.iter().any(|r| r.path == self.current_dir);
            eprintln!(
                "picker-state dir={} filter={} entries={} tree_synced={} focus={:?}",
                self.current_dir.display(),
                self.active_filter,
                self.entries.len(),
                tree_synced,
                self.focus_zone
            );
        }
        if let Some(tp) = lay.tree_pane {
            dump.rect(
                "picker.tree",
                aurora_text::layout::Rect::new(tp.x as f32, tp.y as f32, tp.w as f32, tp.h as f32),
            );
        }
        dump.rect(
            "picker.list",
            aurora_text::layout::Rect::new(
                lay.list_pane.x as f32,
                lay.list_pane.y as f32,
                lay.list_pane.w as f32,
                lay.list_pane.h as f32,
            ),
        );
        if let Some(fb) = lay.filter_btn {
            dump.rect(
                "picker.filter",
                aurora_text::layout::Rect::new(fb.x as f32, fb.y as f32, fb.w as f32, fb.h as f32),
            );
        }
        dump.rect(
            "picker.cancel",
            aurora_text::layout::Rect::new(
                lay.cancel_btn.x as f32,
                lay.cancel_btn.y as f32,
                lay.cancel_btn.w as f32,
                lay.cancel_btn.h as f32,
            ),
        );
        dump.rect(
            "picker.primary",
            aurora_text::layout::Rect::new(
                lay.primary_btn.x as f32,
                lay.primary_btn.y as f32,
                lay.primary_btn.w as f32,
                lay.primary_btn.h as f32,
            ),
        );

        let label = |size, line, weight| TextStyle::new(size, line, "Inter").weight(weight);
        let btn_el =
            |name: &str, w: f32, text: String, primary: bool, enabled: bool, focused: bool| {
                let ink = if !enabled {
                    theme.text_3
                } else if primary {
                    theme.on_accent
                } else {
                    theme.text
                };
                let mut el = Element::row()
                    .name(name)
                    .size(w, CONTROL_H as f32)
                    .radius(8.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .justify_content(LayoutJustify::CENTER)
                    .bg(if primary && enabled {
                        theme.accent
                    } else {
                        theme.card()
                    })
                    .cursor(if enabled {
                        CursorHint::Pointer
                    } else {
                        CursorHint::Default
                    })
                    .child(
                        Element::label(
                            SceneLabel::new(text, label(12.0, 18.0, WEIGHT_LABEL))
                                .color(ink)
                                .align(TextAlign::Center)
                                .single_line()
                                .vertical_center(),
                        )
                        .h_full(),
                    );
                if focused {
                    el = el.border(theme.accent, 1.5);
                } else if !(primary && enabled) {
                    el = el.border(theme.glass_border, 1.0);
                }
                if enabled {
                    el = el.interactive();
                }
                el
            };

        // Top toolbar: Up button, optional tree toggle, path bar, copy-path button.
        let mut crumb_targets: Vec<(String, PathBuf)> = Vec::new();
        let path_el = if self.editing_path {
            let input_style = InputStyle {
                font_size: 12.0,
                line_height: 16.0,
                family: "JetBrains Mono",
                text: colour(theme.text),
                placeholder: colour(theme.text_3),
                background: colour(theme.card()),
                border: colour(theme.glass_border),
                accent: colour(theme.accent),
                radius: 8.0,
                padding: 10.0,
            };
            Element::box_()
                .flex_1()
                .h(CONTROL_H as f32)
                .child(text_input(
                    &self.path_input,
                    input_style,
                    true,
                    picker_l10n::t(PickerKey::PickerPathPlaceholder),
                    None,
                    CONTROL_H as f32,
                    Some("picker.path_input".into()),
                ))
        } else {
            let crumbs = uf3::breadcrumbs(&self.current_dir);
            let crumb_style = TextStyle::new(11.5, 16.0, "JetBrains Mono");
            let widths: Vec<i32> = crumbs
                .iter()
                .map(|c| self.text.measure_styled(&c.label, crumb_style).ceil() as i32 + 12)
                .collect();
            let sep_w = 10;
            let avail_w = (lay.path_bar.w - 16).max(32);
            let mut start = 0usize;
            while start + 1 < crumbs.len() {
                let sum: i32 =
                    widths[start..].iter().sum::<i32>() + sep_w * (crumbs.len() - start - 1) as i32;
                if sum <= avail_w {
                    break;
                }
                start += 1;
            }
            let mut bar = Element::row()
                .name("picker.path")
                .flex_1()
                .h(CONTROL_H as f32)
                .px(8.0)
                .align_items(LayoutAlignItems::CENTER)
                .radius(8.0)
                .bg(theme.card())
                .border(
                    if self.keyboard_focus_visible && self.focus_zone == FocusZone::PathBar {
                        theme.accent
                    } else {
                        theme.glass_border
                    },
                    1.0,
                )
                .clip();
            for (idx, crumb) in crumbs.iter().enumerate().skip(start) {
                if idx > start {
                    bar = bar.child(
                        Element::text("›", crumb_style)
                            .text_color(theme.text_3)
                            .px(2.0)
                            .single_line()
                            .flex_shrink(0.0),
                    );
                }
                let cname = format!("picker.crumb.{idx}");
                crumb_targets.push((cname.clone(), crumb.path.clone()));
                let is_last = idx + 1 == crumbs.len();
                bar = bar.child(
                    Element::row()
                        .name(cname)
                        .h((CONTROL_H - 6) as f32)
                        .px(6.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .radius(5.0)
                        .interactive()
                        .cursor(CursorHint::Pointer)
                        .child(
                            Element::text(crumb.label.clone(), crumb_style)
                                .text_color(if is_last { theme.text } else { theme.text_2 })
                                .single_line(),
                        ),
                );
            }
            bar
        };

        let copy_icon = Element::box_()
            .size(13.0, 14.0)
            .relative()
            .child(
                Element::box_()
                    .absolute()
                    .inset(Some(0.0), None, None, Some(4.0))
                    .size(9.0, 10.0)
                    .radius(2.0)
                    .border(theme.text_2, 1.0),
            )
            .child(
                Element::box_()
                    .absolute()
                    .inset(Some(4.0), None, None, Some(0.0))
                    .size(9.0, 10.0)
                    .radius(2.0)
                    .bg(theme.card())
                    .border(theme.text, 1.0),
            );
        let copy_btn = Element::row()
            .name("picker.copy_path")
            .size(lay.copy_path_btn.w as f32, CONTROL_H as f32)
            .radius(8.0)
            .bg(theme.card())
            .border(
                if self.keyboard_focus_visible && self.focus_zone == FocusZone::CopyPath {
                    theme.accent
                } else {
                    theme.glass_border
                },
                1.0,
            )
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::CENTER)
            .interactive()
            .cursor(CursorHint::Pointer)
            .child(copy_icon);

        let toolbar = Element::row()
            .w_full()
            .h(CONTROL_H as f32)
            .gap(GAP as f32)
            .align_items(LayoutAlignItems::CENTER)
            .child(btn_el(
                "picker.up",
                lay.up_btn.w as f32,
                "↑".into(),
                false,
                self.current_dir.parent().is_some(),
                false,
            ))
            .maybe_child(lay.tree_toggle_btn.map(|tb| {
                btn_el(
                    "picker.tree_toggle",
                    tb.w as f32,
                    "☰".into(),
                    self.show_tree,
                    true,
                    false,
                )
            }))
            .child(path_el)
            .child(copy_btn);

        // Tree pane (when visible).
        let tree_el = lay.tree_pane.map(|tp| {
            let mut pane = Element::column()
                .name("picker.tree")
                .w(tp.w as f32)
                .h_full()
                .flex_shrink(0.0)
                .radius(8.0)
                .bg(theme.card())
                .border(
                    if self.keyboard_focus_visible && self.focus_zone == FocusZone::Tree {
                        theme.accent
                    } else {
                        theme.glass_border
                    },
                    1.0,
                )
                .clip()
                .child(
                    Element::row()
                        .w_full()
                        .h(HEADER_H as f32)
                        .px(10.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .child(
                            Element::text(
                                picker_l10n::t(PickerKey::PickerFolders),
                                label(11.0, 16.0, WEIGHT_LABEL),
                            )
                            .text_color(theme.text_2)
                            .single_line(),
                        ),
                )
                .child(Element::box_().w_full().h(1.0).bg(theme.hairline));
            let tree_row_h = 26;
            let visible_tree = ((tp.h - HEADER_H) / tree_row_h).max(1) as usize;
            let end = (self.tree_offset + visible_tree).min(self.tree_rows.len());
            for row in &self.tree_rows[self.tree_offset..end] {
                let active = row.path == self.current_dir;
                let indent = (row.depth.min(4) as f32) * 10.0;
                let glyph = if !row.has_children {
                    "·"
                } else if row.expanded {
                    "▾"
                } else {
                    "▸"
                };
                pane = pane.child(
                    Element::row()
                        .w_full()
                        .h(tree_row_h as f32)
                        .padding(0.0, 8.0, 0.0, 8.0 + indent)
                        .align_items(LayoutAlignItems::CENTER)
                        .radius(5.0)
                        .bg(if active {
                            theme.accent_soft
                        } else {
                            [0, 0, 0, 0]
                        })
                        .interactive()
                        .cursor(CursorHint::Pointer)
                        .child(
                            Element::text(
                                format!("{glyph} {}", row.name),
                                label(12.0, 17.0, if active { WEIGHT_LABEL } else { WEIGHT_BODY }),
                            )
                            .text_color(if active { theme.text } else { theme.text_2 })
                            .single_line()
                            .min_w(0.0),
                        ),
                );
            }
            pane
        });

        // Main file list pane.
        let lp = lay.list_pane;
        let show_size_col = lp.w >= 260;
        let column_style = label(11.0, 16.0, WEIGHT_LABEL);
        let mut list_pane = Element::column()
            .name("picker.list")
            .flex_1()
            .h_full()
            .min_w(0.0)
            .radius(8.0)
            .bg(theme.card())
            .border(
                if self.keyboard_focus_visible && self.focus_zone == FocusZone::List {
                    theme.accent
                } else {
                    theme.glass_border
                },
                1.0,
            )
            .clip()
            .child(
                Element::row()
                    .w_full()
                    .h(HEADER_H as f32)
                    .px(12.0)
                    .align_items(LayoutAlignItems::CENTER)
                    .child(
                        Element::text(aurora_i18n::common::files_column_name(), column_style)
                            .text_color(theme.text_2)
                            .single_line()
                            .flex_1(),
                    )
                    .maybe_child(show_size_col.then(|| {
                        Element::text(aurora_i18n::common::files_column_size(), column_style)
                            .text_color(theme.text_2)
                            .single_line()
                            .flex_shrink(0.0)
                    })),
            )
            .child(Element::box_().w_full().h(1.0).bg(theme.hairline));

        if self.entries.is_empty() {
            list_pane = list_pane.child(
                Element::text(
                    picker_l10n::t(PickerKey::PickerEmpty),
                    label(13.0, 18.0, WEIGHT_BODY),
                )
                .text_color(theme.text_2)
                .padding(16.0, 16.0, 0.0, 16.0),
            );
        } else {
            let vis_rows = ((lp.h - HEADER_H) / ROW_HEIGHT).max(1) as usize;
            for index in self.offset..(self.offset + vis_rows).min(self.entries.len()) {
                let y = lp.y + HEADER_H + (index - self.offset) as i32 * ROW_HEIGHT;
                dump.rect(
                    &format!("picker.row.{index}"),
                    aurora_text::layout::Rect::new(
                        lp.x as f32,
                        y as f32,
                        lp.w as f32,
                        ROW_HEIGHT as f32,
                    ),
                );
                let entry = &self.entries[index];
                let selected = index == self.selected;
                let glyph = if entry.is_dir { "▸" } else { "▪" };
                let size = entry.size.map(file_size).unwrap_or_else(|| "—".into());
                list_pane = list_pane.child(
                    Element::row()
                        .w_full()
                        .h(ROW_HEIGHT as f32)
                        .px(12.0)
                        .gap(8.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .radius(5.0)
                        .bg(if selected {
                            theme.accent_soft
                        } else {
                            [0, 0, 0, 0]
                        })
                        .interactive()
                        .cursor(CursorHint::Pointer)
                        .child(
                            Element::text(
                                format!("{glyph}  {}", entry.name),
                                label(
                                    13.0,
                                    18.0,
                                    if selected { WEIGHT_LABEL } else { WEIGHT_BODY },
                                ),
                            )
                            .text_color(theme.text)
                            .single_line()
                            .flex_1()
                            .min_w(0.0),
                        )
                        .maybe_child(show_size_col.then(|| {
                            Element::text(size, column_style)
                                .text_color(theme.text_2)
                                .single_line()
                                .flex_shrink(0.0)
                        })),
                );
            }
        }

        let panes = Element::row()
            .w_full()
            .flex_1()
            .min_h(0.0)
            .gap(GAP as f32)
            .maybe_child(tree_el)
            .child(list_pane);

        let save_row = lay.save_name_bar.map(|_| {
            let style = label(13.0, 18.0, WEIGHT_BODY);
            Element::row()
                .w_full()
                .h(CONTROL_H as f32)
                .gap(GAP as f32)
                .align_items(LayoutAlignItems::CENTER)
                .child(
                    Element::text(picker_l10n::t(PickerKey::PickerFileName), style)
                        .text_color(theme.text)
                        .single_line()
                        .flex_shrink(0.0),
                )
                .child(
                    Element::row()
                        .flex_1()
                        .h(CONTROL_H as f32)
                        .px(10.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .radius(8.0)
                        .bg(theme.card())
                        .border(theme.glass_border, 1.0)
                        .child(
                            Element::text(self.name.clone(), style)
                                .text_color(theme.text)
                                .single_line()
                                .min_w(0.0),
                        ),
                )
        });

        let filter_btn = lay.filter_btn.map(|fb| {
            let filter_text = self
                .current_filter()
                .map(|f| {
                    format!(
                        "{}: {} ▾",
                        picker_l10n::t(PickerKey::PickerFilterLabel),
                        f.label
                    )
                })
                .unwrap_or_else(|| picker_l10n::t(PickerKey::PickerAllFiles));
            Element::row()
                .name("picker.filter")
                .size(fb.w as f32, CONTROL_H as f32)
                .px(10.0)
                .align_items(LayoutAlignItems::CENTER)
                .radius(8.0)
                .bg(theme.card())
                .border(
                    if self.keyboard_focus_visible && self.focus_zone == FocusZone::Filter {
                        theme.accent
                    } else {
                        theme.glass_border
                    },
                    1.0,
                )
                .interactive()
                .cursor(CursorHint::Pointer)
                .child(
                    Element::text(filter_text, label(11.5, 17.0, WEIGHT_BODY))
                        .text_color(theme.text)
                        .single_line()
                        .min_w(0.0),
                )
        });

        let footer = Element::row()
            .w_full()
            .h(CONTROL_H as f32)
            .gap(GAP as f32)
            .align_items(LayoutAlignItems::CENTER)
            .maybe_child(filter_btn)
            .child(Element::spacer())
            .child(btn_el(
                "picker.cancel",
                lay.cancel_btn.w as f32,
                aurora_i18n::common::files_cancel(),
                false,
                true,
                self.keyboard_focus_visible && self.focus_zone == FocusZone::Cancel,
            ))
            .child(btn_el(
                "picker.primary",
                lay.primary_btn.w as f32,
                self.primary_label(),
                true,
                self.can_submit(),
                self.keyboard_focus_visible && self.focus_zone == FocusZone::Primary,
            ));

        let filter_overlay = if self.filter_menu_open
            && let Some(fb) = lay.filter_btn
            && !self.filters.is_empty()
        {
            let row_h = 28;
            let menu_h = (self.filters.len() as i32 * row_h + 8).min(height - 32);
            let menu_w = fb.w.max(200).min(width - 2 * INSET);
            let menu_x = fb.x.min(width - INSET - menu_w).max(INSET);
            let menu_y = (fb.y - menu_h - 4).max(INSET);
            let mut menu = Element::column()
                .absolute()
                .inset(Some(menu_y as f32), None, None, Some(menu_x as f32))
                .size(menu_w as f32, menu_h as f32)
                .p(4.0)
                .radius(8.0)
                .bg(theme.surface)
                .border(theme.accent, 1.0)
                .clip();
            for (idx, f) in self.filters.iter().enumerate() {
                let active = idx == self.active_filter;
                menu = menu.child(
                    Element::row()
                        .w_full()
                        .h(row_h as f32)
                        .px(8.0)
                        .align_items(LayoutAlignItems::CENTER)
                        .radius(5.0)
                        .bg(if active {
                            theme.accent_soft
                        } else {
                            [0, 0, 0, 0]
                        })
                        .interactive()
                        .cursor(CursorHint::Pointer)
                        .child(
                            Element::text(
                                f.label.clone(),
                                label(12.0, 17.0, if active { WEIGHT_LABEL } else { WEIGHT_BODY }),
                            )
                            .text_color(theme.text)
                            .single_line(),
                        ),
                );
            }
            Some(menu)
        } else {
            None
        };

        let root = Element::box_()
            .size(width as f32, height as f32)
            .bg(theme.surface)
            .relative()
            .child(
                Element::column()
                    .w_full()
                    .h_full()
                    .p(INSET as f32)
                    .gap(GAP as f32)
                    .child(
                        Element::text(
                            chooser_title(self.save, self.directory),
                            label(20.0, 26.0, WEIGHT_TITLE),
                        )
                        .h(HEADING_H as f32)
                        .text_color(theme.text)
                        .single_line(),
                    )
                    .child(toolbar)
                    .child(panes)
                    .maybe_child(save_row)
                    .child(footer),
            )
            .maybe_child(filter_overlay);

        let out = layout_at_scale(
            root,
            width,
            height,
            Some(&self.text),
            &mut IdGen::new(1),
            output_scale,
        );
        self.breadcrumb_hits.clear();
        for (cname, path) in crumb_targets {
            if let Some(r) = out.rect(&cname) {
                self.breadcrumb_hits.push((
                    uf3::BoxRect {
                        x: r.left,
                        y: r.top,
                        w: r.width(),
                        h: r.height(),
                    },
                    path,
                ));
            }
        }
        out.root
    }

    fn primary_label(&self) -> String {
        if self.save {
            picker_l10n::t(PickerKey::PickerSaveAction)
        } else if self.directory {
            picker_l10n::t(PickerKey::PickerSelect)
        } else {
            aurora_i18n::common::files_open()
        }
    }

    fn can_submit(&self) -> bool {
        if self.save {
            !self.name.is_empty()
                && self.name != "."
                && self.name != ".."
                && !self.name.contains('/')
        } else {
            self.directory || self.entries.get(self.selected).is_some()
        }
    }

    fn draw_confirm(&mut self, mode: ConfirmMode, app: &str, output_scale: f32) -> SceneNode {
        if let Some(actions) = mode.permission_actions() {
            return self.draw_permission(app, mode, actions.len(), output_scale);
        }
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let btn = |label: &str, bg: [u8; 4]| {
            Element::row()
                .size(CONFIRM_BUTTON_W as f32, CONFIRM_BUTTON_H as f32)
                .px(16.0)
                .radius(10.0)
                .bg(bg)
                .align_items(LayoutAlignItems::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .child(
                    Element::text(
                        label,
                        TextStyle::new(12.0, 17.0, "Inter").weight(WEIGHT_LABEL),
                    )
                    .text_color([0xF0, 0xF2, 0xF8, 255])
                    .single_line(),
                )
        };
        let root = Element::column()
            .size(width as f32, height as f32)
            .bg([0x0F, 0x11, 0x16, 255])
            .child(Element::box_().w_full().h(2.0).bg([0x40, 0x6E, 0xFF, 255]))
            .child(
                Element::column()
                    .w_full()
                    .flex_1()
                    .padding(18.0, 28.0, 24.0, 28.0)
                    .child(
                        Element::text(
                            mode.title(),
                            TextStyle::new(17.0, 23.0, "Inter").weight(WEIGHT_TITLE),
                        )
                        .text_color([0xF0, 0xF2, 0xF8, 255])
                        .single_line(),
                    )
                    .child(
                        Element::text(
                            app,
                            TextStyle::new(12.0, 17.0, "Inter").weight(WEIGHT_LABEL),
                        )
                        .margin(13.0, 0.0, 0.0, 0.0)
                        .text_color([0x40, 0x8E, 0xFF, 255])
                        .single_line(),
                    )
                    .child(
                        Element::text(mode.detail(), TextStyle::new(11.0, 16.0, "Inter"))
                            .margin(9.0, 0.0, 0.0, 0.0)
                            .text_color([0x8A, 0x92, 0xA4, 255])
                            .max_lines(2),
                    )
                    .child(Element::spacer())
                    .child(
                        Element::row()
                            .gap(18.0)
                            .child(btn("Allow", [0x40, 0x6E, 0xFF, 255]))
                            .child(btn("Deny", [0x2A, 0x2F, 0x3A, 255])),
                    ),
            );
        layout_at_scale(
            root,
            width,
            height,
            Some(&self.text),
            &mut IdGen::new(1),
            output_scale,
        )
        .root
    }

    fn draw_permission(
        &mut self,
        app: &str,
        mode: ConfirmMode,
        count: usize,
        output_scale: f32,
    ) -> SceneNode {
        let width = NETWORK_WIDTH as i32;
        let height = NETWORK_HEIGHT as i32;
        let theme = self.network_theme;
        let labels = if mode == ConfirmMode::Camera {
            camera_labels()
        } else {
            network_labels()
        };
        let body = TextStyle::new(12.0, 18.0, "Inter");
        let app_style = body.weight(WEIGHT_LABEL);
        let btn_style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);

        let mut btn_row = Element::row()
            .w_full()
            .justify_content(LayoutJustify::END)
            .gap(NETWORK_BUTTON_GAP as f32);
        for (index, label) in labels[labels.len() - count..].iter().enumerate() {
            let (fill, foreground) = if index + 1 == count {
                (theme.accent, theme.on_accent)
            } else {
                (theme.card(), theme.text)
            };
            let mut b = Element::row()
                .size(NETWORK_BUTTON_W as f32, NETWORK_BUTTON_H as f32)
                .radius(8.0)
                .bg(fill)
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .cursor(CursorHint::Pointer)
                .child(
                    Element::label(
                        SceneLabel::new(label.clone(), btn_style)
                            .color(foreground)
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .h_full(),
                );
            if self.network_keyboard_focus && self.network_focus == index {
                b = b.border(theme.accent, 2.0);
            }
            btn_row = btn_row.child(b);
        }

        let root = Element::column()
            .size(width as f32, height as f32)
            .bg(theme.surface)
            .padding(22.0, NETWORK_INSET as f32, 20.0, NETWORK_INSET as f32)
            .child(
                Element::text(
                    labels[1].clone(),
                    TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
                )
                .h(24.0)
                .text_color(theme.text)
                .single_line(),
            )
            .child(
                Element::row()
                    .w_full()
                    .margin(9.0, 0.0, 0.0, 0.0)
                    .child(
                        Element::text(app, app_style)
                            .text_color(theme.text)
                            .single_line(),
                    )
                    .child(
                        Element::text(format!(" {}", labels[2]), body)
                            .text_color(theme.text_2)
                            .single_line()
                            .flex_1()
                            .min_w(0.0),
                    ),
            )
            .child(
                Element::text(labels[3].clone(), body)
                    .margin(9.0, 0.0, 0.0, 0.0)
                    .text_color(theme.text_2)
                    .max_lines(2),
            )
            .child(Element::spacer())
            .child(btn_row);

        layout_at_scale(
            root,
            width,
            height,
            Some(&self.text),
            &mut IdGen::new(1),
            output_scale,
        )
        .root
    }

    fn move_selection(&mut self, delta: i32) {
        if self.entries.is_empty() {
            return;
        }
        let vis = self.visible_rows();
        let next = (self.selected as i32 + delta).clamp(0, self.entries.len() as i32 - 1) as usize;
        self.selected = next;
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + vis {
            self.offset = self.selected + 1 - vis;
        }
    }
}

fn colour([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn file_size(bytes: u64) -> String {
    aurora_i18n::format_bytes_decimal_current(bytes)
}

fn picker_entries(
    directory: &Path,
    folders_only: bool,
    filter: Option<&uf3::FilterSpec>,
) -> Vec<Entry> {
    let mut entries = read_entries(directory);
    if folders_only {
        entries.retain(|entry| entry.is_dir);
    } else if let Some(filter) = filter {
        entries.retain(|entry| entry.is_dir || filter.matches_file(&entry.name, &entry.path));
    }
    entries
}

fn read_entries(directory: &Path) -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Ok(read_dir) = fs::read_dir(directory) {
        let mut children = read_dir
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let metadata = entry.metadata().ok();
                let is_dir = metadata.as_ref().is_some_and(|file| file.is_dir()) || path.is_dir();
                let size = metadata
                    .filter(|file| file.is_file())
                    .map(|file| file.len());
                Some(Entry {
                    name,
                    path,
                    is_dir,
                    size,
                })
            })
            .collect::<Vec<_>>();
        children.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        entries.extend(children);
    }
    entries
}

impl AuroraApp for App {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        if self.font_installer.is_some() {
            (self.width, self.height) = (font::WIDTH, font::HEIGHT);
        } else if self
            .confirm
            .as_ref()
            .and_then(|(mode, _)| mode.permission_actions())
            .is_some()
        {
            (self.width, self.height) = (NETWORK_WIDTH, NETWORK_HEIGHT);
        } else {
            self.width = ctx.width().max(1) as u32;
            self.height = ctx.height().max(1) as u32;
        }
        let mut root = self.draw(ctx.scale_factor());
        // UF36: in-place content cross-fade on directory change (no whole-window slide).
        if self.confirm.is_none() && self.font_installer.is_none() {
            let (dir_gen, _) = self.dir_transition.observe(self.current_dir.clone(), 0);
            let list_x = if self.show_tree { 200 } else { 0 };
            aurora_ui::widgets::motion::apply_content_crossfade(
                &mut root,
                ctx.animator(),
                "picker.dir",
                dir_gen,
                aurora_ui::scene::SceneRect::xywh(
                    list_x,
                    48,
                    (self.width as i32 - list_x).max(0),
                    (self.height as i32 - 96).max(0),
                ),
                self.network_theme.surface,
            );
        }
        root
    }

    fn on_paste(&mut self, ctx: &mut AppContext<'_>, text: String) {
        if self.editing_path && self.path_input.insert_str(&text) {
            ctx.request_redraw();
        }
    }

    fn cursor_hint_at(&self, _hit: Option<&HitInfo>, x: f64, y: f64) -> CursorHint {
        if self.editing_path && self.last_path_bar.contains(x as i32, y as i32) {
            return CursorHint::Text;
        }
        CursorHint::Default
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        if let Some(installer) = self.font_installer.as_mut() {
            if let AppPointerKind::Press { button: 0x110, .. } = event.kind {
                self.exit = installer.click(event.x as i32, event.y as i32);
                if self.exit {
                    ctx.request_exit();
                } else {
                    ctx.request_redraw();
                }
            }
            return;
        }
        if self.confirm.is_some() {
            let AppPointerKind::Press { button: 0x110, .. } = event.kind else {
                return;
            };
            let (x, y) = (event.x, event.y);
            if let Some(actions) = self
                .confirm
                .as_ref()
                .and_then(|(mode, _)| mode.permission_actions())
            {
                if (f64::from(NETWORK_BUTTON_Y)..f64::from(NETWORK_BUTTON_Y + NETWORK_BUTTON_H))
                    .contains(&y)
                {
                    for (index, result) in actions.iter().enumerate() {
                        let left = permission_button_x(index, actions.len());
                        if (f64::from(left)..f64::from(left + NETWORK_BUTTON_W)).contains(&x) {
                            self.network_result = *result;
                            self.exit = true;
                            ctx.request_exit();
                            break;
                        }
                    }
                }
                return;
            }
            let top = confirm_button_y(self.height as i32) as f64;
            let bottom = top + CONFIRM_BUTTON_H as f64;
            if y >= top && y < bottom {
                let allow_x = confirm_button_x(0) as f64;
                if x >= allow_x && x < allow_x + CONFIRM_BUTTON_W as f64 {
                    self.confirm_allowed = true;
                }
                self.exit = true;
                ctx.request_exit();
            }
            return;
        }
        let (x, y) = (event.x as i32, event.y as i32);
        let lay = self.layout();
        if let AppPointerKind::Axis { vertical, .. } = &event.kind {
            let delta = self.scroll_steps.rows(*vertical, 1) as isize;
            if lay.tree_pane.is_some_and(|tp| tp.contains(x, y)) {
                let tp = lay.tree_pane.unwrap();
                let vis = ((tp.h - HEADER_H) / 26).max(1) as usize;
                let max = self.tree_rows.len().saturating_sub(vis);
                self.tree_offset = self.tree_offset.saturating_add_signed(delta).min(max);
            } else if lay.list_pane.contains(x, y) {
                let vis = ((lay.list_pane.h - HEADER_H) / ROW_HEIGHT).max(1) as usize;
                let max = self.entries.len().saturating_sub(vis);
                self.offset = self.offset.saturating_add_signed(delta).min(max);
            } else {
                return;
            }
        } else if let AppPointerKind::Press {
            button: 0x110,
            serial,
            ..
        } = event.kind
        {
            self.keyboard_focus_visible = false;
            if self.filter_menu_open
                && let Some(fb) = lay.filter_btn
            {
                let row_h = 28;
                let menu_h = (self.filters.len() as i32 * row_h + 8).min(self.height as i32 - 32);
                let menu_w = fb.w.max(200).min(self.width as i32 - 2 * INSET);
                let menu_x = fb.x.min(self.width as i32 - INSET - menu_w).max(INSET);
                let menu_y = (fb.y - menu_h - 4).max(INSET);
                if x >= menu_x && x < menu_x + menu_w && y >= menu_y && y < menu_y + menu_h {
                    let idx = ((y - menu_y - 4) / row_h).max(0) as usize;
                    if idx < self.filters.len() {
                        self.active_filter = idx;
                        self.entries = picker_entries(
                            &self.current_dir,
                            self.directory,
                            self.current_filter(),
                        );
                        self.selected = 0;
                        self.offset = 0;
                    }
                }
                self.filter_menu_open = false;
            } else if lay.up_btn.contains(x, y) {
                self.up();
            } else if lay.tree_toggle_btn.is_some_and(|tb| tb.contains(x, y)) {
                self.show_tree = !self.show_tree;
            } else if lay.copy_path_btn.contains(x, y) {
                self.copy_current_path(ctx, Some(serial));
            } else if lay.path_bar.contains(x, y) {
                if !self.editing_path {
                    if let Some((_, target)) = self
                        .breadcrumb_hits
                        .iter()
                        .find(|(rect, _)| rect.contains(x, y))
                        .cloned()
                    {
                        if target == self.current_dir {
                            self.editing_path = true;
                            self.focus_zone = FocusZone::PathBar;
                            self.path_input
                                .set_text(self.current_dir.to_string_lossy().into_owned());
                            self.path_input.select_all();
                        } else {
                            self.navigate_to(target);
                        }
                    } else {
                        self.editing_path = true;
                        self.focus_zone = FocusZone::PathBar;
                        self.path_input
                            .set_text(self.current_dir.to_string_lossy().into_owned());
                        self.path_input.select_all();
                    }
                }
            } else if let Some(tp) = lay.tree_pane
                && tp.contains(x, y)
                && y >= tp.y + HEADER_H
            {
                self.editing_path = false;
                let idx = self.tree_offset + ((y - tp.y - HEADER_H) / 26) as usize;
                if let Some(row) = self.tree_rows.get(idx).cloned() {
                    let chevron_right = tp.x + 22 + (row.depth.min(4) as i32) * 10;
                    if row.has_children && x <= chevron_right {
                        if self.tree_expanded.contains(&row.path) {
                            self.tree_expanded.remove(&row.path);
                        } else {
                            self.tree_expanded.insert(row.path.clone());
                        }
                        self.tree_rows = uf3::build_tree_rows(&self.tree_root, &self.tree_expanded);
                    } else {
                        self.navigate_to(row.path);
                    }
                }
            } else if lay.filter_btn.is_some_and(|fb| fb.contains(x, y)) {
                self.editing_path = false;
                self.filter_menu_open = !self.filter_menu_open;
            } else if lay.cancel_btn.contains(x, y) {
                self.exit = true;
            } else if lay.primary_btn.contains(x, y) && self.can_submit() {
                self.submit();
            } else if lay.list_pane.contains(x, y) && y >= lay.list_pane.y + HEADER_H {
                self.editing_path = false;
                let vis = ((lay.list_pane.h - HEADER_H) / ROW_HEIGHT).max(1) as usize;
                let row = ((y - lay.list_pane.y - HEADER_H) / ROW_HEIGHT) as usize;
                let index = self.offset + row;
                if row < vis && index < self.entries.len() {
                    self.selected = index;
                    if self.last_click.is_some_and(|(last, at)| {
                        last == index && at.elapsed() < Duration::from_millis(450)
                    }) {
                        self.last_click = None;
                        self.choose(index);
                    } else {
                        self.last_click = Some((index, Instant::now()));
                        if self.save && !self.entries[index].is_dir {
                            self.name.clone_from(&self.entries[index].name);
                        }
                    }
                }
            } else {
                self.editing_path = false;
            }
        } else {
            return;
        }
        if self.exit {
            ctx.request_exit();
        } else {
            ctx.request_redraw();
        }
    }

    fn repeat_space(&self) -> bool {
        self.editing_path
            || (self.save
                && !self.keyboard_focus_visible
                && self.confirm.is_none()
                && self.font_installer.is_none())
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        if let Some(installer) = self.font_installer.as_mut() {
            match event.keysym {
                Keysym::Escape => self.exit = true,
                Keysym::Tab | Keysym::ISO_Left_Tab => installer.toggle_focus(),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.exit = installer.activate(true);
                }
                _ => return,
            }
            if self.exit {
                ctx.request_exit();
            } else {
                ctx.request_redraw();
            }
            return;
        }
        if self.confirm.is_some() {
            if let Some(actions) = self
                .confirm
                .as_ref()
                .and_then(|(mode, _)| mode.permission_actions())
            {
                match event.keysym {
                    Keysym::Tab | Keysym::Right => {
                        if self.network_keyboard_focus {
                            self.network_focus = (self.network_focus + 1) % actions.len();
                        }
                        self.network_keyboard_focus = true;
                    }
                    Keysym::ISO_Left_Tab | Keysym::Left => {
                        self.network_focus =
                            (self.network_focus + actions.len() - 1) % actions.len();
                        self.network_keyboard_focus = true;
                    }
                    Keysym::Return | Keysym::KP_Enter | Keysym::space
                        if self.network_keyboard_focus =>
                    {
                        self.network_result = actions[self.network_focus];
                        self.exit = true;
                    }
                    Keysym::Escape => self.exit = true,
                    _ => return,
                }
                if self.exit {
                    ctx.request_exit();
                } else {
                    ctx.request_redraw();
                }
                return;
            }
            match event.keysym {
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.confirm_allowed = true;
                    self.exit = true;
                }
                Keysym::Escape => self.exit = true,
                _ => return,
            }
            if self.exit {
                ctx.request_exit();
            } else {
                ctx.request_redraw();
            }
            return;
        }
        let ctrl = event.modifiers.ctrl;
        let shift = event.modifiers.shift;
        if (event.keysym == Keysym::l && ctrl) || event.keysym == Keysym::F4 {
            self.editing_path = true;
            self.focus_zone = FocusZone::PathBar;
            self.keyboard_focus_visible = true;
            self.path_input
                .set_text(self.current_dir.to_string_lossy().into_owned());
            self.path_input.select_all();
            ctx.request_redraw();
            return;
        }
        if self.editing_path {
            match event.keysym {
                Keysym::Escape => {
                    self.editing_path = false;
                    self.path_input
                        .set_text(self.current_dir.to_string_lossy().into_owned());
                }
                Keysym::Return | Keysym::KP_Enter => {
                    let typed = self.path_input.text().trim().to_string();
                    let target = if let Some(rest) = typed.strip_prefix("~/") {
                        std::env::var_os("HOME")
                            .map(|h| PathBuf::from(h).join(rest))
                            .unwrap_or_else(|| PathBuf::from(&typed))
                    } else {
                        PathBuf::from(&typed)
                    };
                    if target.is_dir() {
                        self.navigate_to(target);
                    } else {
                        self.editing_path = false;
                    }
                }
                Keysym::c | Keysym::C if ctrl => {
                    let text = self
                        .path_input
                        .selected_text()
                        .unwrap_or_else(|| self.path_input.text().to_string());
                    ctx.copy_text(text, Some(event.serial));
                }
                Keysym::v | Keysym::V if ctrl => {
                    ctx.request_paste();
                }
                Keysym::a | Keysym::A if ctrl => self.path_input.select_all(),
                Keysym::Left => self.path_input.move_caret(Movement::Left, shift),
                Keysym::Right => self.path_input.move_caret(Movement::Right, shift),
                Keysym::Home => self.path_input.move_caret(Movement::Home, shift),
                Keysym::End => self.path_input.move_caret(Movement::End, shift),
                Keysym::BackSpace => {
                    self.path_input.backspace();
                }
                Keysym::Delete => {
                    self.path_input.delete_forward();
                }
                _ => {
                    if let Some(text) = event.utf8.as_deref()
                        && !ctrl
                    {
                        self.path_input.insert_str(text);
                    }
                }
            }
            ctx.request_redraw();
            return;
        }
        // Arrow keys edit the path above, but outside that field they can
        // navigate through multiple directories on a single held press.
        if event.repeat
            && (matches!(event.keysym, Keysym::Left | Keysym::Right)
                || (!self.save && event.keysym == Keysym::BackSpace))
        {
            return;
        }
        if event.keysym == Keysym::Tab {
            self.step_focus(1);
            ctx.request_redraw();
            return;
        }
        if event.keysym == Keysym::ISO_Left_Tab {
            self.step_focus(-1);
            ctx.request_redraw();
            return;
        }
        if self.keyboard_focus_visible {
            match (self.focus_zone, event.keysym) {
                (FocusZone::PathBar, Keysym::c | Keysym::C) if ctrl => {
                    self.copy_current_path(ctx, Some(event.serial));
                    ctx.request_redraw();
                    return;
                }
                (FocusZone::CopyPath, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    self.copy_current_path(ctx, Some(event.serial));
                    ctx.request_redraw();
                    return;
                }
                (FocusZone::PathBar, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    self.editing_path = true;
                    self.path_input
                        .set_text(self.current_dir.to_string_lossy().into_owned());
                    self.path_input.select_all();
                    ctx.request_redraw();
                    return;
                }
                (
                    FocusZone::Filter,
                    Keysym::Return
                    | Keysym::KP_Enter
                    | Keysym::space
                    | Keysym::Down
                    | Keysym::Right,
                ) => {
                    self.cycle_filter(1);
                    ctx.request_redraw();
                    return;
                }
                (FocusZone::Filter, Keysym::Up | Keysym::Left) => {
                    self.cycle_filter(-1);
                    ctx.request_redraw();
                    return;
                }
                (FocusZone::Cancel, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    self.exit = true;
                    ctx.request_exit();
                    return;
                }
                (FocusZone::Primary, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    if self.can_submit() {
                        self.submit();
                    }
                    if self.exit {
                        ctx.request_exit();
                    } else {
                        ctx.request_redraw();
                    }
                    return;
                }
                (FocusZone::Tree, Keysym::Down) => {
                    if let Some(pos) = self
                        .tree_rows
                        .iter()
                        .position(|r| r.path == self.current_dir)
                        && let Some(next) = self.tree_rows.get(pos + 1).cloned()
                    {
                        self.navigate_to(next.path);
                    }
                    ctx.request_redraw();
                    return;
                }
                (FocusZone::Tree, Keysym::Up) => {
                    if let Some(pos) = self
                        .tree_rows
                        .iter()
                        .position(|r| r.path == self.current_dir)
                        && pos > 0
                        && let Some(prev) = self.tree_rows.get(pos - 1).cloned()
                    {
                        self.navigate_to(prev.path);
                    }
                    ctx.request_redraw();
                    return;
                }
                (FocusZone::Tree, Keysym::Right | Keysym::Return | Keysym::KP_Enter) => {
                    self.tree_expanded.insert(self.current_dir.clone());
                    self.tree_rows = uf3::build_tree_rows(&self.tree_root, &self.tree_expanded);
                    ctx.request_redraw();
                    return;
                }
                (FocusZone::Tree, Keysym::Left) => {
                    if self.tree_expanded.remove(&self.current_dir) {
                        self.tree_rows = uf3::build_tree_rows(&self.tree_root, &self.tree_expanded);
                    } else {
                        self.up();
                    }
                    ctx.request_redraw();
                    return;
                }
                _ => {}
            }
        }
        if self.save {
            match event.keysym {
                Keysym::Escape => self.exit = true,
                Keysym::Down => self.move_selection(1),
                Keysym::Up => self.move_selection(-1),
                Keysym::Return | Keysym::KP_Enter => self.submit(),
                Keysym::Left => self.up(),
                Keysym::Right => {
                    if self
                        .entries
                        .get(self.selected)
                        .is_some_and(|entry| entry.is_dir)
                    {
                        self.choose(self.selected);
                    }
                }
                Keysym::BackSpace => {
                    self.name.pop();
                }
                _ => {
                    if let Some(text) = event.utf8 {
                        for character in text.chars() {
                            if !character.is_control() && character != '/' {
                                self.name.push(character);
                            }
                        }
                    }
                }
            }
        } else {
            match event.keysym {
                Keysym::Escape => self.exit = true,
                Keysym::Down => self.move_selection(1),
                Keysym::Up => self.move_selection(-1),
                Keysym::Return | Keysym::KP_Enter => self.submit(),
                Keysym::Right => {
                    if self
                        .entries
                        .get(self.selected)
                        .is_some_and(|entry| entry.is_dir)
                    {
                        self.choose(self.selected);
                    }
                }
                Keysym::BackSpace | Keysym::Left => self.up(),
                _ => return,
            }
        }
        if self.exit {
            ctx.request_exit();
        } else {
            ctx.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_dialog_modes_do_not_share_file_picker_app_id() {
        let picker = app_id_for_mode(false, None);
        assert_eq!(picker, "org.aurora.Picker");
        assert_ne!(app_id_for_mode(false, Some(ConfirmMode::Network)), picker);
        assert_ne!(app_id_for_mode(false, Some(ConfirmMode::Camera)), picker);
        assert_ne!(app_id_for_mode(false, Some(ConfirmMode::Remote)), picker);
        assert_ne!(
            app_id_for_mode(false, Some(ConfirmMode::ScreenCast)),
            picker
        );
        assert_eq!(app_id_for_mode(true, None), "org.aurora.FontInstaller");
    }
}
