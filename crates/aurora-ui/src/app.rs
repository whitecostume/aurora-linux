//! Unified Wayland `AppRunner` encapsulating SCTK + calloop window lifecycle,
//! fractional scaling, cursor shapes, clipboard, `text-input-v3` IME, settings
//! hot-reload, and GPU-first (`EglTarget` with `wl_shm` fallback) retained
//! scene presentation.
//!
//! Replaces the repetitive 200–500 lines of Wayland/SCTK delegation boilerplate
//! previously duplicated across every first-party Aurora application.

use std::{
    num::NonZeroU32,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_common::{
    i18n,
    settings::{Settings, data::Watch},
    theme::Theme,
};
use aurora_scene::{CursorHint, HitInfo, Node as SceneNode, Snapshot};
use aurora_text::{TextInput, TextRenderer, WaylandClipboard};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        WritePipe,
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
            Connection, Dispatch, QueueHandle, delegate_noop,
            globals::registry_queue_init,
            protocol::{
                wl_data_device::WlDataDevice,
                wl_data_device_manager::DndAction,
                wl_data_source::WlDataSource,
                wl_keyboard::WlKeyboard,
                wl_output::{Transform, WlOutput},
                wl_pointer::WlPointer,
                wl_seat::WlSeat,
                wl_surface::WlSurface,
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
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    text_input::zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        zwp_text_input_v3::{Event as TextInputEvent, ZwpTextInputV3},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

use crate::{
    cursor::CursorShapeClient,
    ime::{ImeOutcome, ImePurpose, ImeTarget, TextInputSession},
    scene::{ActiveBackend, PresentBackend, SceneSurface},
};

pub use smithay_client_toolkit::seat::{
    keyboard::{Keysym as AppKeysym, Modifiers as AppModifiers},
    pointer::PointerEventKind as AppPointerKind,
};
pub use smithay_client_toolkit::shell::xdg::window::WindowDecorations as AppDecorations;

/// Callback picking initial window logical dimensions from the primary output's
/// logical `(width, height)`.
pub type OutputSizeFn = fn(i32, i32) -> (i32, i32);

/// Window and runtime configuration passed to [`run_app`].
pub struct AppConfig {
    pub app_id: String,
    pub title: String,
    pub initial_size: (i32, i32),
    pub min_size: Option<(i32, i32)>,
    pub max_size: Option<(i32, i32)>,
    /// Optional floating clamp when not tiled/maximized/fullscreen.
    pub max_floating_size: Option<(i32, i32)>,
    /// If true, floating configures keep `initial_size` (dialog behavior).
    pub fixed_floating_size: bool,
    /// Optional callback to pick initial size from the primary output's logical size.
    pub initial_size_from_output: Option<OutputSizeFn>,
    pub decorations: WindowDecorations,
    pub backend: PresentBackend,
    pub tick_interval: Duration,
    pub watch_settings: bool,
    pub watch_data_files: Vec<&'static str>,
    pub enable_clipboard: bool,
    pub enable_ime: bool,
    pub settings: Option<Settings>,
}

impl AppConfig {
    pub fn new(
        app_id: impl Into<String>,
        title: impl Into<String>,
        width: i32,
        height: i32,
    ) -> Self {
        Self {
            app_id: app_id.into(),
            title: title.into(),
            initial_size: (width.max(1), height.max(1)),
            min_size: None,
            max_size: None,
            max_floating_size: None,
            fixed_floating_size: false,
            initial_size_from_output: None,
            decorations: WindowDecorations::RequestServer,
            backend: PresentBackend::Auto,
            tick_interval: Duration::from_millis(150),
            watch_settings: true,
            watch_data_files: Vec::new(),
            enable_clipboard: false,
            enable_ime: false,
            settings: None,
        }
    }
}

/// High-level pointer event enriched with scene-tree hit-test info.
pub struct PointerInput {
    pub kind: PointerEventKind,
    pub x: f64,
    pub y: f64,
    pub hit: Option<HitInfo>,
    pub modifiers: Modifiers,
}

/// High-level keyboard event.
pub struct KeyInput {
    pub keysym: Keysym,
    pub utf8: Option<String>,
    pub modifiers: Modifiers,
    pub pressed: bool,
    pub repeat: bool,
    pub serial: u32,
}

/// Focused IME field description passed to [`AppContext::sync_ime`].
pub struct AppImeField<'a> {
    pub field: &'a TextInput,
    pub cursor_rect: [i32; 4],
    pub purpose: ImePurpose,
}

/// Services exposed to [`AuroraApp`] callbacks without leaking SCTK generics.
pub struct AppContext<'a> {
    width: i32,
    height: i32,
    settings: &'a Settings,
    theme: Theme,
    fonts: &'a mut TextRenderer,
    scene: &'a SceneSurface,
    window: &'a Window,
    ime: &'a mut TextInputSession,
    dirty: &'a mut bool,
    exit: &'a mut bool,
    pending_copy: &'a mut Option<(String, Option<u32>)>,
    pending_paste: &'a mut bool,
}

