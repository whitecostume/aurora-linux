//! Aurora Files — a first-party file manager MVP rendered with `aurora-text`
//! into a wl_shm buffer.
//!
//! The MVP deliberately stays inside the user's home and documents: it lists a
//! directory, navigates with the mouse or keyboard, opens folders, and shows
//! file metadata in a side panel. Double-clicking a file hands it to
//! , which picks the registered application; when nothing claims
//! the type the app shows an Open With list instead of doing nothing.
//!
//! Starting directory: the first argument, `$AURORA_FILES_START`, or `$HOME`.
//! Additional arguments name items to reveal in that directory. The path
//! is shown even when it cannot be read: the error view explains why instead
//! of silently opening somewhere else.

use std::{
    collections::HashMap,
    env, fs,
    io::{ErrorKind, Read, Write},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
mod files {
    include!(concat!(env!("OUT_DIR"), "/i18n_files.rs"));
}

use aurora_common::{
    i18n::{self, Language},
    settings::{Settings, TextSize},
    theme::Theme,
};
use aurora_files_core::{
    Browser, Item, Location, Selection, SortKey, ViewMode,
    ops::{self, TrashEntry},
    thumb::{self, ThumbnailCache},
};
mod storage;
mod storage_ui;
use aurora_text::{
    InputRect, InputStyle, LayoutDump, RasterSurface, TextColor, TextInput, TextRenderer,
    TextStyle, TextWeight, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE,
};
use aurora_ui::ime::{ImeOutcome, ImePurpose, ImeTarget, TextInputSession};
use wayland_client::{Dispatch, delegate_noop};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{Event as TextInputEvent, ZwpTextInputV3},
};

mod sidebar;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        DataDeviceManagerState, ReadPipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{DataSourceHandler, DragSource},
    },
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_output,
    delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_touch,
    delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{
                wl_data_device, wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
                wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface, wl_touch,
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        touch::TouchHandler,
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer as ShmBuffer, SlotPool},
    },
};

// The design's file manager, at its own sizes: `.files-side` is 178 px,
// `.files-toolbar` 40, `.files-head` 29, `.frow` 37, `.files-status` 24. The
// sidebar's internal geometry lives in `sidebar.rs` so the painter and the
// hit regions read one layout.
const SIDEBAR: i32 = sidebar::WIDTH;
const TOOLBAR: i32 = 40;
// prototype.html: .files-toolbar, .crumbs, .viewseg and .newbtn.
const TOOLBAR_PAD: i32 = 12;
const TOOLBAR_GAP: i32 = 9;
const CRUMB_GAP: i32 = 5;
const VIEW_CELL_WIDTH: i32 = 24;
const VIEW_CELL_HEIGHT: i32 = 21;
const VIEW_CELL_HEIGHT_LARGE_TEXT: i32 = 22;
const VIEW_PAD: i32 = 2;
const VIEW_GAP: i32 = 1;
const VIEW_ICON: i32 = 11;
const COLUMN_HEADER: i32 = 29;
const ROW_HEIGHT: i32 = 37;
const GRID_ITEM: i32 = 112;
const GRID_GAP: i32 = 16;
/// `.files-head{padding:0 14px}`.
const HEADER_PADDING: i32 = 14;
/// `.files-rows{padding:3px 6px}`: the row card is inset 6 px from the list.
const ROWS_INSET: i32 = 6;
/// `.frow{padding:0 8px}` inside the 6 px `.files-rows` inset, so the row
/// grid starts at the same content+14 as the header.
const ROW_PADDING: i32 = 8;
/// `.tb-actions{gap:7px}` between the view switch and the New button.
const TOOLBAR_ACTION_GAP: i32 = 7;
/// Side of the square a grid preview occupies. The tile is 56 px wide and
/// 44 px tall, so this is the largest square that fits the icon area.
const THUMB_SIZE: i32 = 44;
/// How far the pointer must travel with the button held before a press turns
/// into a drag. Below this a wobbling hand still counts as a click.
const DRAG_THRESHOLD: f64 = 8.0;
const DOUBLE_CLICK_MS: u32 = 400;
const STATUS_BAR: i32 = 24;
/// The centred empty/error card. The delivery's `states.html` draws
/// `.emptybox`/`.errbox` as a 100 %-height centred column with `gap:6px`; the
/// app puts the same column in the window's `--card` (9 px radius, hairline).
/// The mock's 28–30 px glyph next to 9 px copy scales to 34 px beside the
/// app's 10.5 px heading.
const STATE_ICON: i32 = 34;
/// `.btn{height:20px;padding:0 7px;border-radius:4px}` in the states mock's
/// 7 px type, scaled to the app's 9 px label: 22 high, 12 px padding.
const STATE_BUTTON_HEIGHT: i32 = 22;
const STATE_BUTTON_PAD: i32 = 12;
const STATE_BUTTON_RADIUS: f32 = 6.0;
/// The drag card: the in-window label and the icon handed to the compositor
/// share these, so a drag out of the window looks the same as one inside it.
const DRAG_CARD_HEIGHT: i32 = 26;
const DRAG_CARD_RADIUS: f32 = 8.0;
const DRAG_CARD_PADDING: i32 = 12;
/// The icon's hotspot offset: it hangs below-right of the pointer, the same
/// 14 px the in-window label uses.
const DRAG_ICON_OFFSET: (i32, i32) = (14, 14);
/// Upper bound on a drop payload read from an external source. `text/uri-list`
/// is a few paths; a larger stream is either a misbehaving client or an attempt
/// to make the file manager allocate without bound.
const DROP_PAYLOAD_LIMIT: usize = 16 * 1024 * 1024;
/// How long the background reader waits for the source to write. The source
/// owns the write end of the pipe; a client that never writes must not pin a
/// worker thread (or the offer's fd) forever.
const DROP_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Point the process catalogue at the language saved in `settings.json`.
///
/// Both the startup path and the mtime poll go through here, so a window that
/// is open when the language changes resolves its next frame from the new row
/// exactly like a fresh process does.
fn apply_settings_language(settings: &Settings) {
    i18n::set_language(settings.language);
}

fn main() -> Result<()> {
    aurora_common::set_app_oom_score();
    let mut args = env::args_os().skip(1);
    let first = args.next();
    let chooser_only = first.as_deref() == Some(std::ffi::OsStr::new("--choose-app"));
    let chooser = if chooser_only {
        let mut fields = args.by_ref().map(|arg| arg.to_string_lossy().into_owned());
        let name = fields.next().unwrap_or_default();
        let mime = fields.next().unwrap_or_default();
        let previous = fields.next().unwrap_or_default();
        let registry = aurora_apps::Registry::load();
        let candidates: Vec<_> = fields
            .map(|id| {
                let name = registry
                    .get(id.trim_end_matches(".desktop"))
                    .map(|entry| entry.name.clone())
                    .unwrap_or_else(|| id.trim_end_matches(".desktop").to_owned());
                (id, name)
            })
            .collect();
        let selected = candidates
            .iter()
            .position(|(id, _)| id == &previous)
            .unwrap_or(0);
        Some(Picker {
            path: PathBuf::new(),
            name,
            mime,
            candidates,
            selected,
        })
    } else {
        None
    };
    let start = first
        .filter(|_| !chooser_only)
        .or_else(|| env::var_os("AURORA_FILES_START"))
        .or_else(|| env::var_os("HOME"))
        .map_or_else(|| PathBuf::from("/"), PathBuf::from);

    // The interface language comes from the same shared settings file every
    // other first-party client reads; load it before the first catalogue
    // lookup so the very first title and status line are already localized.
    let settings = Settings::load();
    apply_settings_language(&settings);

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    // Cross-window drag and drop: the file manager is the source, so its
    // window needs a data device for `start_drag`. The manager is always
    // advertised; a compositor that does not implement it is not an Aurora
    // session.
    let data_device_manager =
        DataDeviceManagerState::bind(&globals, &qh).context("wl_data_device_manager")?;

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(files::t(if chooser_only {
        files::Key::OpenWithTitle
    } else {
        files::Key::AppName
    }));
    // Test-only override. `scripts/test-files-drop.sh` needs the real window
    // to be the drop target while `aurora-comp --test-dnd` identifies windows
    // by app id, and that harness only knows the Files/Editor/Terminal ids.
    // The app id is a label for the shell, not a trust boundary (trust checks
    // the executable), so the override cannot widen any capability.
    let app_id = env::var("AURORA_FILES_APP_ID").unwrap_or_else(|_| "org.aurora.Files".to_string());
    window.set_app_id(&app_id);
    window.set_min_size(Some(if chooser_only { (500, 340) } else { (720, 460) }));
    window.commit();

    let scene = aurora_ui::scene::SceneSurface::new(
        &globals,
        &qh,
        &shm,
        window.wl_surface(),
        1600 * 1000 * 4,
    )
    .context("creating files scene surface")?;
    let cursor_shape = aurora_ui::cursor::CursorShapeClient::bind(&globals, &qh);
    // A separate small pool for the drag icon: it is attached to the icon
    // surface and stays busy for the whole drag, which should not take a slot
    // out of the window's pool.
    let icon_pool = SlotPool::new(360 * 48 * 4, &shm).context("creating drag-icon pool")?;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let (drop_sender, drop_events) = mpsc::channel();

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
        data_device_manager,
        data_device: None,
        icon_pool,
        drag_source: None,
        external_drop: None,
        drop_events,
        drop_sender,
        next_drop_id: 0,
        pending_drops: Vec::new(),
        drag_icon: None,
        drag_icon_buffer: None,
        width: if chooser_only { 500 } else { 980 },
        height: if chooser_only { 340 } else { 620 },
        configured: false,
        exit: false,
        text: TextRenderer::new(),
        browser: Browser::new(start.clone()),
        directory: start.clone(),
        offset: 0,
        load_error: None,
        error: String::new(),
        status: String::new(),
        regions: Vec::new(),
        pointer: None,
        keyboard: None,
        touch: None,
        active_touch: None,
        ime: TextInputSession::new(&globals, &qh),
        ime_cursor: None,
        modifiers: Modifiers::default(),
        needs_reload: true,
        picker: chooser,
        chooser_only,
        prompt: None,
        storage: storage_ui::Panel::default(),
        context: None,
        trash_view: None,
        thumbnails: ThumbnailCache::new(THUMB_SIZE as u32),
        thumbnail_dir: None,
        drag: None,
        pending_click: None,
        last_click: None,
        marquee: None,
        home: env::var_os("HOME").map(PathBuf::from),
        hook_applied: false,
        test_drop: env::var("AURORA_FILES_DRAG").ok(),
        hover_applied: false,
        test_hover: env::var("AURORA_FILES_HOVER").ok(),
        menu_applied: false,
        test_menu: env::var("AURORA_FILES_MENU").ok(),
        dialog_applied: false,
        test_dialog: env::var("AURORA_FILES_DIALOG").ok(),
        click_applied: false,
        test_click: env::var("AURORA_FILES_CLICK").ok(),
        hover: None,
        keyboard_focus: false,
        drawn_once: false,
        theme: Theme::from(&settings),
        language: settings.language,
        settings_mtime: Settings::mtime(),
        sidebar_icons: HashMap::new(),
        sidebar_dump_height: None,
        text_size: settings.text_size,
        sidebar_scroll: 0,
    };
    app.reload();
    let requested: Vec<_> = args.collect();
    let indices: Vec<_> = app
        .browser
        .items()
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.path
                .file_name()
                .is_some_and(|name| requested.iter().any(|requested| requested == name))
        })
        .map(|(index, _)| index)
        .collect();
    if let Some((&first, rest)) = indices.split_first() {
        let selection = app.browser.selection_mut();
        selection.click(first);
        for &index in rest {
            selection.toggle(index);
        }
        app.ensure_visible(app.visible_rows());
    }

    // Test hook: navigate away from the starting directory after it loaded.
    // The state captures need the transition (a listing, then an unreadable
    // path) to prove the old rows are dropped under the error card; starting
    // directly at the bad path cannot show that.
    if let Some(target) = env::var_os("AURORA_FILES_NAVIGATE").map(PathBuf::from) {
        app.navigate(target);
    }

    // Test hook: open one path as if the user had double-clicked it. The
    // open/Open With path is otherwise only reachable through pointer events,
    // which a headless screenshot test cannot aim at a specific row.
    if let Some(target) = env::var_os("AURORA_FILES_OPEN").map(PathBuf::from)
        && let Some(index) = app
            .browser
            .items()
            .iter()
            .position(|item| item.path == target)
    {
        app.browser.selection_mut().click(index);
        app.activate(index);
    }

    // Test hooks for the states that are otherwise only reachable by aiming a
    // pointer at a specific column or button. They call the same code the
    // pointer handler calls, so the rendered result is what a click produces.
    if let Ok(sort) = env::var("AURORA_FILES_SORT") {
        let key = match sort.as_str() {
            "size" => Some(SortKey::Size),
            "modified" => Some(SortKey::Modified),
            "type" => Some(SortKey::Type),
            "name" => Some(SortKey::Name),
            _ => None,
        };
        if let Some(key) = key {
            app.browser.sort_by(key);
        }
    }
    if env::var_os("AURORA_FILES_GRID").is_some() {
        app.browser.set_mode(ViewMode::Grid);
    }
    if env::var_os("AURORA_FILES_TRASH").is_some() {
        app.open_trash();
        app.needs_reload = false;
        app.reload_trash();
    }
    if let Ok(query) = env::var("AURORA_FILES_SELECT") {
        // Comma-separated names; exercises multi-selection without a pointer.
        let names: Vec<&str> = query.split(',').map(str::trim).collect();
        let mut first = true;
        for name in names {
            if let Some(index) = app
                .browser
                .items()
                .iter()
                .position(|item| item.name == name)
            {
                if first {
                    app.browser.selection_mut().click(index);
                    first = false;
                } else {
                    app.browser.selection_mut().toggle(index);
                }
            }
        }
    }

    let mut collections =
        aurora_common::settings::data::Watch::new(&["starred.json", "recent.json"]);
    while !app.exit {
        if collections.changed()
            && matches!(
                app.browser.history().current(),
                Location::Recent | Location::Starred
            )
        {
            app.reload_collection();
            app.redraw(&qh);
        }
        if app.poll_storage() {
            app.redraw(&qh);
        }
        // Poll the shared settings file: the compositor and shell both do, and
        // a window still painted in the previous theme after someone switched
        // to light is the one thing the theme tokens exist to prevent.
        if Settings::mtime() != app.settings_mtime {
            app.settings_mtime = Settings::mtime();
            let settings = Settings::load();
            app.theme = Theme::from(&settings);
            if app.text_size != settings.text_size {
                app.text_size = settings.text_size;
                app.sidebar_dump_height = None;
                app.sidebar_scroll = 0;
                app.ensure_visible(app.visible_rows());
            }
            if settings.language != app.language {
                // Same live path as the shell: a language picked in Settings
                // repaints an open window instead of waiting for a restart.
                app.apply_language(settings.language);
            }
            if app.collection_label().is_some() {
                app.context = None;
                app.needs_reload = true;
            } else {
                app.redraw(&qh);
            }
        }
        // External drops are copied on a worker thread; apply each finished
        // one here, where the Wayland queue and the window state are ours.
        while let Ok(outcome) = app.drop_events.try_recv() {
            app.apply_drop_outcome(&qh, outcome);
        }
        if app.needs_reload {
            app.needs_reload = false;
            app.reload();
            // Handlers usually reload and redraw themselves; this path exists
            // for changes made outside a handler (the drag hook, and the first
            // listing before the window is configured).
            app.redraw(&qh);
        }
        // The drag hook needs the regions from the first frame, so it runs
        // after the first dispatch rather than before the loop.
        if !app.hook_applied && app.drawn_once && app.test_drop.is_some() && app.apply_drag_hook() {
            app.redraw(&qh);
        }
        // The context-menu hook needs the listing (or trash) to be loaded.
        if !app.menu_applied && app.drawn_once && app.test_menu.is_some() && app.apply_menu_hook() {
            app.redraw(&qh);
        }
        // The dialog hook only needs the first frame.
        if !app.dialog_applied
            && app.drawn_once
            && app.test_dialog.is_some()
            && app.apply_dialog_hook()
        {
            app.redraw(&qh);
        }
        // The hover hook runs after the menu because `menu:<index>` targets an
        // item that only exists once the menu is open.
        if !app.hover_applied
            && app.drawn_once
            && app.test_hover.is_some()
            && app.apply_hover_hook()
        {
            app.redraw(&qh);
        }
        // The click hook needs the state card's buttons, which exist only
        // after the first frame has laid out the list area.
        if !app.click_applied
            && app.drawn_once
            && app.test_click.is_some()
            && app.apply_click_hook()
        {
            app.redraw(&qh);
        }
        event_loop.dispatch(app.feedback.timeout(Duration::from_millis(100)), &mut app)?;
        if !app.exit && app.feedback.animating() {
            app.draw(&qh)?;
        }
    }
    Ok(())
}

#[derive(Clone)]
enum Action {
    /// A sidebar place.
    Place(Place),
    /// A breadcrumb segment.
    Navigate(PathBuf),
    /// Sort by a column.
    Sort(SortKey),
    /// Switch between the list and the grid.
    Mode(ViewMode),
    /// A row/item click. The modifier state comes from the seat at click time,
    /// so the region only carries the index.
    Row(usize),
    /// A button inside the list area's empty or error card.
    State(StateAction),
    /// A context-menu entry.
    Menu(MenuAction),
    Picker(PickerAction),
    Storage(storage_ui::Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Home,
    /// Parent and history are keyboard/context-menu actions; the sidebar only
    /// lists directories, so these are constructed by those handlers.
    #[allow(dead_code)]
    Parent,
    Back,
    Forward,
    Recent,
    Starred,
    Downloads,
    Pictures,
    Documents,
    Trash,
}

/// The seven sidebar rows, in the delivery's order.
const SIDEBAR_ENTRIES: [(sidebar::Item, files::Key, Place); 7] = [
    (sidebar::Item::Home, files::Key::PlaceHome, Place::Home),
    (
        sidebar::Item::Recent,
        files::Key::PlaceRecent,
        Place::Recent,
    ),
    (
        sidebar::Item::Starred,
        files::Key::PlaceStarred,
        Place::Starred,
    ),
    (
        sidebar::Item::Downloads,
        files::Key::PlaceDownloads,
        Place::Downloads,
    ),
    (
        sidebar::Item::Pictures,
        files::Key::PlacePictures,
        Place::Pictures,
    ),
    (
        sidebar::Item::Documents,
        files::Key::PlaceDocuments,
        Place::Documents,
    ),
    (sidebar::Item::Trash, files::Key::PlaceTrash, Place::Trash),
];

use aurora_ui::PixelRect as Rect;

use aurora_ui::Region;

struct RowClick {
    index: usize,
    position: (f64, f64),
    time: u32,
}

struct Marquee {
    origin: (f64, f64),
    previous: Selection,
    base: Selection,
    rect: Option<Region>,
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
    scene: aurora_ui::scene::SceneSurface,
    cursor_shape: aurora_ui::cursor::CursorShapeClient,
    /// `wl_data_device_manager` and this window's data device. The device is
    /// created once the seat advertises a pointer.
    data_device_manager: DataDeviceManagerState,
    data_device: Option<DataDevice>,
    /// The drag icon's own pool and buffer; the buffer must stay alive until
    /// the compositor has the icon, and the slot is busy for the whole drag.
    icon_pool: SlotPool,
    /// The source of an external drag. Dropping it destroys the
    /// `wl_data_source`; `dnd_finished`/`cancelled` do that once the
    /// compositor says the drag is over.
    drag_source: Option<DragSource>,
    /// A drag *into* this window from another application. `enter`/`motion`
    /// keep it up to date; `drop_performed` turns it into a copy and `leave`
    /// clears it. It is separate from [`Self::drag`], which is the in-window
    /// gesture and the source side of a drag out.
    external_drop: Option<ExternalDrop>,
    /// Results of background copies started by an external drop. The UI polls
    /// this so a slow source pipe or a large file never blocks a frame.
    drop_events: Receiver<DropOutcome>,
    drop_sender: Sender<DropOutcome>,
    /// Id of the next external drop; it ties a worker result back to the offer
    /// that must be finished.
    next_drop_id: u64,
    /// Dropped offers whose data is still being copied. The offer is finished
    /// and destroyed once its worker reports back, which is what makes the
    /// source see `dnd_finished` after the files are on disk.
    pending_drops: Vec<(u64, DragOffer)>,
    drag_icon: Option<wl_surface::WlSurface>,
    drag_icon_buffer: Option<ShmBuffer>,
    width: u32,
    height: u32,
    configured: bool,
    exit: bool,
    text: TextRenderer,
    /// Sorting, selection, navigation history and the clipboard live in the
    /// core crate; this struct is the window around them.
    browser: Browser,
    /// The directory the browser is showing, kept in step with the history.
    directory: PathBuf,
    /// First visible row (list mode) or item (grid mode).
    offset: usize,
    /// A directory that could not be read; the list area shows the error card
    /// until a reload succeeds. Distinct from `error`, a transient status
    /// line.
    load_error: Option<LoadError>,
    error: String,
    status: String,
    regions: Vec<(Region, Action)>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    touch: Option<wl_touch::WlTouch>,
    /// Active touch contact `(id, position)` for touch tap/drag and cancel.
    active_touch: Option<(i32, (f64, f64))>,
    ime: TextInputSession,
    ime_cursor: Option<[i32; 4]>,
    modifiers: Modifiers,
    needs_reload: bool,
    /// Open With dialog: shown when no application is the default for a file
    /// the user opened. Picking an entry starts it and can remember the
    /// choice.
    picker: Option<Picker>,
    chooser_only: bool,
    /// A one-field prompt for rename / new-folder, with what it will do.
    prompt: Option<Prompt>,
    storage: storage_ui::Panel,
    /// The right-click menu over the list.
    context: Option<ContextMenu>,
    /// True while the window shows the trash instead of a directory. The rows
    /// come from `list_trash`, so restore and delete-permanently can act on
    /// the actual records rather than on paths.
    trash_view: Option<HashMap<PathBuf, TrashEntry>>,
    /// Decoded grid thumbnails, bounded and keyed by path plus mtime.
    thumbnails: ThumbnailCache,
    /// The directory the cache was filled from. Navigating elsewhere drops the
    /// cache; refreshing the same directory keeps it.
    thumbnail_dir: Option<PathBuf>,
    /// An in-flight drag, from the press that armed it to the release that
    /// drops it.
    drag: Option<Drag>,
    /// A click completes on release. A drag from a selected row carries the
    /// whole selection and consumes the click.
    pending_click: Option<(usize, (f64, f64))>,
    last_click: Option<RowClick>,
    marquee: Option<Marquee>,
    /// The home directory, resolved once: a drop on the sidebar's Home entry
    /// moves into it.
    home: Option<PathBuf>,
    /// Whether the headless drag hook has run.
    hook_applied: bool,
    /// Set by the headless test hook: the drop target's name, resolved once the
    /// first frame has laid out the regions.
    test_drop: Option<String>,
    /// Whether the headless hover hook has run.
    hover_applied: bool,
    /// Set by `AURORA_FILES_HOVER`: a row name or sidebar place to hover after
    /// the first frame, for a screenshot without a real pointer.
    test_hover: Option<String>,
    /// Whether the headless context-menu hook has run.
    menu_applied: bool,
    /// Set by `AURORA_FILES_MENU`: `trash`, `item` or `empty`, opened after the
    /// first frame so the menu labels can be captured without a pointer.
    test_menu: Option<String>,
    /// Whether the headless dialog hook has run.
    dialog_applied: bool,
    /// Set by `AURORA_FILES_DIALOG`: `new`, `rename` or `picker`.
    test_dialog: Option<String>,
    /// Whether the headless click hook has run.
    click_applied: bool,
    /// Set by `AURORA_FILES_CLICK`: `retry`, `home` or `new-folder`. The hook
    /// finds the button's region, so it exercises the layout as well as the
    /// action.
    test_click: Option<String>,
    /// The row or sidebar place under the pointer, for the design's hover
    /// backgrounds.
    hover: Option<Hover>,
    /// Whether the seat gave this window keyboard focus; the focus ring is
    /// only meaningful while it has.
    keyboard_focus: bool,
    /// Whether a frame has been drawn, so the test hook knows the regions are
    /// meaningful.
    drawn_once: bool,
    /// The shared appearance tokens. Polled by mtime like every other Aurora
    /// surface, so switching theme in Settings repaints an open window instead
    /// of leaving the file manager on the previous palette.
    theme: Theme,
    /// The language the window is currently painted in, so a settings change
    /// can repaint the title without reloading the directory.
    language: Language,
    settings_mtime: Option<SystemTime>,
    /// 13 px alpha masks for the sidebar icons, keyed by `(name, dark, size)`.
    /// Only the alpha channel is cached; the row colour is applied at paint
    /// time so active/hover/disabled share one mask.
    sidebar_icons: HashMap<(String, bool, i32), Option<SidebarIconMask>>,
    /// The last height whose sidebar rects were dumped, so `AURORA_LAYOUT_DUMP`
    /// prints one table instead of one per frame.
    sidebar_dump_height: Option<i32>,
    text_size: TextSize,
    sidebar_scroll: i32,
}

/// A decoded alpha-only icon mask. The source PNG's RGB is deliberately
/// discarded: the dark and light sets are tinted differently, and the design
/// asks for the row colour (text_2 / text / accent) to show through.
#[derive(Clone)]
struct SidebarIconMask {
    width: i32,
    height: i32,
    alpha: Vec<u8>,
}

/// A single-line prompt (rename, new folder).
struct Prompt {
    kind: PromptKind,
    input: TextInput,
}

/// An in-flight drag: which items travel and where the pointer is now.
struct Drag {
    /// Paths being dragged. They are the selection at press time, so a drag
    /// out of a multi-selection moves the whole selection.
    paths: Vec<PathBuf>,
    /// Starting point, to tell a drag from a click.
    origin: (f64, f64),
    /// Current pointer position, for the drag label.
    current: (f64, f64),
    /// True once the pointer moved past [`DRAG_THRESHOLD`].
    active: bool,
    /// What is under the pointer when `active`: a folder row, the Home entry,
    /// or the trash, which is worth highlighting.
    target: Option<DropTarget>,
    /// The serial of the press that armed the drag. `wl_data_device.start_drag`
    /// must quote it, and the compositor accepts it only while its implicit
    /// grab for that press is alive. `None` for the headless hook, which has
    /// no real press and therefore cannot start a compositor drag.
    press_serial: Option<u32>,
}

impl Drag {
    fn new(paths: Vec<PathBuf>, origin: (f64, f64), press_serial: Option<u32>) -> Self {
        Self {
            paths,
            origin,
            current: origin,
            active: false,
            target: None,
            press_serial,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DropTarget {
    /// A folder row (index into the current listing).
    Folder(usize),
    /// The sidebar's Home entry.
    Home,
    /// The sidebar's Trash entry.
    Trash,
}

/// Where a drag from another application would land.
///
/// The in-window gesture keeps its own [`DropTarget`]: it also accepts the
/// Trash, while an external drop only ever copies into a directory. "Current"
/// is the folder the window is showing, used when the pointer is over the list
/// but not over a folder row, which is the target a desktop file manager shows
/// for empty space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExternalTarget {
    Current,
    Folder(usize),
    Place(Place),
}

/// An external drag currently over the window.
struct ExternalDrop {
    /// The mime type accepted for this offer: `text/uri-list` when the source
    /// offers it, `text/plain` otherwise.
    mime: String,
    /// Resolved from the pointer position; `None` means the window refuses the
    /// drop at that point (sidebar, toolbar, trash view).
    target: Option<ExternalTarget>,
}

/// A finished background copy, sent back to the UI thread.
struct DropOutcome {
    id: u64,
    destination: PathBuf,
    result: std::result::Result<ops::Report, String>,
}

/// What the pointer is over, for the design's hover backgrounds.
///
/// The delivery defines `.frow:hover` and `.side-item:hover` but not a third
/// state, so only rows and sidebar places are tracked. A row index is the
/// sorted-view index, the same one the regions carry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hover {
    Row(usize),
    Place(Place),
    Menu(MenuAction),
    /// A button in the empty/error card, which uses the card hover token.
    State(StateAction),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    Rename(usize),
    NewFolder,
}

/// The design's `files/error` actions plus the empty folder's create button.
///
/// They live in the list area rather than the toolbar, so they need their own
/// action kind; the pointer handler and the headless click hook both go
/// through [`App::run_state_action`], which is what keeps the screenshot and
/// a real click on the same code path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StateAction {
    Retry,
    Home,
    NewFolder,
}

/// Why the current directory could not be read.
///
/// Kept apart from [`App::error`], which is the status line for a failed
/// action (a rename, a copy): a failed listing replaces the rows with the
/// centred error card, while an action error leaves the listing in place.
struct LoadError {
    kind: ErrorKind,
    /// The OS reason, shown when it is not one of the kinds with a translated
    /// sentence.
    message: String,
}

/// The sentence under the error title.
///
/// The design's sentence ("permission denied; the system space is read-only")
/// is only true for `PermissionDenied`; a file, a missing path or an I/O
/// failure gets the matching sentence or the OS reason. Free function rather
/// than a method so the mapping is unit-tested without a Wayland window.
fn error_body(load: &LoadError) -> String {
    match load.kind {
        ErrorKind::PermissionDenied => files::t(files::Key::ErrorPermissionBody).to_string(),
        ErrorKind::NotFound => files::t(files::Key::ErrorNotFoundBody).to_string(),
        ErrorKind::NotADirectory => files::t(files::Key::ErrorNotDirectoryBody).to_string(),
        _ => files::one(files::Key::ErrorOsBody, &load.message),
    }
}

/// The right-click menu. Its items depend on whether the click landed on an
/// item or on empty space.
struct ContextMenu {
    x: f64,
    y: f64,
    /// Row the menu was opened on, if any.
    target: Option<usize>,
    /// Actions only: the label is resolved from the catalogue at paint time,
    /// so a language change while the menu is open updates it too.
    items: Vec<MenuAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuAction {
    Open,
    OpenWith,
    Compress,
    Extract,
    Copy,
    Cut,
    Paste,
    Rename,
    Star,
    Unstar,
    NewFolder,
    Trash,
    /// Trash-view verbs.
    Restore,
    DeleteForever,
    EmptyTrash,
}

impl ContextMenu {
    /// The menu inside the trash: restore and permanent delete replace the
    /// directory verbs, because copying or renaming a parked item would break
    /// the record that makes it recoverable.
    fn trash(x: f64, y: f64, target: Option<usize>) -> Self {
        let mut items: Vec<MenuAction> = Vec::new();
        if target.is_some() {
            items.push(MenuAction::Restore);
            items.push(MenuAction::DeleteForever);
        }
        items.push(MenuAction::EmptyTrash);
        Self {
            x,
            y,
            target,
            items,
        }
    }

