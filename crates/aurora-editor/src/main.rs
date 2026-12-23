//! Aurora Editor — the native text editor.
//!
//! A single window: a status/toolbar strip, the text area with a line-number
//! gutter, and a find bar. Editing lives in `aurora_text::Document` (pure
//! state, unit-tested); this file owns the window, the key bindings and the
//! file dialogs.
//!
//! Keys follow the usual desktop conventions:
//!
//! | Keys | Action |
//! |---|---|
//! | arrows / Home / End / PageUp / PageDown | move (Shift extends) |
//! | Ctrl+Left/Right | word movement |
//! | Ctrl+A / C / X / V | select all, copy, cut, paste |
//! | Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y | undo, redo |
//! | Ctrl+S / Ctrl+Shift+S / Ctrl+O | save, save as, open |
//! | Ctrl+F / F3 / Shift+F3 | find, next, previous |
//! | Escape | close the find bar, else the window |
//!
//! The file dialogs are deliberately simple path prompts: the native picker in
//! `aurora-picker` is a separate process driven by the document portal, which
//! would need a portal session just to save a file the user is already editing.
//! A prompt keeps the editor self-contained, and it is what the tests drive.

use std::{
    env,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_common::{
    i18n,
    settings::{Settings, TextSize},
    theme::Theme,
};

mod editor {
    include!(concat!(env!("OUT_DIR"), "/i18n_editor.rs"));
}
use aurora_text::{
    Document, Move as CaretMove, Position, RasterSurface, RowSpan, TextColor, TextInput,
    TextRenderer, TextStyle, TextWeight, WEIGHT_BODY, WEIGHT_TITLE, WaylandClipboard,
    draw_text_input,
};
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
            Connection, QueueHandle,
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
        keyboard::{KeyEvent, KeyboardHandler, Modifiers},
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
use wayland_client::{Dispatch, delegate_noop};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{Event as FractionalScaleEvent, WpFractionalScaleV1},
    },
    text_input::zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        zwp_text_input_v3::{ContentHint, ContentPurpose, Event as TextInputEvent, ZwpTextInputV3},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

const FONT_FAMILY: &str = "JetBrains Mono";
/// The design's `.ed-code` is 12 px at 1.95 line-height.
const FONT_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 23.4;
/// The design's `.ed-tabs` is 36 px; the tab strip is one row now, so the
/// toolbar shrank from 44 when it also carried a shortcut hint.
const TOOLBAR: i32 = 36;
/// `.ed-tabs { padding: 0 10px }`.
const TABS_PADDING: i32 = 10;
/// `.ed-tab { height: 27px; padding: 0 9px }`; the 36 px strip centres it.
const TAB_HEIGHT: i32 = 27;
const TAB_PADDING: i32 = 9;
/// `.ed-tab .app-ic { width:14px; height:14px; border-radius:4px }`.
const TAB_ICON: i32 = 14;
/// `gap: 6px` inside `.ed-tab`.
const TAB_GAP: i32 = 6;
/// `.ed-status { gap: 15px }` between its entries.
const STATUS_GAP: i32 = 15;
/// The design's `.ed-status` is 25 px.
const STATUS: i32 = 25;
/// `.ed-status { padding: 0 13px }`.
const STATUS_PADDING: i32 = 13;
const FIND_HEIGHT: i32 = 40;
/// The design's `.ed-gutter` is 44 px at its 11.5 px line numbers.
const GUTTER: i32 = 44;
const PADDING: i32 = 12;

/// The design's `.ed-rail`: 178 px, a headed resource tree.
const RAIL: i32 = 178;
/// A rail row, from `.ed-item { height:27px }`.
const RAIL_ROW: i32 = 27;
/// The heading's own band, `.ed-rail-head`.
const RAIL_HEAD: i32 = 30;

/// The shipped `resources/assets/icons/png/apps/editor-32.png` colours: a
/// violet tile with a pale document glyph. The tab strip has no image loader,
/// so the 14 px icon is this two-colour vector version of the same mark.
const EDITOR_ICON_BG: TextColor = TextColor::rgb(0x8A, 0x64, 0xF9);
const EDITOR_ICON_GLYPH: TextColor = TextColor::rgb(0xE1, 0xD7, 0xFD);

/// Load the shared settings file and publish its language to the catalogue.
///
/// Startup and the mtime poll both call this, so the title, the status bar and
/// the palette always agree on the language in force. The mtime is read
/// *before* the file so a write that lands during the read causes one extra
/// reload rather than being missed (the opposite order would record the new
/// mtime while holding the old language).
fn load_settings() -> (Settings, Option<SystemTime>) {
    let mtime = Settings::mtime();
    let settings = Settings::load();
    i18n::set_language(settings.language);
    (settings, mtime)
}

fn main() -> Result<()> {
    let initial: Option<PathBuf> = env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-'))
        .map(PathBuf::from);
    // Read the language before the first window title is set: a German user
    // must not see an English frame between map and the first settings poll.
    let (settings, settings_mtime) = load_settings();
    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    // The editor is a drop target: a file manager (or any client) can hand it
    // a `text/uri-list` when the pointer is released over the window.
    let clipboard = WaylandClipboard::bind(&globals, &qh).context("wl_data_device_manager")?;

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(editor::t(editor::Key::AppTitle));
    window.set_app_id("org.aurora.Editor");
    window.set_min_size(Some((560, 360)));
    window.commit();

    let scene = aurora_ui::scene::SceneSurface::new(
        &globals,
        &qh,
        &shm,
        window.wl_surface(),
        900 * 620 * 4 * 2,
    )
    .context("creating editor scene surface")?;
    let cursor_shape = aurora_ui::cursor::CursorShapeClient::bind(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let mut document = match &initial {
        Some(path) => match Document::open(path) {
            Ok(document) => document,
            Err(err) => {
                eprintln!("could not open {}: {err}", path.display());
                Document::empty()
            }
        },
        None => Document::empty(),
    };
    // A path given on the command line is remembered even when the file did
    // not exist yet, so Ctrl+S creates it.
    if document.path().is_none()
        && let Some(path) = &initial
    {
        document.set_path(path);
    }
    let title = initial
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
    window.set_title(editor::one(editor::Key::WindowTitle, &title));

    // The rail's root: the open document's directory, else the working
    // directory. A file given on the command line that does not exist yet has
    // a path but no directory on disk; its parent is still the right root, and
    // `rail_entries` returns nothing for a directory that is not there.
    let rail_root = initial
        .as_ref()
        .and_then(|path| path.parent())
        .filter(|parent| parent.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| env::current_dir().ok())
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"));
    window.commit();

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
        drop_active: false,
        drop_rx: None,
        picker_rx: None,
        width: 900,
        height: 620,
        configured: false,
        exit: false,
        text: TextRenderer::new(),
        document,
        tabs: vec![EditorTab::placeholder()],
        active_tab: 0,
        clipboard,
        prompt: None,
        status: None,
        scroll_line: 0,
        scroll_column: 0,
        cell_width: 0.0,
        caret_visible: true,
        last_blink: Instant::now(),
        pointer: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        text_input_manager: globals.bind(&qh, 1..=1, ()).ok(),
        text_input: None,
        ime_entered: false,
        ime_cursor: None,
        ime_commit: String::new(),
        needs_redraw: true,
        palette: Palette::from_settings(&settings),
        text_size: settings.text_size,
        rail_scroll: 0,
        settings_mtime,
        rail_root,
        rail_expanded: Vec::new(),
        rail_hits: Vec::new(),
        hovered_rail: None,
        tab_close: None,
        tab_hits: Vec::new(),
        menu_open_btn: None,
        menu_new_btn: None,
        add_tab_btn: None,
    };
    app.update_text_metrics();

    while !app.exit {
        // Poll the shared settings file, so a theme or language switch repaints
        // an open editor rather than leaving it on the previous palette or
        // chrome language. The title is refreshed because the compositor draws
        // it outside this surface.
        if Settings::mtime() != app.settings_mtime {
            let (settings, mtime) = load_settings();
            app.settings_mtime = mtime;
            app.palette = Palette::from_settings(&settings);
            if app.text_size != settings.text_size {
                app.text_size = settings.text_size;
                app.update_text_metrics();
                app.ime_cursor = None;
                app.ensure_caret_visible();
            }
            app.refresh_title();
            app.needs_redraw = true;
        }
        let timeout = if app.caret_visible || app.document.has_selection() {
            16
        } else {
            120
        };
        event_loop.dispatch(
            app.feedback.timeout(Duration::from_millis(timeout)),
            &mut app,
        )?;
        app.needs_redraw |= app.feedback.animating();
        // A drop is read on a thread; apply it here, on the UI thread.
        app.poll_drop();
        app.poll_picker();
        if let Some(text) = app.clipboard.take_paste()
            && app.document.insert_text(&text)
        {
            app.document.refresh_find();
            app.ensure_caret_visible();
            app.needs_redraw = true;
        }
        // Blink the caret on a half-second clock, like the shared widget.
        if app.last_blink.elapsed() >= Duration::from_millis(530) {
            app.last_blink = Instant::now();
            app.caret_visible = !app.caret_visible;
            app.needs_redraw = true;
        }
        if app.needs_redraw && app.configured {
            app.needs_redraw = false;
            if let Err(err) = app.draw(&qh) {
                eprintln!("editor redraw failed: {err:?}");
            }
        }
    }
    Ok(())
}

/// What the path prompt is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    Open,
    SaveAs,
    Find,
}

/// Horizontal slots of the `.ed-status` band.
///
/// The caret position keeps its full measured width; the metadata and the
/// filename are fixed slots. A transient action message only gets what is left
/// (and is dropped entirely when that is too little), because the position is
/// information the user needs and the message is a hint.
#[derive(Debug, PartialEq, Eq)]
struct StatusLayout {
    left: i32,
    left_width: i32,
    meta_x: i32,
    meta_visible: bool,
    message_x: i32,
    message_room: i32,
    file_x: i32,
    file_visible: bool,
}

fn lay_out_status(
    width: i32,
    status_left: i32,
    left_width: i32,
    meta_total: i32,
    file_width: i32,
    gap: i32,
    padding: i32,
) -> StatusLayout {
    let file_x = width - padding - file_width;
    let file_visible = status_left + left_width + gap <= file_x;
    let file_right = if file_visible {
        file_x - gap
    } else {
        width - padding
    };
    let meta_x = status_left + left_width + gap;
    let meta_visible = meta_x + meta_total <= file_right;
    let message_x = meta_x + meta_total + gap;
    let message_room = if meta_visible {
        (file_right - message_x).max(0)
    } else {
        0
    };
    StatusLayout {
        left: status_left,
        left_width,
        meta_x,
        meta_visible,
        message_x,
        message_room,
        file_x,
        file_visible,
    }
}

struct Prompt {
    kind: PromptKind,
    input: TextInput,
}

/// A status-bar message, kept as data rather than a rendered string.
///
/// The status bar is one of the few places that keeps text between frames. If
/// it stored the formatted sentence, a language switch would leave the old
/// language there until the next action; re-rendering from these variants on
/// every paint makes the mtime poll sufficient.
enum Status {
    Opened(String),
    OpenFailed { path: String, error: String },
    Saved(String),
    SaveFailed(String),
    SaveAsFailed { path: String, error: String },
    NoMatches(String),
    MatchCount(usize),
    UnsavedChanges,
}

impl Status {
    fn text(&self) -> String {
        match self {
            Self::Opened(path) => editor::one(editor::Key::Opened, path),
            Self::OpenFailed { path, error } => editor::two(editor::Key::OpenFailed, path, error),
            Self::Saved(path) => editor::one(editor::Key::SavedPath, path),
            Self::SaveFailed(error) => editor::one(editor::Key::SaveFailed, error),
            Self::SaveAsFailed { path, error } => {
                editor::two(editor::Key::SaveAsFailed, path, error)
            }
            Self::NoMatches(query) => editor::one(editor::Key::NoMatches, query),
            Self::MatchCount(count) => editor::one(editor::Key::MatchCount, count),
            Self::UnsavedChanges => editor::t(editor::Key::UnsavedChanges).to_string(),
        }
    }

    /// Failure messages are painted with `theme.danger`; the successful ones
    /// stay on the status bar's text-3 like the delivery's other entries.
    fn is_error(&self) -> bool {
        matches!(
            self,
            Self::OpenFailed { .. } | Self::SaveFailed(_) | Self::SaveAsFailed { .. }
        )
    }
}

struct EditorTab {
    document: Document,
    scroll_line: usize,
    scroll_column: usize,
}