impl<'a> AppContext<'a> {
    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn scale_factor(&self) -> f32 {
        self.scene.scale_factor()
    }

    pub fn settings(&self) -> &Settings {
        self.settings
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn fonts(&self) -> &TextRenderer {
        self.fonts
    }

    pub fn fonts_mut(&mut self) -> &mut TextRenderer {
        self.fonts
    }

    pub fn active_backend(&self) -> ActiveBackend {
        self.scene.active_backend()
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.scene.snapshot()
    }

    pub fn hit_test(&self, x: f64, y: f64) -> Option<HitInfo> {
        self.scene.hit_test(x, y)
    }

    pub fn set_title(&self, title: impl Into<String>) {
        self.window.set_title(title);
    }

    pub fn request_redraw(&mut self) {
        *self.dirty = true;
    }

    pub fn request_exit(&mut self) {
        *self.exit = true;
    }

    pub fn copy_text(&mut self, text: impl Into<String>, serial: Option<u32>) {
        *self.pending_copy = Some((text.into(), serial));
    }

    pub fn request_paste(&mut self) {
        *self.pending_paste = true;
    }

    pub fn ime(&self) -> &TextInputSession {
        self.ime
    }

    pub fn sync_ime(&mut self, target: Option<AppImeField<'_>>) {
        let surface = self.window.wl_surface();
        self.ime.sync(target.map(|t| ImeTarget {
            surface,
            field: t.field,
            cursor_rect: t.cursor_rect,
            purpose: t.purpose,
        }));
    }
}

/// Application trait implemented by first-party Aurora Wayland clients.
pub trait AuroraApp: Sized + 'static {
    /// Build the current logical scene tree for `(ctx.width(), ctx.height())`.
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode;