    /// The items for a click on `target`, following the order a desktop file
    /// manager uses: the verbs that act on one item first, then the clipboard,
    /// then creation, then the destructive one last.
    fn new(x: f64, y: f64, target: Option<usize>, has_clipboard: bool) -> Self {
        let mut items: Vec<MenuAction> = Vec::new();
        if target.is_some() {
            items.push(MenuAction::Open);
            items.push(MenuAction::OpenWith);
            items.push(MenuAction::Copy);
            items.push(MenuAction::Cut);
            if has_clipboard {
                items.push(MenuAction::Paste);
            }
            items.push(MenuAction::Rename);
            items.push(MenuAction::Trash);
        } else {
            if has_clipboard {
                items.push(MenuAction::Paste);
            }
            items.push(MenuAction::NewFolder);
        }
        Self {
            x,
            y,
            target,
            items,
        }
    }
}

/// The verbs the delivery paints with `.menu-item.danger`.
fn menu_destructive(action: MenuAction) -> bool {
    matches!(
        action,
        MenuAction::Trash | MenuAction::DeleteForever | MenuAction::EmptyTrash
    )
}

/// The catalogue key behind a context-menu entry.
fn menu_label(action: MenuAction) -> String {
    let key = match action {
        MenuAction::Open => return aurora_i18n::common::files_open(),
        MenuAction::OpenWith => files::Key::OpenWith,
        MenuAction::Compress => files::Key::CompressZip,
        MenuAction::Extract => files::Key::ExtractHere,
        MenuAction::Copy => files::Key::Copy,
        MenuAction::Cut => files::Key::Cut,
        MenuAction::Paste => files::Key::Paste,
        MenuAction::Rename => files::Key::Rename,
        MenuAction::Star => files::Key::AddStar,
        MenuAction::Unstar => files::Key::RemoveStar,
        MenuAction::NewFolder => files::Key::NewFolder,
        MenuAction::Trash => files::Key::MoveToTrash,
        MenuAction::Restore => files::Key::Restore,
        MenuAction::DeleteForever => files::Key::DeleteForever,
        MenuAction::EmptyTrash => files::Key::EmptyTrash,
    };
    files::t(key)
}

/// The "no default application" dialog.
#[derive(Clone)]
struct Picker {
    path: PathBuf,
    name: String,
    mime: String,
    /// `(id, display name)` pairs, in registry order.
    candidates: Vec<(String, String)>,
    selected: usize,
}

#[derive(Clone, Copy)]
enum PickerAction {
    Choose(usize),
    Remember,
    Cancel,
}

/// The Open With list without the file manager itself.
///
/// `Files` is not a text or Markdown opener, and offering it in its own picker
/// would hand the file straight back to the browser. Excluding the app id here
/// also keeps the synthetic dialog hook from advertising a candidate the real
/// registry would never resolve.
const SELF_APP_ID: &str = "org.aurora.Files";

fn keep_open_with_candidate(id: &str) -> bool {
    id != SELF_APP_ID
}

fn external_candidates(registry: &aurora_apps::Registry, mime: &str) -> Vec<(String, String)> {
    registry
        .open_with_candidates(mime)
        .into_iter()
        .filter(|candidate| keep_open_with_candidate(&candidate.id))
        .map(|candidate| (candidate.id.clone(), candidate.name.clone()))
        .collect()
}

/// Decode one sidebar icon into an alpha-only mask.
///
/// `sidebar::icon_path` finds the themed 16 px PNG; `Triangle` resizes it to
/// the 13 px row icon. Only alpha survives, because the dark and light sets
/// carry different RGB and the design tints the glyph with the row colour.
fn load_sidebar_icon(
    cache: &mut HashMap<(String, bool, i32), Option<SidebarIconMask>>,
    name: &str,
    dark: bool,
    size: i32,
) -> Option<SidebarIconMask> {
    let key = (name.to_string(), dark, size);
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    let mask = sidebar::icon_path(&aurora_apps::data_dirs(), name, dark, size).and_then(|path| {
        let image = image::open(path).ok()?.to_rgba8();
        let mut alpha = image::GrayImage::new(image.width(), image.height());
        for (x, y, pixel) in image.enumerate_pixels() {
            alpha.put_pixel(x, y, image::Luma([pixel[3]]));
        }
        let size = size.max(1) as u32;
        let resized = image::imageops::resize(
            &alpha,
            size,
            size,
            // Nearest would eat the 1.8-unit strokes at 16→13; the theme
            // raster is small enough that a real filter matters.
            image::imageops::FilterType::Triangle,
        );
        Some(SidebarIconMask {
            width: size as i32,
            height: size as i32,
            alpha: resized.into_raw(),
        })
    });
    cache.insert(key, mask.clone());
    mask
}

/// Composite an alpha mask in `color` at `opacity`.
///
/// The mask is straight alpha, so the output is the row colour at
/// `mask * opacity`; no source RGB is involved.
fn blend_sidebar_icon(
    canvas: &mut RasterSurface,
    mask: &SidebarIconMask,
    x: i32,
    y: i32,
    color: TextColor,
    opacity: f32,
) {
    canvas.blend_mask(
        &mask.alpha,
        (mask.width, mask.height),
        (x, y),
        aurora_ui::fade_color(color, opacity),
    );
}

impl App {
    fn open_context(&mut self, x: f64, y: f64, target: Option<usize>) {
        if self.trash_view.is_some() {
            self.context = Some(ContextMenu::trash(x, y, target));
            return;
        }
        let collection = self.collection_label().is_some();
        if collection && target.is_none() {
            self.context = None;
            return;
        }
        let mut menu = ContextMenu::new(x, y, target, !self.browser.clipboard().0.is_empty());
        if collection {
            menu.items.retain(|action| {
                matches!(
                    action,
                    MenuAction::Open | MenuAction::OpenWith | MenuAction::Copy
                )
            });
        }
        if let Some(item) = target.and_then(|index| self.browser.item(index)) {
            if !collection {
                menu.items.insert(2, MenuAction::Compress);
                if !item.is_dir
                    && self.browser.selection().len() == 1
                    && storage::archive_stem(&item.name).is_some()
                {
                    menu.items.insert(3, MenuAction::Extract);
                }
            }
            if item.is_dir && collection {
                menu.items.retain(|action| *action != MenuAction::OpenWith);
            }
            let action = if aurora_common::settings::FilePlaces::load()
                .starred
                .contains(&item.path)
            {
                MenuAction::Unstar
            } else {
                MenuAction::Star
            };
            let index = menu
                .items
                .iter()
                .position(|action| *action == MenuAction::Trash)
                .unwrap_or(menu.items.len());
            menu.items.insert(index, action);
        }
        self.context = Some(menu);
    }

    /// Switch the window to `language` without touching the listing.
    ///
    /// Stored outcome lines were composed in the previous language and cannot
    /// be re-derived, so they are dropped; the centred status line and every
    /// other label are resolved from the catalogue on the next frame.
    fn apply_language(&mut self, language: Language) {
        self.language = language;
        i18n::set_language(language);
        self.status.clear();
        self.error.clear();
        self.update_title();
    }

    /// Re-read the current directory into the browser.
    ///
    /// An unreadable directory is not a status-line error: the window shows
    /// the design's error card in place of the listing, with retry and home
    /// actions, and keeps the sidebar and toolbar so the user can leave.
    /// Transient failures of a rename/copy stay in [`Self::error`].
    fn reload(&mut self) {
        self.load_error = None;
        self.pending_click = None;
        self.last_click = None;
        self.marquee = None;
        // The row indices behind a hover are about to change (or disappear).
        self.hover = None;
        // The trash is not a directory: its rows are the records in
        // `$XDG_DATA_HOME/Trash/info`, so it loads through its own path.
        if self.trash_view.is_some() {
            self.reload_trash();
            return;
        }
        self.error.clear();
        if self.collection_label().is_some() {
            self.reload_collection();
            return;
        }
        let read = match fs::read_dir(&self.directory) {
            Ok(read) => read,
            Err(err) => {
                // No stale rows under the card: the previous listing would
                // contradict the message, and its regions would still accept
                // clicks for paths the user can no longer see.
                self.load_error = Some(LoadError {
                    kind: err.kind(),
                    message: err.to_string(),
                });
                self.browser.set_items(Vec::new());
                self.browser.selection_mut().clear();
                self.offset = 0;
                self.status.clear();
                self.update_title();
                self.dump_state("reload");
                self.window.commit();
                return;
            }
        };
        let mut items = Vec::new();
        // A different folder has a different set of pictures; a refresh of the
        // same folder keeps the decoded ones (changed files invalidate through
        // the path+mtime key).
        if self.thumbnail_dir.as_ref() != Some(&self.directory) {
            self.thumbnails.clear();
            self.thumbnail_dir = Some(self.directory.clone());
        }
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            // `metadata` follows symlinks, which is what the size and date
            // columns should show; a dangling link reports its own type.
            let metadata = entry.metadata().or_else(|_| {
                entry.file_type().map(|_| {
                    fs::metadata(&path)
                        .unwrap_or_else(|_| fs::metadata("/").expect("root metadata"))
                })
            });
            let Ok(metadata) = metadata else {
                continue;
            };
            items.push(Item {
                name,
                path,
                is_dir: metadata.is_dir(),
                size: metadata.len(),
                modified: metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs()),
            });
        }
        self.browser.set_items(items);
        self.offset = 0;
        // The status bar composes "N 个项目 · 已选择 M 项 · X 可用" from the
        // browser itself; a stored copy of the count was drawn over it.
        self.status.clear();
        self.update_title();
        self.dump_state("reload");
        self.window.commit();
    }

    /// Show the trash: the parked items with the path each came from.
    fn open_trash(&mut self) {
        self.trash_view = Some(HashMap::new());
        self.browser.selection_mut().clear();
        self.status.clear();
        self.error.clear();
        self.offset = 0;
        self.needs_reload = true;
    }

    /// Leave the trash and go back to a directory.
    fn leave_trash(&mut self) {
        if self.trash_view.take().is_some() {
            self.browser.selection_mut().clear();
            self.update_title();
        }
        self.needs_reload = true;
    }