impl EditorTab {
    fn placeholder() -> Self {
        Self {
            document: Document::empty(),
            scroll_line: 0,
            scroll_column: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TabHit {
    index: usize,
    bounds: Rect,
    close: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolbarLayout {
    open_btn: Rect,
    new_btn: Rect,
    add_btn: Rect,
    state_x: i32,
    tabs_left: i32,
    tabs_right: i32,
    visible_tabs: Vec<(usize, Rect)>,
}

/// Compute `.ed-tabs` toolbar geometry so the visible menu "Open"/"New" buttons
/// and the pinned right-end `+` button stay visible and clickable even when tabs
/// overflow (UF2).
#[allow(clippy::too_many_arguments)]
fn compute_toolbar_layout(
    width: i32,
    toolbar_h: i32,
    tab_h: i32,
    open_w: i32,
    new_w: i32,
    state_w: i32,
    tab_widths: &[i32],
    active_tab: usize,
) -> ToolbarLayout {
    let tab_y = (toolbar_h - tab_h) / 2;
    let open_btn = Rect {
        x: TABS_PADDING,
        y: tab_y,
        width: open_w.max(36),
        height: tab_h,
    };
    let new_btn = Rect {
        x: open_btn.x + open_btn.width + 6,
        y: tab_y,
        width: new_w.max(36),
        height: tab_h,
    };
    let state_x = (width - TABS_PADDING - state_w).max(new_btn.x + new_btn.width + 40);
    let add_w = tab_h.clamp(24, 34);
    let add_btn = Rect {
        x: (state_x - 8 - add_w).max(new_btn.x + new_btn.width + 8),
        y: tab_y,
        width: add_w,
        height: tab_h,
    };
    let tabs_left = new_btn.x + new_btn.width + 12;
    let tabs_right = (add_btn.x - 6).max(tabs_left);
    let avail = (tabs_right - tabs_left).max(0);

    let mut visible_tabs = Vec::new();
    if avail > 0 && !tab_widths.is_empty() {
        let count = tab_widths.len();
        let active = active_tab.min(count - 1);
        let gap = 4;
        let total: i32 = tab_widths.iter().sum::<i32>() + gap * (count.saturating_sub(1) as i32);
        if total <= avail {
            let mut x = tabs_left;
            for (i, &w) in tab_widths.iter().enumerate() {
                visible_tabs.push((
                    i,
                    Rect {
                        x,
                        y: tab_y,
                        width: w,
                        height: tab_h,
                    },
                ));
                x += w + gap;
            }
        } else {
            // Overflow: fit as many tabs as possible anchored around active_tab
            // without ever colliding with the pinned `+` button.
            let min_w = 72;
            let per_tab =
                ((avail - gap * (count.saturating_sub(1) as i32)) / count as i32).clamp(min_w, 180);
            let max_visible = ((avail + gap) / (per_tab + gap)).max(1) as usize;
            let visible_count = max_visible.min(count);
            let start = active
                .saturating_sub(visible_count / 2)
                .min(count.saturating_sub(visible_count));
            let end = (start + visible_count).min(count);
            let slot_w = ((avail - gap * (visible_count.saturating_sub(1) as i32))
                / visible_count as i32)
                .max(32);
            let mut x = tabs_left;
            for i in start..end {
                let w = slot_w.min(tabs_right - x).max(0);
                if w <= 0 {
                    break;
                }
                visible_tabs.push((
                    i,
                    Rect {
                        x,
                        y: tab_y,
                        width: w,
                        height: tab_h,
                    },
                ));
                x += w + gap;
            }
        }
    }
    ToolbarLayout {
        open_btn,
        new_btn,
        add_btn,
        state_x,
        tabs_left,
        tabs_right,
        visible_tabs,
    }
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
    /// `wl_data_device_manager` and this window's data device, created when
    /// the seat appears.
    /// A drag is hovering the window; the pane is outlined in the accent.
    drop_active: bool,
    /// A background reader for the dropped `text/uri-list`. Reading the
    /// source's pipe must not stall the UI thread, so the payload arrives
    /// here and the event loop applies it.
    drop_rx: Option<mpsc::Receiver<DropPayload>>,
    /// Asynchronous file picker result for the visible menu "Open" button (UF2).
    picker_rx: Option<mpsc::Receiver<Option<PathBuf>>>,
    width: u32,
    height: u32,
    configured: bool,
    exit: bool,
    text: TextRenderer,
    document: Document,
    tabs: Vec<EditorTab>,
    active_tab: usize,
    clipboard: WaylandClipboard,
    prompt: Option<Prompt>,
    /// The last status message, rendered in the language current at paint time.
    status: Option<Status>,
    /// First visible line and column, in the units the renderer uses.
    scroll_line: usize,
    scroll_column: usize,
    cell_width: f32,
    caret_visible: bool,
    last_blink: Instant,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
    text_input_manager: Option<ZwpTextInputManagerV3>,
    text_input: Option<ZwpTextInputV3>,
    ime_entered: bool,
    ime_cursor: Option<(i32, i32, i32)>,
    ime_commit: String,
    needs_redraw: bool,
    /// The appearance snapshot, re-read when the shared settings file changes.
    palette: Palette,
    text_size: TextSize,
    rail_scroll: usize,
    settings_mtime: Option<SystemTime>,
    /// The rail's root: the open document's directory, or the working
    /// directory when the buffer has never been saved.
    rail_root: PathBuf,
    /// Subdirectories whose children are shown in the rail.
    rail_expanded: Vec<PathBuf>,
    /// The rail's rows for this frame, with their hit rectangles. Built by
    /// `draw_rail` and read by the pointer handler, so a click opens the row
    /// the user saw rather than a re-listed directory.
    rail_hits: Vec<(Rect, RailRow)>,
    /// The rail row under the pointer, for the design's `.ed-item:hover`.
    hovered_rail: Option<PathBuf>,
    /// The active tab's close × hit region, built by `draw`.
    tab_close: Option<Rect>,
    /// All visible tabs and their close × regions (UF2).
    tab_hits: Vec<TabHit>,
    menu_open_btn: Option<Rect>,
    menu_new_btn: Option<Rect>,
    add_tab_btn: Option<Rect>,
}

/// One completed drop read off the wayland pipe.
struct DropPayload {
    /// True for `text/uri-list`, false for `text/plain`.
    uri_list: bool,
    text: String,
}

impl App {
    fn ime_cursor(&mut self, x: i32, y: i32, height: i32) {
        let rect = (x, y, height);
        if self.ime_entered
            && self.ime_cursor != Some(rect)
            && let Some(input) = &self.text_input
        {
            self.ime_cursor = Some(rect);
            input.set_cursor_rectangle(x, y, 2, height);
            input.commit();
        }
    }

    // prototype.html .ed-code, .ed-gutter, .ed-tabs, .ed-status and .ed-size-find.
    fn update_text_metrics(&mut self) {
        self.cell_width = self.text.monospace_advance(self.font_size(), FONT_FAMILY);
    }

    fn font_size(&self) -> f32 {
        FONT_SIZE * self.text_size.factor()
    }

    fn line_height(&self) -> i32 {
        (LINE_HEIGHT * self.text_size.factor()).floor() as i32
    }

    fn chrome_px(&self, base: i32) -> i32 {
        (base as f32 * self.text_size.factor()).round() as i32
    }

    fn chrome_style(&self, font: f32, line: f32, family: &'static str) -> TextStyle {
        let factor = self.text_size.factor();
        TextStyle::new(font * factor, line * factor, family)
    }

    fn visible_rows(&self) -> usize {
        let find = self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::Find);
        let find_height = if find && self.text_size != TextSize::Normal {
            self.chrome_px(FIND_HEIGHT)
        } else {
            0
        };
        let available = self.height as i32
            - self.chrome_px(TOOLBAR)
            - self.chrome_px(STATUS)
            - PADDING * 2
            - find_height;
        (available / self.line_height()).max(1) as usize
    }

    fn visible_columns(&self) -> usize {
        let rail = if self.text_size == TextSize::Normal {
            0
        } else {
            RAIL
        };
        let width = self.width as i32 - rail - self.chrome_px(GUTTER) - PADDING;
        if self.cell_width <= 0.0 {
            return 1;
        }
        ((width as f32 / self.cell_width).floor() as usize).max(1)
    }

    fn line_caret_x(&mut self, line: usize, column: usize) -> i32 {
        let prefix: String = self
            .document
            .line(line)
            .chars()
            .take(column)
            .skip(self.scroll_column)
            .collect();
        self.text
            .measure_row(
                &prefix,
                self.font_size(),
                LINE_HEIGHT * self.text_size.factor(),
                FONT_FAMILY,
            )
            .round() as i32
    }

    /// Keep the caret inside the visible area.
    fn ensure_caret_visible(&mut self) {
        let cursor = self.document.cursor();
        let rows = self.visible_rows();
        if cursor.line < self.scroll_line {
            self.scroll_line = cursor.line;
        } else if cursor.line >= self.scroll_line + rows {
            self.scroll_line = cursor.line + 1 - rows;
        }
        let columns = self.visible_columns();
        if cursor.column < self.scroll_column {
            self.scroll_column = cursor.column;
        } else if cursor.column >= self.scroll_column + columns {
            self.scroll_column = cursor.column + 1 - columns;
        }
    }

    /// Truncate `text` to one line with an ellipsis when it exceeds `max_width`.
    ///
    /// The delivery's single-line labels (`.ed-item`, `.ed-tab`, the status
    /// band) are `nowrap`, while [`TextRenderer::draw_styled`] wraps by
    /// default: a long German or Portuguese word would otherwise flow into the
    /// next 27 px rail row. Measuring with the same [`TextStyle`] the caller
    /// paints with keeps weight and tracking in the fit.
    fn fit_line(&mut self, text: &str, style: TextStyle, max_width: f32) -> String {
        if text.is_empty() || self.text.measure_styled(text, style) <= max_width {
            return text.to_string();
        }
        let ellipsis = "…";
        let ellipsis_width = self.text.measure_styled(ellipsis, style);
        let mut fitted = String::new();
        for character in text.chars() {
            let mut candidate = fitted.clone();
            candidate.push(character);
            if self.text.measure_styled(&candidate, style) + ellipsis_width > max_width {
                break;
            }
            fitted = candidate;
        }
        fitted.push('…');
        fitted
    }

    /// Track the rail row under the pointer for the design's `.ed-item:hover`.
    ///
    /// Motion arrives even when no button is down, so the row gets the `card`
    /// background before a click; opening a prompt clears it because the card
    /// covers the rail.
    fn hover_rail(&mut self, x: f64, y: f64) {
        let hovered = if self.prompt.is_some() {
            None
        } else {
            rail_hover_at(&self.rail_hits, x, y)
        };
        if hovered != self.hovered_rail {
            self.hovered_rail = hovered;
            self.needs_redraw = true;
        }
    }

    /// Close the window unless the buffer has unsaved changes.
    ///
    /// The compositor's close button and the tab's × share this path: there is
    /// no modal dialog yet, so an unsaved buffer keeps the window open and says
    /// how to save or discard.
    fn try_close(&mut self) {
        if self.document.modified() && !self.document.lines().iter().all(|line| line.is_empty()) {
            self.status = Some(Status::UnsavedChanges);
            self.needs_redraw = true;
            return;
        }
        self.exit = true;
    }

    fn title(&self) -> String {
        let name = self
            .document
            .path()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
        if self.document.modified() {
            editor::one(editor::Key::WindowTitleModified, name)
        } else {
            editor::one(editor::Key::WindowTitle, name)
        }
    }

    fn refresh_title(&mut self) {
        let title = self.title();
        self.window.set_title(title);
        self.window.commit();
    }

    /// The default directory for the open/save prompt.
    fn default_directory(&self) -> PathBuf {
        if let Some(path) = self.document.path()
            && let Some(parent) = path.parent()
        {
            return parent.to_path_buf();
        }
        env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    fn open_prompt(&mut self, kind: PromptKind, initial: &str) {
        let mut input = TextInput::new().with_max_chars(4096);
        input.set_text(initial);
        self.prompt = Some(Prompt { kind, input });
        self.needs_redraw = true;
    }

    fn tab_label(&self, idx: usize) -> String {
        let doc = if idx == self.active_tab {
            &self.document
        } else {
            &self.tabs[idx].document
        };
        let base = doc
            .path()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
        if doc.modified() {
            format!("• {base}")
        } else {
            base
        }
    }

    fn switch_to_tab(&mut self, index: usize) {
        if index == self.active_tab || index >= self.tabs.len() {
            return;
        }
        std::mem::swap(&mut self.document, &mut self.tabs[self.active_tab].document);
        std::mem::swap(
            &mut self.scroll_line,
            &mut self.tabs[self.active_tab].scroll_line,
        );
        std::mem::swap(
            &mut self.scroll_column,
            &mut self.tabs[self.active_tab].scroll_column,
        );
        self.active_tab = index;
        std::mem::swap(&mut self.document, &mut self.tabs[index].document);
        std::mem::swap(&mut self.scroll_line, &mut self.tabs[index].scroll_line);
        std::mem::swap(&mut self.scroll_column, &mut self.tabs[index].scroll_column);
        if let Some(parent) = self.document.path().and_then(Path::parent) {
            self.rail_root = parent.to_path_buf();
        }
        self.refresh_title();
        self.ensure_caret_visible();
        self.needs_redraw = true;
    }

    /// Create and focus a new blank tab while keeping every existing tab's
    /// document, caret and unsaved edits untouched (UF2).
    fn new_tab(&mut self) {
        std::mem::swap(&mut self.document, &mut self.tabs[self.active_tab].document);
        std::mem::swap(
            &mut self.scroll_line,
            &mut self.tabs[self.active_tab].scroll_line,
        );
        std::mem::swap(
            &mut self.scroll_column,
            &mut self.tabs[self.active_tab].scroll_column,
        );
        self.tabs.push(EditorTab::placeholder());
        self.active_tab = self.tabs.len() - 1;
        self.document = Document::empty();
        self.scroll_line = 0;
        self.scroll_column = 0;
        self.prompt = None;
        self.refresh_title();
        self.needs_redraw = true;
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.try_close();
            return;
        }
        if index != self.active_tab {
            self.switch_to_tab(index);
        }
        if self.document.modified() {
            self.status = Some(Status::UnsavedChanges);
            self.needs_redraw = true;
            return;
        }
        self.tabs.remove(index);
        let next = index.min(self.tabs.len() - 1);
        self.active_tab = next;
        let tab = std::mem::replace(&mut self.tabs[next], EditorTab::placeholder());
        self.document = tab.document;
        self.scroll_line = tab.scroll_line;
        self.scroll_column = tab.scroll_column;
        self.refresh_title();
        self.ensure_caret_visible();
        self.needs_redraw = true;
    }

    /// Spawn `aurora-picker` asynchronously for the visible menu "Open" button.
    /// Cancelling the picker leaves the active tab, cursor and unsaved edits
    /// completely untouched (UF2).
    fn launch_file_picker(&mut self) {
        if self.picker_rx.is_some() {
            return;
        }
        let start = self.default_directory();
        let picker_bin = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("aurora-picker")))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-picker"));
        let (tx, rx) = mpsc::channel();
        self.picker_rx = Some(rx);
        thread::spawn(move || {
            let stamp = SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let out_path = env::temp_dir().join(format!(
                "aurora-editor-open-{}-{stamp}.txt",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&out_path);
            let status = std::process::Command::new(&picker_bin)
                .arg("--start")
                .arg(&start)
                .arg("--out")
                .arg(&out_path)
                .status();
            let chosen = match status {
                Ok(s) if s.success() => std::fs::read_to_string(&out_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from),
                _ => None,
            };
            let _ = std::fs::remove_file(&out_path);
            let _ = tx.send(chosen);
        });
    }

    fn poll_picker(&mut self) {
        let Some(rx) = self.picker_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Some(path)) => {
                // If already open in another tab, focus it; if the current tab is
                // non-empty or modified, open in a fresh tab to preserve unsaved work.
                if let Some(existing) = self.find_open_tab(&path) {
                    self.switch_to_tab(existing);
                } else {
                    let untouched_empty = self.document.path().is_none()
                        && !self.document.modified()
                        && self.document.text().is_empty();
                    if !untouched_empty {
                        self.new_tab();
                    }
                    if let Err(err) = self.open_file(&path) {
                        eprintln!("picker open failed: {err}");
                    } else if let Some(parent) = path.parent() {
                        self.rail_root = parent.to_path_buf();
                    }
                }
                self.needs_redraw = true;
            }
            Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                // Picker cancelled: preserve active tab, cursor, and unsaved edits.
                self.needs_redraw = true;
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.picker_rx = Some(rx);
            }
        }
    }

    fn find_open_tab(&self, path: &Path) -> Option<usize> {
        for i in 0..self.tabs.len() {
            let doc = if i == self.active_tab {
                &self.document
            } else {
                &self.tabs[i].document
            };
            if doc.path().is_some_and(|p| p == path) {
                return Some(i);
            }
        }
        None
    }

    fn cursor_hint_at(&self, x: f64, y: f64) -> aurora_ui::CursorHint {
        if self.prompt.is_some() {
            return aurora_ui::CursorHint::Text;
        }
        if self.menu_open_btn.is_some_and(|r| r.contains(x, y))
            || self.menu_new_btn.is_some_and(|r| r.contains(x, y))
            || self.add_tab_btn.is_some_and(|r| r.contains(x, y))
            || self
                .tab_hits
                .iter()
                .any(|t| t.bounds.contains(x, y) || t.close.contains(x, y))
            || self.rail_hits.iter().any(|(r, _)| r.contains(x, y))
        {
            return aurora_ui::CursorHint::Pointer;
        }
        let toolbar = f64::from(self.chrome_px(TOOLBAR));
        let status_top = f64::from(self.height as i32 - self.chrome_px(STATUS));
        if x >= f64::from(RAIL + self.chrome_px(GUTTER)) && y >= toolbar && y < status_top {
            return aurora_ui::CursorHint::Text;
        }
        aurora_ui::CursorHint::Default
    }

    fn open_file(&mut self, path: &Path) -> Result<()> {
        match Document::open(path) {
            Ok(mut document) => {
                std::mem::swap(&mut self.document, &mut document);
                self.scroll_line = 0;
                self.scroll_column = 0;
                self.status = Some(Status::Opened(path.display().to_string()));
                self.refresh_title();
                Ok(())
            }
            Err(err) => {
                self.status = Some(Status::OpenFailed {
                    path: path.display().to_string(),
                    error: err.to_string(),
                });
                Err(err.into())
            }
        }
    }

    /// Read one finished drop, if the background reader has produced one.
    ///
    /// Returns whether a payload was applied, so the caller redraws.
    fn poll_drop(&mut self) -> bool {
        let Some(rx) = self.drop_rx.take() else {
            return false;
        };
        match rx.try_recv() {
            Ok(payload) => {
                self.apply_drop(payload);
                true
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.drop_rx = Some(rx);
                false
            }
            // The reader thread vanished without a payload; nothing to open.
            Err(mpsc::TryRecvError::Disconnected) => false,
        }
    }

    /// Open the first local file from a drop.
    ///
    /// A dropped file that is already open only updates the status: the
    /// editor has one document per window, so "focus" means leaving the
    /// buffer alone. Any other file replaces the buffer through the same
    /// `open_file` path as the Open dialog.
    fn apply_drop(&mut self, payload: DropPayload) {
        let paths = if payload.uri_list {
            parse_uri_list(&payload.text)
        } else {
            payload
                .text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect()
        };
        let Some(path) = paths.into_iter().find(|path| path.is_file()) else {
            return;
        };
        if self
            .document
            .path()
            .is_some_and(|open| open == path.as_path())
        {
            self.status = Some(Status::Opened(path.display().to_string()));
            self.drop_log("same", &path);
        } else {
            match self.open_file(&path) {
                Ok(()) => self.drop_log("open", &path),
                Err(err) => eprintln!("drop open failed: {err}"),
            }
        }
        self.needs_redraw = true;
    }

    /// Test-only: append a line to `$AURORA_EDITOR_DROP_LOG` from the code
    /// that actually opens the dropped file.
    fn drop_log(&self, action: &str, path: &Path) {
        let Some(log) = env::var_os("AURORA_EDITOR_DROP_LOG") else {
            return;
        };
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            let _ = writeln!(file, "{action} {}", path.display());
        }
    }

    fn save(&mut self) -> bool {
        if self.document.path().is_none() {
            let directory = self.default_directory();
            self.open_prompt(
                PromptKind::SaveAs,
                &format!(
                    "{}/{}",
                    directory.display(),
                    editor::t(editor::Key::UntitledFile)
                ),
            );
            return false;
        }
        match self.document.save() {
            Ok(()) => {
                self.status = Some(Status::Saved(
                    self.document
                        .path()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                ));
                self.refresh_title();
                true
            }
            Err(err) => {
                self.status = Some(Status::SaveFailed(err.to_string()));
                false
            }
        }
    }

    fn save_as(&mut self, path: &Path) {
        match self.document.save_as(path) {
            Ok(()) => {
                self.status = Some(Status::Saved(path.display().to_string()));
                self.refresh_title();
            }
            Err(err) => {
                self.status = Some(Status::SaveAsFailed {
                    path: path.display().to_string(),
                    error: err.to_string(),
                });
            }
        }
    }

    /// Submit the current prompt.
    fn submit_prompt(&mut self) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let value = prompt.input.text().to_string();
        match prompt.kind {
            PromptKind::Open => {
                let path = expand_path(&value, &self.default_directory());
                if let Err(err) = self.open_file(&path) {
                    eprintln!("open failed: {err}");
                }
            }
            PromptKind::SaveAs => {
                let path = expand_path(&value, &self.default_directory());
                self.save_as(&path);
            }
            PromptKind::Find => {
                self.document.set_find_query(&value);
                if self.document.find_matches().is_empty() {
                    self.status = Some(Status::NoMatches(value));
                } else {
                    self.document.find_next(true);
                    self.status = Some(Status::MatchCount(self.document.find_matches().len()));
                    self.ensure_caret_visible();
                }
            }
        }
        self.needs_redraw = true;
    }

    fn edit_key(
        &mut self,
        keysym: smithay_client_toolkit::seat::keyboard::Keysym,
        shift: bool,
    ) -> bool {
        let ctrl = self.modifiers.ctrl;
        let page = self.visible_rows().saturating_sub(1).max(1);
        if ctrl {
            match keysym {
                smithay_client_toolkit::seat::keyboard::Keysym::a => {
                    self.document.select_all();
                    return true;
                }
                smithay_client_toolkit::seat::keyboard::Keysym::z => {
                    if shift {
                        self.document.redo();
                    } else {
                        self.document.undo();
                    }
                    self.document.refresh_find();
                    return true;
                }
                smithay_client_toolkit::seat::keyboard::Keysym::y => {
                    self.document.redo();
                    self.document.refresh_find();
                    return true;
                }
                _ => return false,
            }
        }
        let movement = match keysym {
            smithay_client_toolkit::seat::keyboard::Keysym::Left => CaretMove::Left,
            smithay_client_toolkit::seat::keyboard::Keysym::Right => CaretMove::Right,
            smithay_client_toolkit::seat::keyboard::Keysym::Up => CaretMove::Up,
            smithay_client_toolkit::seat::keyboard::Keysym::Down => CaretMove::Down,
            smithay_client_toolkit::seat::keyboard::Keysym::Home => CaretMove::LineStart,
            smithay_client_toolkit::seat::keyboard::Keysym::End => CaretMove::LineEnd,
            smithay_client_toolkit::seat::keyboard::Keysym::Page_Up => CaretMove::PageUp(page),
            smithay_client_toolkit::seat::keyboard::Keysym::Page_Down => CaretMove::PageDown(page),
            _ => {
                return match keysym {
                    smithay_client_toolkit::seat::keyboard::Keysym::BackSpace => {
                        self.document.backspace();
                        self.document.refresh_find();
                        true
                    }
                    smithay_client_toolkit::seat::keyboard::Keysym::Delete => {
                        self.document.delete_forward();
                        self.document.refresh_find();
                        true
                    }
                    _ => false,
                };
            }
        };
        self.document.move_caret(movement, shift);
        true
    }

    /// Draw the design's `.ed-rail`: a headed tree of the current
    /// directory, with the open document highlighted.
    fn draw_rail(&mut self, canvas: &mut RasterSurface, height: i32) {
        self.feedback.sample(self.palette.tokens.reduce_motion);
        let palette = self.palette;
        let toolbar = self.chrome_px(TOOLBAR);
        let head = self.chrome_px(RAIL_HEAD);
        let row_height = self.chrome_px(RAIL_ROW);
        let rail = Rect {
            x: 0,
            y: toolbar,
            width: RAIL,
            height: height - toolbar,
        };
        canvas.fill_rect(rail.x, rail.y, rail.width, rail.height, palette.gutter);
        canvas.fill_rect(
            rail.x + rail.width - 1,
            rail.y,
            1,
            rail.height,
            palette.card,
        );

        // The heading is `.ed-rail-head`: text left, the design's `more` icon
        // right. The root name used to sit in that right slot at 8 px, below
        // the localization minimum, so it is gone rather than shrunk further.
        canvas.fill_rect(rail.x, rail.y, rail.width, head, palette.gutter);
        canvas.fill_rect(rail.x, rail.y + head, rail.width, 1, palette.card);
        let heading_style = self
            .chrome_style(8.5, 12.0, "Inter")
            .weight(WEIGHT_TITLE)
            .tracking(0.12);
        self.text.draw_styled(
            canvas,
            &rail_heading(),
            rail.x + 15,
            rail.y + 9,
            (rail.width - 30) as f32,
            heading_style,
            palette.gutter_text,
        );
        // `.sic[data-icon=more]`: three solid 2 px dots, right-aligned with
        // the heading's 15 px inset. Square pixels keep the text-3 weight; a
        // rounded 2 px block anti-aliases down to roughly a third of it and
        // disappears against the rail.
        for dot in 0..3 {
            canvas.fill_rect(
                rail.x + rail.width - 25 + dot * 4,
                rail.y + 13,
                2,
                2,
                palette.gutter_text,
            );
        }

        let rows = rail_rows(&self.rail_root, &self.rail_expanded);
        self.rail_hits.clear();
        let capacity = ((rail.height - head - 4) / row_height).max(0) as usize;
        let current = self.document.path().map(Path::to_path_buf);
        self.rail_scroll = self.rail_scroll.min(rows.len().saturating_sub(capacity));
        for (index, row) in rows
            .iter()
            .skip(self.rail_scroll)
            .take(capacity)
            .enumerate()
        {
            let y = rail.y + head + 4 + index as i32 * row_height;
            let rect = Rect {
                x: rail.x + 6,
                y,
                width: rail.width - 12,
                height: row_height,
            };
            let is_current = !row.is_dir && current.as_deref() == Some(row.path.as_path());
            let is_hovered = self.hovered_rail.as_deref() == Some(row.path.as_path());
            // `.ed-item:hover` paints `--card`; `.ed-item.on` paints the 14 %
            // `--accent-soft`. Hover follows the delivery's later rule, so it
            // wins when the pointer is over the current row.
            let amount = self.feedback.hover_amount(rect.into(), is_hovered);
            if is_current {
                canvas.fill_rounded_rect(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                    6.0,
                    palette.accent_soft,
                );
            }
            if amount > 0. {
                canvas.fill_rounded_rect(
                    rect.x as f32,
                    rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                    6.0,
                    aurora_ui::fade_color(palette.card, amount),
                );
            }
            let inset = 4 + row.depth * 14;
            if row.is_dir {
                // An amber folder block and a chevron that turns when open.
                canvas.fill_rounded_rect(
                    (rect.x + inset) as f32,
                    (rect.y + 9) as f32,
                    10.0,
                    8.0,
                    2.0,
                    palette.find_current,
                );
                canvas.fill_rounded_rect(
                    (rect.x + inset) as f32,
                    (rect.y + 8) as f32,
                    5.0,
                    3.0,
                    1.0,
                    palette.find_current,
                );
            } else {
                canvas.fill_rounded_rect(
                    (rect.x + inset) as f32,
                    (rect.y + 8) as f32,
                    8.0,
                    10.0,
                    2.0,
                    palette.gutter_text,
                );
            }
            let row_style = self.chrome_style(10.0, 14.0, "Inter").weight(WEIGHT_BODY);
            let row_width = (rect.width - inset - 22) as f32;
            // `.ed-item` is nowrap: a long translated folder name ellipsizes
            // instead of wrapping into the next row's 27 px band.
            let label = self.fit_line(&row.name, row_style, row_width);
            self.text.draw_styled(
                canvas,
                &label,
                rect.x + inset + 16,
                rect.y + 7,
                row_width,
                row_style,
                if is_current {
                    palette.accent
                } else {
                    // `.ed-item { color: var(--text-2) }`, not the body text
                    // token; the file and folder rows are secondary chrome.
                    palette.secondary
                },
            );
            self.rail_hits.push((rect, row.clone()));
        }

        // An empty root says so rather than showing a blank panel.
        if rows.is_empty() {
            self.text.draw(
                canvas,
                &editor::t(editor::Key::EmptyFolder),
                rail.x + 15,
                rail.y + head + 12,
                (rail.width - 30) as f32,
                9.0,
                13.0,
                "Inter",
                TextWeight::NORMAL,
                palette.gutter_text,
            );
        }
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        aurora_common::profile_scope!("editor.draw");
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let toolbar = self.chrome_px(TOOLBAR);
        let tab_height = self.chrome_px(TAB_HEIGHT);
        let gutter = self.chrome_px(GUTTER);
        let status_height = self.chrome_px(STATUS);
        let font_size = self.font_size();
        let row_height = self.line_height();
        let line_height = if self.text_size == TextSize::Normal {
            LINE_HEIGHT
        } else {
            row_height as f32
        };
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "editor-layout width={width} height={height} text_size={} rows={} row_height={row_height} toolbar={toolbar} gutter={gutter} status={status_height} find={} font_size={font_size}",
                u16::from(self.text_size),
                self.visible_rows(),
                self.prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.kind == PromptKind::Find)
            );
            let canvas_x = RAIL + gutter;
            let canvas_w = (width - canvas_x).max(1);
            let canvas_h = (height - toolbar - status_height).max(1);
            eprintln!(
                "layout name=editor.canvas x={canvas_x} y={toolbar} w={canvas_w} h={canvas_h}"
            );
        }

        let palette = self.palette;
        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, palette.background);
        self.ensure_caret_visible();

        // The tab strip is the design's `.ed-tabs`: visible menu Open/New buttons,
        // active & inactive tabs, and a pinned `+` button on the far right that stays
        // clickable even when tabs overflow (UF2).
        canvas.fill_rect(0, 0, width, toolbar, palette.toolbar);
        canvas.fill_rect(0, toolbar - 1, width, 1, palette.card);
        let tab_style = self.chrome_style(10.0, 15.0, "Inter").weight(WEIGHT_BODY);
        let btn_style = self.chrome_style(10.0, 14.0, "Inter").weight(WEIGHT_BODY);
        let close_style = self.chrome_style(10.0, 13.0, "Inter").weight(WEIGHT_BODY);
        let close_width = self.text.measure_styled("×", close_style).ceil() as i32;

        let open_label = editor::t(editor::Key::MenuOpen);
        let new_label = editor::t(editor::Key::MenuNew);
        let open_w = self.text.measure_styled(&open_label, btn_style).ceil() as i32 + 16;
        let new_w = self.text.measure_styled(&new_label, btn_style).ceil() as i32 + 16;

        let state = if self.document.modified() {
            editor::t(editor::Key::Unsaved)
        } else {
            editor::t(editor::Key::Saved)
        };
        let state_colour = if self.document.modified() {
            palette.find_current
        } else {
            palette.gutter_text
        };
        let state_style = self.chrome_style(8.5, 13.0, "Inter").weight(WEIGHT_BODY);
        let state_width = self.text.measure_styled(&state, state_style).ceil() as i32;

        let tab_labels: Vec<String> = (0..self.tabs.len()).map(|i| self.tab_label(i)).collect();
        let tab_widths: Vec<i32> = tab_labels
            .iter()
            .map(|lbl| {
                let tw = self.text.measure_styled(lbl, tab_style).ceil().min(180.0) as i32;
                (TAB_PADDING + TAB_ICON + TAB_GAP + tw + TAB_GAP + 2 + close_width + TAB_PADDING)
                    .clamp(84, 240)
            })
            .collect();
        let bar = compute_toolbar_layout(
            width,
            toolbar,
            tab_height,
            open_w,
            new_w,
            state_width,
            &tab_widths,
            self.active_tab,
        );

        // Visible menu buttons: "Open" and "New".
        for (rect, label, dump_name) in [
            (bar.open_btn, open_label.as_str(), "editor.menu.open"),
            (bar.new_btn, new_label.as_str(), "editor.menu.new"),
        ] {
            canvas.fill_rounded_rect(
                rect.x as f32,
                rect.y as f32,
                rect.width as f32,
                rect.height as f32,
                6.0,
                palette.card,
            );
            let tw = self.text.measure_styled(label, btn_style).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                label,
                rect.x + ((rect.width - tw) / 2).max(4),
                rect.y + (rect.height - self.chrome_px(14)) / 2,
                (rect.width - 6).max(16) as f32,
                btn_style,
                palette.text,
            );
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!(
                    "layout name={dump_name} x={} y={} w={} h={}",
                    rect.x, rect.y, rect.width, rect.height
                );
            }
        }
        // Subtle separator between menu actions and tab strip.
        canvas.fill_rect(
            bar.new_btn.x + bar.new_btn.width + 6,
            bar.new_btn.y + 5,
            1,
            (bar.new_btn.height - 10).max(8),
            palette.card,
        );

        // Tabs.
        self.tab_hits.clear();
        self.tab_close = None;
        for (idx, tab_rect) in &bar.visible_tabs {
            let active = *idx == self.active_tab;
            let bg = if active {
                palette.background
            } else {
                palette.card
            };
            canvas.fill_rounded_rect(
                tab_rect.x as f32,
                tab_rect.y as f32,
                tab_rect.width as f32,
                12.0,
                6.0,
                bg,
            );
            canvas.fill_rect(
                tab_rect.x,
                tab_rect.y + 6,
                tab_rect.width,
                (tab_rect.height - 6).max(0),
                bg,
            );
            let icon_x = tab_rect.x + TAB_PADDING;
            let icon_y = tab_rect.y + (tab_rect.height - TAB_ICON) / 2;
            canvas.fill_rounded_rect(
                icon_x as f32,
                icon_y as f32,
                TAB_ICON as f32,
                TAB_ICON as f32,
                4.0,
                EDITOR_ICON_BG,
            );
            canvas.fill_rounded_rect(
                (icon_x + 4) as f32,
                (icon_y + 3) as f32,
                6.0,
                8.0,
                1.5,
                EDITOR_ICON_GLYPH,
            );
            for line in 0..3 {
                canvas.fill_rect(icon_x + 5, icon_y + 5 + line * 2, 4, 1, EDITOR_ICON_BG);
            }
            let close_x = (tab_rect.x + tab_rect.width - TAB_PADDING - close_width)
                .max(icon_x + TAB_ICON + 6);
            let text_x = icon_x + TAB_ICON + TAB_GAP;
            let text_room = (close_x - text_x - TAB_GAP).max(16) as f32;
            let fitted = self.fit_line(&tab_labels[*idx], tab_style, text_room);
            self.text.draw_styled(
                &mut canvas,
                &fitted,
                text_x,
                tab_rect.y + (tab_rect.height - self.chrome_px(15)) / 2,
                text_room,
                tab_style,
                if active {
                    palette.text
                } else {
                    palette.secondary
                },
            );
            self.text.draw_styled(
                &mut canvas,
                "×",
                close_x,
                tab_rect.y + (tab_rect.height - self.chrome_px(13)) / 2,
                (close_width + 4) as f32,
                close_style,
                palette.muted,
            );
            if active {
                canvas.fill_rect(
                    tab_rect.x,
                    tab_rect.y + tab_rect.height - 2,
                    tab_rect.width,
                    2,
                    palette.accent,
                );
            }
            let close_rect = Rect {
                x: close_x - 2,
                y: tab_rect.y,
                width: close_width + 4,
                height: tab_rect.height,
            };
            if active {
                self.tab_close = Some(close_rect);
            }
            self.tab_hits.push(TabHit {
                index: *idx,
                bounds: *tab_rect,
                close: close_rect,
            });
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!(
                    "layout name=editor.tab.{idx} x={} y={} w={} h={}",
                    tab_rect.x, tab_rect.y, tab_rect.width, tab_rect.height
                );
            }
        }

        // Pinned `+` button on the far right of the tab bar (always clickable even
        // when tabs overflow).
        canvas.fill_rounded_rect(
            bar.add_btn.x as f32,
            bar.add_btn.y as f32,
            bar.add_btn.width as f32,
            bar.add_btn.height as f32,
            6.0,
            palette.card,
        );
        let plus_style = self.chrome_style(13.0, 15.0, "Inter").weight(WEIGHT_BODY);
        let plus_w = self.text.measure_styled("+", plus_style).ceil() as i32;
        self.text.draw_styled(
            &mut canvas,
            "+",
            bar.add_btn.x + ((bar.add_btn.width - plus_w) / 2).max(2),
            bar.add_btn.y + (bar.add_btn.height - self.chrome_px(15)) / 2,
            (bar.add_btn.width - 2).max(10) as f32,
            plus_style,
            palette.text,
        );
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "layout name=editor.tab.add x={} y={} w={} h={}",
                bar.add_btn.x, bar.add_btn.y, bar.add_btn.width, bar.add_btn.height
            );
        }
        self.menu_open_btn = Some(bar.open_btn);
        self.menu_new_btn = Some(bar.new_btn);
        self.add_tab_btn = Some(bar.add_btn);

        self.text.draw_styled(
            &mut canvas,
            &state,
            bar.state_x,
            10,
            (state_width + 4) as f32,
            state_style,
            state_colour,
        );

        // The rail takes the design's 178 px from the toolbar down to the
        // status bar; the editor pane starts to its right.
        let pane_x = RAIL;
        self.draw_rail(&mut canvas, height);

        // Text area.
        let text_top = toolbar + PADDING;
        let rows = self.visible_rows();
        let line_count = self.document.line_count();
        let selection = self.document.selection();
        let matches: Vec<aurora_text::Match> = self.document.find_matches().to_vec();
        let current_match = self
            .document
            .find_current()
            .and_then(|index| matches.get(index).cloned());

        // Gutter. It sits at the left edge of the pane, not of the window.
        canvas.fill_rect(
            pane_x,
            toolbar,
            gutter,
            height - toolbar - status_height,
            palette.gutter,
        );
        for row in 0..rows {
            let line_index = self.scroll_line + row;
            if line_index >= line_count {
                break;
            }
            let label = format!("{}", line_index + 1);
            let style = TextStyle::new(11.5 * self.text_size.factor(), line_height, FONT_FAMILY);
            let label_width = self.text.measure_styled(&label, style).ceil() as i32;
            let x = pane_x + gutter - 12 - label_width;
            self.text.draw_styled(
                &mut canvas,
                &label,
                x,
                text_top + (row as i32) * row_height + 1,
                48.0,
                style.tabular(true),
                palette.gutter_text,
            );
        }

        for row in 0..rows {
            let line_index = self.scroll_line + row;
            if line_index >= line_count {
                break;
            }
            let line = self.document.line(line_index);
            let chars: Vec<char> = line.chars().collect();
            let y = text_top + (row as i32) * row_height;
            let x = pane_x + gutter + PADDING;

            // Selection highlight for this line.
            if let Some((start, end)) = selection
                && line_index >= start.line
                && line_index <= end.line
            {
                let from = if line_index == start.line {
                    start.column
                } else {
                    0
                };
                let to = if line_index == end.line {
                    end.column
                } else {
                    chars.len()
                };
                let from = from.saturating_sub(self.scroll_column);
                let to = to.saturating_sub(self.scroll_column);
                if to > from {
                    canvas.fill_rect(
                        x + (from as f32 * self.cell_width) as i32,
                        y,
                        ((to - from) as f32 * self.cell_width) as i32,
                        row_height,
                        palette.accent_soft,
                    );
                }
            }
            // Find highlights.
            for found in matches.iter().filter(|found| found.line == line_index) {
                let is_current = current_match.as_ref() == Some(found);
                let from = found.start.saturating_sub(self.scroll_column);
                let to = found.end.saturating_sub(self.scroll_column);
                if to > from {
                    canvas.fill_rect(
                        x + (from as f32 * self.cell_width) as i32,
                        y,
                        ((to - from) as f32 * self.cell_width) as i32,
                        row_height,
                        if is_current {
                            palette.find_current
                        } else {
                            palette.find_other
                        },
                    );
                }
            }

            // Visible slice of the line.
            if self.scroll_column < chars.len() {
                let visible: String = chars
                    .iter()
                    .skip(self.scroll_column)
                    .take(self.visible_columns())
                    .collect();
                self.text.draw_row(
                    &mut canvas,
                    &[RowSpan {
                        text: &visible,
                        color: palette.text,
                        weight: TextWeight::NORMAL,
                    }],
                    x,
                    y,
                    font_size,
                    line_height,
                    FONT_FAMILY,
                );
            }
        }

        // Caret.
        if self.prompt.is_none() {
            let cursor = self.document.cursor();
            if cursor.line >= self.scroll_line && cursor.line < self.scroll_line + rows {
                let row = cursor.line - self.scroll_line;
                let x = pane_x + gutter + PADDING + self.line_caret_x(cursor.line, cursor.column);
                let y = text_top + (row as i32) * row_height;
                self.ime_cursor(x, y, row_height);
                if self.caret_visible {
                    canvas.fill_rect(x, y + 2, 2, row_height - 4, palette.caret);
                }
            }
        }

        // Status bar.
        canvas.fill_rect(
            pane_x,
            height - status_height,
            width - pane_x,
            status_height,
            palette.status,
        );
        let (line, column) = self.document.caret_line_column();
        let state = if self.document.modified() {
            editor::t(editor::Key::Unsaved)
        } else {
            editor::t(editor::Key::Saved)
        };
        let left = format!(
            "{}   {state}",
            editor::three(
                editor::Key::StatusLine,
                line,
                column,
                self.document.line_count()
            )
        );
        let status_style = self.chrome_style(8.5, 14.0, "JetBrains Mono").tabular(true);
        // `.ed-status` sits inside the pane and has 13 px horizontal padding:
        // the left text starts at RAIL + 13, not at the window's 12 px page
        // margin (which would paint it over the rail).
        let status_left = pane_x + STATUS_PADDING;
        let status_y = height - status_height + self.chrome_px(6);
        // The delivery's metadata slot: Markdown/Text, UTF-8, LF, each 15 px
        // apart. This editor always decodes UTF-8 and stores LF, so the two
        // technical tokens are facts rather than placeholders.
        let meta = [document_language(self.document.path()), "UTF-8", "LF"];
        let meta_widths = [
            self.text.measure_styled(meta[0], status_style).ceil() as i32,
            self.text.measure_styled(meta[1], status_style).ceil() as i32,
            self.text.measure_styled(meta[2], status_style).ceil() as i32,
        ];
        let meta_total = meta_widths.iter().sum::<i32>() + STATUS_GAP * (meta.len() as i32 - 1);

        // The position string is not an ellipsizable slot: measure it whole
        // and let only the transient message yield. (The delivery's status
        // entries are fixed labels; a truncated caret position is not useful.)
        let left_width = self.text.measure_styled(&left, status_style).ceil() as i32;
        let file_name = self
            .document
            .path()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
        let file_name = self.fit_line(&file_name, status_style, (width / 3) as f32);
        let file_width = self.text.measure_styled(&file_name, status_style).ceil() as i32;
        let layout = lay_out_status(
            width,
            status_left,
            left_width,
            meta_total,
            file_width,
            STATUS_GAP,
            STATUS_PADDING,
        );
        let message = self.status.as_ref().map(Status::text);
        let message_failed = self.status.as_ref().is_some_and(Status::is_error);
        let mut message_line: Option<(String, i32)> = None;
        if layout.meta_visible
            && layout.message_room >= 40
            && let Some(message) = message
        {
            let message = self.fit_line(&message, status_style, layout.message_room as f32);
            message_line = Some((message, layout.message_x));
        }
        self.text.draw_styled(
            &mut canvas,
            &left,
            layout.left,
            status_y,
            (layout.left_width + 4) as f32,
            status_style,
            palette.gutter_text,
        );
        if layout.meta_visible {
            let mut meta_draw_x = layout.meta_x;
            for (entry, entry_width) in meta.iter().zip(meta_widths) {
                self.text.draw_styled(
                    &mut canvas,
                    entry,
                    meta_draw_x,
                    status_y,
                    (entry_width + 4) as f32,
                    status_style,
                    palette.gutter_text,
                );
                meta_draw_x += entry_width + STATUS_GAP;
            }
        }
        // Failures are the one status colour that is not text-3: an unreadable
        // file or a failed save in the success mint would read as good news.
        if let Some((message, message_x)) = message_line {
            let message_colour = if message_failed {
                palette.danger
            } else {
                palette.gutter_text
            };
            let message_width = self.text.measure_styled(&message, status_style).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                &message,
                message_x,
                status_y,
                (message_width + 4) as f32,
                status_style,
                message_colour,
            );
        }
        if layout.file_visible {
            self.text.draw_styled(
                &mut canvas,
                &file_name,
                layout.file_x,
                status_y,
                (file_width + 4) as f32,
                status_style,
                palette.gutter_text,
            );
        }

        // A drag hovering the window: a two-pixel accent frame inside the
        // editor pane. The delivery has no screen for a cross-application
        // drag, so this reuses `--accent` rather than introducing a token or
        // a measurement.
        if self.drop_active {
            let frame_x = pane_x + 1;
            let frame_y = toolbar + 1;
            let frame_w = width - pane_x - 2;
            let frame_h = height - toolbar - status_height - 2;
            canvas.stroke_rect(frame_x, frame_y, frame_w, frame_h, palette.accent);
            canvas.stroke_rect(
                frame_x + 1,
                frame_y + 1,
                frame_w - 2,
                frame_h - 2,
                palette.accent,
            );
        }

        // Find bar sits above the status bar.
        if let Some(prompt) = self.prompt.as_ref()
            && prompt.kind == PromptKind::Find
        {
            let y = height - status_height - self.chrome_px(FIND_HEIGHT);
            let from = if self.text_size == TextSize::Normal {
                0
            } else {
                pane_x
            };
            canvas.fill_rect(
                from,
                y,
                width - from,
                self.chrome_px(FIND_HEIGHT),
                palette.toolbar,
            );
            let count = self.document.find_matches().len();
            let label = if count == 0 {
                if self.document.find_query().is_empty() {
                    editor::t(editor::Key::Find).to_string()
                } else {
                    editor::t(editor::Key::NoMatchesShort).to_string()
                }
            } else {
                let current = self
                    .document
                    .find_current()
                    .map(|index| index + 1)
                    .unwrap_or(0);
                format!("{current}/{count}")
            };
            return self.draw_prompt(canvas, width, y, &label);
        }

        // Path prompt (open / save as) is a centred card over everything.
        if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind != PromptKind::Find)
        {
            self.draw_path_prompt(&mut canvas, width, height);
        }

        self.commit(canvas, width, height)
    }

    /// The find bar's input field plus its label.
    fn draw_prompt(
        &mut self,
        mut canvas: RasterSurface,
        width: i32,
        y: i32,
        label: &str,
    ) -> Result<()> {
        let height = self.height.max(1) as i32;
        let palette = self.palette;
        if self.text_size != TextSize::Normal {
            let field_height = self.chrome_px(26);
            let find_height = self.chrome_px(FIND_HEIGHT);
            let field_y = y + (find_height - field_height) / 2;
            let field_x = RAIL + PADDING;
            let label_style = self.chrome_style(10.0, 14.0, "Inter");
            let label_width = (self.text.measure_styled(label, label_style).ceil() as i32 + 2)
                .min((width - field_x).max(1) / 3);
            let label_x = width - PADDING - label_width;
            let field = aurora_text::InputRect::new(
                field_x,
                field_y,
                (label_x - 12 - field_x).max(1),
                field_height,
            );
            let mut style = input_style(palette.accent, palette.text, palette.secondary);
            style.font_size = 11.0 * self.text_size.factor();
            style.line_height = 16.0 * self.text_size.factor();
            style.radius = 7.0;
            style.padding = 8.0;
            let Some(prompt) = &mut self.prompt else {
                return Ok(());
            };
            let caret = draw_text_input(
                &mut canvas,
                &mut self.text,
                &mut prompt.input,
                field,
                &style,
                true,
                &editor::t(editor::Key::SearchPlaceholder),
            );
            for pad in [3, 4] {
                canvas.stroke_rounded_rect(
                    (field.x - pad) as f32,
                    (field.y - pad) as f32,
                    (field.width + 2 * pad) as f32,
                    (field.height + 2 * pad) as f32,
                    (6 + pad) as f32,
                    palette.accent,
                );
            }
            self.text.draw_styled(
                &mut canvas,
                label,
                label_x,
                y + (find_height - label_style.line_height.ceil() as i32) / 2,
                label_width.max(1) as f32,
                label_style,
                palette.secondary,
            );
            self.ime_cursor(caret, field_y, field_height);
            return self.commit(canvas, width, height);
        }
        let label_x = PADDING;
        // The label's container follows the translation ("Aucune
        // correspondance" is three times "查找") instead of clipping it or
        // wrapping the 40 px find bar; the input keeps the remaining width.
        let label_style = TextStyle::new(9.5, 14.0, "Inter").weight(WEIGHT_BODY);
        let label_width = self.text.measure_styled(label, label_style).ceil() as i32;
        self.text.draw_styled(
            &mut canvas,
            label,
            label_x,
            y + 12,
            (label_width + 4) as f32,
            label_style,
            palette.secondary,
        );
        let style = input_style(palette.accent, palette.text, palette.secondary);
        let field_x = (label_x + label_width + 12).max(96);
        let field_width = (width - field_x - PADDING).max(40);
        let Some(prompt) = self.prompt.as_mut() else {
            return Ok(());
        };
        let caret = draw_text_input(
            &mut canvas,
            &mut self.text,
            &mut prompt.input,
            aurora_text::InputRect::new(field_x, y + 6, field_width, 28),
            &style,
            true,
            &editor::t(editor::Key::SearchPlaceholder),
        );
        self.ime_cursor(caret, y + 6, 28);
        self.commit(canvas, width, height)
    }

    fn draw_path_prompt(&mut self, canvas: &mut RasterSurface, width: i32, height: i32) {
        // prototype.html .app-size-card uses scaled field and text metrics.
        let palette = self.palette;
        let large = self.text_size != TextSize::Normal;
        let scale = self.text_size.factor();
        let field_offset = if large {
            16 + self.chrome_px(18) + 12
        } else {
            52
        };
        let field_height = self.chrome_px(34);
        let hint_offset = if large {
            field_offset + field_height + 12
        } else {
            100
        };
        let hint_style = self.chrome_style(9.5, 13.0, "Inter").weight(WEIGHT_BODY);
        let title_style = self.chrome_style(13.0, 18.0, "Inter").weight(WEIGHT_TITLE);
        let toolbar = self.chrome_px(TOOLBAR);
        canvas.fill_rect(
            0,
            toolbar,
            width,
            height - toolbar,
            TextColor::rgba(0, 0, 0, 140),
        );
        let card_width = (width - 120).clamp(320, if large { 520 } else { 620 });
        let card_height = if large {
            hint_offset + self.chrome_px(14) + 16
        } else {
            150
        };
        let x = (width - card_width) / 2;
        let y = (height - card_height) / 2;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            card_width as f32,
            card_height as f32,
            14.0,
            palette.card,
        );
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let title = editor::t(match prompt.kind {
            PromptKind::Open => editor::Key::OpenFile,
            PromptKind::SaveAs => editor::Key::SaveAs,
            PromptKind::Find => editor::Key::Find,
        });
        self.text.draw_styled(
            canvas,
            &title,
            x + 20,
            y + 18,
            (card_width - 40) as f32,
            title_style,
            palette.text,
        );
        let mut style = input_style(palette.accent, palette.text, palette.secondary);
        style.font_size *= scale;
        style.line_height *= scale;
        let field =
            aurora_text::InputRect::new(x + 20, y + field_offset, card_width - 40, field_height);
        let caret = draw_text_input(
            canvas,
            &mut self.text,
            &mut prompt.input,
            field,
            &style,
            true,
            &editor::t(editor::Key::PathPlaceholder),
        );
        self.ime_cursor(caret, field.y, field.height);
        if large {
            for margin in [3, 4] {
                canvas.stroke_rounded_rect(
                    (field.x - margin) as f32,
                    (field.y - margin) as f32,
                    (field.width + 2 * margin) as f32,
                    (field.height + 2 * margin) as f32,
                    (9 + margin) as f32,
                    palette.accent,
                );
            }
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!("editor-path-prompt field_height={field_height}");
            }
        }
        let hint = editor::t(editor::Key::ConfirmHint);
        self.text.draw_styled(
            canvas,
            &hint,
            x + 20,
            y + hint_offset,
            (card_width - 40) as f32,
            hint_style,
            palette.secondary,
        );
    }

    fn commit(&mut self, mut canvas: RasterSurface, width: i32, height: i32) -> Result<()> {
        let interactive = self.prompt.is_none();
        let controls = self
            .menu_open_btn
            .into_iter()
            .chain(self.menu_new_btn)
            .chain(self.add_tab_btn)
            .map(|r| aurora_ui::Region::from(r).rounded(6.))
            .chain(
                self.tab_hits
                    .iter()
                    .map(|t| aurora_ui::Region::from(t.close).rounded(4.)),
            )
            .chain(
                self.rail_hits
                    .iter()
                    .map(|(r, _)| aurora_ui::Region::from(*r).background()),
            )
            .filter(|_| interactive);
        self.feedback
            .paint(&mut canvas, &self.palette.tokens, controls);

        let mut ids = aurora_ui::scene::IdGen::new(2);
        let mut overlays = Vec::new();
        let toolbar = self.chrome_px(TOOLBAR);
        let status_h = self.chrome_px(STATUS);
        let gutter = self.chrome_px(GUTTER);
        overlays.push(
            aurora_scene::Node::new(
                ids.next_id(),
                aurora_scene::Rect::xywh(
                    RAIL + gutter,
                    toolbar,
                    (width - RAIL - gutter).max(1),
                    (height - toolbar - status_h).max(1),
                ),
            )
            .with_name("editor.canvas")
            .with_interactive(true)
            .with_cursor(aurora_scene::CursorHint::Text),
        );
        for (rect, name, role, label) in [
            (
                self.menu_open_btn,
                "editor.menu.open",
                "button",
                editor::t(editor::Key::MenuOpen),
            ),
            (
                self.menu_new_btn,
                "editor.menu.new",
                "button",
                editor::t(editor::Key::MenuNew),
            ),
            (
                self.add_tab_btn,
                "editor.tab.add",
                "button",
                "+".to_string(),
            ),
        ] {
            if let Some(r) = rect {
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    eprintln!(
                        "layout name={name} x={} y={} w={} h={}",
                        r.x, r.y, r.width, r.height
                    );
                }
                overlays.push(
                    aurora_scene::Node::new(
                        ids.next_id(),
                        aurora_scene::Rect::xywh(r.x, r.y, r.width, r.height),
                    )
                    .with_name(name)
                    .with_interactive(interactive)
                    .with_cursor(aurora_scene::CursorHint::Pointer)
                    .with_semantics(aurora_scene::Semantics::new(role, label)),
                );
            }
        }
        for hit in &self.tab_hits {
            overlays.push(
                aurora_scene::Node::new(
                    ids.next_id(),
                    aurora_scene::Rect::xywh(
                        hit.bounds.x,
                        hit.bounds.y,
                        hit.bounds.width,
                        hit.bounds.height,
                    ),
                )
                .with_name(format!("editor.tab.{}", hit.index))
                .with_interactive(interactive)
                .with_cursor(aurora_scene::CursorHint::Pointer)
                .with_semantics(aurora_scene::Semantics::new(
                    "tab",
                    self.tab_label(hit.index),
                )),
            );
        }
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            let caret = self.document.cursor();
            eprintln!(
                "editor-state tabs={} active={} caret={}:{} modified={} lines={} chars={} picker_open={}",
                self.tabs.len(),
                self.active_tab,
                caret.line,
                caret.column,
                self.document.modified(),
                self.document.line_count(),
                self.document.text().chars().count(),
                self.picker_rx.is_some()
            );
        }
        self.scene.present_canvas_with_overlay(
            self.window.wl_surface(),
            &canvas,
            &self.palette.tokens,
            Some(&self.text),
            width,
            height,
            overlays,
        )?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Palette {
    tokens: Theme,
    background: TextColor,
    toolbar: TextColor,
    status: TextColor,
    gutter: TextColor,
    gutter_text: TextColor,
    card: TextColor,
    text: TextColor,
    secondary: TextColor,
    accent: TextColor,
    /// The design's 14 % `--accent-soft`: rail current row and code selection.
    accent_soft: TextColor,
    find_current: TextColor,
    find_other: TextColor,
    caret: TextColor,
    /// Failure status text (`theme.danger`); success stays on text-3.
    danger: TextColor,
    /// text-3 at 50 %, for the tab's close × (`.ed-tab .x { opacity:.5 }`).
    muted: TextColor,
}