    /// Called right after `build` has been presented onto the surface (useful
    /// for syncing IME cursor rectangles or emitting `AURORA_LAYOUT_DUMP`).
    fn after_present(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called whenever the window logical size changes.
    fn on_resize(&mut self, _ctx: &mut AppContext<'_>, _width: i32, _height: i32) {}

    /// Called on pointer enter, motion, press, release, axis, or leave.
    fn on_pointer(&mut self, _ctx: &mut AppContext<'_>, _event: PointerInput) {}

    /// Called on keyboard press, key repeat, or release.
    fn on_key(&mut self, _ctx: &mut AppContext<'_>, _event: KeyInput) {}

    /// Called when keyboard focus leaves the window.
    fn on_focus_lost(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called when a requested clipboard paste completes.
    fn on_paste(&mut self, _ctx: &mut AppContext<'_>, _text: String) {}

    /// Called when `zwp_text_input_v3` delivers a `Done` batch while enabled.
    fn on_ime_ready(&mut self, _ctx: &mut AppContext<'_>, ime: &mut TextInputSession) {
        ime.discard_pending();
    }

    /// Called when `$XDG_CONFIG_HOME/aurora/settings.json` changes on disk.
    fn on_settings_changed(&mut self, _ctx: &mut AppContext<'_>, _settings: &Settings) {}

    /// Called when any file listed in `AppConfig::watch_data_files` changes.
    fn on_data_changed(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Periodic tick driven by `AppConfig::tick_interval`.
    fn on_tick(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called when the compositor asks the window to close. Return `true` to exit.
    fn on_close_requested(&mut self, _ctx: &mut AppContext<'_>) -> bool {
        true
    }

    /// Override cursor shape resolution; defaults to the hit node's `CursorHint`.
    fn cursor_hint(&self, hit: Option<&HitInfo>) -> CursorHint {
        hit.map_or(CursorHint::Default, |h| h.cursor)
    }
}

/// Run a single-window first-party Aurora application until exit and return
/// the final application state (useful for dialogs returning an outcome).
pub fn run_app<A: AuroraApp>(config: AppConfig, app: A) -> Result<A> {
    let settings = config.settings.clone().unwrap_or_else(Settings::load);
    i18n::set_language(settings.language);

    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, queue) = registry_queue_init::<Runner<A>>(&connection)?;
    let qh = queue.handle();
    let mut events: EventLoop<Runner<A>> = EventLoop::try_new()?;
    WaylandSource::new(connection.clone(), queue).insert(events.handle())?;

    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let outputs = OutputState::new(&globals, &qh);
    let surface = compositor.create_surface(&qh);
    let window = shell.create_window(surface, config.decorations, &qh);
    window.set_title(config.title.clone());
    window.set_app_id(config.app_id.clone());
    if let Some((min_w, min_h)) = config.min_size {
        window.set_min_size(Some((min_w.max(1) as u32, min_h.max(1) as u32)));
    }
    if let Some((max_w, max_h)) = config.max_size {
        window.set_max_size(Some((max_w.max(1) as u32, max_h.max(1) as u32)));
    }
    window.commit();

    let (init_w, init_h) = config.initial_size;
    let scene = SceneSurface::new_with_backend(
        connection.clone(),
        &globals,
        &qh,
        &shm,
        window.wl_surface(),
        (init_w.max(1) * init_h.max(1) * 4 * 2) as usize,
        config.backend,
    )?;
    let cursor_shape = CursorShapeClient::bind(&globals, &qh);
    let clipboard = if config.enable_clipboard {
        WaylandClipboard::bind(&globals, &qh).ok()
    } else {
        None
    };
    let ime = if config.enable_ime {
        TextInputSession::new(&globals, &qh)
    } else {
        TextInputSession::default()
    };
    let data_watch = if config.watch_data_files.is_empty() {
        None
    } else {
        Some(Watch::new(&config.watch_data_files))
    };

    let mut runner = Runner {
        app,
        config,
        connection: connection.clone(),
        qh: qh.clone(),
        registry: RegistryState::new(&globals),
        outputs,
        seats: SeatState::new(&globals, &qh),
        shm,
        window,
        scene,
        cursor_shape,
        keyboard: None,
        pointer: None,
        modifiers: Modifiers::default(),
        clipboard,
        ime,
        fonts: TextRenderer::new(),
        settings,
        last_settings: Settings::mtime(),
        data_watch,
        width: init_w,
        height: init_h,
        configured: false,
        resize_pending: false,
        last_configure: (None, None),
        dirty: true,
        exit: false,
        pending_copy: None,
        pending_paste: false,
    };

    let mut last_poll = Instant::now();
    while !runner.exit {
        events.dispatch(runner.config.tick_interval, &mut runner)?;
        if runner.exit {
            break;
        }
        runner.flush_clipboard();
        if let Some(text) = runner
            .clipboard
            .as_mut()
            .and_then(WaylandClipboard::take_paste)
        {
            runner.with_ctx(|app, ctx| app.on_paste(ctx, text));
            runner.flush_clipboard();
        }
        if last_poll.elapsed() >= Duration::from_secs(1) {
            last_poll = Instant::now();
            if runner.config.watch_settings {
                let mtime = Settings::mtime();
                if mtime != runner.last_settings {
                    runner.last_settings = mtime;
                    let reloaded = Settings::load();
                    i18n::set_language(reloaded.language);
                    runner.settings = reloaded;
                    runner.dirty = true;
                    let copy = runner.settings.clone();
                    runner.with_ctx(|app, ctx| app.on_settings_changed(ctx, &copy));
                }
            }
            if let Some(watch) = &mut runner.data_watch
                && watch.changed()
            {
                runner.dirty = true;
                runner.with_ctx(|app, ctx| app.on_data_changed(ctx));
            }
        }
        runner.with_ctx(|app, ctx| app.on_tick(ctx));
        runner.flush_clipboard();
        if !runner.exit && runner.configured && runner.dirty {
            runner.present()?;
        }
    }

    Ok(runner.app)
}

struct Runner<A: AuroraApp> {
    app: A,
    config: AppConfig,
    connection: Connection,
    qh: QueueHandle<Self>,
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    window: Window,
    scene: SceneSurface,
    cursor_shape: CursorShapeClient,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    modifiers: Modifiers,
    clipboard: Option<WaylandClipboard>,
    ime: TextInputSession,
    fonts: TextRenderer,
    settings: Settings,
    last_settings: Option<SystemTime>,
    data_watch: Option<Watch>,
    width: i32,
    height: i32,
    configured: bool,
    resize_pending: bool,
    last_configure: (Option<NonZeroU32>, Option<NonZeroU32>),
    dirty: bool,
    exit: bool,
    pending_copy: Option<(String, Option<u32>)>,
    pending_paste: bool,
}

impl<A: AuroraApp> Runner<A> {
    fn with_ctx<R>(&mut self, f: impl FnOnce(&mut A, &mut AppContext<'_>) -> R) -> R {
        let theme = Theme::from(&self.settings);
        let mut ctx = AppContext {
            width: self.width,
            height: self.height,
            settings: &self.settings,
            theme,
            fonts: &mut self.fonts,
            scene: &self.scene,
            window: &self.window,
            ime: &mut self.ime,
            dirty: &mut self.dirty,
            exit: &mut self.exit,
            pending_copy: &mut self.pending_copy,
            pending_paste: &mut self.pending_paste,
        };
        f(&mut self.app, &mut ctx)
    }

    fn flush_clipboard(&mut self) {
        if let Some((text, serial)) = self.pending_copy.take()
            && let Some(cb) = &mut self.clipboard
        {
            if let Some(serial) = serial {
                cb.set_serial(serial);
            }
            cb.copy(&self.qh, &text);
        }
        if self.pending_paste {
            self.pending_paste = false;
            if let Some(cb) = &mut self.clipboard {
                cb.request_paste();
            }
        }
    }

    fn present(&mut self) -> Result<()> {
        let root = self.with_ctx(|app, ctx| app.build(ctx));
        let theme = Theme::from(&self.settings);
        self.scene.present_node(
            self.window.wl_surface(),
            &root,
            &theme,
            Some(&self.fonts),
            self.width,
            self.height,
        )?;
        let _ = self.connection.flush();
        self.dirty = false;
        self.with_ctx(|app, ctx| app.after_present(ctx));
        Ok(())
    }
}

impl<A: AuroraApp> WindowHandler for Runner<A> {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        let should_exit = self.with_ctx(|app, ctx| app.on_close_requested(ctx));
        if should_exit {
            self.exit = true;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        config: WindowConfigure,
        _: u32,
    ) {
        let previous = (self.width, self.height);
        let expanded = config.is_maximized() || config.is_fullscreen() || config.is_tiled();
        if self.config.fixed_floating_size {
            if expanded {
                if let (Some(w), Some(h)) = config.new_size {
                    self.width = w.get() as i32;
                    self.height = h.get() as i32;
                }
            } else {
                (self.width, self.height) = self.config.initial_size;
            }
        } else {
            let sized = expanded
                || config.is_resizing()
                || self.resize_pending
                || (self.configured && config.new_size != self.last_configure);
            if let (Some(w), Some(h)) = config.new_size
                && sized
            {
                let size = (w.get() as i32, h.get() as i32);
                (self.width, self.height) = if expanded {
                    size
                } else if let Some((max_w, max_h)) = self.config.max_floating_size {
                    (size.0.min(max_w), size.1.min(max_h))
                } else {
                    size
                };
            } else if !self.configured {
                if let Some(chooser) = self.config.initial_size_from_output
                    && let Some((ow, oh)) = self.outputs.outputs().find_map(|output| {
                        let info = self.outputs.info(&output)?;
                        info.logical_size.or_else(|| {
                            let mode = info.modes.iter().find(|mode| mode.current)?;
                            let scale = info.scale_factor.max(1);
                            Some((mode.dimensions.0 / scale, mode.dimensions.1 / scale))
                        })
                    })
                {
                    (self.width, self.height) = chooser(ow, oh);
                } else if let Some((w, h)) = config.suggested_bounds {
                    self.width = self.width.min(w as i32);
                    self.height = self.height.min(h as i32);
                }
            }
        }

        self.last_configure = config.new_size;
        self.resize_pending = config.is_resizing() || expanded;
        self.configured = true;
        self.dirty = true;
        if previous != (self.width, self.height) {
            let (w, h) = (self.width, self.height);
            self.with_ctx(|app, ctx| app.on_resize(ctx, w, h));
        }
        if let Err(err) = self.present() {
            tracing::error!("aurora-ui present failed on configure: {err:#}");
            self.exit = true;
        }
    }
}

impl<A: AuroraApp> CompositorHandler for Runner<A> {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        new_factor: i32,
    ) {
        if surface == self.window.wl_surface() && self.scene.set_integer_scale(new_factor) {
            self.dirty = true;
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl<A: AuroraApp> OutputHandler for Runner<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl<A: AuroraApp> SeatHandler for Runner<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if let Some(cb) = &mut self.clipboard {
            cb.attach(qh, &seat);
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            if let Some(pointer) = &self.pointer {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(qh, &seat, None).ok();
            if self.config.enable_ime {
                self.ime.bind(&seat, qh);
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
        if capability == Capability::Keyboard {
            if let Some(keyboard) = self.keyboard.take() {
                keyboard.release();
            }
            if self.config.enable_ime {
                self.ime.unbind();
            }
        }
    }
}

impl<A: AuroraApp> PointerHandler for Runner<A> {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            let (x, y) = event.position;
            let hit = self.scene.hit_test(x, y);
            let hint = self.app.cursor_hint(hit.as_ref());
            self.cursor_shape.sync_pointer(&event.kind, hint);
            let input = PointerInput {
                kind: event.kind.clone(),
                x,
                y,
                hit,
                modifiers: self.modifiers,
            };
            self.with_ctx(|app, ctx| app.on_pointer(ctx, input));
            self.flush_clipboard();
        }
        if !self.exit
            && self.configured
            && self.dirty
            && let Err(err) = self.present()
        {
            tracing::error!("aurora-ui present failed on pointer: {err:#}");
            self.exit = true;
        }
    }
}

impl<A: AuroraApp> KeyboardHandler for Runner<A> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        self.with_ctx(|app, ctx| app.on_focus_lost(ctx));
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        let input = KeyInput {
            keysym: event.keysym,
            utf8: event.utf8,
            modifiers: self.modifiers,
            pressed: true,
            repeat: false,
            serial,
        };
        self.with_ctx(|app, ctx| app.on_key(ctx, input));
        self.flush_clipboard();
        if !self.exit
            && self.configured
            && self.dirty
            && let Err(err) = self.present()
        {
            tracing::error!("aurora-ui present failed on key press: {err:#}");
            self.exit = true;
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        let input = KeyInput {
            keysym: event.keysym,
            utf8: event.utf8,
            modifiers: self.modifiers,
            pressed: false,
            repeat: false,
            serial,
        };
        self.with_ctx(|app, ctx| app.on_key(ctx, input));
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl<A: AuroraApp> Dispatch<ZwpTextInputV3, ()> for Runner<A> {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: TextInputEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match state.ime.handle_event(input, event) {
            ImeOutcome::Entered(_) => {
                state.dirty = true;
            }
            ImeOutcome::Left { changed } => {
                if changed {
                    state.dirty = true;
                }
            }
            ImeOutcome::Ready { .. } => {
                // Temporarily swap `ime` out so the app callback can inspect
                // `AppContext` and mutate `TextInputSession` together.
                let mut ime = std::mem::take(&mut state.ime);
                state.with_ctx(|app, ctx| app.on_ime_ready(ctx, &mut ime));
                state.ime = ime;
                state.dirty = true;
            }
            ImeOutcome::None => {}
        }
    }
}

impl<A: AuroraApp> DataDeviceHandler for Runner<A> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        _: &WlSurface,
    ) {
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        if let Some(cb) = &mut self.clipboard {
            cb.on_selection(device);
        }
    }
}

impl<A: AuroraApp> DataOfferHandler for Runner<A> {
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

impl<A: AuroraApp> DataSourceHandler for Runner<A> {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        mut pipe: WritePipe,
    ) {
        if let Some(cb) = &self.clipboard {
            cb.on_send(source, &mime, &mut pipe);
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if let Some(cb) = &mut self.clipboard {
            cb.on_cancelled(source);
        }
    }
}

impl<A: AuroraApp> ShmHandler for Runner<A> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl<A: AuroraApp> ProvidesRegistryState for Runner<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

impl<A: AuroraApp> Dispatch<WpFractionalScaleV1, ()> for Runner<A> {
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
        {
            state.dirty = true;
        }
    }
}

delegate_noop!(@<A: AuroraApp> Runner<A>: ignore WpFractionalScaleManagerV1);
delegate_noop!(@<A: AuroraApp> Runner<A>: ignore WpViewporter);
delegate_noop!(@<A: AuroraApp> Runner<A>: ignore WpViewport);
delegate_noop!(@<A: AuroraApp> Runner<A>: ignore WpCursorShapeManagerV1);
delegate_noop!(@<A: AuroraApp> Runner<A>: ignore WpCursorShapeDeviceV1);
delegate_noop!(@<A: AuroraApp> Runner<A>: ignore ZwpTextInputManagerV3);

delegate_compositor!(@<A: AuroraApp> Runner<A>);
delegate_output!(@<A: AuroraApp> Runner<A>);
delegate_seat!(@<A: AuroraApp> Runner<A>);
delegate_keyboard!(@<A: AuroraApp> Runner<A>);
delegate_pointer!(@<A: AuroraApp> Runner<A>);
delegate_data_device!(@<A: AuroraApp> Runner<A>);
delegate_shm!(@<A: AuroraApp> Runner<A>);
delegate_xdg_shell!(@<A: AuroraApp> Runner<A>);
delegate_xdg_window!(@<A: AuroraApp> Runner<A>);
delegate_registry!(@<A: AuroraApp> Runner<A>);