    fn reload_trash(&mut self) {
        let entries = ops::list_trash();
        // The list shows the original name (what someone recognises) and the
        // path it was deleted from; the parked name is only an implementation
        // detail of the trash.
        let items: Vec<Item> = entries
            .iter()
            .map(|entry| Item {
                name: entry
                    .original
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| entry.parked_name.clone()),
                path: entry.parked.clone(),
                is_dir: entry.is_dir,
                size: entry.size,
                modified: Some(deleted_seconds(&entry.deleted)),
            })
            .collect();
        if env::var_os("AURORA_FILES_DUMP_TRASH").is_some() {
            // Test-only evidence: the rendered strings for the DeleteDate
            // column and the centred status phrase, so a capture script can
            // assert local wall time and singular/plural without OCR.
            let now = SystemTime::now();
            for item in &items {
                let stamp = item
                    .modified
                    .map(|seconds| {
                        format_time(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds), now)
                    })
                    .unwrap_or_default();
                eprintln!("trash-row {} {stamp}", item.name);
            }
            eprintln!(
                "trash-status {}",
                files::one(files::Key::TrashItems, items_phrase(items.len()))
            );
        }
        let selected: Vec<PathBuf> = self
            .browser
            .selected_items()
            .into_iter()
            .map(|item| item.path.clone())
            .collect();
        self.browser.set_items(items);
        self.browser.selection_mut().clear();
        for path in selected {
            if let Some(index) = self
                .browser
                .items()
                .iter()
                .position(|item| item.path == path)
            {
                self.browser.selection_mut().toggle(index);
            }
        }
        self.trash_view = Some(
            entries
                .into_iter()
                .map(|entry| (entry.parked.clone(), entry))
                .collect(),
        );
        self.update_title();
        self.window.commit();
    }

    fn operate_on_trash_selection(
        &mut self,
        operation: fn(&TrashEntry) -> ops::Report,
        success_label: files::Key,
    ) {
        let Some(entries) = self.trash_view.as_ref() else {
            return;
        };
        // Sort order can change independently of the trash records. Resolve
        // the current selection by the parked paths before acting on it.
        let selected = self.browser.selected_items();
        if selected.is_empty() {
            return;
        }
        let mut done = 0;
        let mut failure = None;
        for item in selected {
            let Some(entry) = entries.get(&item.path) else {
                continue;
            };
            let report = operation(entry);
            if report.ok() {
                done += 1;
            } else if failure.is_none() {
                failure = report.failed.into_iter().next();
            }
        }
        self.status = if done > 0 {
            files::one(success_label, done)
        } else {
            String::new()
        };
        self.error = failure
            .map(|(path, reason)| files::two(files::Key::ErrorPath, path.display(), reason))
            .unwrap_or_default();
        self.browser.selection_mut().clear();
        self.needs_reload = true;
    }

    fn restore_selection(&mut self) {
        self.operate_on_trash_selection(ops::restore, files::Key::RestoredItems);
    }

    fn delete_selection_permanently(&mut self) {
        self.operate_on_trash_selection(ops::delete_permanently, files::Key::DeletedItems);
    }

    fn empty_trash(&mut self) {
        let report = ops::empty_trash();
        self.status = files::one(files::Key::EmptiedTrash, report.done.len());
        self.error = report
            .failed
            .first()
            .map(|(path, reason)| files::two(files::Key::ErrorPath, path.display(), reason))
            .unwrap_or_default();
        self.browser.selection_mut().clear();
        self.needs_reload = true;
    }

    fn update_title(&mut self) {
        let name = if self.trash_view.is_some() {
            files::t(files::Key::PlaceTrash).to_string()
        } else if let Some(label) = self.collection_label() {
            files::t(label).to_string()
        } else {
            self.directory.file_name().map_or_else(
                || self.directory.display().to_string(),
                |name| name.to_string_lossy().to_string(),
            )
        };
        self.window.set_title(files::two(
            files::Key::WindowTitle,
            files::t(files::Key::AppName),
            name,
        ));
        self.window.commit();
    }

    /// Navigate to `path`, recording it in the history.
    fn navigate(&mut self, path: PathBuf) {
        self.browser.history_mut().visit(path);
        self.sync_location();
    }

    fn sync_location(&mut self) {
        self.trash_view = None;
        if let Location::Directory(path) = self.browser.history().current() {
            self.directory.clone_from(path);
        }
        self.browser.selection_mut().clear();
        self.needs_reload = true;
    }

    fn collection_label(&self) -> Option<files::Key> {
        if self.trash_view.is_some() {
            return None;
        }
        match self.browser.history().current() {
            Location::Recent => Some(files::Key::PlaceRecent),
            Location::Starred => Some(files::Key::PlaceStarred),
            Location::Directory(_) => None,
        }
    }

    fn open_collection(&mut self, location: Location) {
        self.browser.history_mut().visit_location(location);
        self.sync_location();
    }

    fn reload_collection(&mut self) {
        let places = aurora_common::settings::FilePlaces::load();
        let recent = matches!(self.browser.history().current(), Location::Recent);
        let paths: Vec<_> = if recent {
            let mut visits: Vec<_> = places
                .recent
                .into_iter()
                .map(|item| (item.path, Some(item.opened)))
                .collect();
            visits.extend(
                aurora_apps::launcher::load_recent(200)
                    .into_iter()
                    .map(|item| (item.path, item.opened)),
            );
            // Preserve each source's order when visits have the same timestamp
            // or when an old XBEL entry lacks one.
            visits.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
            visits.into_iter().map(|(path, _)| path).collect()
        } else {
            places.starred
        };
        let mut seen = std::collections::HashSet::new();
        let items: Vec<_> = paths
            .into_iter()
            .filter_map(|path| {
                if !path.is_absolute() || !seen.insert(path.clone()) {
                    return None;
                }
                let metadata = path.metadata().ok()?;
                if recent && !metadata.is_file() {
                    return None;
                }
                Some(Item {
                    name: path.file_name()?.to_string_lossy().into_owned(),
                    path,
                    is_dir: metadata.is_dir(),
                    size: metadata.len(),
                    modified: metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map(|time| time.as_secs()),
                })
            })
            .collect();
        self.browser.selection_mut().clear();
        if recent {
            self.browser.set_ordered_items(items);
        } else {
            self.browser.set_items(items);
        }
        self.offset = 0;
        self.status.clear();
        self.update_title();
        self.dump_state("collection");
        self.window.commit();
    }

    fn activate(&mut self, index: usize) {
        let Some(entry) = self.browser.item(index).cloned() else {
            return;
        };
        if entry.is_dir {
            self.navigate(entry.path);
            return;
        }
        let mime = aurora_apps::Registry::mime_of(&entry.path);
        let registry = aurora_apps::Registry::load();
        let default = registry.configured_default_app(&mime);
        // Files uses the built-in installers when the user has no default.
        if default.is_none()
            && (aurora_apps::PackageInstaller::for_path(&entry.path).is_some()
                || aurora_apps::is_truetype_path(&entry.path))
        {
            self.spawn_open(&entry.path, None);
            return;
        }
        self.error.clear();
        if let Some(app) = default {
            self.status = files::two(files::Key::OpeningWith, &entry.name, &app.name);
            self.spawn_open(&entry.path, Some(&app.id));
        } else {
            self.status.clear();
            self.picker = Some(Picker {
                path: entry.path,
                name: entry.name,
                candidates: external_candidates(&registry, &mime),
                mime,
                selected: 0,
            });
        }
    }

    /// Start `aurora-open`. `with` forces a specific application id.
    fn spawn_open(&mut self, path: &std::path::Path, with: Option<&str>) {
        let open = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|directory| directory.join("aurora-open")))
            .filter(|candidate| candidate.is_file())
            .unwrap_or_else(|| PathBuf::from("aurora-open"));
        let mut command = Command::new(open);
        if let Some(app_id) = with {
            command.arg("--with").arg(app_id);
        }
        match command.arg(path).spawn() {
            Ok(child) => {
                eprintln!("opened {} (pid {})", path.display(), child.id());
            }
            Err(err) => self.error = files::one(files::Key::OpenFailed, err),
        }
    }

    /// Act on the Open With dialog. `Choose(usize::MAX)` is the Open button,
    /// which uses the highlighted row.
    fn handle_picker(&mut self, action: PickerAction) {
        if self.chooser_only {
            match action {
                PickerAction::Cancel => self.exit = true,
                PickerAction::Choose(usize::MAX) | PickerAction::Remember => {
                    if let Some(picker) = &self.picker
                        && let Some((id, _)) = picker.candidates.get(picker.selected)
                    {
                        println!("{id}");
                        self.exit = true;
                    }
                }
                PickerAction::Choose(index) => {
                    if let Some(picker) = &mut self.picker {
                        picker.selected = index;
                    }
                }
            }
            return;
        }
        // Copy what the decision needs out of the dialog first: the branches
        // below assign to the picker and call other mutable methods.
        let Some((name, candidates, selected)) = self.picker.as_ref().map(|picker| {
            (
                picker.name.clone(),
                picker.candidates.clone(),
                picker.selected,
            )
        }) else {
            return;
        };
        let path = match self.picker.as_ref() {
            Some(picker) => picker.path.clone(),
            None => return,
        };
        match action {
            PickerAction::Choose(index) => {
                let index = if index == usize::MAX {
                    selected
                } else {
                    if index < candidates.len()
                        && let Some(picker) = self.picker.as_mut()
                    {
                        picker.selected = index;
                    }
                    return;
                };
                let Some((app_id, app_name)) = candidates.get(index).cloned() else {
                    return;
                };
                self.picker = None;
                self.status = files::two(files::Key::OpeningWith, &name, &app_name);
                self.spawn_open(&path, Some(&app_id));
            }
            PickerAction::Remember => {
                let Some((app_id, app_name)) = candidates.get(selected).cloned() else {
                    return;
                };
                self.set_default(&app_id);
                self.picker = None;
                self.status = files::two(files::Key::OpeningWith, &name, &app_name);
                self.spawn_open(&path, Some(&app_id));
            }
            PickerAction::Cancel => {
                self.picker = None;
                self.status.clear();
            }
        }
    }

    /// Remember the picked application as the default for its type.
    fn set_default(&mut self, app_id: &str) {
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        match aurora_apps::Registry::set_default(&picker.mime, app_id) {
            Ok(path) => {
                self.status = files::two(files::Key::DefaultNowOpens, &picker.name, &picker.mime);
                eprintln!(
                    "saved default {} for {} in {}",
                    app_id,
                    picker.mime,
                    path.display()
                );
            }
            Err(err) => self.error = files::one(files::Key::DefaultSaveFailed, err),
        }
    }

    fn go_parent(&mut self) {
        if self.collection_label().is_some() || self.trash_view.is_some() {
            self.go_back();
        } else if self.browser.history_mut().parent().is_some() {
            self.sync_location();
        }
    }

    fn go_home(&mut self) {
        if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
            self.navigate(home);
        }
    }

    /// Where a sidebar place points.
    ///
    /// The design's sidebar lists 下载 / 图片 / 文稿, which are XDG user
    /// directories. This reads `user-dirs.dirs` rather than assuming the
    /// English names, because a localised system stores 下载 as `~/Téléchargements`
    /// — and it falls back to the English path when the file is absent, which
    /// is the case in a bare container.
    fn directory_of(&self, place: Place) -> PathBuf {
        let home = self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
        let key = match place {
            Place::Downloads => "XDG_DOWNLOAD_DIR",
            Place::Pictures => "XDG_PICTURES_DIR",
            Place::Documents => "XDG_DOCUMENTS_DIR",
            _ => return home,
        };
        user_directory(key).unwrap_or_else(|| {
            let name = match place {
                Place::Downloads => "Downloads",
                Place::Pictures => "Pictures",
                _ => "Documents",
            };
            home.join(name)
        })
    }

    /// Back/forward move through the history without recording a new entry.
    fn go_back(&mut self) {
        if self.trash_view.is_some() {
            self.leave_trash();
        } else if self.browser.history_mut().back().is_some() {
            self.sync_location();
        }
    }

    fn go_forward(&mut self) {
        if self.trash_view.is_none() && self.browser.history_mut().forward().is_some() {
            self.sync_location();
        }
    }

    // prototype.html .files-toolbar, .files-head, .frow and .files-status.
    fn px(&self, value: i32) -> i32 {
        (value as f32 * self.text_size.factor()).round() as i32
    }

    fn style(&self, font: f32, line: f32, family: &'static str) -> TextStyle {
        let factor = self.text_size.factor();
        TextStyle::new(font * factor, line * factor, family)
    }

    fn large_grid(&self) -> bool {
        self.text_size != TextSize::Normal
            && self.trash_view.is_none()
            && self.collection_label().is_none()
            && self.browser.mode() == ViewMode::Grid
    }

    fn grid_columns(&self) -> usize {
        ((self.width as i32 - SIDEBAR - 48 + GRID_GAP) / (self.px(GRID_ITEM) + GRID_GAP))
            .clamp(1, 12) as usize
    }

    fn ensure_visible(&mut self, visible_rows: usize) {
        let Some(primary) = self.browser.selection().primary() else {
            return;
        };
        if self.large_grid() {
            let columns = self.grid_columns();
            let selected_row = primary / columns;
            let first = self.offset / columns;
            let row = first
                .min(selected_row)
                .max(selected_row.saturating_add(1).saturating_sub(visible_rows));
            self.offset = row * columns;
            return;
        }
        if primary < self.offset {
            self.offset = primary;
        }
        if visible_rows > 0 && primary >= self.offset + visible_rows {
            self.offset = primary + 1 - visible_rows;
        }
    }

    /// Visible rows in the current view, excluding the header and status bar.
    fn visible_rows(&self) -> usize {
        let available = self.height as i32 - self.px(TOOLBAR) - self.px(STATUS_BAR);
        if self.large_grid() {
            return ((available - 20 + GRID_GAP) / (self.px(GRID_ITEM) + GRID_GAP)).max(1) as usize;
        }
        ((available - self.px(COLUMN_HEADER)) / self.px(ROW_HEIGHT)).max(1) as usize
    }

    fn visible_page(&self) -> isize {
        let columns = if self.large_grid() {
            self.grid_columns()
        } else {
            1
        };
        (columns * self.visible_rows()) as isize
    }

    /// Copy or cut the current selection into the browser's clipboard.
    fn set_clipboard(&mut self, cut: bool) {
        if self.trash_view.is_some() {
            return;
        }
        let paths: Vec<PathBuf> = self
            .browser
            .selected_items()
            .into_iter()
            .map(|item| item.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        self.status = if cut {
            files::one(files::Key::CutItems, paths.len())
        } else {
            files::one(files::Key::CopiedItems, paths.len())
        };
        self.browser.set_clipboard(paths, cut);
    }

    /// Paste the clipboard into the current directory.
    fn paste(&mut self) {
        if self.trash_view.is_some() {
            return;
        }
        let (paths, cut) = self.browser.clipboard();
        if paths.is_empty() {
            return;
        }
        let paths = paths.to_vec();
        let conflicts = self.browser.paste_conflicts(&self.directory);
        // Collisions are resolved by renaming, so only a self-nesting copy is a
        // hard stop; `paste_conflicts` reports both, and the copy code itself
        // refuses the nesting case.
        let report = if cut {
            ops::move_into(&paths, &self.directory)
        } else {
            ops::copy_into(&paths, &self.directory)
        };
        self.status = if report.done.is_empty() && !report.ok() {
            String::new()
        } else if conflicts.is_empty() {
            files::one(files::Key::PastedItems, report.done.len())
        } else {
            files::two(
                files::Key::PastedRenamed,
                report.done.len(),
                conflicts.len(),
            )
        };
        if !report.ok() {
            self.error = report
                .failed
                .first()
                .map(|(path, reason)| files::two(files::Key::ErrorPath, path.display(), reason))
                .unwrap_or_default();
        }
        if report.ok() && cut {
            self.browser.clear_clipboard();
        }
        self.needs_reload = true;
    }

    /// Trash the selection.
    fn trash_selection(&mut self) {
        let paths: Vec<PathBuf> = self
            .browser
            .selected_items()
            .into_iter()
            .map(|item| item.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        let report = ops::trash_all(&paths);
        self.status = if report.done.is_empty() && !report.ok() {
            String::new()
        } else {
            files::one(files::Key::TrashedItems, report.done.len())
        };
        if !report.ok() {
            self.error = report
                .failed
                .first()
                .map(|(path, reason)| files::two(files::Key::ErrorPath, path.display(), reason))
                .unwrap_or_default();
        }
        self.needs_reload = true;
    }

    /// The paths of the current selection, for a drag.
    fn selected_paths(&self) -> Vec<PathBuf> {
        self.browser
            .selected_items()
            .into_iter()
            .map(|item| item.path.clone())
            .collect()
    }

    /// Headless drag hook: `AURORA_FILES_DRAG=<source>-><folder>`.
    ///
    /// Runs after the first frame, when the row regions exist. It arms the drag
    /// on the source item and moves the pointer over the target folder through
    /// the same fields the pointer handler writes, so the rendered highlight and
    /// label come from the real drag code. With `AURORA_FILES_DRAG_DROP=1` it
    /// also releases there, exercising `drop_drag` and the move.
    ///
    /// Returns whether it changed anything, so the caller can redraw.
    fn apply_drag_hook(&mut self) -> bool {
        self.hook_applied = true;
        let Some(spec) = self.test_drop.take() else {
            return false;
        };
        let Some((source, target_name)) = spec.split_once("->") else {
            self.error = format!("AURORA_FILES_DRAG needs source->target, got {spec}");
            return true;
        };
        let Some(source_index) = self
            .browser
            .items()
            .iter()
            .position(|item| item.name == source)
        else {
            self.error = format!("AURORA_FILES_DRAG: no {source} in the listing");
            return true;
        };
        // A folder name drops into that row; the sidebar entries have no row,
        // so they are addressed by name.
        let (target, region) = if target_name == "trash" {
            (
                DropTarget::Trash,
                self.regions
                    .iter()
                    .find(|(_, action)| matches!(action, Action::Place(Place::Trash)))
                    .cloned(),
            )
        } else if target_name == "home" {
            (
                DropTarget::Home,
                self.regions
                    .iter()
                    .find(|(_, action)| matches!(action, Action::Place(Place::Home)))
                    .cloned(),
            )
        } else {
            let Some(folder_index) = self
                .browser
                .items()
                .iter()
                .position(|item| item.name == target_name && item.is_dir)
            else {
                self.error = format!("AURORA_FILES_DRAG: no folder {target_name} in the listing");
                return true;
            };
            (
                DropTarget::Folder(folder_index),
                self.regions
                    .iter()
                    .find(|(_, action)| {
                        matches!(action, Action::Row(index) if *index == folder_index)
                    })
                    .cloned(),
            )
        };
        // The point inside the target, used for the highlight and the drop.
        let Some((region, _)) = region else {
            self.error = "AURORA_FILES_DRAG: the target has no region".to_string();
            return true;
        };
        let point = (
            region.x + region.width * 0.5,
            region.y + region.height * 0.5,
        );
        self.browser.selection_mut().click(source_index);
        self.drag = Some(Drag {
            paths: vec![self.browser.items()[source_index].path.clone()],
            origin: (point.0 - 40.0, point.1 - 60.0),
            current: point,
            active: true,
            target: Some(target),
            // The hook has no pointer press, so it has no serial the
            // compositor would accept for `start_drag`.
            press_serial: None,
        });
        if env::var_os("AURORA_FILES_DRAG_DROP").is_some()
            && let Some(drag) = self.drag.take()
        {
            self.drop_drag(drag);
        }
        true
    }

    /// Headless hover hook: `AURORA_FILES_HOVER=<row name>` or a sidebar
    /// place (`home`, `recent`, `downloads`, `pictures`, `documents`, `trash`).
    ///
    /// Runs after the first frame so the capture shows the same card
    /// background a real pointer produces, without a synthetic pointer.
    fn apply_hover_hook(&mut self) -> bool {
        self.hover_applied = true;
        let Some(spec) = self.test_hover.take() else {
            return false;
        };
        if let Some(index) = spec
            .strip_prefix("menu:")
            .and_then(|index| index.parse::<usize>().ok())
        {
            self.hover = self
                .context
                .as_ref()
                .and_then(|menu| menu.items.get(index).copied())
                .map(Hover::Menu);
            return self.hover.is_some();
        }
        self.hover = match spec.as_str() {
            "home" => Some(Hover::Place(Place::Home)),
            "recent" => Some(Hover::Place(Place::Recent)),
            "starred" => Some(Hover::Place(Place::Starred)),
            "downloads" => Some(Hover::Place(Place::Downloads)),
            "pictures" => Some(Hover::Place(Place::Pictures)),
            "documents" => Some(Hover::Place(Place::Documents)),
            "trash" => Some(Hover::Place(Place::Trash)),
            // The empty/error card buttons; a capture compares the button
            // fill with the un-hovered card.
            "state:retry" => Some(Hover::State(StateAction::Retry)),
            "state:home" => Some(Hover::State(StateAction::Home)),
            "state:new-folder" => Some(Hover::State(StateAction::NewFolder)),
            name => self
                .browser
                .items()
                .iter()
                .position(|item| item.name == name)
                .map(Hover::Row),
        };
        true
    }

    /// Headless context-menu hook: `AURORA_FILES_MENU=trash|item|empty`.
    ///
    /// Opens the same menu the right-click handler builds, at a fixed point
    /// inside the window, so a capture can assert the translated verbs (the
    /// trash menu is the only place restore/permanent-delete appear).
    fn apply_menu_hook(&mut self) -> bool {
        self.menu_applied = true;
        let Some(spec) = self.test_menu.take() else {
            return false;
        };
        let menu = match spec.as_str() {
            "trash" => Some(ContextMenu::trash(240.0, 120.0, Some(0))),
            "item" => Some(ContextMenu::new(240.0, 120.0, Some(0), false)),
            "empty" => Some(ContextMenu::new(240.0, 120.0, None, true)),
            _ => None,
        };
        let opened = menu.is_some();
        self.context = menu;
        opened
    }

    /// Headless dialog hook: `AURORA_FILES_DIALOG=new|rename|picker`.
    ///
    /// Opens the prompt or Open With dialog the click path would open, so a
    /// light-theme capture can show the themed chrome without a pointer.
    fn apply_dialog_hook(&mut self) -> bool {
        self.dialog_applied = true;
        let Some(spec) = self.test_dialog.take() else {
            return false;
        };
        match spec.as_str() {
            "new" => self.begin_new_folder(),
            "rename" => self.begin_rename(),
            "picker" => {
                self.picker = Some(Picker {
                    path: self.directory.join("README.md"),
                    name: "README.md".to_string(),
                    mime: "text/markdown".to_string(),
                    candidates: vec![("org.aurora.Editor".to_string(), "Text Editor".to_string())],
                    selected: 0,
                });
            }
            _ => return false,
        }
        true
    }

    /// Headless click hook: `AURORA_FILES_CLICK=retry|home|new-folder`.
    ///
    /// The state-card buttons are only reachable by aiming a pointer at the
    /// centred card, which a headless capture cannot do. The hook looks the
    /// button up by its laid-out region (so a missing or misplaced button is
    /// a failure, not a silently skipped click) and then runs the same
    /// [`Self::run_state_action`] the pointer handler calls.
    fn apply_click_hook(&mut self) -> bool {
        self.click_applied = true;
        let Some(spec) = self.test_click.take() else {
            return false;
        };
        let wanted = match spec.as_str() {
            "retry" => StateAction::Retry,
            "home" => StateAction::Home,
            "new-folder" => StateAction::NewFolder,
            _ => {
                eprintln!("files-state click unknown={spec}");
                return false;
            }
        };
        let available: Vec<&str> = self
            .regions
            .iter()
            .filter_map(|(_, action)| match action {
                Action::State(action) => Some(match action {
                    StateAction::Retry => "retry",
                    StateAction::Home => "home",
                    StateAction::NewFolder => "new-folder",
                }),
                _ => None,
            })
            .collect();
        let actions = if available.is_empty() {
            "none".to_string()
        } else {
            available.join(",")
        };
        eprintln!("files-state-actions {actions}");
        if !self
            .regions
            .iter()
            .any(|(_, action)| matches!(action, Action::State(state) if *state == wanted))
        {
            return false;
        }
        self.run_state_action(wanted);
        if self.needs_reload {
            self.needs_reload = false;
            self.reload();
        }
        self.dump_state("click");
        true
    }

    /// Run one of the empty/error card's buttons.
    fn run_state_action(&mut self, action: StateAction) {
        match action {
            StateAction::Retry => self.needs_reload = true,
            StateAction::Home => {
                self.leave_trash();
                self.go_home();
            }
            StateAction::NewFolder => self.begin_new_folder(),
        }
    }

    /// Test-only evidence for the state capture script: the directory and
    /// the state the window will paint, plus the exact translated strings a
    /// text assertion would otherwise need OCR for.
    fn dump_state(&self, reason: &str) {
        if env::var_os("AURORA_FILES_DUMP_STATE").is_none() {
            return;
        }
        let error = match &self.load_error {
            None => "ok",
            Some(load) => match load.kind {
                ErrorKind::PermissionDenied => "permission-denied",
                ErrorKind::NotFound => "not-found",
                ErrorKind::NotADirectory => "not-directory",
                _ => "other",
            },
        };
        let prompt = match self.prompt.as_ref().map(|prompt| prompt.kind) {
            Some(PromptKind::NewFolder) => "new-folder",
            Some(PromptKind::Rename(_)) => "rename",
            None => "none",
        };
        eprintln!(
            "files-state {reason} directory={} error={error} prompt={prompt} items={}",
            self.directory.display(),
            self.browser.items().len(),
        );
        if let Some(load) = &self.load_error {
            eprintln!(
                "files-error-title {}",
                files::t(files::Key::ErrorLocationTitle)
            );
            eprintln!("files-error-body {}", error_body(load));
        }
    }

    fn drop_target_at(&self, x: f64, y: f64) -> Option<DropTarget> {
        if self.trash_view.is_some() {
            return None;
        }
        let action = self
            .regions
            .iter()
            .find(|(region, _)| region.contains(x, y))
            .map(|(_, action)| action.clone())?;
        match action {
            Action::Row(index) if self.browser.item(index).is_some_and(|item| item.is_dir) => {
                Some(DropTarget::Folder(index))
            }
            Action::Place(Place::Home) => Some(DropTarget::Home),
            Action::Place(Place::Trash) => Some(DropTarget::Trash),
            _ => None,
        }
    }

    /// The y of the first list/grid item, mirroring the draw code.
    fn list_top(&self) -> i32 {
        if self.browser.mode() == ViewMode::Grid {
            self.px(TOOLBAR) + 8
        } else {
            self.px(TOOLBAR) + self.px(COLUMN_HEADER)
        }
    }

    /// Where an offer from another application would be copied.
    ///
    /// A folder row under the pointer wins, then the sidebar's Home, and
    /// anywhere else in the list body means the directory the window shows —
    /// the target a drop on empty space uses. The sidebar, toolbar and status
    /// bar are refused, and the trash view accepts nothing: an external drop
    /// must never delete or park a file the window does not own.
    fn external_target_at(&self, x: f64, y: f64) -> Option<ExternalTarget> {
        if self.trash_view.is_some()
            || self.load_error.is_some()
            || self.collection_label().is_some()
        {
            // An unreadable directory cannot accept a copy either: the error
            // card is not a drop surface, and writing into it would fail after
            // the transfer started.
            return None;
        }
        if let Some((_, action)) = self
            .regions
            .iter()
            .find(|(region, _)| region.contains(x, y))
        {
            match action {
                Action::Row(index) => {
                    return if self.browser.item(*index).is_some_and(|item| item.is_dir) {
                        Some(ExternalTarget::Folder(*index))
                    } else {
                        // Dropping on a file means "into this folder", not
                        // "onto the file"; most desktops behave this way.
                        Some(ExternalTarget::Current)
                    };
                }
                Action::Place(
                    place @ (Place::Home | Place::Downloads | Place::Pictures | Place::Documents),
                ) => return Some(ExternalTarget::Place(*place)),
                _ => return None,
            }
        }
        let height = i32::try_from(self.height).unwrap_or(i32::MAX);
        let list_top = self.list_top();
        if x >= f64::from(SIDEBAR)
            && y >= f64::from(list_top)
            && y < f64::from((height - self.px(STATUS_BAR)).max(list_top))
        {
            Some(ExternalTarget::Current)
        } else {
            None
        }
    }

    /// The directory an external target writes into.
    fn external_destination(&self, target: ExternalTarget) -> Option<PathBuf> {
        match target {
            ExternalTarget::Current => Some(self.directory.clone()),
            // The listing can change between enter and drop (a refresh from
            // settings); a target that no longer names a folder is refused
            // rather than written to a stale path.
            ExternalTarget::Folder(index) => self
                .browser
                .item(index)
                .filter(|item| item.is_dir)
                .map(|item| item.path.clone()),
            ExternalTarget::Place(Place::Home) => self.home.clone(),
            ExternalTarget::Place(place) => Some(self.directory_of(place)),
        }
    }

    /// A test-readable name for the target, used by the drop log.
    fn external_target_name(&self, target: Option<ExternalTarget>) -> String {
        match target {
            None => "none".to_string(),
            Some(ExternalTarget::Current) => "current".to_string(),
            Some(ExternalTarget::Place(Place::Home)) => "home".to_string(),
            Some(ExternalTarget::Place(Place::Downloads)) => "downloads".to_string(),
            Some(ExternalTarget::Place(Place::Pictures)) => "pictures".to_string(),
            Some(ExternalTarget::Place(Place::Documents)) => "documents".to_string(),
            Some(ExternalTarget::Place(_)) => "place".to_string(),
            Some(ExternalTarget::Folder(index)) => self
                .browser
                .item(index)
                .map(|item| format!("folder:{}", item.name))
                .unwrap_or_else(|| "folder:?".to_string()),
        }
    }

    /// Pick the mime type an offer should be accepted with.
    ///
    /// `text/uri-list` is the standard form and wins; `text/plain` is the
    /// fallback terminals and simple viewers offer. Anything else is refused,
    /// which is what lets the compositor cancel the drop instead of sending a
    /// payload the file manager cannot interpret.
    fn offer_mime(offer: &DragOffer) -> Option<String> {
        offer.with_mime_types(preferred_drop_mime)
    }

    /// Accept or refuse the active external offer for a pointer position.
    fn refresh_external_offer(&mut self, x: f64, y: f64) -> bool {
        let target = self.external_target_at(x, y);
        let Some(external) = self.external_drop.as_mut() else {
            return false;
        };
        let changed = external.target != target;
        external.target = target;
        if let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|device| device.data().drag_offer())
        {
            match target {
                Some(_) => offer.accept_mime_type(offer.serial, Some(external.mime.clone())),
                None => offer.accept_mime_type(offer.serial, None),
            }
            // Copy, never move: the file belongs to another application and a
            // drop must not delete it. The same-file-system shortcut the
            // in-window move uses would require knowing the source is local
            // and safe to remove, which an external offer cannot promise.
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
        changed
    }

    /// Turn a received drop into a background copy.
    fn begin_external_copy(&mut self, external: ExternalDrop) -> bool {
        let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|device| device.data().drag_offer())
        else {
            self.external_drop = None;
            return false;
        };
        let Some(target) = external.target else {
            offer.accept_mime_type(offer.serial, None);
            offer.finish();
            offer.destroy();
            self.dnd_log("external-drop-no-target");
            self.external_drop = None;
            return false;
        };
        let Some(destination) = self.external_destination(target) else {
            offer.accept_mime_type(offer.serial, None);
            offer.finish();
            offer.destroy();
            self.dnd_log("external-drop-stale-target");
            self.external_drop = None;
            return false;
        };
        let pipe = match offer.receive(external.mime.clone()) {
            Ok(pipe) => pipe,
            Err(err) => {
                self.dnd_log(&format!("external-drop-receive-failed {err}"));
                self.error = files::two(files::Key::ErrorPath, destination.display(), err);
                offer.finish();
                offer.destroy();
                self.external_drop = None;
                return false;
            }
        };
        let id = self.next_drop_id;
        self.next_drop_id += 1;
        self.dnd_log(&format!(
            "external-drop {} {}",
            external.mime,
            self.external_target_name(Some(target))
        ));
        // The offer must outlive the worker: `finish` tells the source the
        // drop completed, and the protocol requires that call for a dropped
        // offer. It is sent from the UI thread when the result arrives.
        self.pending_drops.push((id, offer));
        self.external_drop = None;
        let sender = self.drop_sender.clone();
        std::thread::spawn(move || {
            let result = read_drop_pipe(pipe).and_then(|payload| {
                if !destination.is_dir() {
                    return Err(format!("{} is not a folder", destination.display()));
                }
                let text = String::from_utf8_lossy(&payload);
                let paths = parse_drop_payload(&external.mime, &text);
                if paths.is_empty() {
                    return Err("the drop contained no local files".to_string());
                }
                Ok(copy_drop_sources(paths, &destination))
            });
            let _ = sender.send(DropOutcome {
                id,
                destination,
                result,
            });
        });
        true
    }

    /// Apply a finished background copy on the UI thread.
    fn apply_drop_outcome(&mut self, qh: &QueueHandle<Self>, outcome: DropOutcome) {
        if let Some(index) = self
            .pending_drops
            .iter()
            .position(|(id, _)| *id == outcome.id)
        {
            let (_, offer) = self.pending_drops.remove(index);
            // The data has been read; finish the offer and let the source
            // receive `dnd_finished`, then destroy the dropped offer (SCTK
            // leaves ownership to the client after a drop).
            offer.finish();
            offer.destroy();
            self.dnd_log(&format!("external-finish {}", outcome.id));
        }
        // `reload` clears the transient status/error lines, so the listing is
        // refreshed first and the outcome written afterwards.
        let copied = matches!(&outcome.result, Ok(report) if !report.done.is_empty());
        if self.needs_reload || copied {
            self.needs_reload = false;
            self.reload();
        }
        match outcome.result {
            Ok(report) => {
                self.dnd_log(&format!(
                    "external-copied {} {}",
                    report.done.len(),
                    outcome.destination.display()
                ));
                self.status = if report.done.is_empty() && !report.ok() {
                    String::new()
                } else {
                    files::one(files::Key::CopiedItems, report.done.len())
                };
                self.error = report
                    .failed
                    .first()
                    .map(|(path, reason)| files::two(files::Key::ErrorPath, path.display(), reason))
                    .unwrap_or_default();
            }
            Err(reason) => {
                self.dnd_log(&format!("external-failed {reason}"));
                self.status.clear();
                self.error =
                    files::two(files::Key::ErrorPath, outcome.destination.display(), reason);
            }
        }
        self.redraw(qh);
    }

    /// Finish a drag: move the paths onto the target under the pointer.
    fn drop_drag(&mut self, drag: Drag) {
        let Some(target) = drag.target else {
            self.status = files::t(files::Key::NothingToDrop).to_string();
            return;
        };
        // Dropping on the trash is the pointer form of the Delete key.
        if target == DropTarget::Trash {
            let report = ops::trash_all(&drag.paths);
            self.status = if report.done.is_empty() && !report.ok() {
                String::new()
            } else {
                files::one(files::Key::TrashedItems, report.done.len())
            };
            if !report.ok() {
                self.error = report
                    .failed
                    .first()
                    .map(|(path, reason)| files::two(files::Key::ErrorPath, path.display(), reason))
                    .unwrap_or_default();
            }
            if !report.done.is_empty() {
                self.needs_reload = true;
            }
            return;
        }
        let destination = match target {
            DropTarget::Folder(index) => match self.browser.item(index) {
                Some(item) => item.path.clone(),
                None => return,
            },
            DropTarget::Home => match self.home.clone() {
                Some(home) => home,
                None => return,
            },
            // Handled above.
            DropTarget::Trash => return,
        };
        // Dropping into the folder the files already live in is a no-op;
        // reporting "Moved 0" would just be confusing.
        if destination == self.directory {
            return;
        }
        let report = ops::move_into(&drag.paths, &destination);
        self.status = if report.done.is_empty() && !report.ok() {
            String::new()
        } else {
            let folder = destination.file_name().map_or_else(
                || destination.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            files::two(files::Key::MovedItems, report.done.len(), folder)
        };
        if !report.ok() {
            self.error = report
                .failed
                .first()
                .map(|(path, reason)| files::two(files::Key::ErrorPath, path.display(), reason))
                .unwrap_or_default();
        }
        // The moved items left this listing, whichever target they went to.
        if !report.done.is_empty() {
            self.needs_reload = true;
        }
    }

    /// Turn the armed in-window drag into a real `wl_data_device` drag.
    ///
    /// Called when the pointer leaves the window. The compositor's DnD grab
    /// then owns the pointer and reports motion and drops back through
    /// `wl_data_device`; [`Self::drop_target_at`] keeps the legacy
    /// folder/Home/Trash targets working if the pointer comes back, and
    /// [`Self::drop_performed`] finishes the offer, runs the same `drop_drag`
    /// code and destroys the source. A drag that never leaves the window
    /// creates no source at all, so the pure in-window path is untouched.
    fn begin_external_drag(&mut self, qh: &QueueHandle<Self>) {
        if self.drag_source.is_some() {
            return;
        }
        let Some(drag) = self.drag.as_ref() else {
            return;
        };
        // A leave before the pointer moved 8 px is still a click; only a
        // drag that crossed the threshold may become a source.
        if !drag.active {
            return;
        }
        let Some(serial) = drag.press_serial else {
            // The headless hook has no press serial, and a compositor would
            // reject a fabricated one.
            return;
        };
        let Some(label) = self.drag_label() else {
            return;
        };
        if self.data_device.is_none() {
            return;
        }
        let icon = self.build_drag_icon(qh, &label);
        let Some(device) = self.data_device.as_ref() else {
            return;
        };
        // Copy, not move: the source cannot know whether the destination is
        // another Aurora app or a foreign client, and a drop must never
        // delete the original. The in-window folder/Home/Trash paths still
        // move, because they never create a source.
        let source = self.data_device_manager.create_drag_and_drop_source(
            qh,
            ["text/uri-list", "text/plain"],
            DndAction::Copy,
        );
        source.start_drag(device, self.window.wl_surface(), icon.as_ref(), serial);
        if let Some(icon) = icon.as_ref() {
            // The compositor assigns the `dnd_icon` role in `start_drag`; the
            // commit is what makes the buffer available to it.
            icon.commit();
        }
        self.drag_source = Some(source);
        self.drag_icon = icon;
        self.dnd_log("source-start");
    }

    /// The drag card's text: the name of a single file, or a localized count.
    fn drag_label(&self) -> Option<String> {
        let drag = self.drag.as_ref()?;
        Some(if drag.paths.len() == 1 {
            drag.paths[0]
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            files::drag_items(drag.paths.len() as i64)
        })
    }

    /// Rasterize the small card the compositor draws under the pointer.
    ///
    /// It uses the same 26 px / 8 px-radius / 12 px-padding card and theme
    /// tokens as the in-window label, so a drag looks identical before and
    /// after it crosses the window edge. The surface offset places it
    /// below-right of the pointer, where the label sits inside the window.
    fn build_drag_icon(
        &mut self,
        qh: &QueueHandle<Self>,
        label: &str,
    ) -> Option<wl_surface::WlSurface> {
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let style = TextStyle::new(11.0, 16.0, "Inter").weight(TextWeight::MEDIUM);
        let text_width = self.text.measure_styled(label, style).ceil() as i32;
        let width = (text_width + 2 * DRAG_CARD_PADDING).clamp(40, 320);
        let height = DRAG_CARD_HEIGHT;
        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rounded_rect(
            0.0,
            0.0,
            width as f32,
            height as f32,
            DRAG_CARD_RADIUS,
            colour(theme.glass_strong),
        );
        canvas.stroke_rounded_rect(
            0.5,
            0.5,
            (width - 1) as f32,
            (height - 1) as f32,
            DRAG_CARD_RADIUS,
            colour(theme.hairline),
        );
        self.text.draw_styled(
            &mut canvas,
            label,
            DRAG_CARD_PADDING,
            (height - 16) / 2,
            (width - 2 * DRAG_CARD_PADDING) as f32,
            style,
            colour(theme.text),
        );

        let stride = width * 4;
        let (buffer, shm_canvas) = self
            .icon_pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .ok()?;
        canvas.write_argb8888(shm_canvas).ok()?;

        let surface = self.compositor_state.create_surface(qh);
        if buffer.attach_to(&surface).is_err() {
            surface.destroy();
            return None;
        }
        surface.offset(DRAG_ICON_OFFSET.0, DRAG_ICON_OFFSET.1);
        self.drag_icon_buffer = Some(buffer);
        Some(surface)
    }

    /// Destroy the source and icon of an external drag, keeping the in-window
    /// gesture state (used when a compositor refuses the drag).
    fn clear_drag_source(&mut self) {
        self.drag_source = None;
        self.drag_icon_buffer = None;
        if let Some(icon) = self.drag_icon.take() {
            icon.destroy();
        }
    }

    /// End the external drag and the in-window gesture it grew out of.
    fn finish_external_drag(&mut self) {
        self.clear_drag_source();
        self.drag = None;
        self.pending_click = None;
        self.last_click = None;
    }

    /// The bytes a destination may ask for. `text/uri-list` is the standard
    /// form (one `file://` URI per line); `text/plain` is the old path-per-line
    /// fallback that terminals and simple viewers accept.
    fn drag_payload(&self, mime: &str) -> Option<String> {
        let drag = self.drag.as_ref()?;
        match mime {
            "text/uri-list" => {
                let mut payload = String::new();
                for path in &drag.paths {
                    payload.push_str(&uri_for_path(path));
                    payload.push('\n');
                }
                Some(payload)
            }
            "text/plain" => Some(
                drag.paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        }
    }

    /// Test-only: append a line to `$AURORA_FILES_DND_LOG` from the code that
    /// actually starts, sends, drops or cancels a drag, so the integration
    /// script can assert the protocol state without OCR.
    fn dnd_log(&self, line: &str) {
        let Some(path) = env::var_os("AURORA_FILES_DND_LOG") else {
            return;
        };
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }

    /// Start a rename prompt for the primary selection.
    fn begin_rename(&mut self) {
        if self.trash_view.is_some() {
            return;
        }
        let Some(index) = self.browser.selection().primary() else {
            return;
        };
        let Some(item) = self.browser.item(index) else {
            return;
        };
        let mut input = TextInput::new().with_max_chars(255);
        input.set_text(item.name.clone());
        // Selecting the stem rather than the whole name matches what every
        // other file manager does, so typing replaces the name and keeps the
        // extension.
        self.prompt = Some(Prompt {
            kind: PromptKind::Rename(index),
            input,
        });
    }

    fn begin_new_folder(&mut self) {
        if self.trash_view.is_some() {
            return;
        }
        let mut input = TextInput::new().with_max_chars(255);
        // The placeholder is a real, editable default name, so it follows the
        // interface language like any other prompt label.
        input.set_text(files::t(files::Key::NewFolder).to_string());
        self.prompt = Some(Prompt {
            kind: PromptKind::NewFolder,
            input,
        });
    }

    /// Apply the prompt's value.
    fn submit_prompt(&mut self) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let value = prompt.input.text().trim().to_string();
        match prompt.kind {
            PromptKind::Rename(index) => {
                let Some(item) = self.browser.item(index) else {
                    return;
                };
                if let Some(error) = validate_name(&value) {
                    self.error = error;
                    return;
                }
                if value == item.name {
                    return;
                }
                let target = item.path.with_file_name(&value);
                if target.exists() {
                    self.error = files::one(files::Key::NameExists, &value);
                    return;
                }
                let report = ops::rename(&item.path, &value);
                if report.ok() {
                    self.status = files::one(files::Key::RenamedTo, &value);
                    self.error.clear();
                } else {
                    self.error = report
                        .failed
                        .first()
                        .map(|(path, reason)| {
                            files::two(files::Key::ErrorPath, path.display(), reason)
                        })
                        .unwrap_or_default();
                }
            }
            PromptKind::NewFolder => {
                // An empty prompt still means "create a folder" with the
                // localized default name, with the usual "(2)" suffix when
                // that name is taken.
                let value = if value.is_empty() {
                    free_folder_name(&self.directory, &files::t(files::Key::NewFolder))
                } else {
                    if let Some(error) = validate_name(&value) {
                        self.error = error;
                        return;
                    }
                    value
                };
                let path = self.directory.join(&value);
                match fs::create_dir(&path) {
                    Ok(()) => {
                        self.status = files::one(files::Key::FolderCreated, &value);
                        self.error.clear();
                    }
                    Err(err) => {
                        self.error = files::two(files::Key::FolderCreateFailed, &value, err);
                    }
                }
            }
        }
        self.needs_reload = true;
    }

    /// Draw one UI label the way the delivery does: `white-space:nowrap` plus
    /// `text-overflow:ellipsis`.
    ///
    /// `TextRenderer::draw` leaves SkParagraph's default word wrap in place,
    /// which turns an over-long file name into two lines inside a 37 px row.
    /// The rasterizing path sets `Wrap::None` and `Ellipsize::End(Lines(1))`
    /// (aurora-text `rasterize_styled`), so this is the one-line entry point
    /// for rows, headers, sidebar entries and the status bar.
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
        if max_width < 1.0 {
            return;
        }
        let bitmap = self
            .text
            .rasterize_styled(text, style, color.as_rgba(), max_width);
        canvas.blend_bitmap(&bitmap, x, y);
    }

    /// The width a line will actually occupy after the one-line limit.
    fn line_width(&mut self, text: &str, style: TextStyle, limit: f32) -> f32 {
        self.text
            .measure_styled(text, style)
            .min(limit.max(1.0))
            .ceil()
            .max(1.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_centered_line(
        &mut self,
        canvas: &mut RasterSurface,
        text: &str,
        center_x: i32,
        y: i32,
        limit: f32,
        style: TextStyle,
        color: TextColor,
    ) {
        let width = self.line_width(text, style, limit);
        let bitmap = self
            .text
            .rasterize_styled(text, style, color.as_rgba(), width);
        canvas.blend_bitmap(&bitmap, center_x - width as i32 / 2, y);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_right_line(
        &mut self,
        canvas: &mut RasterSurface,
        text: &str,
        right_x: i32,
        y: i32,
        limit: f32,
        style: TextStyle,
        color: TextColor,
    ) {
        let width = self.line_width(text, style, limit);
        let bitmap = self
            .text
            .rasterize_styled(text, style, color.as_rgba(), width);
        canvas.blend_bitmap(&bitmap, right_x - width as i32, y);
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        aurora_common::profile_scope!("files.draw");
        self.drawn_once = true;
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        self.feedback.sample(self.theme.reduce_motion);
        self.regions.clear();
        self.ime_cursor = None;
        let toolbar = self.px(TOOLBAR);
        let column_header = self.px(COLUMN_HEADER);
        let row_height = self.px(ROW_HEIGHT);
        let grid_item = self.px(GRID_ITEM);
        let status_bar = self.px(STATUS_BAR);
        let toolbar_button = self.px(24);
        let toolbar_y = (toolbar - toolbar_button) / 2;
        let scale = self.text_size.factor();
        let compact = scale > 1.0 && width <= 720;

        // The shared appearance tokens. Every colour on this window comes from
        // here, so switching to the light theme repaints the file manager
        // instead of leaving a black pane under a white titlebar.
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let background = colour(theme.surface);
        let sidebar = colour(theme.sidebar);
        let card = colour(theme.card());
        let text = colour(theme.text);
        let secondary = colour(theme.text_2);
        let tertiary = colour(theme.text_3);
        let accent = colour(theme.accent);
        let on_accent = colour(theme.on_accent);
        let danger = colour(theme.danger);
        let warning = colour(theme.warning);
        let accent_soft = colour(theme.accent_soft);
        let folder_tint = TextColor::rgba(warning.r(), warning.g(), warning.b(), 230);

        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, background);
        if self.chooser_only {
            self.draw_picker(&mut canvas, width, height);
            return self.present(canvas, width, height);
        }

        // ---- sidebar ------------------------------------------------------
        // `.files-side`: 178 px, three headed groups (收藏 / 位置 / 其他),
        // then the current path pinned 31 px above the bottom. The geometry
        // and the hit regions come from the same `sidebar::layout`.
        let unscrolled = sidebar::layout(height, scale, 0);
        let sidebar_extent = unscrolled
            .items
            .last()
            .map_or(0, |row| (row.rect.y + row.rect.height * 3.0) as i32 + 4);
        let max_scroll = (sidebar_extent + 6 - unscrolled.foot.y as i32).max(0);
        self.sidebar_scroll = self.sidebar_scroll.clamp(0, max_scroll);
        let sidebar_layout = if self.sidebar_scroll == 0 {
            unscrolled
        } else {
            sidebar::layout(height, scale, self.sidebar_scroll)
        };
        let dump = LayoutDump::from_env();
        if dump.enabled() {
            eprintln!(
                "files-layout width={width} height={height} text_size={} sidebar={SIDEBAR} toolbar={toolbar} header={column_header} row={row_height} status={status_bar} compact={compact} view={} selected={:?}",
                u16::from(self.text_size),
                if self.browser.mode() == ViewMode::Grid {
                    "grid"
                } else {
                    "list"
                },
                self.browser.selection().primary()
            );
            let content_x = sidebar_layout.sidebar.width as i32 + sidebar_layout.rule.width as i32;
            let content_w = (width - content_x).max(1);
            dump.rect(
                "files.row.0",
                Region::new(content_x, toolbar + column_header, content_w, row_height).rect(),
            );
        }
        if dump.enabled() && self.sidebar_dump_height != Some(height) {
            sidebar_layout.dump(&dump);
            self.sidebar_dump_height = Some(height);
        }
        canvas.fill_rect(
            0,
            0,
            sidebar_layout.sidebar.width as i32,
            sidebar_layout.height,
            sidebar,
        );
        canvas.fill_rect(
            sidebar_layout.rule.x as i32,
            0,
            sidebar_layout.rule.width as i32,
            sidebar_layout.height,
            colour(theme.hairline),
        );

        // Decode the seven alpha masks before the draw loop borrows the text
        // renderer mutably. The cache is per name/theme/size; tinting happens
        // at paint time so Recent and Starred keep clock/star, not a place
        // icon.
        let mut sidebar_masks = Vec::with_capacity(sidebar::Item::ALL.len());
        for item in sidebar::Item::ALL {
            sidebar_masks.push(load_sidebar_icon(
                &mut self.sidebar_icons,
                item.icon(),
                theme.dark,
                sidebar::ICON,
            ));
        }

        let group_keys = [
            files::Key::GroupFavorites,
            files::Key::GroupLocations,
            files::Key::GroupOther,
        ];
        for (title, key) in sidebar_layout.titles.iter().zip(group_keys) {
            if scale > 1.0
                && (title.text.y < 0.0 || title.text.y + title.text.height > sidebar_layout.foot.y)
            {
                continue;
            }
            // `.side-title` is uppercase; Latin and Cyrillic rows change, CJK
            // rows are already caseless. The type stays 8.5/650 with 0.12em.
            let heading_text = files::t(key).to_uppercase();
            self.draw_line(
                &mut canvas,
                &heading_text,
                title.text.x as i32,
                title.text.y as i32,
                title.text.width,
                self.style(8.5, sidebar::TITLE_LINE, "Inter")
                    .weight(WEIGHT_TITLE)
                    .tracking(0.12),
                tertiary,
            );
        }

        let collection = self.collection_label();
        for (item, label, place) in SIDEBAR_ENTRIES {
            let row = sidebar_layout.items[item.index()];
            if scale > 1.0
                && (row.rect.y < 0.0 || row.rect.y + row.rect.height > sidebar_layout.foot.y)
            {
                continue;
            }
            debug_assert_eq!(row.item, item);
            // The active place is the current directory, not the last click:
            // after navigating by breadcrumb or keyboard the sidebar must
            // still show where the window is.
            let target = match place {
                Place::Home => self.home.clone(),
                Place::Downloads | Place::Pictures | Place::Documents => {
                    Some(self.directory_of(place))
                }
                _ => None,
            };
            let active = match place {
                Place::Trash => self.trash_view.is_some(),
                Place::Recent | Place::Starred => collection == Some(label),
                _ => {
                    self.trash_view.is_none()
                        && collection.is_none()
                        && target.as_ref().is_some_and(|path| *path == self.directory)
                }
            };
            let hovered = self.hover == Some(Hover::Place(place));
            let amount = self.feedback.hover_amount(Region::from(row.rect), hovered);
            if active {
                canvas.fill_rounded_rect(
                    row.rect.x,
                    row.rect.y,
                    row.rect.width,
                    row.rect.height,
                    sidebar::ITEM_RADIUS,
                    accent_soft,
                );
            } else if amount > 0. {
                // `.side-item:hover{background:var(--card);color:var(--text)}`.
                canvas.fill_rounded_rect(
                    row.rect.x,
                    row.rect.y,
                    row.rect.width,
                    row.rect.height,
                    sidebar::ITEM_RADIUS,
                    aurora_ui::fade_color(card, amount),
                );
            }
            let label_color = if active {
                accent
            } else if hovered {
                text
            } else {
                secondary
            };
            if let Some(mask) = sidebar_masks[item.index()].as_ref() {
                blend_sidebar_icon(
                    &mut canvas,
                    mask,
                    row.icon.x as i32,
                    row.icon.y as i32,
                    label_color,
                    0.9,
                );
            }
            self.draw_line(
                &mut canvas,
                &files::t(label),
                row.label.x as i32,
                row.label.y as i32,
                row.label.width,
                self.style(11.0, 16.0, "Inter").weight(WEIGHT_BODY),
                label_color,
            );
            self.regions.push((
                Region::new(
                    row.rect.x as i32,
                    row.rect.y as i32,
                    row.rect.width as i32,
                    row.rect.height as i32,
                ),
                Action::Place(place),
            ));
        }

        // The current directory, per the design's `.side-foot`; the mock's
        // /home/aurora is a demo value, so this stays dynamic and ellipsizes.
        self.draw_storage_places(&mut canvas, &sidebar_layout);
        let in_trash = self.trash_view.is_some();
        let path = if in_trash || collection.is_some() {
            String::new()
        } else {
            self.directory.display().to_string()
        };
        self.draw_line(
            &mut canvas,
            &path,
            sidebar_layout.foot.x as i32,
            sidebar_layout.foot.y as i32,
            sidebar_layout.foot.width,
            self.style(8.5, 12.0, "JetBrains Mono"),
            tertiary,
        );

        // ---- toolbar: breadcrumbs, view switch, new -----------------------
        let content_x = SIDEBAR;
        let content_width = width - SIDEBAR;
        canvas.fill_rect(content_x, 0, content_width, toolbar, background);
        canvas.fill_rect(
            content_x,
            toolbar - 1,
            content_width,
            1,
            colour(theme.hairline),
        );
        // Back and forward: the design's toolbar is crumbs plus actions, but a
        // file manager with no history buttons leaves its own BackSpace
        // binding undiscoverable. Two chevrons sit before the crumbs.
        for (index, (glyph, can, place)) in [
            (
                "‹",
                in_trash || self.browser.history().can_go_back(),
                Place::Back,
            ),
            (
                "›",
                !in_trash && self.browser.history().can_go_forward(),
                Place::Forward,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let x = content_x + 10 + index as i32 * self.px(24);
            if can {
                canvas.fill_rounded_rect(
                    x as f32,
                    toolbar_y as f32,
                    self.px(20) as f32,
                    toolbar_button as f32,
                    5.0,
                    card,
                );
                self.regions.push((
                    Region::new(x, toolbar_y, self.px(20), toolbar_button),
                    Action::Place(place),
                ));
            }
            self.draw_centered_line(
                &mut canvas,
                glyph,
                x + self.px(20) / 2,
                (toolbar - self.px(18)) / 2,
                self.px(20) as f32,
                self.style(13.0, 18.0, "Inter").weight(TextWeight::BOLD),
                if can { secondary } else { tertiary },
            );
        }

        // Breadcrumbs are text, not chips: the design's `.crumbs` is a row of
        // labels with separators, and the current one is the bright one. The
        // first crumb is the place's name, not the on-disk segment.
        // desktop-followup.html `.trash-crumb` uses the same 62 px anchor
        // and 11/16 px label as the virtual collections.
        let location_label = if in_trash {
            Some(files::Key::PlaceTrash)
        } else {
            collection
        };
        let mut crumb_x = content_x + self.px(62);
        let crumb_y = (toolbar - self.px(16)) / 2;
        let cell_w = self.px(VIEW_CELL_WIDTH);
        let cell_h = if scale > 1.0 {
            self.px(VIEW_CELL_HEIGHT_LARGE_TEXT)
        } else {
            VIEW_CELL_HEIGHT
        };
        let seg_w = 2 * (VIEW_PAD + cell_w) + VIEW_GAP;
        let new_style = self.style(10.0, 15.0, "Inter").weight(WEIGHT_TITLE);
        let new_label = files::t(files::Key::ToolbarNew);
        let new_label_width = self.text.measure_styled(&new_label, new_style).ceil() as i32;
        let new_w = new_button_width(new_label_width);
        let new_x = width - TOOLBAR_PAD - new_w;
        let seg_x = new_x - TOOLBAR_ACTION_GAP - seg_w;

        if let Some(label) = location_label {
            let width = (width - TOOLBAR_PAD - crumb_x).max(1) as f32;
            let style = self.style(11.0, 16.0, "Inter").weight(WEIGHT_LABEL);
            self.draw_line(
                &mut canvas,
                &files::t(label),
                crumb_x,
                crumb_y,
                width,
                style,
                text,
            );
            if in_trash {
                dump.rect(
                    "files.trash.crumb",
                    aurora_text::layout::Rect::new(
                        crumb_x as f32,
                        crumb_y as f32,
                        width,
                        style.line_height,
                    ),
                );
            }
        } else {
            let crumbs = self.browser.history().crumbs();
            let crumb_end = seg_x - TOOLBAR_GAP;
            let style = self.style(11.0, 16.0, "Inter");
            let sep_w = self.text.measure_styled("/", style).ceil() as i32;
            let available = (crumb_end - crumb_x).max(0);
            // Fit from the current directory back toward the root. The first
            // visible ancestor can ellipsize without hiding the current path.
            let mut remaining = available;
            let mut visible = Vec::new();
            for (index, (label, path)) in crumbs.iter().enumerate().rev() {
                let current = index + 1 == crumbs.len();
                let style = style.weight(if current {
                    WEIGHT_LABEL
                } else {
                    TextWeight::MEDIUM
                });
                let width = self.text.measure_styled(label, style).ceil() as i32;
                let after = if current {
                    0
                } else if label == "/" {
                    CRUMB_GAP
                } else {
                    2 * CRUMB_GAP + sep_w
                };
                let available = remaining - after;
                if available <= 0 || (!current && available < width.min(self.px(16))) {
                    break;
                }
                let width = width.min(available);
                remaining -= width + after;
                visible.push((label, path, style, width, after, current));
            }
            for (label, path, label_style, label_width, after, current) in visible.into_iter().rev()
            {
                self.draw_line(
                    &mut canvas,
                    label,
                    crumb_x,
                    crumb_y,
                    label_width as f32,
                    label_style,
                    if current { text } else { secondary },
                );
                self.regions.push((
                    Region::new(
                        crumb_x,
                        (toolbar - self.px(28)) / 2,
                        label_width,
                        self.px(28),
                    ),
                    Action::Navigate(path.clone()),
                ));
                dump.rect(
                    if current {
                        "files.toolbar.current"
                    } else {
                        "files.toolbar.ancestor"
                    },
                    aurora_text::layout::Rect::new(
                        crumb_x as f32,
                        crumb_y as f32,
                        label_width as f32,
                        label_style.line_height,
                    ),
                );
                crumb_x += label_width;
                if after > CRUMB_GAP {
                    self.draw_line(
                        &mut canvas,
                        "/",
                        crumb_x + CRUMB_GAP,
                        crumb_y,
                        sep_w as f32,
                        style,
                        aurora_ui::fade_color(tertiary, 0.5),
                    );
                }
                crumb_x += after;
            }
        }

        // The view switch: a segmented control of two icon-ish glyphs, and the
        // accent New button, as in the design's `.viewseg` + `.newbtn`. The
        // button width is its label + `.newbtn`'s 20 px padding and its height
        // 24, so a short label does not sit in a 64 px box.
        if location_label.is_none() {
            let grid_selected = self.browser.mode() == ViewMode::Grid;
            let seg_h = cell_h + 2 * VIEW_PAD;
            canvas.fill_rounded_rect(
                seg_x as f32,
                ((toolbar - seg_h) / 2) as f32,
                seg_w as f32,
                seg_h as f32,
                6.0,
                card,
            );
            for (index, (icon, fallback, mode)) in
                [("list", "≡", ViewMode::List), ("grid", "▦", ViewMode::Grid)]
                    .into_iter()
                    .enumerate()
            {
                let active = (mode == ViewMode::Grid) == grid_selected;
                let cell = layout_rect(
                    seg_x + VIEW_PAD + index as i32 * (cell_w + VIEW_GAP),
                    (toolbar - cell_h) / 2,
                    cell_w,
                    cell_h,
                );
                if active {
                    canvas.fill_rounded_rect(
                        cell.x as f32,
                        cell.y as f32,
                        cell.width as f32,
                        cell.height as f32,
                        4.0,
                        background,
                    );
                }
                let ink = if active { text } else { tertiary };
                let icon_x = cell.x + (cell.width - VIEW_ICON) / 2;
                let icon_y = cell.y + (cell.height - VIEW_ICON) / 2;
                if let Some(mask) =
                    load_sidebar_icon(&mut self.sidebar_icons, icon, theme.dark, VIEW_ICON)
                {
                    blend_sidebar_icon(&mut canvas, &mask, icon_x, icon_y, ink, 1.0);
                } else {
                    self.draw_centered_line(
                        &mut canvas,
                        fallback,
                        cell.x + cell.width / 2,
                        cell.y + (cell.height - 16) / 2,
                        cell.width as f32,
                        TextStyle::new(12.0, 16.0, "Inter").weight(TextWeight::BOLD),
                        ink,
                    );
                }
                if dump.enabled() {
                    dump.rect(
                        &format!("files.toolbar.{icon}"),
                        aurora_text::layout::Rect::new(
                            cell.x as f32,
                            cell.y as f32,
                            cell.width as f32,
                            cell.height as f32,
                        ),
                    );
                    dump.rect(
                        &format!("files.toolbar.{icon}.icon"),
                        aurora_text::layout::Rect::new(
                            icon_x as f32,
                            icon_y as f32,
                            VIEW_ICON as f32,
                            VIEW_ICON as f32,
                        ),
                    );
                }
                self.regions.push((
                    Region::new(cell.x, cell.y, cell.width, cell.height),
                    Action::Mode(mode),
                ));
            }
            canvas.fill_rounded_rect(
                new_x as f32,
                toolbar_y as f32,
                new_w as f32,
                toolbar_button as f32,
                6.0,
                accent,
            );
            self.draw_centered_line(
                &mut canvas,
                &new_label,
                new_x + new_w / 2,
                (toolbar - self.px(15)) / 2,
                (new_w - 8) as f32,
                new_style,
                on_accent,
            );
            self.regions.push((
                Region::new(new_x, toolbar_y, new_w, toolbar_button),
                Action::Menu(MenuAction::NewFolder),
            ));
            dump.rect(
                "files.toolbar.new",
                aurora_text::layout::Rect::new(
                    new_x as f32,
                    toolbar_y as f32,
                    new_w as f32,
                    toolbar_button as f32,
                ),
            );
        }

        // ---- list / grid --------------------------------------------------
        // The column header belongs to the list; a grid has no columns, and
        // drawing 名称/大小/修改时间 over a grid of tiles was the one visual
        // mismatch the first render showed.
        let grid = location_label.is_none() && self.browser.mode() == ViewMode::Grid;
        // The error card replaces the listing, so it also replaces the column
        // header: sortable headers over a directory that cannot be read are
        // dead controls, and the design's error pane has no column row. The
        // card then centres in the whole area below the toolbar.
        let load_failed = self.load_error.is_some();
        let show_columns =
            !grid && !load_failed && (collection.is_none() || !self.browser.items().is_empty());
        let list_top = if load_failed || (!grid && !show_columns) {
            toolbar
        } else if grid {
            toolbar + 8
        } else {
            // `prototype.html .files-rows` adds 3 px before the first row.
            toolbar + column_header + if collection.is_some() { 3 } else { 0 }
        };
        let list_height = height - list_top - status_bar;
        if dump.enabled() && collection.is_some() {
            let rect = aurora_text::layout::Rect::new(
                content_x as f32,
                list_top as f32,
                content_width as f32,
                list_height as f32,
            );
            let name = if self.browser.items().is_empty() {
                "files.collection.empty"
            } else {
                "files.collection.list"
            };
            dump.rect(name, rect);
        }
        if show_columns {
            canvas.fill_rect(content_x, toolbar, content_width, column_header, background);
            canvas.fill_rect(
                content_x,
                toolbar + column_header - 1,
                content_width,
                1,
                colour(theme.hairline),
            );
        }
        let sort = self.browser.sort();
        // The design's `.files-head` grid: `1fr 64px 116px 72px`, 9 px gaps,
        // 14 px header padding and 8 px row padding (prototype.html:190,192).
        // The old right-anchored offsets made the name column ~60 px narrower
        // than the design at the 800 px reference width.
        let header_columns = list_columns(content_x, content_width, HEADER_PADDING, compact);
        // `.files-rows` adds 6 px and `.frow` 8 px, so the row columns land on
        // the same content+14 as the header instead of 6 px to the left.
        let row_columns = list_columns(
            content_x + ROWS_INSET,
            content_width - ROWS_INSET * 2,
            ROW_PADDING,
            compact,
        );
        // Only the list draws the header. The trash rows show the parked
        // item's DeletionDate, so that column is "Deleted", not "Modified".
        if show_columns {
            let date_key = if self.trash_view.is_some() {
                files::Key::ColumnDeleted
            } else {
                files::Key::ColumnModified
            };
            let titles = [
                aurora_i18n::common::files_column_name(),
                aurora_i18n::common::files_column_size(),
                files::t(date_key),
                files::t(files::Key::ColumnType),
            ];
            let sort_keys = [
                SortKey::Name,
                SortKey::Size,
                SortKey::Modified,
                SortKey::Type,
            ];
            for (index, (x, width)) in header_columns.iter().copied().enumerate() {
                if width == 0 {
                    continue;
                }
                let heading = &titles[index];
                let sort_key = sort_keys[index];
                let label = if collection != Some(files::Key::PlaceRecent) && sort.key == sort_key {
                    let arrow = if sort.descending {
                        files::Key::SortDescending
                    } else {
                        files::Key::SortAscending
                    };
                    files::one(arrow, heading)
                } else {
                    heading.clone()
                };
                // The header band is below the toolbar, not in it: drawing at
                // y=8 put 名称/大小/类型 over the breadcrumbs and the view switch.
                self.draw_line(
                    &mut canvas,
                    &label,
                    x,
                    toolbar + (column_header - self.px(13)) / 2,
                    width as f32,
                    self.style(9.5, 13.0, "Inter"),
                    tertiary,
                );
                if collection != Some(files::Key::PlaceRecent) {
                    self.regions.push((
                        Region::new(x, toolbar, width, column_header),
                        Action::Sort(sort_key),
                    ));
                }
            }
        }
        let visible = self.visible_rows();
        self.ensure_visible(visible);
        // A snapshot: the drawing helpers borrow all of `self`, so the list
        // cannot keep the browser's slice alive across the calls.
        let items = self.browser.items().to_vec();
        if grid {
            let columns = if self.large_grid() {
                self.grid_columns()
            } else {
                ((content_width - 48) / (grid_item + GRID_GAP)).clamp(2, 12) as usize
            };
            let start = if self.large_grid() { self.offset } else { 0 };
            for (index, item) in items.iter().enumerate().skip(start) {
                let column = (index - start) % columns;
                let row = (index - start) / columns;
                let x = content_x + 24 + (column as i32) * (grid_item + GRID_GAP);
                let y = list_top + 12 + (row as i32) * (grid_item + GRID_GAP);
                if y + grid_item > list_top + list_height {
                    break;
                }
                let selected = self.browser.selection().contains(index);
                let hovered = self.hover == Some(Hover::Row(index));
                let amount = self
                    .feedback
                    .hover_amount(Region::new(x, y, grid_item, grid_item), hovered);
                if selected {
                    canvas.fill_rounded_rect(
                        x as f32,
                        y as f32,
                        grid_item as f32,
                        grid_item as f32,
                        8.0,
                        accent_soft,
                    );
                } else if amount > 0. {
                    canvas.fill_rounded_rect(
                        x as f32,
                        y as f32,
                        grid_item as f32,
                        grid_item as f32,
                        8.0,
                        aurora_ui::fade_color(card, amount),
                    );
                }
                // A folder gets the design's amber folder tint; a file gets
                // its decoded preview when it is an image, else a coloured
                // extension tile. Anything that fails to decode falls back to
                // the tile, so a corrupt `.png` still shows something.
                let preview = if !item.is_dir && thumb::is_thumbnailable(&item.name) {
                    self.thumbnails.get(&item.path)
                } else {
                    None
                };
                if let Some(preview) = preview {
                    canvas.fill_rounded_rect(
                        (x + 28) as f32,
                        (y + 12) as f32,
                        56.0,
                        44.0,
                        8.0,
                        TextColor::rgba(0x00, 0x00, 0x00, 90),
                    );
                    canvas.blend_rgba(
                        &preview.pixels,
                        preview.width,
                        preview.height,
                        x + 34,
                        y + 12,
                    );
                } else if item.is_dir {
                    // A folder tile is drawn as the design's glyph is: an
                    // amber square with a smaller ink tab, not a character.
                    // The first version rasterized "▰", which Inter has no
                    // glyph for, so every folder showed a dot.
                    canvas.fill_rounded_rect(
                        (x + 28) as f32,
                        (y + 14) as f32,
                        56.0,
                        44.0,
                        8.0,
                        folder_tint,
                    );
                    canvas.fill_rounded_rect(
                        (x + 28) as f32,
                        (y + 12) as f32,
                        24.0,
                        10.0,
                        3.0,
                        folder_tint,
                    );
                } else {
                    canvas.fill_rounded_rect(
                        (x + 28) as f32,
                        (y + 12) as f32,
                        56.0,
                        44.0,
                        8.0,
                        TextColor::rgba(secondary.r(), secondary.g(), secondary.b(), 70),
                    );
                    let glyph = item
                        .extension()
                        .chars()
                        .take(3)
                        .collect::<String>()
                        .to_uppercase();
                    let glyph_bitmap = self.text.rasterize(
                        if glyph.is_empty() { "?" } else { &glyph },
                        14.0,
                        18.0,
                        "Inter",
                        [255, 255, 255, 240],
                        56.0,
                    );
                    canvas.blend_bitmap(&glyph_bitmap, x + 40, y + 26);
                }
                if self.large_grid() {
                    self.draw_centered_line(
                        &mut canvas,
                        &item.name,
                        x + grid_item / 2,
                        y + grid_item * 57 / 100,
                        (grid_item - 16) as f32,
                        self.style(11.0, 16.0, "Inter"),
                        if selected { text } else { secondary },
                    );
                } else {
                    let label = self.text.rasterize(
                        &item.name,
                        10.0,
                        13.0,
                        "Inter",
                        if selected {
                            text.as_rgba()
                        } else {
                            secondary.as_rgba()
                        },
                        (grid_item - 12) as f32,
                    );
                    canvas.blend_bitmap(&label, x + 6, y + 64);
                }
                if self.keyboard_focus && self.browser.selection().primary() == Some(index) {
                    // design-spec §3.4/§9: a 2 px accent ring with a 2 px
                    // offset, never removed. The grid tile is the keyboard
                    // cursor when this mode is active.
                    canvas.stroke_rounded_rect(
                        (x - 3) as f32,
                        (y - 3) as f32,
                        (grid_item + 6) as f32,
                        (grid_item + 6) as f32,
                        10.0,
                        accent,
                    );
                    canvas.stroke_rounded_rect(
                        (x - 2) as f32,
                        (y - 2) as f32,
                        (grid_item + 4) as f32,
                        (grid_item + 4) as f32,
                        9.0,
                        accent,
                    );
                }
                self.regions
                    .push((Region::new(x, y, grid_item, grid_item), Action::Row(index)));
            }
        } else {
            // List rows: the design's `.frow` is 37 px with a 6 px radius
            // selection and an amber folder glyph; the primary row also gets
            // an accent edge so a multi-selection has an anchor.
            let [
                (name_x, name_w),
                (size_x, size_w),
                (modified_x, modified_w),
                (type_x, type_w),
            ] = row_columns;
            let now = SystemTime::now();
            for (row, index) in (self.offset..items.len()).take(visible).enumerate() {
                let item = &items[index];
                let y = list_top + row as i32 * row_height;
                let selected = self.browser.selection().contains(index);
                let primary = self.browser.selection().primary() == Some(index);
                let hovered = self.hover == Some(Hover::Row(index));
                let amount = self.feedback.hover_amount(
                    Region::new(
                        content_x + ROWS_INSET,
                        y,
                        content_width - ROWS_INSET * 2,
                        row_height - 2,
                    ),
                    hovered,
                );
                if selected {
                    canvas.fill_rounded_rect(
                        (content_x + ROWS_INSET) as f32,
                        y as f32,
                        (content_width - ROWS_INSET * 2) as f32,
                        (row_height - 2) as f32,
                        6.0,
                        accent_soft,
                    );
                } else if amount > 0. {
                    // `.frow:hover{background:var(--card)}`.
                    canvas.fill_rounded_rect(
                        (content_x + ROWS_INSET) as f32,
                        y as f32,
                        (content_width - ROWS_INSET * 2) as f32,
                        (row_height - 2) as f32,
                        6.0,
                        aurora_ui::fade_color(card, amount),
                    );
                }
                if primary && collection.is_none() {
                    canvas.fill_rounded_rect(
                        (content_x + ROWS_INSET + 2) as f32,
                        (y + 6) as f32,
                        3.0,
                        (row_height - 14) as f32,
                        1.5,
                        accent,
                    );
                }
                // The type glyph in the name column: an amber folder or a
                // grey document, as the design's `.frow .ic`. The prototype's
                // icon is 15 px and the label starts 23 px in (15 + 8 gap).
                if item.is_dir {
                    canvas.fill_rounded_rect(
                        (name_x + 1) as f32,
                        (y + 13) as f32,
                        14.0,
                        10.0,
                        2.0,
                        folder_tint,
                    );
                    canvas.fill_rounded_rect(
                        name_x as f32,
                        (y + 11) as f32,
                        7.0,
                        4.0,
                        1.5,
                        folder_tint,
                    );
                } else {
                    canvas.fill_rounded_rect(
                        (name_x + 1) as f32,
                        (y + 10) as f32,
                        13.0,
                        15.0,
                        2.0,
                        TextColor::rgba(secondary.r(), secondary.g(), secondary.b(), 110),
                    );
                }
                self.draw_line(
                    &mut canvas,
                    &item.name,
                    name_x + 23,
                    y + if collection.is_some() {
                        self.px(4)
                    } else {
                        (row_height - self.px(16)) / 2
                    },
                    (name_w - 23).max(40) as f32,
                    self.style(11.0, 16.0, "Inter").weight(TextWeight::MEDIUM),
                    text,
                );
                if collection.is_some()
                    && let Some(parent) = item.path.parent()
                {
                    // `prototype.html .collection-name small`: parent paths
                    // disambiguate duplicate names without shifting columns.
                    self.draw_line(
                        &mut canvas,
                        &parent.to_string_lossy(),
                        name_x + 23,
                        y + self.px(20),
                        (name_w - 23).max(1) as f32,
                        self.style(8.5, 12.0, "Inter"),
                        tertiary,
                    );
                }
                let size = if item.is_dir {
                    "—".to_string()
                } else {
                    human_size(item.size)
                };
                self.draw_line(
                    &mut canvas,
                    &size,
                    size_x,
                    y + (row_height - self.px(14)) / 2,
                    size_w as f32,
                    self.style(9.5, 14.0, "Inter"),
                    tertiary,
                );
                let modified = item
                    .modified
                    .map(|seconds| {
                        format_time(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds), now)
                    })
                    .unwrap_or_else(|| "—".to_string());
                self.draw_line(
                    &mut canvas,
                    &modified,
                    modified_x,
                    y + (row_height - self.px(14)) / 2,
                    modified_w as f32,
                    self.style(9.5, 14.0, "Inter"),
                    tertiary,
                );
                let kind = item_kind(item);
                self.draw_line(
                    &mut canvas,
                    &kind,
                    type_x,
                    y + (row_height - self.px(14)) / 2,
                    type_w as f32,
                    self.style(9.5, 14.0, "Inter"),
                    tertiary,
                );
                self.regions.push((
                    Region::new(
                        content_x + ROWS_INSET,
                        y,
                        content_width - ROWS_INSET * 2,
                        row_height - 2,
                    ),
                    Action::Row(index),
                ));
                if dump.enabled() && collection.is_some() {
                    dump.rect(
                        "files.collection.row",
                        aurora_text::layout::Rect::new(
                            (content_x + ROWS_INSET) as f32,
                            y as f32,
                            (content_width - ROWS_INSET * 2) as f32,
                            row_height as f32,
                        ),
                    );
                }
            }
            // The keyboard cursor is the primary row. design-spec §3.4/§9
            // requires a 2 px accent ring with a 2 px offset; the delivery's
            // files prototype has no focus state, so the ring follows the
            // row selection rectangle rather than inventing a new anchor.
            if self.keyboard_focus
                && let Some(primary) = self.browser.selection().primary()
                && primary >= self.offset
                && primary < self.offset + visible
            {
                let y = list_top + (primary - self.offset) as i32 * row_height;
                let x = content_x + ROWS_INSET;
                let w = content_width - ROWS_INSET * 2;
                let h = row_height - 2;
                canvas.stroke_rounded_rect(
                    (x - 3) as f32,
                    (y - 3) as f32,
                    (w + 6) as f32,
                    (h + 6) as f32,
                    9.0,
                    accent,
                );
                canvas.stroke_rounded_rect(
                    (x - 2) as f32,
                    (y - 2) as f32,
                    (w + 4) as f32,
                    (h + 4) as f32,
                    8.0,
                    accent,
                );
            }
        }
        if load_failed {
            self.draw_error_state(&mut canvas, content_x, content_width, list_top, list_height);
        } else if items.is_empty() && self.error.is_empty() {
            if let Some(label) = collection {
                self.draw_collection_empty(
                    &mut canvas,
                    label,
                    content_x,
                    content_width,
                    list_top,
                    list_height,
                );
            } else {
                self.draw_empty_state(&mut canvas, content_x, content_width, list_top, list_height);
            }
        }

        // ---- drag ---------------------------------------------------------
        // Drawn over the list: the drop target is tinted and a label follows
        // the pointer, so it is obvious what releasing will do.
        if let Some(drag) = self.drag.as_ref()
            && drag.active
        {
            let target_region = drag.target.as_ref().and_then(|target| match target {
                DropTarget::Folder(index) => self.regions.iter().find_map(|(region, action)| {
                    matches!(action, Action::Row(row) if row == index).then_some(*region)
                }),
                DropTarget::Home => self.regions.iter().find_map(|(region, action)| {
                    matches!(action, Action::Place(Place::Home)).then_some(*region)
                }),
                DropTarget::Trash => self.regions.iter().find_map(|(region, action)| {
                    matches!(action, Action::Place(Place::Trash)).then_some(*region)
                }),
            });
            if let Some(region) = target_region {
                canvas.fill_rounded_rect(
                    region.x as f32,
                    region.y as f32,
                    region.width as f32,
                    region.height as f32,
                    8.0,
                    TextColor::rgba(0x40, 0x6E, 0xFF, 90),
                );
            }
            // Once the pointer leaves the window the compositor draws the
            // real drag icon at the cursor; keeping the in-window label would
            // paint a second, frozen copy at the last surface-local point.
            if self.drag_source.is_none()
                && let Some(label) = self.drag_label()
            {
                let (pointer_x, pointer_y) = drag.current;
                let label_width = (label.chars().count() as f32 * 7.0 + 24.0).min(260.0);
                let label_x = (pointer_x as i32 + 14).min(width - label_width as i32 - 8);
                let label_y = pointer_y as i32 + 14;
                canvas.fill_rounded_rect(
                    label_x as f32,
                    label_y as f32,
                    label_width,
                    DRAG_CARD_HEIGHT as f32,
                    DRAG_CARD_RADIUS,
                    TextColor::rgba(0x0B, 0x0D, 0x13, 235),
                );
                self.draw_line(
                    &mut canvas,
                    &label,
                    label_x + DRAG_CARD_PADDING,
                    label_y + 5,
                    label_width - 2.0 * DRAG_CARD_PADDING as f32,
                    self.style(11.0, 16.0, "Inter").weight(TextWeight::MEDIUM),
                    text,
                );
            }
        }

        // ---- external drop ------------------------------------------------
        // The in-window gesture tints its target blue; a drag from another
        // application uses the accent token instead. The delivery defines no
        // cross-app drop screen, and the accent is the one highlight colour
        // every first-party surface already uses.
        if let Some(external) = self.external_drop.as_ref()
            && let Some(target) = external.target
        {
            let region = match target {
                ExternalTarget::Folder(index) => {
                    self.regions.iter().find_map(|(region, action)| {
                        matches!(action, Action::Row(row) if *row == index).then_some(*region)
                    })
                }
                ExternalTarget::Place(place) => self.regions.iter().find_map(|(region, action)| {
                    matches!(action, Action::Place(candidate) if *candidate == place)
                        .then_some(*region)
                }),
                // Empty list space drops into the directory on screen, so the
                // whole body is the target.
                ExternalTarget::Current => Some(Region::new(
                    content_x + ROWS_INSET,
                    list_top,
                    (content_width - 2 * ROWS_INSET).max(1),
                    list_height.max(1),
                )),
            };
            if let Some(region) = region {
                canvas.fill_rounded_rect(
                    region.x as f32,
                    region.y as f32,
                    region.width as f32,
                    region.height as f32,
                    8.0,
                    accent_soft,
                );
                // Two 1 px rings, inset 1 and 2 px, are the 2 px accent edge
                // the keyboard cursor also draws; `stroke_rounded_rect` is a
                // one-pixel stroke.
                canvas.stroke_rounded_rect(
                    (region.x + 1.0) as f32,
                    (region.y + 1.0) as f32,
                    (region.width - 2.0).max(1.0) as f32,
                    (region.height - 2.0).max(1.0) as f32,
                    7.0,
                    accent,
                );
                canvas.stroke_rounded_rect(
                    (region.x + 2.0) as f32,
                    (region.y + 2.0) as f32,
                    (region.width - 4.0).max(1.0) as f32,
                    (region.height - 4.0).max(1.0) as f32,
                    6.0,
                    accent,
                );
            }
        }

        // ---- status bar ---------------------------------------------------
        if let Some(rect) = self.marquee.as_ref().and_then(|marquee| marquee.rect) {
            // Match the selection fill and outline of the Studio `.snap-preview`.
            canvas.fill_rounded_rect(
                rect.x as f32,
                rect.y as f32,
                rect.width as f32,
                rect.height as f32,
                0.0,
                accent_soft,
            );
            canvas.stroke_rounded_rect(
                rect.x as f32,
                rect.y as f32,
                rect.width as f32,
                rect.height as f32,
                0.0,
                accent,
            );
        }
        if dump.enabled() {
            for (region, action) in &self.regions {
                if let Action::Row(index) = action
                    && self.browser.selection().contains(*index)
                {
                    dump.rect(
                        "files.selected",
                        aurora_text::layout::Rect::new(
                            region.x as f32,
                            region.y as f32,
                            region.width as f32,
                            region.height as f32,
                        ),
                    );
                }
            }
        }
        let status_y = height - status_bar;
        if collection.is_some() {
            canvas.fill_rect(
                content_x,
                status_y,
                content_width,
                1,
                colour(theme.hairline),
            );
        } else {
            canvas.fill_rect(content_x, status_y, content_width, status_bar, card);
        }
        let selected = self.browser.selection().len();
        // The design's `.files-status`: "5 个项目 · 已选择 1 项 · 124.8 GB
        // 可用". The item count is the listing's, the selection is the
        // browser's, and the free space is read from the filesystem the
        // window is showing rather than from a constant. Each combination has
        // its own translated template, so no clause is concatenated here.
        let count = self.browser.items().len();
        let items = items_phrase(count);
        let summary = if self.trash_view.is_some() {
            let trash = files::one(files::Key::TrashItems, &items);
            if selected > 0 {
                files::two(files::Key::StatusJoin, trash, selected_phrase(selected))
            } else {
                trash
            }
        } else {
            let available = collection
                .is_none()
                .then(|| free_space(&self.directory))
                .flatten();
            match (selected > 0, available) {
                (false, None) => items,
                (false, Some(bytes)) => files::two(
                    files::Key::StatusJoin,
                    items,
                    files::one(files::Key::FreeSpace, human_size(bytes)),
                ),
                (true, None) => {
                    files::two(files::Key::StatusJoin, items, selected_phrase(selected))
                }
                (true, Some(bytes)) => files::three(
                    files::Key::StatusSelectedFree,
                    items,
                    selected_phrase(selected),
                    files::one(files::Key::FreeSpace, human_size(bytes)),
                ),
            }
        };
        // Centred, as the design's status bar is. `.files-status` is
        // `color:var(--text-3)`, so the summary uses text_3, not text_2.
        let summary_style = self.style(9.5, 13.0, "Inter");
        self.draw_centered_line(
            &mut canvas,
            &summary,
            content_x + content_width / 2,
            status_y + (status_bar - self.px(13)) / 2,
            content_width as f32,
            summary_style,
            tertiary,
        );
        if !self.status.is_empty() {
            // An action's outcome is a transient message; it is anchored to
            // the right of the bar so it never sits on the centred summary.
            let status = self.status.clone();
            self.draw_right_line(
                &mut canvas,
                &status,
                content_x + content_width - 12,
                status_y + (status_bar - self.px(13)) / 2,
                (content_width - 24) as f32,
                self.style(9.5, 13.0, "Inter"),
                accent,
            );
        }
        if !self.error.is_empty() {
            // A failed listing never reaches this line: it owns the card in
            // the list area. This line carries an action's outcome (a rename
            // or create that failed) so the toolbar stays usable in the
            // error state.
            let error = self.error.clone();
            self.draw_line(
                &mut canvas,
                &error,
                content_x + 16,
                status_y - 22,
                (content_width - 32) as f32,
                self.style(11.0, 16.0, "Inter"),
                danger,
            );
        }

        // ---- context menu -------------------------------------------------
        if self.context.is_some() {
            self.draw_context_menu(&mut canvas, width, height);
        }

        // ---- prompt -------------------------------------------------------
        if self.prompt.is_some() {
            self.draw_prompt(&mut canvas, width, height);
        }

        // ---- Open With dialog (drawn last, it owns the window) -----------
        if self.picker.is_some() {
            self.draw_picker(&mut canvas, width, height);
        }
        self.draw_storage(&mut canvas, width, height);

        self.present(canvas, width, height)
    }

    fn present(&mut self, mut canvas: RasterSurface, width: i32, height: i32) -> Result<()> {
        let controls = self.regions.iter().filter_map(|(r, action)| {
            if self.prompt.is_some()
                || (self.storage.visible() && !matches!(action, Action::Storage(_)))
                || self.picker.is_some() != matches!(action, Action::Picker(_))
                || self.context.is_some() != matches!(action, Action::Menu(_))
            {
                return None;
            }
            Some(match action {
                Action::Place(_) | Action::Row(_) | Action::Menu(_) => r.background(),
                Action::State(_) => r.custom(),
                _ => r.rounded(6.),
            })
        });
        self.feedback.paint(&mut canvas, &self.theme, controls);
        self.scene.present_canvas_with_overlay(
            self.window.wl_surface(),
            &canvas,
            &self.theme,
            Some(&self.text),
            width,
            height,
            Vec::new(),
        )?;
        self.sync_ime();
        Ok(())
    }

    fn sync_ime(&mut self) {
        let Some(cursor_rect) = self.ime_cursor else {
            self.ime.disable();
            return;
        };
        if let Some(prompt) = self.prompt.as_ref() {
            self.ime.sync(Some(ImeTarget {
                surface: self.window.wl_surface(),
                field: &prompt.input,
                cursor_rect,
                purpose: ImePurpose::Normal,
            }));
        } else if let Some((key, field)) = self.storage.active_field() {
            let purpose = if key == files::Key::ShareAddress {
                ImePurpose::Url
            } else {
                ImePurpose::Normal
            };
            self.ime.sync(Some(ImeTarget {
                surface: self.window.wl_surface(),
                field,
                cursor_rect,
                purpose,
            }));
        } else {
            self.ime.disable();
        }
    }

    /// The right-click menu, drawn at the pointer with its items.
    ///
    /// Follows the delivery's `.menu`: 210 px wide, 12 px radius, 5 px inner
    /// padding, 30 px rows at 9.5 px `text-2`, a hairline border and the
    /// `card` hover; destructive verbs are `danger` on a 10 % danger tint.
    fn draw_context_menu(&mut self, canvas: &mut RasterSurface, width: i32, height: i32) {
        let Some(menu) = self.context.as_ref() else {
            return;
        };
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let file_menu = self.trash_view.is_none();
        let card = colour(if file_menu {
            theme.surface
        } else {
            theme.glass_strong
        });
        let hover_card = colour(theme.card());
        let border = colour(if file_menu {
            theme.glass_border
        } else {
            theme.hairline
        });
        let text = colour(theme.text);
        let secondary = colour(theme.text_2);
        let danger = colour(theme.danger);
        // `prototype.html .files-collection-menu` is also used to add a star
        // in an ordinary folder. Trash retains its own menu.
        let (width_menu, pad, row, radius) = if file_menu {
            (184, 7, 28, 8.0)
        } else {
            (210, 5, 30, 12.0)
        };
        let height_menu = menu.items.len() as i32 * row + pad * 2;
        let x = (menu.x as i32).min(width - width_menu - 8);
        let y = (menu.y as i32).min(height - height_menu - 8);
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            width_menu as f32,
            height_menu as f32,
            radius,
            card,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            width_menu as f32,
            height_menu as f32,
            radius,
            border,
        );
        let entries: Vec<MenuAction> = menu.items.clone();
        for (index, action) in entries.into_iter().enumerate() {
            let row_y = y + pad + index as i32 * row;
            let destructive = menu_destructive(action);
            let hovered = self.hover == Some(Hover::Menu(action));
            let amount = self.feedback.hover_amount(
                Region::new(x + pad, row_y, width_menu - pad * 2, row),
                hovered,
            );
            if amount > 0. {
                let background = if destructive {
                    TextColor::rgba(danger.r(), danger.g(), danger.b(), 26)
                } else {
                    hover_card
                };
                canvas.fill_rounded_rect(
                    (x + pad) as f32,
                    row_y as f32,
                    (width_menu - pad * 2) as f32,
                    row as f32,
                    6.0,
                    aurora_ui::fade_color(background, amount),
                );
            }
            let colour = if destructive {
                danger
            } else if hovered {
                text
            } else {
                secondary
            };
            self.draw_line(
                canvas,
                &menu_label(action),
                x + pad + 8,
                row_y + 7,
                (width_menu - (pad + 8) * 2) as f32,
                TextStyle::new(9.5, 14.0, "Inter").weight(WEIGHT_BODY),
                colour,
            );
            self.regions.push((
                Region::new(x + pad, row_y, width_menu - pad * 2, row),
                Action::Menu(action),
            ));
        }
    }

    /// The rename / new-folder prompt.
    fn draw_prompt(&mut self, canvas: &mut RasterSurface, width: i32, height: i32) {
        // prototype.html .app-size-card keeps the margins and grows the field.
        let scale = self.text_size.factor();
        let field_height = self.px(34);
        let field_offset = if self.text_size == TextSize::Normal {
            46
        } else {
            16 + self.px(18) + 12
        };
        let hint_offset = field_offset + field_height + 12;
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let card = colour(theme.glass_strong);
        let border = colour(theme.hairline);
        let text = colour(theme.text);
        let tertiary = colour(theme.text_3);
        let accent = colour(theme.accent);
        canvas.fill_rect(
            0,
            self.px(TOOLBAR),
            width,
            height - self.px(TOOLBAR),
            TextColor::rgba(0, 0, 0, 130),
        );
        let card_width = (width - 120).clamp(300, 520);
        let card_height = if self.text_size == TextSize::Normal {
            130
        } else {
            hint_offset + self.px(14) + 16
        };
        let x = (width - card_width) / 2;
        let y = (height - card_height) / 2;
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            card_width as f32,
            card_height as f32,
            14.0,
            card,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            card_width as f32,
            card_height as f32,
            14.0,
            border,
        );
        let Some(kind) = self.prompt.as_ref().map(|prompt| prompt.kind) else {
            return;
        };
        let title = match kind {
            PromptKind::Rename(_) => files::t(files::Key::PromptRename),
            // The new-folder input is pre-filled with the localized default
            // name, so using "New Folder" as the title repeated the same words
            // twice. The field name is the honest label; the value says what
            // will be created.
            PromptKind::NewFolder => files::t(files::Key::PromptName),
        };
        self.draw_line(
            canvas,
            &title,
            x + 20,
            y + 16,
            (card_width - 40) as f32,
            self.style(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
            text,
        );
        let style = InputStyle {
            font_size: 13.0 * scale,
            line_height: 18.0 * scale,
            family: "Inter",
            text,
            placeholder: tertiary,
            background: TextColor::rgba(theme.text[0], theme.text[1], theme.text[2], 18),
            border,
            accent,
            radius: 9.0,
            padding: 12.0,
        };
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let field = InputRect::new(x + 20, y + field_offset, card_width - 40, field_height);
        let (caret, _) = self.ime.draw_field(
            canvas,
            &mut self.text,
            &mut prompt.input,
            field,
            &style,
            true,
            true,
            &files::t(files::Key::PromptName),
        );
        self.ime_cursor = Some([caret, field.y, 1, field.height.max(1)]);
        if self.text_size != TextSize::Normal {
            let focus = colour(theme.focus);
            for margin in [3, 4] {
                canvas.stroke_rounded_rect(
                    (field.x - margin) as f32,
                    (field.y - margin) as f32,
                    (field.width + 2 * margin) as f32,
                    (field.height + 2 * margin) as f32,
                    (9 + margin) as f32,
                    focus,
                );
            }
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!("files-prompt field_height={field_height}");
            }
        }
        self.draw_line(
            canvas,
            &files::t(files::Key::PromptHint),
            x + 20,
            y + if self.text_size == TextSize::Normal {
                94
            } else {
                hint_offset
            },
            (card_width - 40) as f32,
            self.style(10.0, 14.0, "Inter"),
            tertiary,
        );
    }

    fn draw_picker(&mut self, canvas: &mut RasterSurface, width: i32, height: i32) {
        // The dialog follows the window theme, so light mode gets a light
        // Open With card instead of a hard-coded dark one.
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let card = colour(theme.glass_strong);
        let card_fill = colour(theme.card());
        let border = colour(theme.hairline);
        let text = colour(theme.text);
        let secondary = colour(theme.text_2);
        let accent = colour(theme.accent);
        let on_accent = colour(theme.on_accent);
        // The dialog needs exclusive input, so it dims the whole window.
        canvas.fill_rect(0, 0, width, height, TextColor::rgba(0x00, 0x00, 0x00, 130));
        let Some(picker) = self.picker.clone() else {
            return;
        };
        let enabled = !picker.candidates.is_empty();
        let large = self.text_size != TextSize::Normal;
        let field_scale = self.text_size.factor();
        let px = |base: i32| (base as f32 * field_scale).round() as i32;
        // prototype.html .app-size-picker retains fixed margins on narrow outputs.
        let card_width = if large {
            540.min((width - 40).max(1))
        } else {
            420.min(width - 80)
        };
        // With no choices, reuse the 130 px height of the short Files prompt.
        let card_height = px(if enabled { 260 } else { 130 }).min((height - 80).max(1));
        let x = (width - card_width) / 2;
        let y = (height - card_height) / 2;
        if !enabled {
            LayoutDump::from_env().rect(
                "files.no-handler",
                aurora_text::layout::Rect::new(
                    x as f32,
                    y as f32,
                    card_width as f32,
                    card_height as f32,
                ),
            );
        }
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            card_width as f32,
            card_height as f32,
            16.0,
            card,
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            card_width as f32,
            card_height as f32,
            16.0,
            border,
        );
        self.draw_line(
            canvas,
            &files::t(files::Key::OpenWithTitle),
            x + 24,
            y + 20,
            (card_width - 48) as f32,
            self.style(13.0, 18.0, "Inter").weight(WEIGHT_TITLE),
            text,
        );
        let subject = files::two(
            if enabled {
                files::Key::FileAndType
            } else {
                files::Key::NoApplication
            },
            &picker.name,
            &picker.mime,
        );
        self.draw_line(
            canvas,
            &subject,
            x + 24,
            y + if large { 20 + px(18) + 12 } else { 48 },
            (card_width - 48) as f32,
            self.style(11.0, 16.0, "Inter"),
            secondary,
        );

        let row_height = px(38);
        let button_h = px(32);
        let content_top = if large {
            20 + px(18) + 12 + px(16) + 12
        } else {
            76
        };
        let list_y = y + content_top;
        let list_bottom = y + card_height - button_h - 24;
        let visible = ((list_bottom - list_y + 4) / (row_height + 4)).max(1) as usize;
        if large && std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "files-picker row_height={row_height} button_height={button_h} candidates={}",
                picker.candidates.len()
            );
        }
        let first = picker.selected.saturating_sub(visible - 1);
        for (index, (_, name)) in picker.candidates.iter().enumerate().skip(first) {
            let row_y = list_y + (index - first) as i32 * (row_height + 4);
            if row_y + row_height > list_bottom {
                break;
            }
            let selected = index == picker.selected;
            canvas.fill_rounded_rect(
                (x + 16) as f32,
                row_y as f32,
                (card_width - 32) as f32,
                row_height as f32,
                10.0,
                if selected {
                    colour(theme.accent_soft)
                } else {
                    card_fill
                },
            );
            self.draw_line(
                canvas,
                name,
                x + 32,
                row_y + if large { (row_height - px(15)) / 2 } else { 10 },
                (card_width - 64) as f32,
                self.style(10.5, 15.0, "Inter").weight(WEIGHT_BODY),
                text,
            );
            if selected && large {
                let focus = colour(theme.focus);
                for margin in [0, 1] {
                    canvas.stroke_rounded_rect(
                        (x + 16 + margin) as f32,
                        (row_y + margin) as f32,
                        (card_width - 32 - 2 * margin) as f32,
                        (row_height - 2 * margin) as f32,
                        10.0,
                        focus,
                    );
                }
            }
            self.regions.push((
                Region::new(x + 16, row_y, card_width - 32, row_height),
                Action::Picker(PickerAction::Choose(index)),
            ));
        }

        // Buttons.
        let button_y = y + card_height - button_h - 12;
        let open_width = px(96);
        let always_width = px(132);
        let cancel_width = px(88);
        let open_x = x + card_width - 24 - open_width;
        let always_x = open_x - 8 - always_width;
        let cancel_x = if self.chooser_only { open_x } else { always_x } - 8 - cancel_width;
        for (button_x, button_width, label, action, primary) in [
            (
                open_x,
                open_width,
                aurora_i18n::common::files_open(),
                PickerAction::Choose(usize::MAX),
                true,
            ),
            (
                always_x,
                always_width,
                files::t(files::Key::AlwaysUse),
                PickerAction::Remember,
                false,
            ),
            (
                if enabled {
                    cancel_x
                } else {
                    open_x + open_width - cancel_width
                },
                cancel_width,
                aurora_i18n::common::files_cancel(),
                PickerAction::Cancel,
                false,
            ),
        ] {
            if (self.chooser_only && matches!(action, PickerAction::Remember))
                || (!enabled && !matches!(action, PickerAction::Cancel))
            {
                continue;
            }
            canvas.fill_rounded_rect(
                button_x as f32,
                button_y as f32,
                button_width as f32,
                button_h as f32,
                9.0,
                if primary && enabled {
                    accent
                } else {
                    card_fill
                },
            );
            self.draw_line(
                canvas,
                &label,
                button_x + 14,
                button_y + if large { (button_h - px(14)) / 2 } else { 8 },
                (button_width - 20) as f32,
                self.style(10.0, 14.0, "Inter").weight(if primary {
                    WEIGHT_TITLE
                } else {
                    WEIGHT_BODY
                }),
                if primary && enabled { on_accent } else { text },
            );
            if enabled || matches!(action, PickerAction::Cancel) {
                self.regions.push((
                    Region::new(button_x, button_y, button_width, button_h),
                    Action::Picker(action),
                ));
            }
        }
    }
}