impl Palette {
    /// The editor's palette, from the shared tokens.
    ///
    /// `dark()` used to hardcode a fourth private palette; a light theme
    /// therefore opened a black editor with white text on a white titlebar.
    /// Every colour now comes from `Theme`, and the two highlight colours are
    /// derived from the accent and warning tokens so all four accents keep a
    /// readable selection.
    fn from_settings(settings: &Settings) -> Self {
        let theme = Theme::from(settings);
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let [cr, cg, cb, _] = theme.card();
        let accent = colour(theme.accent);
        Self {
            tokens: theme,
            background: colour(theme.surface),
            // The toolbar and the gutter are the design's `--titlebar` and
            // `--surface-2`, so the editor's chrome matches a window's.
            toolbar: colour(theme.titlebar),
            status: colour(theme.titlebar),
            gutter: colour(theme.surface_2),
            gutter_text: colour(theme.text_3),
            card: TextColor::rgb(cr, cg, cb),
            text: colour(theme.text),
            secondary: colour(theme.text_2),
            accent,
            // Both `.ed-item.on` and `.ed-code .sel` use `--accent-soft`
            // (14 %), not half-opacity accent.
            accent_soft: colour(theme.accent_soft),
            find_current: colour(theme.warning),
            find_other: TextColor::rgba(theme.warning[0], theme.warning[1], theme.warning[2], 90),
            caret: accent,
            danger: colour(theme.danger),
            muted: TextColor::rgba(theme.text_3[0], theme.text_3[1], theme.text_3[2], 128),
        }
    }
}

