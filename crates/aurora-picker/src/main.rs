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

use anyhow::{Context, Result, bail};
use aurora_common::{i18n, settings::Settings, theme::Theme};
use aurora_text::{
    InputRect, InputStyle, Movement, RasterSurface, TextColor, TextInput, TextRenderer, TextStyle,
    TextWeight, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE, WaylandClipboard, draw_text_input,
};
use clap::Parser;
use picker_l10n::Key as PickerKey;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        data_device::DataDeviceHandler,
        data_offer::{DataOfferHandler, DragOffer},
        data_source::DataSourceHandler,
    },
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_output,
    delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell,
    delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, QueueHandle,
            globals::registry_queue_init,
            protocol::{
                wl_data_device, wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
                wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface,
            },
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
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{Event as FractionalScaleEvent, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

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
const NETWORK_TITLE_Y: i32 = 22;
const NETWORK_REQUEST_Y: i32 = 55;
const NETWORK_HINT_Y: i32 = 82;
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
    window.set_title(if installing_font {
        font::Installer::title()
    } else if let Some(mode) = confirm_mode {
        mode.title()
    } else {
        chooser_title(args.save, args.directory)
    });
    window.set_app_id(if installing_font {
        "org.aurora.FontInstaller"
    } else {
        "org.aurora.Picker"
    });
    if installing_font {
        window.set_min_size(Some((font::WIDTH, font::HEIGHT)));
        window.set_max_size(Some((font::WIDTH, font::HEIGHT)));
    } else if permission_card {
        window.set_min_size(Some((NETWORK_WIDTH, NETWORK_HEIGHT)));
        window.set_max_size(Some((NETWORK_WIDTH, NETWORK_HEIGHT)));
    } else if confirming {
        window.set_min_size(Some((420, 240)));
    } else {
        window.set_min_size(Some((420, 320)));
        window.set_max_size(Some((WIDTH, HEIGHT)));
    }
    window.commit();

    let clipboard = WaylandClipboard::bind(&globals, &qh).ok();
    let scene = aurora_ui::scene::SceneSurface::new(
        &globals,
        &qh,
        &shm,
        window.wl_surface(),
        (WIDTH * HEIGHT * 4 * 2) as usize,
    )
    .context("creating picker scene surface")?;
    let cursor_shape = aurora_ui::cursor::CursorShapeClient::bind(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let mut path_input = TextInput::new().with_max_chars(4096);
    path_input.set_text(current_dir.to_string_lossy().into_owned());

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
        clipboard,
        width: WIDTH,
        height: HEIGHT,
        configured: false,
        exit: false,
        font_installer,
        text: TextRenderer::new(),
        current_dir,
        tree_root,
        tree_expanded,
        tree_rows,
        tree_offset: 0,
        show_tree: true,
        editing_path: false,
        path_input,
        breadcrumb_hits: Vec::new(),
        filters,
        active_filter,
        filter_menu_open: false,
        filter_out: args.filter_out,
        focus_zone: FocusZone::List,
        keyboard_focus_visible: false,
        modifiers: Modifiers::default(),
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
        pointer: None,
        keyboard: None,
    };

    while !app.exit {
        event_loop.dispatch(app.feedback.timeout(Duration::from_millis(100)), &mut app)?;
        if let Some(clip) = app.clipboard.as_mut()
            && let Some(pasted) = clip.take_paste()
            && app.editing_path
            && app.path_input.insert_str(&pasted)
        {
            app.draw(&qh)?;
        }
        if !app.exit && app.feedback.animating() {
            app.draw(&qh)?;
        }
    }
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
    clipboard: Option<WaylandClipboard>,
    width: u32,
    height: u32,
    configured: bool,
    exit: bool,
    font_installer: Option<font::Installer>,
    text: TextRenderer,
    current_dir: PathBuf,
    tree_root: PathBuf,
    tree_expanded: BTreeSet<PathBuf>,
    tree_rows: Vec<uf3::TreeRow>,
    tree_offset: usize,
    show_tree: bool,
    editing_path: bool,
    path_input: TextInput,
    breadcrumb_hits: Vec<(uf3::BoxRect, PathBuf)>,
    filters: Vec<uf3::FilterSpec>,
    active_filter: usize,
    filter_menu_open: bool,
    filter_out: Option<PathBuf>,
    focus_zone: FocusZone,
    keyboard_focus_visible: bool,
    modifiers: Modifiers,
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
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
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

    fn copy_current_path(&mut self, qh: &QueueHandle<Self>) {
        let full = self.current_dir.to_string_lossy().into_owned();
        if let Some(clip) = self.clipboard.as_mut() {
            clip.copy(qh, &full);
        }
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

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        if let Some((mode, app)) = self.confirm.clone() {
            return self.draw_confirm(mode, &app);
        }
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        if let Some(mut installer) = self.font_installer.take() {
            let mut canvas = RasterSurface::new_transparent(width, height);
            canvas.fill_rect(0, 0, width, height, colour(self.network_theme.surface));
            installer.draw(self, &mut canvas);
            self.font_installer = Some(installer);
            return self.commit_canvas(canvas, width, height);
        }
        let theme = self.network_theme;
        let lay = self.layout();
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

        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, colour(theme.surface));

        let label = |size, line, weight| TextStyle::new(size, line, "Inter").weight(weight);
        let heading = chooser_title(self.save, self.directory);
        self.text.draw_styled(
            &mut canvas,
            &heading,
            INSET,
            INSET,
            (width - 2 * INSET) as f32,
            label(20.0, 26.0, WEIGHT_TITLE),
            colour(theme.text),
        );

        let mut controls = Vec::new();
        if self.current_dir.parent().is_some() {
            controls.push(
                aurora_ui::Region::new(lay.up_btn.x, lay.up_btn.y, lay.up_btn.w, lay.up_btn.h)
                    .rounded(6.),
            );
        }
        self.button(
            &mut canvas,
            lay.up_btn.x,
            lay.up_btn.y,
            lay.up_btn.w,
            "↑",
            false,
            self.current_dir.parent().is_some(),
        );
        if let Some(tb) = lay.tree_toggle_btn {
            controls.push(aurora_ui::Region::new(tb.x, tb.y, tb.w, tb.h).rounded(6.));
            self.button(&mut canvas, tb.x, tb.y, tb.w, "☰", self.show_tree, true);
        }

        // Windows-style path bar: clickable parent breadcrumbs in browse mode,
        // or editable full-path TextInput when clicked / Ctrl+L.
        self.breadcrumb_hits.clear();
        if self.editing_path {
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
            draw_text_input(
                &mut canvas,
                &mut self.text,
                &mut self.path_input,
                InputRect::new(
                    lay.path_bar.x,
                    lay.path_bar.y,
                    lay.path_bar.w,
                    lay.path_bar.h,
                ),
                &input_style,
                true,
                &picker_l10n::t(PickerKey::PickerPathPlaceholder),
            );
        } else {
            self.panel(
                &mut canvas,
                lay.path_bar.x,
                lay.path_bar.y,
                lay.path_bar.w,
                lay.path_bar.h,
            );
            if self.keyboard_focus_visible && self.focus_zone == FocusZone::PathBar {
                canvas.stroke_rounded_rect(
                    lay.path_bar.x as f32,
                    lay.path_bar.y as f32,
                    lay.path_bar.w as f32,
                    lay.path_bar.h as f32,
                    8.0,
                    colour(theme.accent),
                );
            }
            let crumbs = uf3::breadcrumbs(&self.current_dir);
            let crumb_style = TextStyle::new(11.5, 16.0, "JetBrains Mono");
            let mut widths: Vec<i32> = crumbs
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
            if let Some(last) = widths.last_mut() {
                *last = (*last).min(avail_w);
            }
            let mut cx = lay.path_bar.x + 8;
            let max_x = lay.path_bar.x + lay.path_bar.w - 8;
            for (idx, crumb) in crumbs.iter().enumerate().skip(start) {
                if idx > start {
                    if cx + sep_w > max_x {
                        break;
                    }
                    self.text.draw_styled(
                        &mut canvas,
                        "›",
                        cx + 2,
                        lay.path_bar.y + 8,
                        sep_w as f32,
                        crumb_style,
                        colour(theme.text_3),
                    );
                    cx += sep_w;
                }
                let seg_w = widths[idx].min(max_x - cx).max(0);
                if seg_w <= 8 {
                    break;
                }
                let hit = uf3::BoxRect {
                    x: cx,
                    y: lay.path_bar.y + 3,
                    w: seg_w,
                    h: lay.path_bar.h - 6,
                };
                controls.push(aurora_ui::Region::new(hit.x, hit.y, hit.w, hit.h).rounded(5.));
                let is_last = idx + 1 == crumbs.len();
                self.text.draw_styled(
                    &mut canvas,
                    &crumb.label,
                    cx + 6,
                    lay.path_bar.y + 8,
                    (seg_w - 8).max(8) as f32,
                    crumb_style,
                    colour(if is_last { theme.text } else { theme.text_2 }),
                );
                self.breadcrumb_hits.push((hit, crumb.path.clone()));
                cx += seg_w;
            }
        }

        // Dedicated Copy Path button beside the path bar (UF3).
        let cp = lay.copy_path_btn;
        controls.push(aurora_ui::Region::new(cp.x, cp.y, cp.w, cp.h).rounded(6.));
        self.panel(&mut canvas, cp.x, cp.y, cp.w, cp.h);
        if self.keyboard_focus_visible && self.focus_zone == FocusZone::CopyPath {
            canvas.stroke_rounded_rect(
                cp.x as f32,
                cp.y as f32,
                cp.w as f32,
                cp.h as f32,
                8.0,
                colour(theme.accent),
            );
        }
        // Two overlapping document rectangles representing copy-to-clipboard.
        let ic_x = cp.x + (cp.w - 13) / 2;
        let ic_y = cp.y + (cp.h - 14) / 2;
        canvas.stroke_rounded_rect(
            (ic_x + 4) as f32,
            ic_y as f32,
            9.0,
            10.0,
            2.0,
            colour(theme.text_2),
        );
        canvas.fill_rounded_rect(
            ic_x as f32,
            (ic_y + 4) as f32,
            9.0,
            10.0,
            2.0,
            colour(theme.card()),
        );
        canvas.stroke_rounded_rect(
            ic_x as f32,
            (ic_y + 4) as f32,
            9.0,
            10.0,
            2.0,
            colour(theme.text),
        );

        // Expandable directory tree sidebar (UF3).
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
            self.panel(&mut canvas, tp.x, tp.y, tp.w, tp.h);
            if self.keyboard_focus_visible && self.focus_zone == FocusZone::Tree {
                canvas.stroke_rounded_rect(
                    tp.x as f32,
                    tp.y as f32,
                    tp.w as f32,
                    tp.h as f32,
                    8.0,
                    colour(theme.accent),
                );
            }
            let column = label(11.0, 16.0, WEIGHT_LABEL);
            self.text.draw_styled(
                &mut canvas,
                &picker_l10n::t(PickerKey::PickerFolders),
                tp.x + 10,
                tp.y + 6,
                (tp.w - 20).max(20) as f32,
                column,
                colour(theme.text_2),
            );
            canvas.fill_rect(
                tp.x + 1,
                tp.y + HEADER_H - 1,
                tp.w - 2,
                1,
                colour(theme.hairline),
            );
            let tree_row_h = 26;
            let visible_tree = ((tp.h - HEADER_H) / tree_row_h).max(1) as usize;
            let end = (self.tree_offset + visible_tree).min(self.tree_rows.len());
            for (slot, row) in self.tree_rows[self.tree_offset..end].iter().enumerate() {
                let ry = tp.y + HEADER_H + slot as i32 * tree_row_h;
                let active = row.path == self.current_dir;
                controls
                    .push(aurora_ui::Region::new(tp.x + 2, ry, tp.w - 4, tree_row_h).rounded(5.));
                if active {
                    canvas.fill_rounded_rect(
                        (tp.x + 2) as f32,
                        ry as f32,
                        (tp.w - 4) as f32,
                        tree_row_h as f32,
                        5.0,
                        colour(theme.accent_soft),
                    );
                }
                let indent = (row.depth.min(4) as i32) * 10;
                let glyph = if !row.has_children {
                    "·"
                } else if row.expanded {
                    "▾"
                } else {
                    "▸"
                };
                let tx = tp.x + 8 + indent;
                let label_w = (tp.x + tp.w - tx - 8).max(16) as f32;
                let line = format!("{glyph} {}", row.name);
                self.text.draw_styled(
                    &mut canvas,
                    &line,
                    tx,
                    ry + 4,
                    label_w,
                    label(12.0, 17.0, if active { WEIGHT_LABEL } else { WEIGHT_BODY }),
                    colour(if active { theme.text } else { theme.text_2 }),
                );
            }
        }

        // Main file list pane.
        let lp = lay.list_pane;
        self.panel(&mut canvas, lp.x, lp.y, lp.w, lp.h);
        if self.keyboard_focus_visible && self.focus_zone == FocusZone::List {
            canvas.stroke_rounded_rect(
                lp.x as f32,
                lp.y as f32,
                lp.w as f32,
                lp.h as f32,
                8.0,
                colour(theme.accent),
            );
        }
        let name_x = lp.x + 12;
        let size_right = lp.x + lp.w - 12;
        let show_size_col = lp.w >= 260;
        let name_w = (if show_size_col {
            size_right - name_x - 84
        } else {
            size_right - name_x
        })
        .max(40) as f32;
        let column = label(11.0, 16.0, WEIGHT_LABEL);
        self.text.draw_styled(
            &mut canvas,
            &aurora_i18n::common::files_column_name(),
            name_x,
            lp.y + 6,
            name_w,
            column,
            colour(theme.text_2),
        );
        if show_size_col {
            self.right_label(
                &mut canvas,
                &aurora_i18n::common::files_column_size(),
                size_right,
                lp.y + 6,
                column,
                colour(theme.text_2),
            );
        }
        canvas.fill_rect(
            lp.x + 1,
            lp.y + HEADER_H - 1,
            lp.w - 2,
            1,
            colour(theme.hairline),
        );

        if self.entries.is_empty() {
            self.text.draw_styled(
                &mut canvas,
                &picker_l10n::t(PickerKey::PickerEmpty),
                lp.x + 16,
                lp.y + HEADER_H + 16,
                (lp.w - 32).max(40) as f32,
                label(13.0, 18.0, WEIGHT_BODY),
                colour(theme.text_2),
            );
        }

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
            controls.push(aurora_ui::Region::new(lp.x, y, lp.w, ROW_HEIGHT).rounded(6.));
            let entry = &self.entries[index];
            let selected = index == self.selected;
            if selected {
                canvas.fill_rounded_rect(
                    (lp.x + 1) as f32,
                    y as f32,
                    (lp.w - 2) as f32,
                    ROW_HEIGHT as f32,
                    5.0,
                    colour(theme.accent_soft),
                );
            }
            let glyph = if entry.is_dir { "▸" } else { "▪" };
            let name = format!("{glyph}  {}", entry.name);
            let size = entry.size.map(file_size).unwrap_or_else(|| "—".into());
            self.text.draw_styled(
                &mut canvas,
                &name,
                name_x,
                y + 8,
                name_w,
                label(
                    13.0,
                    18.0,
                    if selected { WEIGHT_LABEL } else { WEIGHT_BODY },
                ),
                colour(theme.text),
            );
            if show_size_col {
                self.right_label(
                    &mut canvas,
                    &size,
                    size_right,
                    y + 9,
                    column,
                    colour(theme.text_2),
                );
            }
        }

        if let Some(sb) = lay.save_name_bar {
            let name_label = picker_l10n::t(PickerKey::PickerFileName);
            let style = label(13.0, 18.0, WEIGHT_BODY);
            let input_x = sb.x + self.text.measure_styled(&name_label, style).ceil() as i32 + GAP;
            self.text.draw_styled(
                &mut canvas,
                &name_label,
                sb.x,
                sb.y + 8,
                (input_x - sb.x).max(20) as f32,
                style,
                colour(theme.text),
            );
            let box_w = (sb.x + sb.w - input_x).max(60);
            self.panel(&mut canvas, input_x, sb.y, box_w, sb.h);
            self.text.draw_styled(
                &mut canvas,
                &self.name,
                input_x + 10,
                sb.y + 8,
                (box_w - 20).max(20) as f32,
                style,
                colour(theme.text),
            );
        }

        // File type filter selector (UF3).
        if let Some(fb) = lay.filter_btn {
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
            self.panel(&mut canvas, fb.x, fb.y, fb.w, fb.h);
            if self.keyboard_focus_visible && self.focus_zone == FocusZone::Filter {
                canvas.stroke_rounded_rect(
                    fb.x as f32,
                    fb.y as f32,
                    fb.w as f32,
                    fb.h as f32,
                    8.0,
                    colour(theme.accent),
                );
            }
            self.text.draw_styled(
                &mut canvas,
                &filter_text,
                fb.x + 10,
                fb.y + 8,
                (fb.w - 20).max(24) as f32,
                label(11.5, 17.0, WEIGHT_BODY),
                colour(theme.text),
            );
            controls.push(aurora_ui::Region::new(fb.x, fb.y, fb.w, fb.h).rounded(6.));
        }

        self.button(
            &mut canvas,
            lay.cancel_btn.x,
            lay.cancel_btn.y,
            lay.cancel_btn.w,
            &aurora_i18n::common::files_cancel(),
            false,
            true,
        );
        if self.keyboard_focus_visible && self.focus_zone == FocusZone::Cancel {
            canvas.stroke_rounded_rect(
                lay.cancel_btn.x as f32,
                lay.cancel_btn.y as f32,
                lay.cancel_btn.w as f32,
                lay.cancel_btn.h as f32,
                8.0,
                colour(theme.accent),
            );
        }
        let primary_label = self.primary_label();
        let can_submit = self.can_submit();
        self.button(
            &mut canvas,
            lay.primary_btn.x,
            lay.primary_btn.y,
            lay.primary_btn.w,
            &primary_label,
            true,
            can_submit,
        );
        if self.keyboard_focus_visible && self.focus_zone == FocusZone::Primary {
            canvas.stroke_rounded_rect(
                (lay.primary_btn.x - 2) as f32,
                (lay.primary_btn.y - 2) as f32,
                (lay.primary_btn.w + 4) as f32,
                (lay.primary_btn.h + 4) as f32,
                10.0,
                colour(theme.accent),
            );
        }

        controls.push(
            aurora_ui::Region::new(
                lay.cancel_btn.x,
                lay.cancel_btn.y,
                lay.cancel_btn.w,
                lay.cancel_btn.h,
            )
            .rounded(6.),
        );
        if can_submit {
            controls.push(
                aurora_ui::Region::new(
                    lay.primary_btn.x,
                    lay.primary_btn.y,
                    lay.primary_btn.w,
                    lay.primary_btn.h,
                )
                .rounded(6.),
            );
        }

        // Open filter dropdown popover above the filter button.
        if self.filter_menu_open
            && let Some(fb) = lay.filter_btn
            && !self.filters.is_empty()
        {
            let row_h = 28;
            let menu_h = (self.filters.len() as i32 * row_h + 8).min(height - 32);
            let menu_w = fb.w.max(200).min(width - 2 * INSET);
            let menu_x = fb.x.min(width - INSET - menu_w).max(INSET);
            let menu_y = (fb.y - menu_h - 4).max(INSET);
            canvas.fill_rounded_rect(
                menu_x as f32,
                menu_y as f32,
                menu_w as f32,
                menu_h as f32,
                8.0,
                colour(theme.surface),
            );
            canvas.stroke_rounded_rect(
                menu_x as f32,
                menu_y as f32,
                menu_w as f32,
                menu_h as f32,
                8.0,
                colour(theme.accent),
            );
            for (idx, f) in self.filters.iter().enumerate() {
                let ry = menu_y + 4 + idx as i32 * row_h;
                if ry + row_h > menu_y + menu_h {
                    break;
                }
                if idx == self.active_filter {
                    canvas.fill_rounded_rect(
                        (menu_x + 4) as f32,
                        ry as f32,
                        (menu_w - 8) as f32,
                        row_h as f32,
                        5.0,
                        colour(theme.accent_soft),
                    );
                }
                controls
                    .push(aurora_ui::Region::new(menu_x + 4, ry, menu_w - 8, row_h).rounded(5.));
                self.text.draw_styled(
                    &mut canvas,
                    &f.label,
                    menu_x + 12,
                    ry + 5,
                    (menu_w - 24).max(20) as f32,
                    label(
                        12.0,
                        17.0,
                        if idx == self.active_filter {
                            WEIGHT_LABEL
                        } else {
                            WEIGHT_BODY
                        },
                    ),
                    colour(theme.text),
                );
            }
        }

        self.feedback.paint(&mut canvas, &theme, controls);
        self.commit_canvas(canvas, width, height)
    }

    fn commit_canvas(&mut self, canvas: RasterSurface, width: i32, height: i32) -> Result<()> {
        self.scene.present_canvas_with_overlay(
            self.window.wl_surface(),
            &canvas,
            &self.network_theme,
            Some(&self.text),
            width,
            height,
            Vec::new(),
        )?;
        Ok(())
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

    fn panel(&self, canvas: &mut RasterSurface, x: i32, y: i32, w: i32, h: i32) {
        let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
        canvas.fill_rounded_rect(x, y, w, h, 8.0, colour(self.network_theme.card()));
        canvas.stroke_rounded_rect(x, y, w, h, 8.0, colour(self.network_theme.glass_border));
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &mut self,
        canvas: &mut RasterSurface,
        x: i32,
        y: i32,
        w: i32,
        label: &str,
        primary: bool,
        enabled: bool,
    ) {
        let theme = self.network_theme;
        if primary && enabled {
            canvas.fill_rounded_rect(
                x as f32,
                y as f32,
                w as f32,
                CONTROL_H as f32,
                8.0,
                colour(theme.accent),
            );
        } else {
            self.panel(canvas, x, y, w, CONTROL_H);
        }
        let style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        let span = self.text.measure_styled(label, style).round() as i32;
        let ink = if !enabled {
            theme.text_3
        } else if primary {
            theme.on_accent
        } else {
            theme.text
        };
        self.text.draw_styled(
            canvas,
            label,
            x + (w - span) / 2,
            y + 8,
            w as f32,
            style,
            colour(ink),
        );
    }

    fn right_label(
        &mut self,
        canvas: &mut RasterSurface,
        text: &str,
        right: i32,
        y: i32,
        style: TextStyle,
        colour: TextColor,
    ) {
        let width = self.text.measure_styled(text, style).ceil() as i32;
        self.text.draw_styled(
            canvas,
            text,
            right - width,
            y,
            width as f32 + 2.0,
            style,
            colour,
        );
    }

    fn draw_confirm(&mut self, mode: ConfirmMode, app: &str) -> Result<()> {
        if let Some(actions) = mode.permission_actions() {
            return self.draw_permission(app, mode, actions.len());
        }
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, TextColor::rgb(0x0F, 0x11, 0x16));
        canvas.fill_rect(0, 0, width, 2, TextColor::rgb(0x40, 0x6E, 0xFF));
        self.text.draw(
            &mut canvas,
            &mode.title(),
            28,
            20,
            width as f32 - 56.0,
            17.0,
            23.0,
            "Inter",
            TextWeight::BOLD,
            TextColor::rgb(0xF0, 0xF2, 0xF8),
        );
        self.text.draw(
            &mut canvas,
            app,
            28,
            56,
            width as f32 - 56.0,
            12.0,
            17.0,
            "Inter",
            TextWeight::MEDIUM,
            TextColor::rgb(0x40, 0x8E, 0xFF),
        );
        self.text.draw(
            &mut canvas,
            mode.detail(),
            28,
            82,
            width as f32 - 56.0,
            11.0,
            16.0,
            "Inter",
            TextWeight::NORMAL,
            TextColor::rgb(0x8A, 0x92, 0xA4),
        );
        let button_y = confirm_button_y(height);
        for (index, (label, background)) in [
            ("Allow", TextColor::rgb(0x40, 0x6E, 0xFF)),
            ("Deny", TextColor::rgb(0x2A, 0x2F, 0x3A)),
        ]
        .iter()
        .enumerate()
        {
            let x = confirm_button_x(index);
            canvas.fill_rounded_rect(
                x as f32,
                button_y as f32,
                CONFIRM_BUTTON_W as f32,
                CONFIRM_BUTTON_H as f32,
                10.0,
                *background,
            );
            self.text.draw(
                &mut canvas,
                label,
                x + 16,
                button_y + 11,
                (CONFIRM_BUTTON_W - 24) as f32,
                12.0,
                17.0,
                "Inter",
                TextWeight::MEDIUM,
                TextColor::rgb(0xF0, 0xF2, 0xF8),
            );
        }

        self.present_consent(canvas, width, height)
    }

    fn draw_permission(&mut self, app: &str, mode: ConfirmMode, count: usize) -> Result<()> {
        let width = NETWORK_WIDTH as i32;
        let height = NETWORK_HEIGHT as i32;
        let mut canvas = RasterSurface::new_transparent(width, height);
        let theme = self.network_theme;
        let color = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        let labels = if mode == ConfirmMode::Camera {
            camera_labels()
        } else {
            network_labels()
        };
        let text_width = (width - 2 * NETWORK_INSET) as f32;
        canvas.fill_rect(0, 0, width, height, color(theme.surface));
        self.text.draw_styled(
            &mut canvas,
            &labels[1],
            NETWORK_INSET,
            NETWORK_TITLE_Y,
            text_width,
            TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
            color(theme.text),
        );
        let body = TextStyle::new(12.0, 18.0, "Inter");
        let app_style = body.weight(WEIGHT_LABEL);
        let request = format!(" {}", labels[2]);
        let request_width = self.text.measure_styled(&request, body).ceil();
        let app_width = self
            .text
            .measure_styled(app, app_style)
            .ceil()
            .min(text_width - request_width);
        self.text.draw_styled(
            &mut canvas,
            app,
            NETWORK_INSET,
            NETWORK_REQUEST_Y,
            app_width,
            app_style,
            color(theme.text),
        );
        self.text.draw_styled(
            &mut canvas,
            &request,
            NETWORK_INSET + app_width as i32,
            NETWORK_REQUEST_Y,
            request_width,
            body,
            color(theme.text_2),
        );
        self.text.draw_styled(
            &mut canvas,
            &labels[3],
            NETWORK_INSET,
            NETWORK_HINT_Y,
            text_width,
            body,
            color(theme.text_2),
        );
        let style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        for (index, label) in labels[labels.len() - count..].iter().enumerate() {
            let x = permission_button_x(index, count);
            let (fill, foreground) = if index + 1 == count {
                (theme.accent, theme.on_accent)
            } else {
                (theme.card(), theme.text)
            };
            canvas.fill_rounded_rect(
                x as f32,
                NETWORK_BUTTON_Y as f32,
                NETWORK_BUTTON_W as f32,
                NETWORK_BUTTON_H as f32,
                8.0,
                color(fill),
            );
            if self.network_keyboard_focus && self.network_focus == index {
                canvas.stroke_rounded_rect(
                    (x - 2) as f32,
                    (NETWORK_BUTTON_Y - 2) as f32,
                    (NETWORK_BUTTON_W + 4) as f32,
                    (NETWORK_BUTTON_H + 4) as f32,
                    10.0,
                    color(theme.accent),
                );
            }
            let label_x = x
                + ((NETWORK_BUTTON_W as f32 - self.text.measure_styled(label, style)) / 2.0).round()
                    as i32;
            self.text.draw_styled(
                &mut canvas,
                label,
                label_x,
                NETWORK_BUTTON_Y + 7,
                NETWORK_BUTTON_W as f32,
                style,
                color(foreground),
            );
        }
        self.present_consent(canvas, width, height)
    }

    fn present_consent(
        &mut self,
        mut canvas: RasterSurface,
        width: i32,
        height: i32,
    ) -> Result<()> {
        let options = self
            .confirm
            .as_ref()
            .and_then(|(mode, _)| mode.permission_actions());
        let count = options.map_or(2, |actions| actions.len());
        self.feedback.paint(
            &mut canvas,
            &self.network_theme,
            (0..count).map(|i| {
                if options.is_some() {
                    aurora_ui::Region::new(
                        permission_button_x(i, count),
                        NETWORK_BUTTON_Y,
                        NETWORK_BUTTON_W,
                        NETWORK_BUTTON_H,
                    )
                    .rounded(8.)
                } else {
                    aurora_ui::Region::new(
                        confirm_button_x(i),
                        confirm_button_y(height),
                        CONFIRM_BUTTON_W,
                        CONFIRM_BUTTON_H,
                    )
                    .rounded(10.)
                }
            }),
        );
        self.commit_canvas(canvas, width, height)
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

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        if self.font_installer.is_some() {
            (self.width, self.height) = (font::WIDTH, font::HEIGHT);
        } else if self
            .confirm
            .as_ref()
            .and_then(|(mode, _)| mode.permission_actions())
            .is_some()
        {
            (self.width, self.height) = (NETWORK_WIDTH, NETWORK_HEIGHT);
        } else if let (Some(width), Some(height)) = (configure.new_size.0, configure.new_size.1) {
            (self.width, self.height) = if self.confirm.is_some() {
                (width.get(), height.get())
            } else {
                // The generic map suggestion can exceed the chooser's cap.
                (width.get().min(WIDTH), height.get().min(HEIGHT))
            };
        }
        self.configured = true;
        if let Err(err) = self.draw(qh) {
            eprintln!("picker draw failed: {err:?}");
            self.exit = true;
        }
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
        if let Some(clip) = self.clipboard.as_mut() {
            clip.attach(qh, &seat);
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = &self.pointer {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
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
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            self.feedback.pointer(&event.kind, event.position);
            let hint = if self.editing_path {
                let lay = self.layout();
                if lay
                    .path_bar
                    .contains(event.position.0 as i32, event.position.1 as i32)
                {
                    aurora_ui::CursorHint::Text
                } else {
                    self.feedback.cursor_hint()
                }
            } else {
                self.feedback.cursor_hint()
            };
            self.cursor_shape.sync_pointer(&event.kind, hint);
            if let Some(installer) = self.font_installer.as_mut() {
                if let PointerEventKind::Press { button: 0x110, .. } = event.kind {
                    self.exit = installer.click(event.position.0 as i32, event.position.1 as i32);
                    if !self.exit
                        && let Err(error) = self.draw(qh)
                    {
                        eprintln!("font installer redraw failed: {error:#}");
                        self.exit = true;
                    }
                }
                continue;
            }
            if self.confirm.is_some() {
                let PointerEventKind::Press { button, .. } = event.kind else {
                    continue;
                };
                if button != 0x110 {
                    continue;
                }
                let (x, y) = event.position;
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
                                break;
                            }
                        }
                    }
                    continue;
                }
                let top = confirm_button_y(self.height as i32) as f64;
                let bottom = top + CONFIRM_BUTTON_H as f64;
                if y >= top && y < bottom {
                    let allow_x = confirm_button_x(0) as f64;
                    if x >= allow_x && x < allow_x + CONFIRM_BUTTON_W as f64 {
                        self.confirm_allowed = true;
                    }
                    self.exit = true;
                    if let Err(err) = self.draw(qh) {
                        eprintln!("picker redraw failed: {err:?}");
                    }
                }
                continue;
            }
            let (x, y) = (event.position.0 as i32, event.position.1 as i32);
            let lay = self.layout();
            if let PointerEventKind::Axis { vertical, .. } = &event.kind {
                let delta = if vertical.discrete != 0 {
                    vertical.discrete
                } else {
                    vertical.absolute.signum() as i32
                };
                if lay.tree_pane.is_some_and(|tp| tp.contains(x, y)) {
                    let tp = lay.tree_pane.unwrap();
                    let vis = ((tp.h - HEADER_H) / 26).max(1) as usize;
                    let max = self.tree_rows.len().saturating_sub(vis);
                    self.tree_offset = self
                        .tree_offset
                        .saturating_add_signed(delta as isize)
                        .min(max);
                } else if lay.list_pane.contains(x, y) {
                    let vis = ((lay.list_pane.h - HEADER_H) / ROW_HEIGHT).max(1) as usize;
                    let max = self.entries.len().saturating_sub(vis);
                    self.offset = self.offset.saturating_add_signed(delta as isize).min(max);
                } else {
                    continue;
                }
            } else if let PointerEventKind::Press { button: 0x110, .. } = event.kind {
                self.keyboard_focus_visible = false;
                if self.filter_menu_open
                    && let Some(fb) = lay.filter_btn
                {
                    let row_h = 28;
                    let menu_h =
                        (self.filters.len() as i32 * row_h + 8).min(self.height as i32 - 32);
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
                    self.copy_current_path(qh);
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
                            self.tree_rows =
                                uf3::build_tree_rows(&self.tree_root, &self.tree_expanded);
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
                continue;
            }
            if !self.exit
                && let Err(err) = self.draw(qh)
            {
                eprintln!("picker redraw failed: {err:?}");
                self.exit = true;
            }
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
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if let Some(installer) = self.font_installer.as_mut() {
            match event.keysym {
                Keysym::Escape => self.exit = true,
                Keysym::Tab | Keysym::ISO_Left_Tab => installer.toggle_focus(),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.exit = installer.activate(true)
                }
                _ => return,
            }
            if !self.exit
                && let Err(error) = self.draw(qh)
            {
                eprintln!("font installer redraw failed: {error:#}");
                self.exit = true;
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
                let _ = self.draw(qh);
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
            if let Err(err) = self.draw(qh) {
                eprintln!("picker redraw failed: {err:?}");
            }
            return;
        }
        let ctrl = self.modifiers.ctrl;
        let shift = self.modifiers.shift;
        if (event.keysym == Keysym::l && ctrl) || event.keysym == Keysym::F4 {
            self.editing_path = true;
            self.focus_zone = FocusZone::PathBar;
            self.keyboard_focus_visible = true;
            self.path_input
                .set_text(self.current_dir.to_string_lossy().into_owned());
            self.path_input.select_all();
            let _ = self.draw(qh);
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
                    if let Some(clip) = self.clipboard.as_mut() {
                        let text = self
                            .path_input
                            .selected_text()
                            .unwrap_or_else(|| self.path_input.text().to_string());
                        clip.copy(qh, &text);
                    }
                }
                Keysym::v | Keysym::V if ctrl => {
                    if let Some(clip) = self.clipboard.as_mut() {
                        clip.request_paste();
                    }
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
            let _ = self.draw(qh);
            return;
        }
        if event.keysym == Keysym::Tab {
            self.step_focus(1);
            let _ = self.draw(qh);
            return;
        }
        if event.keysym == Keysym::ISO_Left_Tab {
            self.step_focus(-1);
            let _ = self.draw(qh);
            return;
        }
        if self.keyboard_focus_visible {
            match (self.focus_zone, event.keysym) {
                (FocusZone::PathBar, Keysym::c | Keysym::C) if ctrl => {
                    self.copy_current_path(qh);
                    let _ = self.draw(qh);
                    return;
                }
                (FocusZone::CopyPath, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    self.copy_current_path(qh);
                    let _ = self.draw(qh);
                    return;
                }
                (FocusZone::PathBar, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    self.editing_path = true;
                    self.path_input
                        .set_text(self.current_dir.to_string_lossy().into_owned());
                    self.path_input.select_all();
                    let _ = self.draw(qh);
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
                    let _ = self.draw(qh);
                    return;
                }
                (FocusZone::Filter, Keysym::Up | Keysym::Left) => {
                    self.cycle_filter(-1);
                    let _ = self.draw(qh);
                    return;
                }
                (FocusZone::Cancel, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    self.exit = true;
                    return;
                }
                (FocusZone::Primary, Keysym::Return | Keysym::KP_Enter | Keysym::space) => {
                    if self.can_submit() {
                        self.submit();
                    }
                    let _ = self.draw(qh);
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
                    let _ = self.draw(qh);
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
                    let _ = self.draw(qh);
                    return;
                }
                (FocusZone::Tree, Keysym::Right | Keysym::Return | Keysym::KP_Enter) => {
                    self.tree_expanded.insert(self.current_dir.clone());
                    self.tree_rows = uf3::build_tree_rows(&self.tree_root, &self.tree_expanded);
                    let _ = self.draw(qh);
                    return;
                }
                (FocusZone::Tree, Keysym::Left) => {
                    if self.tree_expanded.remove(&self.current_dir) {
                        self.tree_rows = uf3::build_tree_rows(&self.tree_root, &self.tree_expanded);
                    } else {
                        self.up();
                    }
                    let _ = self.draw(qh);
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
        if !self.exit
            && let Err(err) = self.draw(qh)
        {
            eprintln!("picker redraw failed: {err:?}");
            self.exit = true;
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

impl DataDeviceHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _: f64,
        _: f64,
        _: &wl_surface::WlSurface,
    ) {
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {}
    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _: f64,
        _: f64,
    ) {
    }
    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &wl_data_device::WlDataDevice,
    ) {
        if let Some(clip) = self.clipboard.as_mut() {
            clip.on_selection(device);
        }
    }
    fn drop_performed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
    }
}

impl DataOfferHandler for App {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for App {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        mut pipe: smithay_client_toolkit::data_device_manager::WritePipe,
    ) {
        if let Some(clip) = self.clipboard.as_mut() {
            clip.on_send(source, &mime, &mut pipe);
        }
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if let Some(clip) = self.clipboard.as_mut() {
            clip.on_cancelled(source);
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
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
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_data_device!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
delegate_noop!(App: ignore WpFractionalScaleManagerV1);
delegate_noop!(App: ignore WpViewporter);
delegate_noop!(App: ignore WpViewport);
delegate_noop!(App: ignore WpCursorShapeManagerV1);
delegate_noop!(App: ignore WpCursorShapeDeviceV1);

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: FractionalScaleEvent,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let FractionalScaleEvent::PreferredScale { scale } = event
            && state.scene.set_preferred_scale(scale)
        {
            let _ = state.draw(qh);
        }
    }
}