/// The delivery's folder glyph, drawn as two rounded shapes rather than a
/// font character: the states page renders an SVG silhouette and the shipped
/// Inter face has no folder glyph, which is why the list tiles draw the same
/// two shapes instead of "▰".
fn draw_folder_glyph(canvas: &mut RasterSurface, x: i32, y: i32, size: i32, colour: TextColor) {
    let s = size as f32;
    // Tab first, body over it: the overlap is the folder's top edge.
    canvas.fill_rounded_rect(
        x as f32 + s * 0.04,
        y as f32 + s * 0.18,
        s * 0.42,
        s * 0.24,
        3.0,
        colour,
    );
    canvas.fill_rounded_rect(x as f32, y as f32 + s * 0.30, s, s * 0.58, 4.0, colour);
}

/// The design's `I.warn` triangle with round joins at the app's scale.
fn draw_warning_glyph(canvas: &mut RasterSurface, x: i32, y: i32, size: i32, colour: TextColor) {
    let s = size as f32;
    // The triangle is a little inset and its base sits above the box line;
    // the delivery's 30 px icon next to 9 px copy scales to this 34 px glyph.
    let (ax, ay) = (x as f32 + s * 0.50, y as f32 + s * 0.06);
    let (bx, by) = (x as f32 + s * 0.06, y as f32 + s * 0.90);
    let (cx, cy) = (x as f32 + s * 0.94, y as f32 + s * 0.90);
    let stroke = (s * 0.045).max(1.0);
    canvas.stroke_path(&[(ax, ay), (bx, by), (cx, cy)], true, 2. * stroke, colour);
    // The exclamation inside the triangle: a 2 px bar and a dot, as the SVG
    // draws them at this size.
    let bar_x = (x as f32 + s * 0.50).round() as i32 - 1;
    canvas.fill_rect(bar_x, y + (s * 0.36) as i32, 2, (s * 0.24) as i32, colour);
    canvas.fill_rect(bar_x, y + (s * 0.70) as i32, 2, 2, colour);
}