fn input_style(
    accent: TextColor,
    text: TextColor,
    secondary: TextColor,
) -> aurora_text::InputStyle<'static> {
    aurora_text::InputStyle {
        font_size: 13.0,
        line_height: 18.0,
        family: "Inter",
        text,
        placeholder: secondary,
        background: TextColor::rgba(255, 255, 255, 14),
        border: TextColor::rgba(255, 255, 255, 26),
        accent,
        radius: 9.0,
        padding: 12.0,
    }
}

use aurora_ui::PixelRect as Rect;

/// One visible row in the editor's resource rail.
///
/// The rail is a two-level tree: the directory holding the open document, its
/// subdirectories, and the files directly inside it (plus the contents of any
/// expanded subdirectory). Deeper nesting is reachable by reopening the rail's
/// root — the design's `.ed-rail` is 178 px, which cannot hold a deep tree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RailRow {
    path: PathBuf,
    name: String,
    is_dir: bool,
    /// 0 for the root's own entries, 1 for an expanded folder's children.
    depth: i32,
    /// Whether this row's children are shown (always false for a file).
    expanded: bool,
}

/// List `dir` for the rail: directories first, then files, each group
/// case-insensitively sorted. Unreadable entries are skipped rather than
/// producing a row nobody can open.
fn rail_entries(dir: &Path) -> Vec<(PathBuf, String, bool)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(PathBuf, String, bool)> = read
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // Dotfiles are the user's business, not the editor's, and the
            // design's rail shows a curated project tree rather than a raw
            // directory listing.
            if name.starts_with('.') {
                return None;
            }
            let is_dir = entry.file_type().ok()?.is_dir();
            Some((path, name, is_dir))
        })
        .collect();
    entries.sort_by(|a, b| {
        // Directories first, then by name, case-insensitively.
        b.2.cmp(&a.2)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    entries
}

/// The rail heading as painted: `.ed-rail-head { text-transform:uppercase }`.
///
/// CSS applies the transform to the translated label, so the draw site does
/// the same. CJK labels have no case and come back unchanged.
fn rail_heading() -> String {
    editor::t(editor::Key::Explorer).to_uppercase()
}

/// The status bar's language slot.
///
/// The delivery shows `Markdown` for a Markdown document; this editor opens
/// plain text, so every other extension (and an untitled buffer) is `Text`.
fn document_language(path: Option<&Path>) -> &'static str {
    let Some(extension) = path
        .and_then(Path::extension)
        .and_then(|extension| extension.to_str())
    else {
        return "Text";
    };
    if extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown") {
        "Markdown"
    } else {
        "Text"
    }
}

/// The rail row under a pointer position, if the pointer is inside the rail.
///
/// Separate from `App` so the hover hit-test can be unit tested without a
/// Wayland connection; the rectangles come from the last painted frame.
fn rail_hover_at(hits: &[(Rect, RailRow)], x: f64, y: f64) -> Option<PathBuf> {
    if x >= f64::from(RAIL) {
        return None;
    }
    hits.iter()
        .find(|(rect, _)| rect.contains(x, y))
        .map(|(_, row)| row.path.clone())
}

/// Build the rail's visible rows for `root` with `expanded` open.
fn rail_rows(root: &Path, expanded: &[PathBuf]) -> Vec<RailRow> {
    let mut rows = Vec::new();
    for (path, name, is_dir) in rail_entries(root) {
        let open = is_dir && expanded.contains(&path);
        rows.push(RailRow {
            path: path.clone(),
            name,
            is_dir,
            depth: 0,
            expanded: open,
        });
        if open {
            for (child, child_name, child_dir) in rail_entries(&path) {
                rows.push(RailRow {
                    path: child,
                    name: child_name,
                    is_dir: child_dir,
                    depth: 1,
                    expanded: false,
                });
            }
        }
    }
    rows
}

/// Expand `~` and resolve a relative path against `base`.
fn expand_path(value: &str, base: &Path) -> PathBuf {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix("~/")
        && let Some(home) = env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        // Closing with unsaved changes keeps the window open: there is no
        // modal dialog yet, and silently dropping the buffer would lose work.
        self.try_close();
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
        }
        self.configured = true;
        if self.text_size != TextSize::Normal {
            self.ensure_caret_visible();
        }
        if let Err(err) = self.draw(qh) {
            eprintln!("editor draw failed: {err:?}");
        }
    }
}