/// Bytes available to an unprivileged writer on the filesystem holding
/// `path`, from `statvfs`.
///
/// The design's status bar shows free space, and a file manager that cannot
/// say whether a copy will fit is missing the one number people look for. A
/// path that does not exist returns `None` and the status line just omits it.
fn free_space(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    let text = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: `statvfs` fills a plain C struct and reads only the path we
    // pass; `text` outlives the call.
    unsafe {
        let mut stats: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(text.as_ptr(), &mut stats) != 0 {
            return None;
        }
        Some(stats.f_bavail as u64 * stats.f_frsize as u64)
    }
}

/// One of the XDG user directories, from `user-dirs.dirs`.
///
/// The file maps `XDG_DOWNLOAD_DIR="$HOME/下载"` style entries; the value is
/// shell-quoted and may use `$HOME`, so both are handled here. A missing file
/// (a container, a fresh account) returns `None`, and the caller falls back to
/// the English name under `$HOME`.
fn user_directory(key: &str) -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from)?;
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let text = fs::read_to_string(config.join("user-dirs.dirs")).ok()?;
    let value = text.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(key)?.trim_start();
        rest.strip_prefix('=').map(|value| value.trim())
    })?;
    let value = value
        .trim_matches('"')
        .replace("$HOME", &home.to_string_lossy());
    (!value.is_empty()).then(|| PathBuf::from(value))
}