delegate_noop!(App: ignore ZwpTextInputManagerV3);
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
        _: &QueueHandle<Self>,
    ) {
        if let FractionalScaleEvent::PreferredScale { scale } = event
            && state.scene.set_preferred_scale(scale)
        {
            state.needs_redraw = true;
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: TextInputEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            TextInputEvent::Enter { surface } if surface == *state.window.wl_surface() => {
                state.ime_entered = true;
                input.enable();
                input.set_content_type(ContentHint::empty(), ContentPurpose::Normal);
                input.commit();
                state.needs_redraw = true;
            }
            TextInputEvent::Leave { .. } => {
                input.disable();
                input.commit();
                state.ime_entered = false;
                state.ime_cursor = None;
                state.ime_commit.clear();
            }
            TextInputEvent::CommitString { text } if state.ime_entered => {
                state.ime_commit = text.unwrap_or_default();
            }
            TextInputEvent::Done { .. } if state.ime_entered => {
                let text = std::mem::take(&mut state.ime_commit);
                if text.is_empty() {
                    return;
                }
                if let Some(prompt) = state.prompt.as_mut() {
                    prompt.input.insert_str(&text);
                } else {
                    state.document.insert_text(&text);
                    state.document.refresh_find();
                    state.ensure_caret_visible();
                    state.refresh_title();
                }
                state.caret_visible = true;
                state.last_blink = Instant::now();
                state.needs_redraw = true;
            }
            _ => {}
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
        _: &[smithay_client_toolkit::seat::keyboard::Keysym],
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
        serial: u32,
        event: KeyEvent,
    ) {
        use smithay_client_toolkit::seat::keyboard::Keysym;
        self.caret_visible = true;
        self.last_blink = Instant::now();

        // A prompt owns the keyboard while it is up.
        if self.prompt.is_some() {
            match event.keysym {
                Keysym::Escape => {
                    self.prompt = None;
                }
                Keysym::Return | Keysym::KP_Enter => self.submit_prompt(),
                Keysym::BackSpace => {
                    if let Some(prompt) = self.prompt.as_mut() {
                        prompt.input.backspace();
                    }
                }
                Keysym::Left => {
                    if let Some(prompt) = self.prompt.as_mut() {
                        prompt
                            .input
                            .move_caret(aurora_text::Movement::Left, self.modifiers.shift);
                    }
                }
                Keysym::Right => {
                    if let Some(prompt) = self.prompt.as_mut() {
                        prompt
                            .input
                            .move_caret(aurora_text::Movement::Right, self.modifiers.shift);
                    }
                }
                Keysym::a if self.modifiers.ctrl => {
                    if let Some(prompt) = self.prompt.as_mut() {
                        prompt.input.select_all();
                    }
                }
                _ => {
                    if let Some(text) = event.utf8.as_deref()
                        && !text.is_empty()
                        && text.chars().all(|character| !character.is_control())
                        && let Some(prompt) = self.prompt.as_mut()
                    {
                        prompt.input.insert_str(text);
                    }
                }
            }
            self.needs_redraw = true;
            if let Err(err) = self.draw(qh) {
                eprintln!("editor draw failed: {err:?}");
            }
            return;
        }

        let ctrl = self.modifiers.ctrl;
        let shift = self.modifiers.shift;
        let mut handled = true;
        match event.keysym {
            Keysym::Escape => self.exit = true,
            Keysym::c | Keysym::x if ctrl => {
                self.clipboard.set_serial(serial);
                let changed = if event.keysym == Keysym::x {
                    let changed = self.document.cut(&mut self.clipboard);
                    self.document.refresh_find();
                    self.ensure_caret_visible();
                    changed
                } else {
                    self.document.copy(&mut self.clipboard)
                };
                if changed.is_some() {
                    self.clipboard.publish(qh);
                }
            }
            Keysym::v if ctrl => self.clipboard.request_paste(),
            Keysym::F3 => {
                self.document.find_next(!shift);
                self.ensure_caret_visible();
            }
            Keysym::Return | Keysym::KP_Enter => {
                self.document.newline();
                self.document.refresh_find();
            }
            Keysym::s | Keysym::S if ctrl && shift => {
                let directory = self.default_directory();
                self.open_prompt(PromptKind::SaveAs, &format!("{}/", directory.display()));
            }
            Keysym::s if ctrl => {
                self.save();
            }
            Keysym::o if ctrl => {
                let directory = self.default_directory();
                self.open_prompt(PromptKind::Open, &format!("{}/", directory.display()));
            }
            Keysym::n | Keysym::t if ctrl => {
                self.new_tab();
            }
            Keysym::w if ctrl => {
                self.close_tab(self.active_tab);
            }
            Keysym::f if ctrl => {
                let existing = self.document.find_query().to_string();
                self.open_prompt(PromptKind::Find, &existing);
            }
            Keysym::q if ctrl => {
                // Force close, discarding unsaved changes.
                self.exit = true;
            }
            _ => {
                if self.edit_key(event.keysym, shift) {
                    self.ensure_caret_visible();
                } else if let Some(text) = event.utf8.as_deref()
                    && !text.is_empty()
                    && !ctrl
                    && text.chars().all(|character| !character.is_control())
                {
                    self.document.insert_text(text);
                    self.document.refresh_find();
                    self.ensure_caret_visible();
                } else {
                    handled = false;
                }
            }
        }
        if handled {
            self.needs_redraw = true;
            self.refresh_title();
        }
        if let Err(err) = self.draw(qh) {
            eprintln!("editor draw failed: {err:?}");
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
            // Motion without a button is what drives `.ed-item:hover`; the
            // press filter below must not swallow it.
            match &event.kind {
                PointerEventKind::Enter { serial } => {
                    self.hover_rail(x, y);
                    self.cursor_shape
                        .on_enter(*serial, self.cursor_hint_at(x, y));
                    continue;
                }
                PointerEventKind::Motion { .. } => {
                    self.hover_rail(x, y);
                    self.cursor_shape.set(self.cursor_hint_at(x, y));
                    continue;
                }
                PointerEventKind::Axis { vertical, .. }
                    if x < f64::from(RAIL) && self.text_size != TextSize::Normal =>
                {
                    let delta = if vertical.discrete != 0 {
                        vertical.discrete
                    } else {
                        vertical.absolute.signum() as i32
                    };
                    self.rail_scroll = self.rail_scroll.saturating_add_signed(delta as isize);
                    self.needs_redraw = true;
                    continue;
                }
                PointerEventKind::Leave { .. } => {
                    self.hover_rail(f64::from(RAIL), 0.0);
                    self.cursor_shape.on_leave();
                    continue;
                }
                PointerEventKind::Press { button, .. }
                    if *button == 0x110 && self.prompt.is_none() => {}
                _ => continue,
            }
            if self.cell_width <= 0.0 {
                continue;
            }
            // Visible menu "Open" / "New" and pinned `+` button (UF2).
            if self.menu_open_btn.is_some_and(|rect| rect.contains(x, y)) {
                self.launch_file_picker();
                continue;
            }
            if self.menu_new_btn.is_some_and(|rect| rect.contains(x, y))
                || self.add_tab_btn.is_some_and(|rect| rect.contains(x, y))
            {
                self.new_tab();
                if let Err(err) = self.draw(qh) {
                    eprintln!("editor draw failed: {err:?}");
                }
                continue;
            }
            if let Some(hit) = self
                .tab_hits
                .iter()
                .find(|t| t.bounds.contains(x, y) || t.close.contains(x, y))
                .copied()
            {
                if hit.close.contains(x, y) {
                    self.close_tab(hit.index);
                } else {
                    self.switch_to_tab(hit.index);
                }
                self.needs_redraw = true;
                if let Err(err) = self.draw(qh) {
                    eprintln!("editor draw failed: {err:?}");
                }
                continue;
            }
            // A click in the rail belongs to the rail: opening a file or
            // toggling a folder, never moving the caret to a column the pane
            // would have computed for the same x.
            if x < f64::from(RAIL)
                && let Some((_, row)) = self
                    .rail_hits
                    .iter()
                    .find(|(rect, _)| rect.contains(x, y))
                    .cloned()
            {
                if row.is_dir {
                    if let Some(index) =
                        self.rail_expanded.iter().position(|path| *path == row.path)
                    {
                        self.rail_expanded.remove(index);
                    } else {
                        self.rail_expanded.push(row.path.clone());
                    }
                } else if let Some(directory) = row.path.parent() {
                    // Opening from the rail re-roots the rail there, so the
                    // tree follows the document the user is editing.
                    self.rail_root = directory.to_path_buf();
                }
                if !row.is_dir
                    && let Err(err) = self.open_file(&row.path)
                {
                    // `open_file` already published the catalogue message;
                    // name the rail's row here because the full path does not
                    // fit beside the rail's own tree.
                    self.status = Some(Status::OpenFailed {
                        path: row.name.clone(),
                        error: err.to_string(),
                    });
                }
                self.needs_redraw = true;
                if let Err(err) = self.draw(qh) {
                    eprintln!("editor draw failed: {err:?}");
                }
                continue;
            }
            let text_top = f64::from(self.chrome_px(TOOLBAR) + PADDING);
            let text_left = f64::from(RAIL + self.chrome_px(GUTTER) + PADDING);
            if y < text_top {
                continue;
            }
            let row = ((y - text_top) / f64::from(self.line_height())).floor() as usize;
            let column = if x < text_left {
                0
            } else {
                ((x - text_left) / self.cell_width as f64).floor() as usize
            };
            let line = self.scroll_line + row;
            let column = self.scroll_column + column;
            let line = line.min(self.document.line_count().saturating_sub(1));
            self.document
                .set_caret(Position::new(line, column), self.modifiers.shift);
            self.needs_redraw = true;
            if let Err(err) = self.draw(qh) {
                eprintln!("editor draw failed: {err:?}");
            }
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if surface == self.window.wl_surface() && self.scene.set_integer_scale(new_factor) {
            self.needs_redraw = true;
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
        self.clipboard.attach(qh, &seat);
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
            if self.text_input.is_none()
                && let Some(manager) = &self.text_input_manager
            {
                self.text_input = Some(manager.get_text_input(&seat, qh, ()));
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = &self.pointer {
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
        if capability == Capability::Keyboard
            && let Some(input) = self.text_input.take()
        {
            input.destroy();
            self.ime_entered = false;
            self.ime_cursor = None;
            self.ime_commit.clear();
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

impl DataDeviceHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _x: f64,
        _y: f64,
        surface: &wl_surface::WlSurface,
    ) {
        if surface != self.window.wl_surface() {
            return;
        }
        let Some(offer) = self
            .clipboard
            .data_device()
            .and_then(|device| device.data().drag_offer())
        else {
            return;
        };
        let accepts = offer
            .with_mime_types(|types| types.iter().any(|mime| mime.as_str() == "text/uri-list"));
        if accepts {
            offer.accept_mime_type(offer.serial, Some("text/uri-list".to_string()));
            // Copy is the non-destructive action and the only one the editor
            // can honour; the compositor resolves the source's set against
            // it.
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        } else {
            offer.accept_mime_type(offer.serial, None);
        }
        self.drop_active = accepts;
        self.needs_redraw = true;
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _x: f64,
        _y: f64,
    ) {
        // The whole window is the drop area, so motion changes nothing.
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {
        if self.drop_active {
            self.drop_active = false;
            self.needs_redraw = true;
        }
    }

    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &wl_data_device::WlDataDevice,
    ) {
        self.clipboard.on_selection(device);
    }

    fn drop_performed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
        self.drop_active = false;
        self.needs_redraw = true;
        let Some(offer) = self
            .clipboard
            .data_device()
            .and_then(|device| device.data().drag_offer())
        else {
            return;
        };
        let mime = offer.with_mime_types(|types| {
            if types.iter().any(|mime| mime.as_str() == "text/uri-list") {
                Some("text/uri-list")
            } else if types.iter().any(|mime| mime.as_str() == "text/plain") {
                Some("text/plain")
            } else {
                None
            }
        });
        let Some(mime) = mime else {
            return;
        };
        let Ok(mut pipe) = offer.receive(mime.to_string()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.drop_rx = Some(rx);
        // Reading the source's pipe can block until it has written; a thread
        // keeps the window responsive, and the event loop applies the
        // payload when it arrives. `finish` tells the source it may destroy
        // the resource.
        thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            offer.finish();
            let _ = tx.send(DropPayload {
                uri_list: mime == "text/uri-list",
                text,
            });
        });
    }
}

impl DataOfferHandler for App {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _: DndAction,
    ) {
        let accepts = offer
            .with_mime_types(|types| types.iter().any(|mime| mime.as_str() == "text/uri-list"));
        if accepts {
            // The offer can arrive with the mime list already complete;
            // accepting here covers a compositor that sends source_actions
            // after the enter.
            offer.accept_mime_type(offer.serial, Some("text/uri-list".to_string()));
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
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

/// Empty source side: the editor is a drop target, but `delegate_data_device!`
/// wires the data source object as well.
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
        self.clipboard.on_send(source, &mime, &mut pipe);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.clipboard.on_cancelled(source);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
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

/// Parse a `text/uri-list` payload into local paths.
///
/// RFC 2483: one URI per line, lines starting with `#` are comments, and the
/// line ending may be CRLF. Only `file://` URIs with no remote host are
/// returned; the percent escapes are decoded so a name with a space or
/// non-ASCII character survives the round trip.
fn parse_uri_list(payload: &str) -> Vec<PathBuf> {
    payload
        .lines()
        .map(|line| line.trim_end_matches('\r').trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(file_uri_to_path)
        .collect()
}

fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // `file://localhost/path` is local; any other host is a network share
    // this editor cannot open.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let source = rest.as_bytes();
    let mut bytes = Vec::with_capacity(source.len());
    let mut index = 0;
    while index < source.len() {
        if source[index] == b'%' {
            let hex = source.get(index + 1..index + 3)?;
            let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            bytes.push(value);
            index += 3;
        } else {
            bytes.push(source[index]);
            index += 1;
        }
    }
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::i18n::Language;
    use std::sync::Mutex;

    /// Serializes the tests that change the process language or XDG_CONFIG_HOME;
    /// the catalogue's `t()` reads process-global state.
    static CHROME_LOCK: Mutex<()> = Mutex::new(());

    /// A temporary directory with a fixed shape: two folders and two files.
    fn project(tag: &str) -> PathBuf {
        let root = env::temp_dir().join(format!("aurora-editor-rail-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("项目")).unwrap();
        std::fs::create_dir_all(root.join("参考")).unwrap();
        std::fs::write(root.join("笔记.md"), "x\n").unwrap();
        std::fs::write(root.join("a.txt"), "y\n").unwrap();
        root
    }

    #[test]
    fn the_rail_puts_directories_first_then_files() {
        let root = project("order");
        let rows = rail_rows(&root, &[]);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["参考", "项目", "a.txt", "笔记.md"]);
        assert!(rows[0].is_dir && rows[1].is_dir, "folders come first");
        assert!(!rows[2].is_dir && !rows[3].is_dir);
        // Nothing is expanded, so every row is at depth 0.
        assert!(rows.iter().all(|row| row.depth == 0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn expanding_a_folder_inserts_its_children_under_it() {
        let root = project("expand");
        let folder = root.join("项目");
        std::fs::write(folder.join("子.md"), "z\n").unwrap();
        let rows = rail_rows(&root, std::slice::from_ref(&folder));
        let open = rows
            .iter()
            .position(|row| row.path == folder)
            .expect("the expanded folder is listed");
        assert!(rows[open].expanded);
        let child = rows
            .get(open + 1)
            .expect("the expanded folder's child follows it");
        assert_eq!(child.name, "子.md");
        assert_eq!(child.depth, 1, "a child is one level in");
        assert!(!child.expanded);
        // The collapsed folder is still a plain row with no children under it.
        let other = rows
            .iter()
            .position(|row| row.name == "参考")
            .expect("the other folder is listed");
        assert!(!rows[other].expanded);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_root_lists_nothing_instead_of_failing() {
        // A document opened from a path whose directory was deleted must not
        // take the window down: the rail shows its empty state.
        let rows = rail_rows(Path::new("/definitely/not/a/real/dir"), &[]);
        assert!(rows.is_empty());
    }

    #[test]
    fn dotfiles_stay_out_of_the_rail() {
        let root = project("dot");
        std::fs::write(root.join(".hidden"), "h\n").unwrap();
        let rows = rail_rows(&root, &[]);
        assert!(
            !rows.iter().any(|row| row.name == ".hidden"),
            "a dotfile is the user's business, not the editor's"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_hit_region_is_half_open() {
        // The rail's rows are adjacent, so the bottom edge must not belong to
        // the row above it or two rows would both claim a click.
        let rect = Rect {
            x: 10,
            y: 20,
            width: 100,
            height: 30,
        };
        assert!(rect.contains(10.0, 20.0));
        assert!(rect.contains(109.9, 49.9));
        assert!(!rect.contains(110.0, 30.0), "the right edge is exclusive");
        assert!(!rect.contains(50.0, 50.0), "the bottom edge is exclusive");
    }

    #[test]
    fn the_palette_uses_the_designed_row_and_status_tokens() {
        let settings = Settings::default();
        let palette = Palette::from_settings(&settings);
        let theme = Theme::from(&settings);
        assert_eq!(palette.accent_soft.as_rgba(), theme.accent_soft);
        assert_eq!(
            palette.accent_soft.a(),
            36,
            "the rail highlight is the 14 % accent-soft token, not 25 %"
        );
        assert_eq!(palette.secondary.as_rgba(), theme.text_2);
        assert_eq!(palette.gutter_text.as_rgba(), theme.text_3);
        assert_eq!(palette.card.as_rgba(), theme.card());
        assert_eq!(palette.danger.as_rgba(), theme.danger);
        assert_eq!(
            palette.muted.as_rgba(),
            [theme.text_3[0], theme.text_3[1], theme.text_3[2], 128]
        );
    }

    #[test]
    fn the_tab_icon_uses_the_shipped_editor_mark_colours() {
        assert_eq!(EDITOR_ICON_BG.as_rgba(), [0x8A, 0x64, 0xF9, 0xFF]);
        assert_eq!(EDITOR_ICON_GLYPH.as_rgba(), [0xE1, 0xD7, 0xFD, 0xFF]);
    }

    #[test]
    fn the_rail_heading_follows_the_delivery_uppercase() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pseudo = i18n::pseudo_locale();
        i18n::set_pseudo_locale(false);

        i18n::set_language(Language::En);
        assert_eq!(rail_heading(), "EXPLORER");
        i18n::set_language(Language::Fr);
        assert_eq!(rail_heading(), "EXPLORATEUR");
        i18n::set_language(Language::It);
        assert_eq!(rail_heading(), "ESPLORA RISORSE");
        i18n::set_language(Language::Ja);
        assert_eq!(
            rail_heading(),
            "エクスプローラー",
            "CJK has no case and must stay unchanged"
        );

        i18n::set_language(Language::ZhCn);
        i18n::set_pseudo_locale(pseudo);
    }

    #[test]
    fn the_status_language_slot_separates_markdown_and_plain_text() {
        assert_eq!(document_language(Some(Path::new("notes.md"))), "Markdown");
        assert_eq!(
            document_language(Some(Path::new("NOTES.MARKDOWN"))),
            "Markdown"
        );
        assert_eq!(document_language(Some(Path::new("notes.txt"))), "Text");
        assert_eq!(document_language(None), "Text");
    }

    #[test]
    fn failure_status_lines_are_painted_with_danger() {
        assert!(
            Status::OpenFailed {
                path: "a.txt".to_string(),
                error: "denied".to_string(),
            }
            .is_error()
        );
        assert!(Status::SaveFailed("disk full".to_string()).is_error());
        assert!(
            Status::SaveAsFailed {
                path: "a.txt".to_string(),
                error: "denied".to_string(),
            }
            .is_error()
        );
        assert!(!Status::Opened("/tmp/a.txt".to_string()).is_error());
        assert!(!Status::Saved("/tmp/a.txt".to_string()).is_error());
        assert!(!Status::NoMatches("needle".to_string()).is_error());
        assert!(!Status::MatchCount(2).is_error());
        assert!(!Status::UnsavedChanges.is_error());
    }

    #[test]
    fn a_pointer_over_a_rail_row_reports_that_row() {
        let row = RailRow {
            path: PathBuf::from("/project/notes.txt"),
            name: "notes.txt".to_string(),
            is_dir: false,
            depth: 0,
            expanded: false,
        };
        let hits = vec![
            (
                Rect {
                    x: 6,
                    y: 70,
                    width: 166,
                    height: 27,
                },
                row.clone(),
            ),
            (
                Rect {
                    x: 6,
                    y: 97,
                    width: 166,
                    height: 27,
                },
                RailRow {
                    path: PathBuf::from("/project/docs"),
                    name: "docs".to_string(),
                    is_dir: true,
                    depth: 0,
                    expanded: false,
                },
            ),
        ];
        assert_eq!(
            rail_hover_at(&hits, 10.0, 75.0),
            Some(row.path.clone()),
            "a point inside the first row selects it"
        );
        assert_eq!(
            rail_hover_at(&hits, 10.0, 100.0),
            Some(PathBuf::from("/project/docs")),
            "the row under the pointer wins, not the first row"
        );
        assert_eq!(
            rail_hover_at(&hits, f64::from(RAIL), 75.0),
            None,
            "the rail's right edge is exclusive"
        );
        assert_eq!(
            rail_hover_at(&hits, 10.0, 200.0),
            None,
            "empty rail space has no hover row"
        );
    }

    #[test]
    fn the_status_position_keeps_its_width_when_an_error_message_is_long() {
        // German at the 800 px reference: 217 px position, 85 px metadata and
        // 45 px filename. The transient message only gets the remainder.
        let layout = lay_out_status(800, 191, 217, 85, 45, STATUS_GAP, STATUS_PADDING);
        assert_eq!(layout.left, 191);
        assert_eq!(layout.left_width, 217);
        assert!(layout.meta_visible);
        assert!(layout.file_visible);
        assert!(layout.message_room >= 40);
        assert!(
            layout.message_room < 291,
            "the German error message must yield before the position does"
        );

        // At the 560 px minimum the fixed slots no longer fit together; the
        // position and filename survive, the metadata and message are dropped.
        let narrow = lay_out_status(560, 191, 217, 85, 45, STATUS_GAP, STATUS_PADDING);
        assert_eq!(narrow.left_width, 217);
        assert!(!narrow.meta_visible);
        assert_eq!(narrow.message_room, 0);
        assert!(narrow.file_visible);
    }

    #[test]
    fn every_editor_key_has_nine_languages() {
        let mut seen = std::collections::HashSet::new();
        for key in editor::ALL {
            assert!(seen.insert(*key), "{key:?} is listed twice in ALL");
            for language in Language::ALL {
                assert!(
                    !editor::text(language, *key).trim().is_empty(),
                    "{key:?} has no text in {language:?}"
                );
            }
        }
    }

    #[test]
    fn every_editor_key_keeps_its_placeholder_count() {
        for key in editor::ALL {
            let expected = editor::text(Language::En, *key).matches("$arg").count();
            for language in Language::ALL {
                let actual = editor::text(language, *key).matches("$arg").count();
                assert_eq!(
                    actual, expected,
                    "{key:?} has {actual} placeholders in {language:?}, English has {expected}"
                );
            }
        }
    }

    #[test]
    fn the_chrome_templates_fill_in_order() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pseudo = i18n::pseudo_locale();
        i18n::set_pseudo_locale(false);

        i18n::set_language(Language::En);
        assert_eq!(
            editor::three(editor::Key::StatusLine, 18, 24, 5),
            "Ln 18, Col 24   lines: 5"
        );
        assert_eq!(
            editor::two(editor::Key::OpenFailed, "a.txt", "denied"),
            "Could not open a.txt: denied"
        );
        assert_eq!(
            editor::one(editor::Key::SavedPath, "/tmp/a.txt"),
            "Saved /tmp/a.txt"
        );

        i18n::set_language(Language::De);
        assert_eq!(
            editor::one(editor::Key::SavedPath, "/tmp/a.txt"),
            "/tmp/a.txt gespeichert"
        );

        i18n::set_language(Language::ZhCn);
        i18n::set_pseudo_locale(pseudo);
    }

    #[test]
    fn a_status_message_follows_a_language_change() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pseudo = i18n::pseudo_locale();
        i18n::set_pseudo_locale(false);

        let status = Status::Saved("/tmp/a.txt".to_string());
        i18n::set_language(Language::En);
        assert_eq!(status.text(), "Saved /tmp/a.txt");
        i18n::set_language(Language::Ja);
        assert_eq!(status.text(), "/tmp/a.txt を保存しました");

        i18n::set_language(Language::ZhCn);
        i18n::set_pseudo_locale(pseudo);
    }

    #[test]
    fn the_language_is_read_from_the_shared_settings_file() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = env::temp_dir().join(format!("aurora-editor-language-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("aurora")).unwrap();
        std::fs::write(
            root.join("aurora").join("settings.json"),
            r#"{"language": "ru"}"#,
        )
        .unwrap();

        let previous = env::var_os("XDG_CONFIG_HOME");
        // Settings::path resolves the env var lazily; the lock keeps this test
        // from racing the other tests that render chrome.
        unsafe { env::set_var("XDG_CONFIG_HOME", &root) };
        let (settings, _) = load_settings();
        let active = i18n::language();
        match previous {
            Some(value) => unsafe { env::set_var("XDG_CONFIG_HOME", value) },
            None => unsafe { env::remove_var("XDG_CONFIG_HOME") },
        }
        i18n::set_language(Language::ZhCn);
        let _ = std::fs::remove_dir_all(root);

        assert_eq!(settings.language, Language::Ru);
        assert_eq!(active, Language::Ru);
    }

    #[test]
    fn uri_list_yields_only_local_paths() {
        let payload = "# a comment\r\nfile:///home/u/a%20b.txt\r\n\
                       file://localhost/home/u/c.txt\r\n\
                       file://server/share/d.txt\r\n\r\n";
        assert_eq!(
            parse_uri_list(payload),
            [
                PathBuf::from("/home/u/a b.txt"),
                PathBuf::from("/home/u/c.txt")
            ]
        );
    }

    #[test]
    fn a_malformed_escape_is_skipped_not_guessed() {
        assert_eq!(parse_uri_list("file:///home/u/%zz"), Vec::<PathBuf>::new());
        assert_eq!(
            parse_uri_list("file:///home/u/%E6%96%87.txt"),
            [PathBuf::from("/home/u/文.txt")]
        );
    }

    #[test]
    fn uf2_toolbar_keeps_open_new_and_pinned_plus_clickable_on_tab_overflow() {
        // 25 wide tabs inside a 680 px window must never clip or collide with
        // the visible menu Open/New buttons or the pinned right-end `+` button.
        let tabs = vec![140; 25];
        let bar = compute_toolbar_layout(680, 36, 27, 48, 48, 44, &tabs, 18);
        assert!(bar.open_btn.x >= 0 && bar.open_btn.width >= 36);
        assert!(bar.new_btn.x > bar.open_btn.x + bar.open_btn.width);
        assert!(bar.add_btn.x > bar.new_btn.x + bar.new_btn.width);
        assert!(bar.add_btn.x + bar.add_btn.width <= bar.state_x);
        assert!(bar.state_x + 44 <= 680);
        assert!(!bar.visible_tabs.is_empty());
        assert!(
            bar.visible_tabs.iter().any(|(idx, _)| *idx == 18),
            "active tab must remain visible during overflow"
        );
        for (_, rect) in &bar.visible_tabs {
            assert!(rect.x >= bar.tabs_left);
            assert!(
                rect.x + rect.width <= bar.add_btn.x,
                "tab overlapped pinned + button: {rect:?} vs {:?}",
                bar.add_btn
            );
        }
    }
}