/// `.newbtn{padding:0 10px}`: the label plus 20 px, never narrower than a
/// comfortable 40 px target at the shortest interface language.
fn new_button_width(label_width: i32) -> i32 {
    (label_width + 20).max(40)
}

/// A layout rectangle in integer pixels.
fn layout_rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// The prototype's file-list grid: `1fr 64px 116px 72px`, a 9 px gap and the
/// caller's horizontal padding (14 in `.files-head`, 8 in `.frow`).
///
/// Returns `(x, width)` for name, size, modified and type. The name column is
/// what the right-anchored offsets used to shrink by ~60 px at the 800 px
/// reference width; sizing it from the grid keeps the header and the design
/// identical.
fn list_columns(
    content_x: i32,
    content_width: i32,
    padding: i32,
    compact: bool,
) -> [(i32, i32); 4] {
    const GAP: i32 = 9;
    const SIZE: i32 = 64;
    const MODIFIED: i32 = 116;
    const TYPE: i32 = 72;
    let modified = if compact { 0 } else { MODIFIED };
    let gaps = if compact { 2 } else { 3 };
    let name = (content_width - padding * 2 - SIZE - modified - TYPE - GAP * gaps).max(40);
    let name_x = content_x + padding;
    let size_x = name_x + name + GAP;
    let modified_x = size_x + SIZE + GAP;
    let type_x = modified_x + modified + if compact { 0 } else { GAP };
    [
        (name_x, name),
        (size_x, SIZE),
        (modified_x, modified),
        (type_x, TYPE),
    ]
}

/// `YYYY-MM-DDThh:mm:ss` (the trash format) to epoch seconds.
///
/// The freedesktop trash spec stores `DeletionDate` as **local** wall time.
/// Parsing it as UTC and converting back through `localtime_r` would shift
/// every trash row by the time-zone offset, so `mktime` (which interprets the
/// `tm` as local time) is the matching inverse.
fn deleted_seconds(stamp: &str) -> u64 {
    let mut parts = stamp.split(['-', 'T', ':']);
    let mut number = || -> i32 { parts.next().and_then(|part| part.parse().ok()).unwrap_or(0) };
    let year = number();
    let month = number();
    let day = number();
    let hour = number();
    let minute = number();
    let second = number();
    // SAFETY: `mktime` only reads the `tm` owned by this frame. `tm_isdst =
    // -1` asks libc to decide whether the local date is in DST.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year - 1900;
    tm.tm_mon = month - 1;
    tm.tm_mday = day;
    tm.tm_hour = hour;
    tm.tm_min = minute;
    tm.tm_sec = second;
    tm.tm_isdst = -1;
    let seconds = unsafe { libc::mktime(&mut tm) };
    if seconds < 0 { 0 } else { seconds as u64 }
}

/// `1 item` / `2 items` / `5 элементов` via Fluent CLDR plural rules.
fn items_phrase(count: usize) -> String {
    files::items_count(count as i64)
}

/// `1 selected` / `выбрано 2 элемента` via Fluent CLDR plural rules.
fn selected_phrase(count: usize) -> String {
    files::selected_count(count as i64)
}

fn human_size(bytes: u64) -> String {
    aurora_i18n::format_bytes_binary_current(bytes)
}

/// The type-column label, translated here rather than read from
/// `Item::kind()`: that helper is core state and returns a fixed Chinese
/// string, which would leave one column untranslated in every other language.
fn item_kind(item: &Item) -> String {
    if item.is_dir {
        return files::t(files::Key::KindFolder).to_string();
    }
    match item.extension() {
        extension if extension.is_empty() => files::t(files::Key::KindText).to_string(),
        extension => files::one(files::Key::KindExtension, extension.to_uppercase()),
    }
}

/// Prompt validation shared by rename and new folder, so both reject the same
/// names. `None` means the name can be attempted.
fn validate_name(value: &str) -> Option<String> {
    if value.is_empty() {
        Some(files::t(files::Key::NameRequired).to_string())
    } else if value.contains('/') || value == "." || value == ".." {
        Some(files::t(files::Key::NameInvalid).to_string())
    } else {
        None
    }
}

/// A free name under `directory`, starting from the localized default
/// (`New folder`, `Neuer Ordner`, …) and adding the usual ` (2)` suffix.
///
/// `ops::create_folder` does the same, but its base name is a fixed English
/// string; the prompt's default name is already translated, so the caller
/// owns the suffix here instead.
fn free_folder_name(directory: &Path, base: &str) -> String {
    if !directory.join(base).exists() {
        return base.to_string();
    }
    for suffix in 2..1000 {
        let candidate = format!("{base} ({suffix})");
        if !directory.join(&candidate).exists() {
            return candidate;
        }
    }
    base.to_string()
}

/// The mime type to accept from a drag offer.
///
/// `text/uri-list` is the standard form and wins; `text/plain` is the fallback
/// a terminal or a simple viewer offers. Anything else is refused, which lets
/// the compositor cancel the drop instead of sending a payload the file
/// manager cannot interpret.
fn preferred_drop_mime(types: &[String]) -> Option<String> {
    let has = |mime: &str| types.iter().any(|candidate| candidate == mime);
    if has("text/uri-list") {
        Some("text/uri-list".to_string())
    } else if has("text/plain") {
        Some("text/plain".to_string())
    } else {
        None
    }
}

/// Copy dropped sources into `destination`, refusing a folder that contains it.
///
/// `ops::copy_into` has no recursion guard. An external source can name any
/// directory, including one that contains the destination, and
/// `copy_recursive` would keep finding the growing copy.
fn copy_drop_sources(sources: Vec<PathBuf>, destination: &Path) -> ops::Report {
    let mut safe = Vec::with_capacity(sources.len());
    let mut refused = Vec::new();
    for source in sources {
        if destination.starts_with(&source) {
            refused.push((source, "cannot copy a folder into itself".to_string()));
        } else {
            safe.push(source);
        }
    }
    let mut report = ops::copy_into(&safe, destination);
    report.failed.extend(refused);
    report
}

/// Read a drop's payload with a timeout and a size cap.
///
/// The pipe is not the window's: another client owns the write end, so a
/// client that starts a drop and then stalls must not block the UI thread (it
/// runs on a worker) or allocate without bound. `poll` gives the file
/// descriptor a deadline; the cap turns a runaway stream into an error.
fn read_drop_pipe(mut pipe: ReadPipe) -> std::result::Result<Vec<u8>, String> {
    let fd = pipe.as_raw_fd();
    let mut payload = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let mut poll_fd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `poll_fd` is a valid, live `pollfd` for the duration of the
        // call; the descriptor belongs to `pipe`.
        let ready = unsafe { libc::poll(&mut poll_fd, 1, DROP_READ_TIMEOUT.as_millis() as i32) };
        if ready < 0 {
            let err = std::io::Error::last_os_error();
            // A signal delivered to the worker is not the source's fault;
            // wait out the rest of the deadline.
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err.to_string());
        }
        if ready == 0 {
            return Err("the drag source did not send its data".to_string());
        }
        let read = pipe.read(&mut buffer).map_err(|err| err.to_string())?;
        if read == 0 {
            break;
        }
        if payload.len() + read > DROP_PAYLOAD_LIMIT {
            return Err("the drop payload is too large".to_string());
        }
        payload.extend_from_slice(&buffer[..read]);
    }
    Ok(payload)
}

/// The paths a drop payload names.
///
/// `text/uri-list` is one URI per line (RFC 2483); `text/plain` is a fallback
/// that some clients fill with raw paths. Both forms are accepted for either
/// mime so a slightly non-conforming source still works, while non-local URIs
/// (`http:`, `file://remote/...`) are dropped instead of being guessed at.
fn parse_drop_payload(mime: &str, payload: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in payload.lines() {
        let line = line.trim();
        // A comment line is legal in a URI list.
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(path) = parse_drop_line(mime, line) {
            paths.push(path);
        }
    }
    paths
}

fn parse_drop_line(mime: &str, line: &str) -> Option<PathBuf> {
    let is_uri = line
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file://"));
    if is_uri {
        let rest = &line[7..];
        // `file:///path` has an empty host; `file://localhost/path` is the
        // only other local form. A remote host is not something this file
        // manager can copy from.
        let (host, path) = match rest.strip_prefix('/') {
            Some(path) => ("", path),
            None => rest.split_once('/').unwrap_or((rest, "")),
        };
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        if path.is_empty() {
            return None;
        }
        // A URI fragment or query is not part of the file name; the file
        // manager's own source percent-encodes `#` and `?`, so an unescaped
        // one here is URI syntax, not a byte of the path.
        let path = path.split(['?', '#']).next().unwrap_or(path);
        if path.is_empty() {
            return None;
        }
        let decoded = ops::percent_decode(path);
        let path = PathBuf::from(format!("/{decoded}"));
        // Copying the filesystem root recursively is never what a drop means
        // and would run for hours before failing on a permission.
        return (path.is_absolute() && path != Path::new("/")).then_some(path);
    }
    // `text/plain` may be raw paths; also tolerate a URI list that was offered
    // as plain text. A relative path would resolve against the file manager's
    // cwd, not the source's, so it is refused.
    if mime == "text/plain" || mime == "text/uri-list" {
        let path = PathBuf::from(line);
        if path.is_absolute() && path != Path::new("/") {
            return Some(path);
        }
    }
    None
}

/// The `file://` URI a drag advertises for `path`.
///
/// Path bytes outside the URI unreserved set are percent-encoded: a file name
/// with a space, `#` or non-ASCII character must survive the text round trip
/// through another process. A relative path (possible when
/// `AURORA_FILES_START` is relative) is made absolute first, because
/// `file://` has no meaning otherwise.
fn uri_for_path(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|directory| directory.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut uri = String::from("file://");
    for byte in absolute.to_string_lossy().bytes() {
        let unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/');
        if unreserved {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// A local calendar time, as `localtime_r` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalTime {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    /// Days since 1970-01-01 in the local calendar, for "today"/"yesterday".
    day_number: i64,
}

/// `seconds` since the epoch as local time.
///
/// Rust's `SystemTime` has no time zone; the file manager stores timestamps as
/// epoch seconds, and the design's modified column reads local clock time
/// ("今天 14:32"), so the conversion goes through libc like `statvfs` does.
fn local_time(seconds: u64) -> Option<LocalTime> {
    let timestamp = seconds as libc::time_t;
    // SAFETY: `localtime_r` writes a `tm` owned by this frame and reads the
    // timestamp beside it; both outlive the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::localtime_r(&timestamp, &mut tm) };
    if result.is_null() {
        return None;
    }
    let year = tm.tm_year + 1900;
    let month = (tm.tm_mon + 1) as u32;
    let day = tm.tm_mday as u32;
    Some(LocalTime {
        year,
        month,
        day,
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
        day_number: days_from_civil(year as i64, month, day),
    })
}

/// Howard Hinnant's `days_from_civil`, used to compare local calendar days.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp as i64 + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `今天 14:32` / `Yesterday 18:04` for a timestamp within two local days.
fn relative_day_label(day: i64, now: i64, hour: u32, minute: u32) -> Option<String> {
    let time = format!("{hour:02}:{minute:02}");
    if day == now {
        Some(files::one(files::Key::TodayTime, time))
    } else if day + 1 == now {
        Some(files::one(files::Key::YesterdayTime, time))
    } else {
        None
    }
}

fn format_time(time: SystemTime, now: SystemTime) -> String {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let now_seconds = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(seconds);
    let Some(local) = local_time(seconds) else {
        return String::new();
    };
    let Some(today) = local_time(now_seconds) else {
        return String::new();
    };
    if let Some(label) =
        relative_day_label(local.day_number, today.day_number, local.hour, local.minute)
    {
        return label;
    }
    format!(
        "{} {:02}:{:02}",
        aurora_i18n::short_date(local.year, local.month, local.day),
        local.hour,
        local.minute
    )
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        if let (Some(w), Some(h)) = (configure.new_size.0, configure.new_size.1) {
            self.width = w.get();
            self.height = h.get();
        }
        self.configured = true;
        if let Err(err) = self.draw(qh) {
            eprintln!("files draw failed: {err:?}");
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
            self.redraw(qh);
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
        if self.data_device.is_none() {
            // Dragging is a pointer gesture, but the device also delivers the
            // `leave` when a drag comes back over the window, so it is created
            // for any seat capability.
            self.data_device = Some(self.data_device_manager.get_data_device(qh, &seat));
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = &self.pointer {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
            if self.keyboard.is_some() {
                self.ime.bind(&seat, qh);
            }
        }
        if capability == Capability::Touch && self.touch.is_none() {
            self.touch = self.seat_state.get_touch(qh, &seat).ok();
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
            self.ime.unbind();
            keyboard.release();
        }
        if capability == Capability::Touch
            && let Some(touch) = self.touch.take()
        {
            self.cancel_touch_interaction();
            touch.release();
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
            let hint = if self.prompt.is_some() {
                aurora_ui::CursorHint::Text
            } else {
                self.feedback.cursor_hint()
            };
            self.cursor_shape.sync_pointer(&event.kind, hint);
            let (x, y) = event.position;
            let (button, press_serial) = match event.kind {
                PointerEventKind::Axis { vertical, .. }
                    if self.text_size != TextSize::Normal
                        && x < f64::from(SIDEBAR)
                        && self.prompt.is_none()
                        && self.picker.is_none() =>
                {
                    let delta = if vertical.discrete != 0 {
                        vertical.discrete * 28
                    } else {
                        vertical.absolute.round() as i32
                    };
                    self.sidebar_scroll = self.sidebar_scroll.saturating_add(delta);
                    self.redraw(qh);
                    continue;
                }
                PointerEventKind::Leave { .. } => {
                    self.last_click = None;
                    if self.marquee.take().is_some() {
                        self.redraw(qh);
                    }
                    if self.hover.take().is_some() {
                        self.redraw(qh);
                    }
                    // A compositor that does not keep the implicit grab sends
                    // a leave instead of surface-local motion outside the
                    // window; either signal turns the armed drag into a real
                    // data-device drag.
                    self.begin_external_drag(qh);
                    continue;
                }
                PointerEventKind::Motion { .. } if self.marquee.is_some() => {
                    self.update_marquee(x, y);
                    self.redraw(qh);
                    continue;
                }
                PointerEventKind::Motion { .. } if self.drag.is_none() => {
                    // No gesture in flight: this is the design's hover state
                    // for rows and sidebar places.
                    let hover = self
                        .regions
                        .iter()
                        .find(|(region, _)| region.contains(x, y))
                        .and_then(|(_, action)| match action {
                            Action::Row(index) => Some(Hover::Row(*index)),
                            Action::Place(place) => Some(Hover::Place(*place)),
                            Action::Menu(action) => Some(Hover::Menu(*action)),
                            Action::State(action) => Some(Hover::State(*action)),
                            _ => None,
                        });
                    if hover != self.hover {
                        self.hover = hover;
                        self.redraw(qh);
                    }
                    continue;
                }
                PointerEventKind::Motion { .. } => {
                    let Some(dragging) = self.drag.as_ref() else {
                        continue;
                    };
                    let (origin_x, origin_y) = dragging.origin;
                    let distance = (x - origin_x).powi(2) + (y - origin_y).powi(2);
                    if !dragging.active && distance < DRAG_THRESHOLD * DRAG_THRESHOLD {
                        continue;
                    }
                    let target = self.drop_target_at(x, y);
                    if let Some(drag) = self.drag.as_mut() {
                        drag.current = (x, y);
                        drag.active = true;
                        drag.target = target;
                    }
                    // A drag claims the press: releasing must not open or
                    // collapse the selection.
                    self.pending_click = None;
                    self.last_click = None;
                    // The wl_data_source is created when the drag leaves the
                    // window, not when it crosses the threshold: inside the
                    // window the legacy gesture must stay in charge, so a
                    // quick drag-and-release over a folder cannot lose the
                    // move to a drop negotiation that has not round-tripped
                    // yet. With the compositor's implicit grab the pointer
                    // focus stays here, which is why "outside" arrives as
                    // surface-local motion outside 0..size (a compositor
                    // without the grab sends a leave, handled below).
                    // Only a real pointer press has a serial the compositor
                    // accepts; the headless hook (`press_serial: None`) stays
                    // an in-window drag.
                    let outside = x < 0.0
                        || y < 0.0
                        || x >= f64::from(self.width)
                        || y >= f64::from(self.height);
                    if outside {
                        self.begin_external_drag(qh);
                    }
                    self.redraw(qh);
                    continue;
                }
                PointerEventKind::Release {
                    button: 0x110,
                    time,
                    ..
                } => {
                    if self.marquee.take().is_some() {
                        self.redraw(qh);
                        continue;
                    }
                    // While the compositor's DnD grab is active this window
                    // receives no pointer release; a release here means a
                    // compositor denied `start_drag`, so drop the unused
                    // source and let the in-window path finish the gesture.
                    if self.drag_source.is_some() {
                        self.clear_drag_source();
                    }
                    let drag = self.drag.take();
                    if drag.is_none() && self.pending_click.is_none() {
                        continue;
                    }
                    if let Some(drag) = drag.filter(|drag| drag.active) {
                        self.drop_drag(drag);
                    } else if let Some((index, origin)) = self.pending_click.take() {
                        self.release_row(
                            index,
                            origin,
                            RowClick {
                                index,
                                position: (x, y),
                                time,
                            },
                        );
                    }
                    if self.needs_reload {
                        self.needs_reload = false;
                        self.reload();
                    }
                    self.redraw(qh);
                    continue;
                }
                PointerEventKind::Press { button, serial, .. } => (button, serial),
                _ => continue,
            };

            // A modal (prompt or Open With) owns every click.
            if self.storage.visible() {
                if button == 0x110
                    && let Some(action) =
                        self.regions
                            .iter()
                            .find_map(|(region, action)| match action {
                                Action::Storage(action) if region.contains(x, y) => Some(*action),
                                _ => None,
                            })
                {
                    self.storage_action(action);
                    self.redraw(qh);
                }
                continue;
            }
            if self.prompt.is_some() {
                continue;
            }
            if self.picker.is_some() {
                if button == 0x110
                    && let Some(picker_action) =
                        self.regions
                            .iter()
                            .find_map(|(region, action)| match action {
                                Action::Picker(action) if region.contains(x, y) => Some(*action),
                                _ => None,
                            })
                {
                    self.handle_picker(picker_action);
                    self.redraw(qh);
                }
                continue;
            }

            // Right click: open the context menu, selecting the row under the
            // pointer first so the verbs act on what was clicked.
            if button == 0x111 {
                // A right click ends any armed left-button gesture, so the
                // eventual left release does not open the row underneath.
                self.drag = None;
                self.pending_click = None;
                self.last_click = None;
                self.marquee = None;
                let target = self
                    .regions
                    .iter()
                    .find(|(region, _)| region.contains(x, y))
                    .and_then(|(_, action)| match action {
                        Action::Row(index) => Some(*index),
                        _ => None,
                    });
                if let Some(index) = target {
                    let already = self.browser.selection().contains(index);
                    if !already {
                        self.browser.selection_mut().click(index);
                    }
                }
                self.open_context(x, y, target);
                self.hover = None;
                self.redraw(qh);
                continue;
            }
            if button != 0x110 {
                continue;
            }

            // The menu is painted above the listing. Dispatch its clicks
            // before clearing the row target or hit-testing the row below.
            if let Some(menu) = self.context.as_ref() {
                let clicked = self.regions.iter().rev().take(menu.items.len()).find_map(
                    |(region, action)| match action {
                        Action::Menu(action) if region.contains(x, y) => Some(*action),
                        _ => None,
                    },
                );
                if let Some(action) = clicked {
                    self.run_menu(action);
                    if self.needs_reload {
                        self.needs_reload = false;
                        self.reload();
                    }
                    self.redraw(qh);
                    continue;
                }
                self.context = None;
                self.hover = None;
            }

            // The region lookup gives a row's index; the modifier state comes
            // from the seat, which is what makes Ctrl/Shift clicking work.
            let toggle = self.modifiers.ctrl;
            let extend = self.modifiers.shift;
            let action = self
                .regions
                .iter()
                .find(|(region, _)| region.contains(x, y))
                .map(|(_, action)| action.clone());
            let Some(action) = action else {
                self.last_click = None;
                if self
                    .list_region()
                    .is_some_and(|region| region.contains(x, y))
                {
                    let previous = self.browser.selection().clone();
                    let base = if toggle || extend {
                        previous.clone()
                    } else {
                        Selection::default()
                    };
                    *self.browser.selection_mut() = base.clone();
                    self.marquee = Some(Marquee {
                        origin: (x, y),
                        previous,
                        base,
                        rect: None,
                    });
                    self.hover = None;
                    self.redraw(qh);
                }
                continue;
            };
            if toggle || extend || !matches!(action, Action::Row(_)) {
                self.last_click = None;
            }
            match action {
                Action::Place(Place::Home) => {
                    self.leave_trash();
                    self.go_home();
                }
                Action::Place(Place::Trash) => self.open_trash(),
                Action::Place(Place::Back) => self.go_back(),
                Action::Place(Place::Forward) => self.go_forward(),
                Action::Place(Place::Parent) => self.go_parent(),
                Action::Place(Place::Downloads) => {
                    self.leave_trash();
                    self.navigate(self.directory_of(Place::Downloads));
                }
                Action::Place(Place::Pictures) => {
                    self.leave_trash();
                    self.navigate(self.directory_of(Place::Pictures));
                }
                Action::Place(Place::Documents) => {
                    self.leave_trash();
                    self.navigate(self.directory_of(Place::Documents));
                }
                Action::Place(Place::Recent) => self.open_collection(Location::Recent),
                Action::Place(Place::Starred) => self.open_collection(Location::Starred),
                Action::Storage(action) => self.storage_action(action),
                Action::Navigate(path) => self.navigate(path),
                Action::Sort(key) => {
                    self.browser.sort_by(key);
                    self.offset = 0;
                }
                Action::Mode(mode) => {
                    self.browser.set_mode(mode);
                    self.offset = 0;
                }
                Action::Row(index) => {
                    if toggle && extend {
                        self.browser.selection_mut().extend_adding(index);
                    } else if toggle {
                        self.browser.selection_mut().toggle(index);
                    } else if extend {
                        self.browser.selection_mut().extend(index);
                    } else {
                        self.pending_click = Some((index, (x, y)));
                        if !self.browser.selection().contains(index) {
                            self.browser.selection_mut().click(index);
                        }
                        // The trash holds the parked copies; moving them out
                        // directly would leave their `.trashinfo` behind.
                        if self.trash_view.is_none() && self.collection_label().is_none() {
                            self.drag =
                                Some(Drag::new(self.selected_paths(), (x, y), Some(press_serial)));
                        }
                    }
                }
                Action::Menu(action) => self.run_menu(action),
                Action::State(action) => self.run_state_action(action),
                Action::Picker(picker_action) => self.handle_picker(picker_action),
            }
            if self.needs_reload {
                self.needs_reload = false;
                self.reload();
            }
            self.redraw(qh);
        }
    }
}

impl App {
    fn release_row(&mut self, index: usize, origin: (f64, f64), click: RowClick) {
        let (x, y) = click.position;
        let previous = self.last_click.take();
        if (x - origin.0).hypot(y - origin.1) >= DRAG_THRESHOLD
            || !self.regions.iter().any(|(region, action)| {
                matches!(action, Action::Row(row) if *row == index) && region.contains(x, y)
            })
        {
            return;
        }
        self.browser.selection_mut().click(index);
        if previous.is_some_and(|previous| {
            previous.index == index
                && click.time.wrapping_sub(previous.time) <= DOUBLE_CLICK_MS
                && (x - previous.position.0).hypot(y - previous.position.1) < DRAG_THRESHOLD
        }) {
            self.activate(index);
        } else {
            self.last_click = Some(click);
        }
    }

    fn list_region(&self) -> Option<Region> {
        let top = self.list_top();
        let height = self.height as i32 - self.px(STATUS_BAR) - top;
        (self.load_error.is_none() && height > 0)
            .then(|| Region::new(SIDEBAR, top, (self.width as i32 - SIDEBAR).max(0), height))
    }

    fn update_marquee(&mut self, x: f64, y: f64) {
        let Some(bounds) = self.list_region() else {
            return;
        };
        let Some(marquee) = self.marquee.as_mut() else {
            return;
        };
        let (origin_x, origin_y) = marquee.origin;
        if marquee.rect.is_none() && (x - origin_x).hypot(y - origin_y) < DRAG_THRESHOLD {
            return;
        }
        let (x, y) = bounds.clamp((x, y));
        let rect = Region {
            x: x.min(origin_x),
            y: y.min(origin_y),
            width: (x - origin_x).abs(),
            height: (y - origin_y).abs(),
        };
        marquee.rect = Some(rect);
        let mut selection = marquee.base.clone();
        selection.add_indices(
            self.regions
                .iter()
                .filter_map(|(region, action)| match action {
                    Action::Row(index) if rect.intersects(*region) => Some(*index),
                    _ => None,
                }),
        );
        *self.browser.selection_mut() = selection;
    }

    /// The design's empty-folder state (`states.html` `.emptybox` in the
    /// files/empty pane): a centred card with the folder glyph, a heading,
    /// one line of explanation and a 新建文件夹 button. The trash keeps its
    /// own copy and no button, because "create something" is not a trash
    /// action.
    fn draw_empty_state(
        &mut self,
        canvas: &mut RasterSurface,
        content_x: i32,
        content_width: i32,
        list_top: i32,
        list_height: i32,
    ) {
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let card = colour(theme.card());
        let secondary = colour(theme.text_2);
        let tertiary = colour(theme.text_3);
        let (heading, body) = if self.trash_view.is_some() {
            (
                files::t(files::Key::EmptyTrashHeading),
                files::t(files::Key::EmptyTrashBody),
            )
        } else {
            (
                files::t(files::Key::EmptyFolderHeading),
                files::t(files::Key::EmptyFolderBody),
            )
        };
        let body_style = TextStyle::new(8.5, 12.0, "Inter");
        let box_w = (content_width - 96).clamp(240, 420);
        let line_width = (box_w - 48) as f32;
        // The trash card keeps its existing 150 px height and has no glyph or
        // button: only the folder offers creation.
        let trash = self.trash_view.is_some();
        let body_lines = if trash {
            1
        } else {
            self.paragraph_lines(&body, line_width, body_style)
                .len()
                .min(2)
        };
        let box_h = if trash {
            150
        } else {
            // glyph + 8 + heading + 6 + body + 10 + button, with the
            // delivery's 28 px breathing room above and below.
            STATE_ICON + 8 + 15 + 6 + 12 * body_lines as i32 + 10 + STATE_BUTTON_HEIGHT + 56
        };
        let x = content_x + (content_width - box_w) / 2;
        let y = list_top + (list_height - box_h) / 2;
        canvas.fill_rounded_rect(x as f32, y as f32, box_w as f32, box_h as f32, 9.0, card);
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            box_w as f32,
            box_h as f32,
            9.0,
            colour(theme.hairline),
        );
        let center_x = x + box_w / 2;
        if trash {
            self.draw_centered_line(
                canvas,
                &heading,
                center_x,
                y + 40,
                (box_w - 24) as f32,
                TextStyle::new(10.5, 15.0, "Inter").weight(WEIGHT_LABEL),
                secondary,
            );
            self.draw_centered_paragraph(
                canvas,
                &body,
                center_x,
                y + 62,
                line_width,
                2,
                body_style,
                tertiary,
            );
        } else {
            draw_folder_glyph(
                canvas,
                center_x - STATE_ICON / 2,
                y + 28,
                STATE_ICON,
                tertiary,
            );
            self.draw_centered_line(
                canvas,
                &heading,
                center_x,
                y + 70,
                (box_w - 24) as f32,
                TextStyle::new(10.5, 15.0, "Inter").weight(WEIGHT_LABEL),
                secondary,
            );
            self.draw_centered_paragraph(
                canvas,
                &body,
                center_x,
                y + 91,
                line_width,
                2,
                body_style,
                tertiary,
            );
            let button_y = y + box_h - 28 - STATE_BUTTON_HEIGHT;
            self.draw_state_button(
                canvas,
                &files::t(files::Key::NewFolder),
                center_x,
                button_y,
                StateAction::NewFolder,
            );
            if env::var_os("AURORA_FILES_DUMP_STATE").is_some() {
                eprintln!("files-state-actions new-folder");
            }
        }
        if env::var_os("AURORA_FILES_DUMP_STATE").is_some() {
            eprintln!("files-empty-heading {heading}");
            eprintln!("files-state-size {}x{}", self.width, self.height);
        }
    }

    fn draw_collection_empty(
        &mut self,
        canvas: &mut RasterSurface,
        label: files::Key,
        x: i32,
        width: i32,
        y: i32,
        height: i32,
    ) {
        let (icon, heading, body) = if label == files::Key::PlaceRecent {
            (
                "clock",
                files::Key::EmptyRecentHeading,
                files::Key::EmptyRecentBody,
            )
        } else {
            (
                "star",
                files::Key::EmptyStarredHeading,
                files::Key::EmptyStarredBody,
            )
        };
        let theme = self.theme;
        let colour = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        let center = x + width / 2;
        let body_style = TextStyle::new(11.0, 16.0, "Inter");
        let body_width = (width - 32).max(1) as f32;
        let body = files::t(body);
        let lines = self
            .paragraph_lines(&body, body_width, body_style)
            .len()
            .min(2) as i32;
        // `prototype.html .files-collection-empty`: 32 px icon, 8 px to the
        // title, 20 px headline box, then 4 px before 16 px body lines.
        let top = y + (height - (32 + 8 + 20 + 4 + 16 * lines)) / 2;
        if let Some(mask) = load_sidebar_icon(&mut self.sidebar_icons, icon, theme.dark, 32) {
            blend_sidebar_icon(canvas, &mask, center - 16, top, colour(theme.text_3), 1.0);
        }
        self.draw_centered_line(
            canvas,
            &files::t(heading),
            center,
            top + 40,
            body_width,
            TextStyle::new(14.0, 20.0, "Inter").weight(WEIGHT_TITLE),
            colour(theme.text),
        );
        self.draw_centered_paragraph(
            canvas,
            &body,
            center,
            top + 64,
            body_width,
            2,
            body_style,
            colour(theme.text_2),
        );
    }

    /// The design's permission/read error (`states.html` files/error):
    /// warning glyph in `danger`, a danger heading, the reason and the two
    /// actions stacked under it. The sidebar and toolbar stay live, so the
    /// user can leave without the error card having to offer navigation.
    fn draw_error_state(
        &mut self,
        canvas: &mut RasterSurface,
        content_x: i32,
        content_width: i32,
        list_top: i32,
        list_height: i32,
    ) {
        let Some(load) = self.load_error.as_ref() else {
            return;
        };
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let card = colour(theme.card());
        let danger = colour(theme.danger);
        let tertiary = colour(theme.text_3);
        let title = files::t(files::Key::ErrorLocationTitle);
        let body = error_body(load);
        let body_style = TextStyle::new(8.5, 12.0, "Inter");
        let box_w = (content_width - 96).clamp(300, 560);
        let line_width = (box_w - 48) as f32;
        let body_lines = self
            .paragraph_lines(&body, line_width, body_style)
            .len()
            .min(2) as i32;
        let content_h = STATE_ICON
            + 8
            + 15
            + 6
            + 12 * body_lines
            + 12
            + STATE_BUTTON_HEIGHT
            + 6
            + STATE_BUTTON_HEIGHT;
        let box_h = content_h + 56;
        let x = content_x + (content_width - box_w) / 2;
        let y = list_top + (list_height - box_h) / 2;
        let center_x = x + box_w / 2;
        canvas.fill_rounded_rect(x as f32, y as f32, box_w as f32, box_h as f32, 9.0, card);
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            box_w as f32,
            box_h as f32,
            9.0,
            colour(theme.hairline),
        );
        draw_warning_glyph(
            canvas,
            center_x - STATE_ICON / 2,
            y + 28,
            STATE_ICON,
            danger,
        );
        self.draw_centered_line(
            canvas,
            &title,
            center_x,
            y + 70,
            (box_w - 24) as f32,
            TextStyle::new(10.5, 15.0, "Inter").weight(WEIGHT_LABEL),
            danger,
        );
        self.draw_centered_paragraph(
            canvas,
            &body,
            center_x,
            y + 91,
            line_width,
            2,
            body_style,
            tertiary,
        );
        let retry_y = y + 91 + 12 * body_lines + 12;
        self.draw_state_button(
            canvas,
            &files::t(files::Key::Retry),
            center_x,
            retry_y,
            StateAction::Retry,
        );
        self.draw_state_button(
            canvas,
            &files::t(files::Key::GoHome),
            center_x,
            retry_y + STATE_BUTTON_HEIGHT + 6,
            StateAction::Home,
        );
        if env::var_os("AURORA_FILES_DUMP_STATE").is_some() {
            eprintln!("files-state-actions retry,home");
            eprintln!("files-state-size {}x{}", self.width, self.height);
        }
    }

    /// One `.btn` from the delivery: 20 px high with 7 px side padding at the
    /// mock's 8 px type, which the app's 9 px label scales to 22 px and 12 px
    /// padding. The card sits on `--win`, so the button takes the window
    /// surface inside the card and the card-hover token under the pointer.
    fn draw_state_button(
        &mut self,
        canvas: &mut RasterSurface,
        label: &str,
        center_x: i32,
        y: i32,
        action: StateAction,
    ) {
        let theme = self.theme;
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let style = TextStyle::new(9.0, 14.0, "Inter").weight(TextWeight::MEDIUM);
        let label_width = self.text.measure_styled(label, style).ceil() as i32;
        let width = (label_width + STATE_BUTTON_PAD * 2).max(64);
        let x = center_x - width / 2;
        let hovered = self.hover == Some(Hover::State(action));
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            STATE_BUTTON_HEIGHT as f32,
            STATE_BUTTON_RADIUS,
            if hovered {
                colour(theme.card_hover())
            } else {
                colour(theme.surface)
            },
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            STATE_BUTTON_HEIGHT as f32,
            STATE_BUTTON_RADIUS,
            colour(theme.hairline),
        );
        self.draw_centered_line(
            canvas,
            label,
            center_x,
            y + 4,
            (width - 10) as f32,
            style,
            if hovered {
                colour(theme.text)
            } else {
                colour(theme.text_2)
            },
        );
        self.regions.push((
            Region::new(x, y, width, STATE_BUTTON_HEIGHT),
            Action::State(action),
        ));
    }

    /// Wrap `text` at spaces into at most `max_lines` centred lines of
    /// `max_width`; the delivery's Chinese copy is one line, but the error
    /// body is translated and an OS reason can be longer, so cutting it to a
    /// single ellipsized line would remove the explanation.
    #[allow(clippy::too_many_arguments)]
    fn draw_centered_paragraph(
        &mut self,
        canvas: &mut RasterSurface,
        text: &str,
        center_x: i32,
        y: i32,
        max_width: f32,
        max_lines: usize,
        style: TextStyle,
        colour: TextColor,
    ) -> i32 {
        let lines = self.paragraph_lines(text, max_width, style);
        let shown = lines.len().min(max_lines.max(1));
        for (index, line) in lines.iter().take(shown).enumerate() {
            self.draw_centered_line(
                canvas,
                line,
                center_x,
                y + index as i32 * style.line_height as i32,
                max_width,
                style,
                colour,
            );
        }
        shown as i32
    }

    /// The lines [`Self::draw_centered_paragraph`] would draw. A language
    /// without spaces (Chinese, Japanese) stays one line; the card is sized
    /// for the count, so a two-line translation does not overlap the button.
    fn paragraph_lines(&mut self, text: &str, max_width: f32, style: TextStyle) -> Vec<String> {
        let mut lines = Vec::new();
        let mut current = String::new();
        for word in text.split(' ') {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if current.is_empty() || self.text.measure_styled(&candidate, style) <= max_width {
                current = candidate;
            } else {
                lines.push(current);
                current = word.to_string();
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }

    fn redraw(&mut self, qh: &QueueHandle<Self>) {
        if self.configured
            && let Err(err) = self.draw(qh)
        {
            eprintln!("files redraw failed: {err:?}");
        }
    }

    /// Run a context-menu entry. The menu closes either way.
    fn run_menu(&mut self, action: MenuAction) {
        let target = self.context.as_ref().and_then(|menu| menu.target);
        self.context = None;
        self.hover = None;
        match action {
            MenuAction::Open => {
                if let Some(index) = target {
                    self.activate(index);
                }
            }
            MenuAction::OpenWith => {
                if let Some(index) = target {
                    self.open_with(index);
                }
            }
            MenuAction::Copy => self.set_clipboard(false),
            MenuAction::Compress => self.compress_selection(),
            MenuAction::Extract => {
                if let Some(index) = target {
                    self.extract_selection(index);
                }
            }
            MenuAction::Cut => self.set_clipboard(true),
            MenuAction::Paste => self.paste(),
            MenuAction::Rename => self.begin_rename(),
            MenuAction::Star | MenuAction::Unstar => {
                if let Some(item) = target.and_then(|index| self.browser.item(index)) {
                    let result = std::path::absolute(&item.path).and_then(|path| {
                        aurora_common::settings::FilePlaces::set_file_starred(
                            &path,
                            action == MenuAction::Star,
                        )
                    });
                    match result {
                        Ok(()) => {
                            self.needs_reload =
                                self.collection_label() == Some(files::Key::PlaceStarred);
                        }
                        Err(err) => self.error = files::one(files::Key::StarError, err),
                    }
                }
            }
            MenuAction::NewFolder => self.begin_new_folder(),
            MenuAction::Trash => self.trash_selection(),
            MenuAction::Restore => self.restore_selection(),
            MenuAction::DeleteForever => self.delete_selection_permanently(),
            MenuAction::EmptyTrash => self.empty_trash(),
        }
    }

    /// Open the Open With dialog for a file even when a default exists.
    fn open_with(&mut self, index: usize) {
        let Some(item) = self.browser.item(index).cloned() else {
            return;
        };
        if item.is_dir {
            self.navigate(item.path);
            return;
        }
        let mime = aurora_apps::Registry::mime_of(&item.path);
        let registry = aurora_apps::Registry::load();
        let candidates = external_candidates(&registry, &mime);
        if candidates.is_empty() {
            self.error = files::two(files::Key::NoApplication, &item.name, &mime);
            return;
        }
        self.picker = Some(Picker {
            path: item.path,
            name: item.name,
            mime,
            candidates,
            selected: 0,
        });
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        if !self.keyboard_focus {
            self.keyboard_focus = true;
            self.redraw(qh);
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
        if self.keyboard_focus {
            self.keyboard_focus = false;
            self.redraw(qh);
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
        self.last_click = None;
        // While the Open With dialog is up it owns the keyboard: Escape
        // cancels, Up/Down move the highlight and Return opens the highlighted
        // application (Shift+Return also remembers it).
        if self.picker.is_some() {
            match event.keysym {
                Keysym::Escape => self.handle_picker(PickerAction::Cancel),
                Keysym::Return | Keysym::KP_Enter
                    if self
                        .picker
                        .as_ref()
                        .is_some_and(|picker| picker.candidates.is_empty()) =>
                {
                    self.handle_picker(PickerAction::Cancel);
                }
                Keysym::Return | Keysym::KP_Enter => {
                    self.handle_picker(if self.modifiers.shift {
                        PickerAction::Remember
                    } else {
                        PickerAction::Choose(usize::MAX)
                    });
                }
                Keysym::Up => {
                    if let Some(picker) = self.picker.as_mut()
                        && picker.selected > 0
                    {
                        picker.selected -= 1;
                    }
                }
                Keysym::Down => {
                    if let Some(picker) = self.picker.as_mut()
                        && picker.selected + 1 < picker.candidates.len()
                    {
                        picker.selected += 1;
                    }
                }
                _ => {}
            }
            if self.configured
                && let Err(err) = self.draw(qh)
            {
                eprintln!("files redraw failed: {err:?}");
            }
            return;
        }
        // A prompt owns the keyboard: Enter applies, Escape cancels.
        if self.storage.visible() {
            self.storage_key(&event);
            self.redraw(qh);
            return;
        }
        if self.prompt.is_some() {
            match event.keysym {
                Keysym::Escape => self.prompt = None,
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
            if self.needs_reload {
                self.needs_reload = false;
                self.reload();
            }
            self.redraw(qh);
            return;
        }

        // An open context menu takes the navigation keys and Escape.
        if self.context.is_some() {
            self.context = None;
            self.hover = None;
            self.redraw(qh);
            return;
        }

        // Escape cancels an in-flight drag instead of closing the window.
        if event.keysym == Keysym::Escape {
            if let Some(marquee) = self.marquee.take() {
                *self.browser.selection_mut() = marquee.previous;
                self.redraw(qh);
                return;
            }
            if self.drag.take().is_some() {
                self.pending_click = None;
                self.redraw(qh);
                return;
            }
        }

        let count = self.browser.items().len();
        let ctrl = self.modifiers.ctrl;
        let shift = self.modifiers.shift;
        match event.keysym {
            Keysym::Escape => {
                self.exit = true;
                return;
            }
            Keysym::BackSpace => self.go_parent(),
            Keysym::Return | Keysym::KP_Enter => {
                let selection = self.browser.selection();
                if let Some(index) = selection
                    .primary()
                    .filter(|index| selection.contains(*index))
                {
                    self.activate(index);
                }
            }
            Keysym::Up => {
                let step = if self.large_grid() {
                    self.grid_columns() as isize
                } else {
                    1
                };
                self.browser.selection_mut().step(-step, count);
                self.ensure_visible(self.visible_rows());
            }
            Keysym::Down => {
                let step = if self.large_grid() {
                    self.grid_columns() as isize
                } else {
                    1
                };
                self.browser.selection_mut().step(step, count);
                self.ensure_visible(self.visible_rows());
            }
            Keysym::Left | Keysym::Right if self.large_grid() => {
                self.browser
                    .selection_mut()
                    .step(if event.keysym == Keysym::Left { -1 } else { 1 }, count);
                self.ensure_visible(self.visible_rows());
            }
            Keysym::Home => {
                if count > 0 {
                    self.browser.selection_mut().click(0);
                    self.offset = 0;
                }
            }
            Keysym::End => {
                if count > 0 {
                    self.browser.selection_mut().click(count - 1);
                    self.ensure_visible(self.visible_rows());
                }
            }
            Keysym::F2 if self.collection_label().is_none() => self.begin_rename(),
            Keysym::Delete if self.collection_label().is_none() => {
                if self.trash_view.is_some() {
                    self.delete_selection_permanently();
                } else {
                    self.trash_selection();
                }
            }
            Keysym::F5 => self.needs_reload = true,
            Keysym::Page_Up => {
                let page = self.visible_page();
                self.browser.selection_mut().step(-page, count);
                self.ensure_visible(self.visible_rows());
            }
            Keysym::Page_Down => {
                let page = self.visible_page();
                self.browser.selection_mut().step(page, count);
                self.ensure_visible(self.visible_rows());
            }
            Keysym::a if ctrl => {
                self.browser.selection_mut().select_all(count);
            }
            Keysym::c if ctrl => self.set_clipboard(false),
            Keysym::x if ctrl && self.collection_label().is_none() => self.set_clipboard(true),
            Keysym::v if ctrl && self.collection_label().is_none() => self.paste(),
            Keysym::f if ctrl && self.collection_label().is_none() => self.begin_new_folder(),
            Keysym::l if ctrl => {
                // Ctrl+L focuses the location bar; there is none yet, so Home
                // is the closest documented behaviour.
                self.go_home();
            }
            _ => {
                // Ctrl+Shift+N is the conventional "new folder" on Linux.
                if ctrl && shift && event.keysym == Keysym::n && self.collection_label().is_none() {
                    self.begin_new_folder();
                }
            }
        }
        if self.needs_reload {
            self.needs_reload = false;
            self.reload();
        }
        self.redraw(qh);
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
        qh: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        x: f64,
        y: f64,
        surface: &wl_surface::WlSurface,
    ) {
        if surface != self.window.wl_surface() {
            return;
        }
        let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|device| device.data().drag_offer())
        else {
            return;
        };
        // Our own drag, coming back over the window after the compositor took
        // ownership. Paths are already in memory, so this offer is used for
        // the coordinates only; the legacy folder/Home/Trash move finishes
        // the gesture.
        if self.drag_source.is_some() {
            let has_uri = offer
                .with_mime_types(|types| types.iter().any(|mime| mime.as_str() == "text/uri-list"));
            offer.accept_mime_type(offer.serial, has_uri.then(|| "text/uri-list".to_string()));
            if has_uri {
                offer.set_actions(DndAction::Copy, DndAction::Copy);
            }
            let target = self.drop_target_at(x, y);
            if let Some(drag) = self.drag.as_mut() {
                drag.current = (x, y);
                drag.target = target;
            }
            self.redraw(qh);
            return;
        }
        // A drag from another application. Accept it only where a directory
        // can be resolved; over the toolbar or the sidebar's non-place rows
        // the offer is refused so the source shows "no drop" rather than a
        // highlight that could not be honoured.
        let Some(mime) = Self::offer_mime(&offer) else {
            offer.accept_mime_type(offer.serial, None);
            self.external_drop = None;
            self.dnd_log("external-enter unsupported");
            // An earlier offer's highlight must not survive this refusal.
            self.redraw(qh);
            return;
        };
        let target = self.external_target_at(x, y);
        match target {
            Some(_) => offer.accept_mime_type(offer.serial, Some(mime.clone())),
            None => offer.accept_mime_type(offer.serial, None),
        }
        offer.set_actions(DndAction::Copy, DndAction::Copy);
        self.dnd_log(&format!(
            "external-enter {mime} {}",
            self.external_target_name(target)
        ));
        self.external_drop = Some(ExternalDrop { mime, target });
        self.redraw(qh);
    }

    fn motion(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        x: f64,
        y: f64,
    ) {
        if self.drag_source.is_some() {
            let target = self.drop_target_at(x, y);
            if let Some(drag) = self.drag.as_mut() {
                drag.current = (x, y);
                drag.target = target;
            }
            self.redraw(qh);
            return;
        }
        if self.external_drop.is_none() {
            return;
        }
        if self.refresh_external_offer(x, y) {
            let target = self.external_drop.as_ref().and_then(|drop| drop.target);
            self.dnd_log(&format!(
                "external-target {}",
                self.external_target_name(target)
            ));
            self.redraw(qh);
        }
    }

    fn leave(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {
        if self.drag_source.is_some() {
            if let Some(drag) = self.drag.as_mut() {
                drag.target = None;
            }
            self.redraw(qh);
            return;
        }
        if self.external_drop.take().is_some() {
            self.dnd_log("external-leave");
            self.redraw(qh);
        }
    }

    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
        // Clipboard selection is managed by the compositor and the shell;
        // the file manager only uses its in-memory clipboard.
    }

    fn drop_performed(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
        if self.drag_source.is_some() {
            if let Some(offer) = self
                .data_device
                .as_ref()
                .and_then(|device| device.data().drag_offer())
            {
                // Finish before destroying the source: the offer's `finish`
                // request is what produces `wl_data_source.dnd_finished` on
                // the source side, and reading the payload back through a
                // pipe would duplicate the in-memory paths.
                offer.finish();
            }
            if let Some(drag) = self.drag.take()
                && drag.active
            {
                self.drop_drag(drag);
            }
            self.clear_drag_source();
            self.dnd_log("own-drop");
            if self.needs_reload {
                self.needs_reload = false;
                self.reload();
            }
            self.redraw(qh);
            return;
        }
        // An external drop is always a copy; the worker reads the source pipe
        // and writes the files without blocking a frame.
        if let Some(external) = self.external_drop.take() {
            self.begin_external_copy(external);
            self.redraw(qh);
        }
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
        // Accept the offer's actions for our own returning drag and for an
        // external drag already admitted by `enter`. The event can arrive
        // before or after `enter`; when it is early the enter handler's
        // accept is the one that counts, and repeating it here is harmless.
        // The external mime type comes from the offer itself: accepting
        // `text/uri-list` on an offer that only advertises `text/plain` would
        // be a protocol error.
        let mime = if self.drag_source.is_some() {
            Some("text/uri-list".to_string())
        } else {
            self.external_drop.as_ref().map(|drop| drop.mime.clone())
        };
        if let Some(mime) = mime {
            offer.accept_mime_type(offer.serial, Some(mime));
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        actions: DndAction,
    ) {
        self.dnd_log(&format!("action {actions:?}"));
    }
}

impl DataSourceHandler for App {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        mime: Option<String>,
    ) {
        if let Some(mime) = mime {
            self.dnd_log(&format!("accept {mime}"));
        }
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        mime: String,
        mut fd: smithay_client_toolkit::data_device_manager::WritePipe,
    ) {
        if let Some(payload) = self.drag_payload(&mime) {
            // Dropping `fd` closes the write end, which is the destination's
            // EOF.
            let _ = fd.write_all(payload.as_bytes());
            self.dnd_log(&format!("send {mime} {}", payload.len()));
        }
    }

    fn cancelled(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &WlDataSource) {
        self.dnd_log("cancelled");
        self.finish_external_drag();
        self.redraw(qh);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        // The destination has the data; the source stays alive until
        // `dnd_finished` in case it asks for another mime type.
        self.dnd_log("drop-performed");
    }

    fn dnd_finished(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &WlDataSource) {
        self.dnd_log("finished");
        self.finish_external_drag();
        self.redraw(qh);
    }

    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        action: DndAction,
    ) {
        self.dnd_log(&format!("source-action {action:?}"));
    }
}

delegate_noop!(App: ignore ZwpTextInputManagerV3);
impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: TextInputEvent,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match state.ime.handle_event(input, event) {
            ImeOutcome::None => {}
            ImeOutcome::Entered(surface) if surface == *state.window.wl_surface() => {
                state.sync_ime();
                if state.prompt.is_some() || state.storage.active_field().is_some() {
                    state.redraw(qh);
                }
            }
            ImeOutcome::Entered(_) => {}
            ImeOutcome::Left { changed } => {
                if changed {
                    state.redraw(qh);
                }
            }
            ImeOutcome::Ready { surface } if surface == *state.window.wl_surface() => {
                let update = if let Some(prompt) = state.prompt.as_mut() {
                    state.ime.apply_pending(&mut prompt.input)
                } else if let Some(field) = state.storage.active_field_mut() {
                    state.ime.apply_pending(field)
                } else {
                    state.ime.discard_pending();
                    return;
                };
                if update.any() {
                    state.redraw(qh);
                }
            }
            ImeOutcome::Ready { .. } => {
                state.ime.discard_pending();
            }
        }
    }
}

impl App {
    /// Abort any in-flight touch, drag, marquee or external drop gesture without
    /// modifying any file on disk. Called on `wl_touch.cancel` and touch
    /// capability removal (B21).
    fn cancel_touch_interaction(&mut self) -> bool {
        let had_state = self.active_touch.take().is_some()
            || self.drag.take().is_some()
            || self.external_drop.take().is_some()
            || self.marquee.take().is_some()
            || self.pending_click.take().is_some();
        if self.drag_source.is_some() {
            self.clear_drag_source();
        }
        if had_state {
            self.dnd_log("touch-cancel");
        }
        had_state
    }
}

impl TouchHandler for App {
    fn down(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _serial: u32,
        _time: u32,
        surface: wl_surface::WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        if surface != *self.window.wl_surface() {
            return;
        }
        self.active_touch = Some((id, position));
        if let Some((_, Action::Row(index))) = self
            .regions
            .iter()
            .find(|(region, _)| region.contains(position.0, position.1))
            .cloned()
        {
            self.pending_click = Some((index, position));
            self.redraw(qh);
        }
    }

    fn up(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _serial: u32,
        _time: u32,
        id: i32,
    ) {
        let Some((active_id, position)) = self.active_touch.take() else {
            return;
        };
        if active_id != id {
            return;
        }
        self.pending_click = None;
        if let Some(drag) = self.drag.take() {
            if drag.active {
                self.drop_drag(drag);
            }
            self.clear_drag_source();
        } else if let Some((_, action)) = self
            .regions
            .iter()
            .find(|(region, _)| region.contains(position.0, position.1))
            .cloned()
        {
            match action {
                Action::Row(index) => self.browser.selection_mut().click(index),
                Action::Place(Place::Home) => {
                    self.leave_trash();
                    self.go_home();
                }
                Action::Place(Place::Trash) => self.open_trash(),
                Action::Place(Place::Back) => self.go_back(),
                Action::Place(Place::Forward) => self.go_forward(),
                Action::Place(Place::Parent) => self.go_parent(),
                Action::Place(place @ (Place::Downloads | Place::Pictures | Place::Documents)) => {
                    self.leave_trash();
                    self.navigate(self.directory_of(place));
                }
                Action::Place(Place::Recent) => self.open_collection(Location::Recent),
                Action::Place(Place::Starred) => self.open_collection(Location::Starred),
                Action::Navigate(path) => {
                    self.leave_trash();
                    self.navigate(path);
                }
                Action::Sort(key) => self.browser.sort_by(key),
                Action::Mode(mode) => self.browser.set_mode(mode),
                Action::State(action) => self.run_state_action(action),
                Action::Menu(action) => self.run_menu(action),
                Action::Picker(action) => self.handle_picker(action),
                Action::Storage(action) => self.storage_action(action),
            }
        }
        if self.needs_reload {
            self.needs_reload = false;
            self.reload();
        }
        self.redraw(qh);
    }

    fn motion(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _time: u32,
        id: i32,
        position: (f64, f64),
    ) {
        let Some((active_id, origin)) = self.active_touch else {
            return;
        };
        if active_id != id {
            return;
        }
        if self.drag.is_some() {
            let target = self.drop_target_at(position.0, position.1);
            let mut needs_redraw = false;
            if let Some(drag) = self.drag.as_mut() {
                drag.current = position;
                let dx = position.0 - drag.origin.0;
                let dy = position.1 - drag.origin.1;
                if !drag.active && (dx * dx + dy * dy).sqrt() >= DRAG_THRESHOLD {
                    drag.active = true;
                }
                if drag.active {
                    drag.target = target;
                    needs_redraw = true;
                }
            }
            if needs_redraw {
                self.redraw(qh);
            }
        } else if let Some((index, press_pos)) = self.pending_click {
            let dx = position.0 - origin.0;
            let dy = position.1 - origin.1;
            if (dx * dx + dy * dy).sqrt() >= DRAG_THRESHOLD {
                self.pending_click = None;
                let paths = if self.browser.selection().contains(index) {
                    self.selected_paths()
                } else {
                    self.browser
                        .item(index)
                        .map(|item| vec![item.path.clone()])
                        .unwrap_or_default()
                };
                if !paths.is_empty() {
                    let target = self.drop_target_at(position.0, position.1);
                    self.drag = Some(Drag {
                        paths,
                        origin: press_pos,
                        current: position,
                        active: true,
                        target,
                        press_serial: None,
                    });
                    self.redraw(qh);
                }
            }
        }
    }

    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _: i32,
        _: f64,
        _: f64,
    ) {
    }

    fn orientation(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _: i32,
        _: f64,
    ) {
    }

    fn cancel(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_touch::WlTouch) {
        if self.cancel_touch_interaction() {
            self.redraw(qh);
        }
    }
}

delegate_compositor!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_touch!(App);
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
            state.redraw(qh);
        }
    }
}
delegate_data_device!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The language is process-global, so the tests that switch it must not
    /// run at the same time as each other.
    static LANGUAGE_LOCK: Mutex<()> = Mutex::new(());

    fn lock_language() -> std::sync::MutexGuard<'static, ()> {
        LANGUAGE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The startup path and the mtime poll both go through
    /// `apply_settings_language`; this pins that it actually selects the
    /// catalogue row saved in `settings.json`.
    #[test]
    fn settings_language_points_the_catalogue_at_the_saved_language() {
        let _guard = lock_language();
        i18n::set_language(Language::ZhCn);
        let settings = Settings {
            language: Language::De,
            ..Settings::default()
        };
        apply_settings_language(&settings);
        assert_eq!(i18n::language(), Language::De);
        assert_eq!(files::t(files::Key::AppName), "Dateien");
        assert_eq!(items_phrase(3), "3 Elemente");
        assert_eq!(files::t(files::Key::ColumnDeleted), "Gelöscht");
        assert_ne!(
            files::t(files::Key::ColumnDeleted),
            files::t(files::Key::ColumnModified)
        );
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn status_phrases_follow_the_language_plural_rules() {
        let _guard = lock_language();
        i18n::set_pseudo_locale(false);
        // English: 1 -> one, 0/2/5/21 -> other
        i18n::set_language(Language::En);
        assert_eq!(items_phrase(0), "0 items");
        assert_eq!(items_phrase(1), "1 item");
        assert_eq!(items_phrase(2), "2 items");
        assert_eq!(items_phrase(5), "5 items");
        assert_eq!(items_phrase(21), "21 items");
        assert_eq!(files::drag_items(1), "1 item");
        assert_eq!(files::drag_items(2), "2 items");
        // French: 0 and 1 -> one, 2/5/21 -> other
        i18n::set_language(Language::Fr);
        assert_eq!(items_phrase(0), "0 élément");
        assert_eq!(items_phrase(1), "1 élément");
        assert_eq!(items_phrase(2), "2 éléments");
        assert_eq!(items_phrase(5), "5 éléments");
        assert_eq!(items_phrase(21), "21 éléments");
        assert_eq!(selected_phrase(0), "0 sélectionné");
        assert_eq!(selected_phrase(1), "1 sélectionné");
        assert_eq!(selected_phrase(2), "2 sélectionnés");
        assert_eq!(selected_phrase(5), "5 sélectionnés");
        assert_eq!(selected_phrase(21), "21 sélectionnés");
        assert_eq!(files::drag_items(0), "0 élément");
        assert_eq!(files::drag_items(1), "1 élément");
        assert_eq!(files::drag_items(2), "2 éléments");
        // German
        i18n::set_language(Language::De);
        assert_eq!(items_phrase(1), "1 Element");
        assert_eq!(items_phrase(2), "2 Elemente");
        // Russian: 1/21 -> one, 2 -> few, 0/5 -> many
        i18n::set_language(Language::Ru);
        assert_eq!(items_phrase(0), "0 элементов");
        assert_eq!(items_phrase(1), "1 элемент");
        assert_eq!(items_phrase(2), "2 элемента");
        assert_eq!(items_phrase(5), "5 элементов");
        assert_eq!(items_phrase(21), "21 элемент");
        assert_eq!(items_phrase(22), "22 элемента");
        assert_eq!(items_phrase(25), "25 элементов");
        assert_eq!(selected_phrase(0), "выбрано 0 элементов");
        assert_eq!(selected_phrase(1), "выбран 1 элемент");
        assert_eq!(selected_phrase(2), "выбрано 2 элемента");
        assert_eq!(selected_phrase(5), "выбрано 5 элементов");
        assert_eq!(selected_phrase(21), "выбран 21 элемент");
        assert_eq!(files::drag_items(0), "0 элементов");
        assert_eq!(files::drag_items(1), "1 элемент");
        assert_eq!(files::drag_items(2), "2 элемента");
        assert_eq!(files::drag_items(5), "5 элементов");
        assert_eq!(files::drag_items(21), "21 элемент");
        i18n::set_language(Language::ZhCn);
    }

    /// `.trashinfo` stores DeletionDate as local wall time; the parse and the
    /// display must round-trip 10:00/11:30 unchanged in any time zone.
    #[test]
    fn trash_dates_stay_in_local_wall_time() {
        for (stamp, expected) in [
            ("2026-01-02T10:00:00", (2026, 1, 2, 10, 0)),
            ("2026-01-03T11:30:00", (2026, 1, 3, 11, 30)),
        ] {
            let local = local_time(deleted_seconds(stamp)).expect("local time");
            assert_eq!(
                (local.year, local.month, local.day, local.hour, local.minute),
                expected,
                "{stamp} was shifted"
            );
        }
    }

    #[test]
    fn older_dates_use_the_locale_short_format() {
        let _guard = lock_language();
        i18n::set_pseudo_locale(false);
        assert_eq!(
            aurora_i18n::short_date_for(Language::En, 2026, 1, 2),
            "Jan 2, 2026"
        );
        assert_eq!(
            aurora_i18n::short_date_for(Language::De, 2026, 1, 2),
            "02.01.2026"
        );
        assert_eq!(
            aurora_i18n::short_date_for(Language::Ru, 2026, 1, 2),
            "02.01.2026"
        );
        assert_eq!(
            aurora_i18n::short_date_for(Language::ZhCn, 2026, 1, 2),
            "2026/01/02"
        );
        assert_eq!(
            aurora_i18n::short_date_for(Language::Ja, 2026, 1, 2),
            "2026/01/02"
        );
    }

    #[test]
    fn human_size_uses_the_locale_decimal_separator() {
        let _guard = lock_language();
        i18n::set_language(Language::En);
        assert_eq!(human_size(1536), "1.5 KiB");
        i18n::set_language(Language::De);
        assert_eq!(human_size(1536), "1,5 KiB");
        i18n::set_language(Language::Ru);
        assert_eq!(human_size(1536), "1,5 KiB");
        i18n::set_language(Language::PtBr);
        assert_eq!(human_size(1536), "1,5 KiB");
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn prompt_names_share_one_validation_rule() {
        assert!(validate_name("").is_some());
        assert!(validate_name("a/b").is_some());
        assert!(validate_name(".").is_some());
        assert!(validate_name("..").is_some());
        assert!(validate_name("notes.txt").is_none());
    }

    /// The design's `.files-head`/`.frow` grid at the 800 px reference window:
    /// content_width is 622 after the 178 px sidebar. `.files-rows` contributes
    /// a 6 px inset and `.frow` 8 px, so the row grid must land on the same
    /// content+14 columns as the header.
    #[test]
    fn the_list_grid_matches_the_prototype_columns() {
        let header = list_columns(0, 622, HEADER_PADDING, false);
        assert_eq!(header, [(14, 315), (338, 64), (411, 116), (536, 72)]);
        let row = list_columns(ROWS_INSET, 622 - ROWS_INSET * 2, ROW_PADDING, false);
        assert_eq!(row, header, "row and header columns must align");
        // The name column is the `1fr`; the three fixed columns and gaps must
        // fit inside the padding.
        assert_eq!(row[3].0 + row[3].1 + HEADER_PADDING, 622);
    }

    #[test]
    fn the_new_button_is_label_width_plus_padding() {
        assert_eq!(new_button_width(20), 40);
        assert_eq!(new_button_width(40), 60);
        assert_eq!(new_button_width(63), 83);
    }

    /// Restore/permanent-delete only exist in the trash menu, so the fixture
    /// path and the menu construction both need a unit test.
    #[test]
    fn context_menus_carry_the_translated_verbs() {
        let _guard = lock_language();
        i18n::set_pseudo_locale(false);
        let trash = ContextMenu::trash(0.0, 0.0, Some(0));
        assert_eq!(
            trash.items,
            vec![
                MenuAction::Restore,
                MenuAction::DeleteForever,
                MenuAction::EmptyTrash,
            ]
        );
        let item = ContextMenu::new(0.0, 0.0, Some(0), false);
        assert_eq!(
            item.items,
            vec![
                MenuAction::Open,
                MenuAction::OpenWith,
                MenuAction::Copy,
                MenuAction::Cut,
                MenuAction::Rename,
                MenuAction::Trash,
            ]
        );
        let actions = [
            MenuAction::Open,
            MenuAction::OpenWith,
            MenuAction::Copy,
            MenuAction::Cut,
            MenuAction::Paste,
            MenuAction::Rename,
            MenuAction::NewFolder,
            MenuAction::Trash,
            MenuAction::Restore,
            MenuAction::DeleteForever,
            MenuAction::EmptyTrash,
        ];
        assert!(menu_destructive(MenuAction::Trash));
        assert!(menu_destructive(MenuAction::DeleteForever));
        assert!(menu_destructive(MenuAction::EmptyTrash));
        assert!(!menu_destructive(MenuAction::Open));
        assert!(!menu_destructive(MenuAction::Restore));
        for language in Language::ALL {
            i18n::set_language(language);
            for action in actions {
                assert!(
                    !menu_label(action).trim().is_empty(),
                    "{action:?} is empty in {language:?}"
                );
            }
        }
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn modified_times_use_today_and_yesterday_labels() {
        let _guard = lock_language();
        i18n::set_pseudo_locale(false);
        i18n::set_language(Language::ZhCn);
        assert_eq!(
            relative_day_label(100, 100, 14, 32).as_deref(),
            Some("今天 14:32")
        );
        assert_eq!(
            relative_day_label(99, 100, 18, 4).as_deref(),
            Some("昨天 18:04")
        );
        assert_eq!(relative_day_label(98, 100, 18, 4), None);
        i18n::set_language(Language::De);
        assert_eq!(
            relative_day_label(100, 100, 8, 5).as_deref(),
            Some("Heute 08:05")
        );
        // Every language renders both relative rows with the clock value.
        for language in Language::ALL {
            i18n::set_language(language);
            let today = relative_day_label(100, 100, 14, 32)
                .unwrap_or_else(|| panic!("{language:?} has no today label"));
            assert!(today.contains("14:32"), "{language:?}: {today}");
            let yesterday = relative_day_label(99, 100, 18, 4)
                .unwrap_or_else(|| panic!("{language:?} has no yesterday label"));
            assert!(yesterday.contains("18:04"), "{language:?}: {yesterday}");
        }
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn civil_day_numbers_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn open_with_never_offers_files_itself() {
        assert!(!keep_open_with_candidate(SELF_APP_ID));
        assert!(keep_open_with_candidate("org.aurora.Editor"));
    }

    #[test]
    fn drag_uri_percent_encodes_the_path() {
        assert_eq!(
            uri_for_path(Path::new("/home/u/notes.txt")),
            "file:///home/u/notes.txt"
        );
        // A space and a fragment marker would otherwise be re-interpreted by
        // whichever client reads the list.
        assert_eq!(
            uri_for_path(Path::new("/home/u/a b#c.txt")),
            "file:///home/u/a%20b%23c.txt"
        );
        assert_eq!(
            uri_for_path(Path::new("/home/u/文档.txt")),
            "file:///home/u/%E6%96%87%E6%A1%A3.txt"
        );
    }

    #[test]
    fn drop_uri_list_decodes_local_files_and_rejects_remote_hosts() {
        let payload = concat!(
            "# comment\r\n",
            "file:///home/u/a%20b.txt\r\n",
            "\r\n",
            "file://localhost/home/u/%E6%96%87%E6%A1%A3.txt\r\n",
            "file://remote.example/home/u/c.txt\r\n",
            "https://example.com/d.txt\r\n",
            "/home/u/plain path.txt\r\n",
            "file:///home/u/escaped%23hash.txt#fragment\r\n",
        );
        assert_eq!(
            parse_drop_payload("text/uri-list", payload),
            vec![
                PathBuf::from("/home/u/a b.txt"),
                PathBuf::from("/home/u/文档.txt"),
                PathBuf::from("/home/u/plain path.txt"),
                PathBuf::from("/home/u/escaped#hash.txt"),
            ]
        );
    }

    #[test]
    fn drop_prefers_uri_list_over_plain_text() {
        let types = ["text/plain".to_string(), "text/uri-list".to_string()];
        assert_eq!(
            preferred_drop_mime(&types).as_deref(),
            Some("text/uri-list")
        );
        // A source that only offers plain text is still accepted; anything
        // else (an image drag, say) is refused so the compositor cancels.
        assert_eq!(
            preferred_drop_mime(&["text/plain".to_string()]).as_deref(),
            Some("text/plain")
        );
        assert_eq!(preferred_drop_mime(&["image/png".to_string()]), None);
        assert_eq!(preferred_drop_mime(&[]), None);
    }

    #[test]
    fn drop_copy_refuses_a_folder_that_contains_the_destination() {
        let root = std::env::temp_dir().join(format!(
            "aurora-files-drop-guard-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("inside")).unwrap();
        fs::write(root.join("inside/keep.txt"), b"keep").unwrap();
        fs::write(root.join("file.txt"), b"file").unwrap();
        let destination = root.join("inside");

        // The folder contains the destination, so copying it would recurse
        // into the newly created copy; the entry is reported, not attempted.
        let report = copy_drop_sources(vec![root.clone()], &destination);
        assert!(!report.ok());
        assert!(report.done.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert!(!destination.join(root.file_name().unwrap()).exists());

        // A sibling file in the same payload is still copied.
        let report = copy_drop_sources(vec![root.join("file.txt")], &destination);
        assert!(report.ok());
        assert_eq!(fs::read(destination.join("file.txt")).unwrap(), b"file");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn drop_plain_text_accepts_absolute_paths_only() {
        let payload = "/home/u/a.txt\nrelative.txt\n\n file:///home/u/b.txt \n";
        assert_eq!(
            parse_drop_payload("text/plain", payload),
            vec![
                PathBuf::from("/home/u/a.txt"),
                PathBuf::from("/home/u/b.txt"),
            ]
        );
        // A payload with no absolute path yields no sources instead of
        // resolving names against this process's working directory.
        assert!(parse_drop_payload("text/plain", "a.txt\nb.txt").is_empty());
        // Root is refused: copying `/` recursively is never a drop.
        assert!(parse_drop_payload("text/uri-list", "file:///").is_empty());
        assert!(parse_drop_payload("text/plain", "/").is_empty());
    }

    /// The design's error sentence is about a permission failure. A file, a
    /// missing path or a generic I/O error must not borrow it; the ENOTDIR
    /// case is the one the state capture drives.
    #[test]
    fn the_permission_copy_only_appears_for_permission_errors() {
        let _guard = lock_language();
        i18n::set_pseudo_locale(false);
        i18n::set_language(Language::ZhCn);
        let load = |kind| LoadError {
            kind,
            message: "Permission denied (os error 13)".to_string(),
        };
        assert_eq!(
            error_body(&load(ErrorKind::PermissionDenied)),
            files::t(files::Key::ErrorPermissionBody)
        );
        let not_directory = error_body(&load(ErrorKind::NotADirectory));
        assert_eq!(not_directory, "这不是文件夹。");
        assert_ne!(not_directory, files::t(files::Key::ErrorPermissionBody));
        assert_eq!(error_body(&load(ErrorKind::NotFound)), "此位置不存在。");
        assert_eq!(
            error_body(&LoadError {
                kind: ErrorKind::Other,
                message: "EIO".to_string(),
            }),
            "系统错误：EIO"
        );
    }
}
