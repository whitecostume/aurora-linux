//! Unified Wayland `AppRunner` encapsulating SCTK + calloop window lifecycle,
//! fractional scaling, cursor shapes, clipboard, `text-input-v3` IME, settings
//! hot-reload, and GPU-first (`EglTarget` with `wl_shm` fallback) retained
//! scene presentation.
//!
//! Replaces the repetitive 200–500 lines of Wayland/SCTK delegation boilerplate
//! previously duplicated across every first-party Aurora application.

use std::{
    io::Read,
    num::NonZeroU32,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_common::{
    i18n,
    settings::{Settings, data::Watch},
    theme::Theme,
};
use aurora_scene::{CursorHint, Snapshot};
use aurora_text::{RasterSurface, TextInput, TextRenderer, WaylandClipboard};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        WritePipe,
        data_device::DataDeviceHandler,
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
                wl_shm,
                wl_surface::WlSurface,
                wl_touch::WlTouch,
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
    anim::{
        Animator, CubicBezier, RectSample, ScrollPhysicsInput, ScrollPhysicsSample, SpringConfig,
        Stagger,
    },
    cursor::CursorShapeClient,
    ime::{ImeOutcome, ImePurpose, ImeTarget, TextInputSession},
    scene::{ActiveBackend, PresentBackend, SceneSurface},
};

pub use aurora_motion::{CubicBezier as AppCurve, SpringConfig as AppSpring};
pub use aurora_scene::{HitInfo, Node as SceneNode, NodeTransform};
pub use smithay_client_toolkit::data_device_manager::data_offer::SelectionOffer as AppSelection;
pub use smithay_client_toolkit::reexports::client::protocol::wl_data_device_manager::DndAction as AppDndAction;
pub use smithay_client_toolkit::seat::{
    keyboard::{Keysym as AppKeysym, Modifiers as AppModifiers},
    pointer::PointerEventKind as AppPointerKind,
};
pub use smithay_client_toolkit::shell::xdg::window::WindowDecorations as AppDecorations;

/// Snapshot of one advertised Wayland `wl_output`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppOutputInfo {
    pub id: u32,
    pub name: Option<String>,
    pub description: Option<String>,
    pub logical_size: Option<(i32, i32)>,
    pub logical_position: Option<(i32, i32)>,
    pub location: (i32, i32),
    pub scale_factor: i32,
    /// Current (or largest advertised) mode `(width, height, refresh_mhz)`.
    pub mode: Option<(i32, i32, i32)>,
}

/// Optional drag-and-drop icon attached to an [`OutgoingDrag`].
pub struct DragIcon {
    pub surface: RasterSurface,
    pub offset: (i32, i32),
}

/// Request to start an outgoing Wayland `wl_data_device.start_drag` session.
pub struct OutgoingDrag {
    pub mimes: Vec<&'static str>,
    pub actions: DndAction,
    pub serial: u32,
    pub icon: Option<DragIcon>,
}

/// Lifecycle notification emitted by an active outgoing drag source.
#[derive(Clone, Debug)]
pub enum DragSourceEvent {
    AcceptMime(String),
    DropPerformed,
    Finished,
    Cancelled,
    Action(DndAction),
}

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
    pub fullscreen: bool,
    pub backend: PresentBackend,
    pub tick_interval: Duration,
    pub watch_settings: bool,
    pub watch_data_files: Vec<&'static str>,
    pub enable_clipboard: bool,
    pub enable_drop: bool,
    /// Opt in to Aurora's private `application/x-aurora-desktop-transfer`
    /// move-capable MIME type. Only `aurora-files` is authorized by the
    /// desktop shell's `SO_PEERCRED` check; every other drop target (such as
    /// `aurora-editor` and `aurora-term`) must negotiate `text/uri-list`.
    pub enable_desktop_transfer: bool,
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
            fullscreen: false,
            backend: PresentBackend::Auto,
            tick_interval: Duration::from_millis(150),
            watch_settings: true,
            watch_data_files: Vec::new(),
            enable_clipboard: false,
            enable_drop: false,
            enable_desktop_transfer: false,
            enable_ime: false,
            settings: None,
        }
    }
}

/// Completed drag-and-drop payload received via `wl_data_device`.
#[derive(Clone, Debug)]
pub struct DropPayload {
    /// True when the accepted MIME type was `text/uri-list` or `DESKTOP_TRANSFER`;
    /// false for `text/plain`.
    pub uri_list: bool,
    pub mime: String,
    pub text: String,
    pub action: DndAction,
    pub x: f64,
    pub y: f64,
}

/// High-level pointer event enriched with scene-tree hit-test info.
pub struct PointerInput {
    pub kind: PointerEventKind,
    pub x: f64,
    pub y: f64,
    pub hit: Option<HitInfo>,
    pub modifiers: Modifiers,
}

/// High-level touch event.
#[derive(Clone, Copy, Debug)]
pub enum TouchInput {
    Down { id: i32, x: f64, y: f64 },
    Motion { id: i32, x: f64, y: f64 },
    Up { id: i32 },
    Cancel,
}

mod scroll;
pub use scroll::ScrollSteps;
mod repeat;
pub use repeat::KeyRepeat;

/// High-level keyboard event.
pub struct KeyInput {
    pub keysym: Keysym,
    pub raw_code: u32,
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
    focused: bool,
    settings: &'a mut Settings,
    theme: Theme,
    fonts: &'a mut TextRenderer,
    scene: &'a SceneSurface,
    outputs: &'a OutputState,
    window: &'a Window,
    feedback: &'a mut crate::Feedback,
    animator: &'a mut Animator,
    ime: &'a mut TextInputSession,
    dirty: &'a mut bool,
    frame_redraw: &'a mut bool,
    exit: &'a mut bool,
    pending_copy: &'a mut Option<(String, Option<u32>)>,
    pending_paste: &'a mut bool,
    has_drag_source: bool,
    pending_start_drag: &'a mut Option<OutgoingDrag>,
    pending_update_drag_icon: &'a mut Option<DragIcon>,
    pending_clear_drag: &'a mut bool,
}

impl<'a> AppContext<'a> {
    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn scale_factor(&self) -> f32 {
        self.scene.scale_factor()
    }

    pub fn settings(&self) -> &Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.theme = Theme::from(&settings);
        *self.settings = settings;
        *self.dirty = true;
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

    pub fn feedback(&self) -> &crate::Feedback {
        self.feedback
    }

    pub fn feedback_mut(&mut self) -> &mut crate::Feedback {
        self.feedback
    }

    pub fn animator(&mut self) -> &mut Animator {
        self.animator
    }

    pub fn animate_spring(
        &mut self,
        key: impl AsRef<str>,
        target: f32,
        config: SpringConfig,
    ) -> f32 {
        self.animator.spring(key, target, config)
    }

    pub fn animate_spring_from(
        &mut self,
        key: impl AsRef<str>,
        initial: f32,
        target: f32,
        config: SpringConfig,
    ) -> f32 {
        self.animator.spring_from(key, initial, target, config)
    }

    pub fn animate_ease(
        &mut self,
        key: impl AsRef<str>,
        target: f32,
        duration_secs: f32,
        curve: CubicBezier,
    ) -> f32 {
        self.animator.ease(key, target, duration_secs, curve)
    }

    pub fn animate_ease_from(
        &mut self,
        key: impl AsRef<str>,
        initial: f32,
        target: f32,
        duration_secs: f32,
        curve: CubicBezier,
    ) -> f32 {
        self.animator
            .ease_from(key, initial, target, duration_secs, curve)
    }

    pub fn animate_presence(
        &mut self,
        key: impl AsRef<str>,
        visible: bool,
        config: SpringConfig,
    ) -> Option<f32> {
        self.animator.presence(key, visible, config)
    }

    pub fn set_animation_velocity(&mut self, key: impl AsRef<str>, velocity: f32) {
        self.animator.set_velocity(key, velocity);
    }

    pub fn animate_spring_with_velocity(
        &mut self,
        key: impl AsRef<str>,
        target: f32,
        velocity: f32,
        config: SpringConfig,
    ) -> f32 {
        self.animator
            .spring_with_velocity(key, target, velocity, config)
    }

    pub fn animate_vec2(
        &mut self,
        key: impl AsRef<str>,
        target: (f32, f32),
        config: SpringConfig,
    ) -> (f32, f32) {
        self.animator.vec2(key, target, config)
    }

    pub fn animate_rect(
        &mut self,
        key: impl AsRef<str>,
        target: RectSample,
        config: SpringConfig,
    ) -> RectSample {
        self.animator.rect(key, target, config)
    }

    pub fn animate_color(
        &mut self,
        key: impl AsRef<str>,
        target: [u8; 4],
        config: SpringConfig,
    ) -> [u8; 4] {
        self.animator.color(key, target, config)
    }

    pub fn animate_scroll_physics(
        &mut self,
        key: impl AsRef<str>,
        input: ScrollPhysicsInput,
    ) -> ScrollPhysicsSample {
        self.animator.scroll_physics(key, input)
    }

    pub fn animate_stagger_presence(
        &mut self,
        key: impl AsRef<str>,
        index: usize,
        visible: bool,
        stagger: Stagger,
        config: SpringConfig,
    ) -> Option<f32> {
        self.animator
            .stagger_presence(key, index, visible, stagger, config)
    }

    pub fn trigger_shake(&mut self, key: impl AsRef<str>) {
        self.animator.trigger_shake(key);
    }

    pub fn animate_shake(&mut self, key: impl AsRef<str>) -> f32 {
        self.animator.shake(key)
    }

    pub fn window(&self) -> &Window {
        self.window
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

    /// Coalesce continuous input before drawing and wait for the compositor
    /// to accept another frame. Discrete actions can still redraw immediately.
    pub fn request_frame_redraw(&mut self) {
        *self.frame_redraw = true;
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

    pub fn feedback_and_ime(&mut self) -> (&mut crate::Feedback, &TextInputSession) {
        (self.feedback, self.ime)
    }

    /// Simultaneous mutable access to `Feedback`, `TextInputSession` and
    /// `Animator` so `AuroraApp::build` can drive Motion v2 physics directly.
    pub fn feedback_ime_animator(
        &mut self,
    ) -> (&mut crate::Feedback, &TextInputSession, &mut Animator) {
        (self.feedback, self.ime, self.animator)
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

    pub fn sync_ime_raw(&mut self, target: Option<([i32; 4], ImePurpose)>) {
        self.ime.sync_raw(self.window.wl_surface(), target);
    }

    pub fn outputs(&self) -> Vec<AppOutputInfo> {
        self.outputs
            .outputs()
            .filter_map(|output| {
                let info = self.outputs.info(&output)?;
                let mode = info
                    .modes
                    .iter()
                    .max_by_key(|m| (m.current, m.dimensions.0 * m.dimensions.1))
                    .map(|m| (m.dimensions.0, m.dimensions.1, m.refresh_rate));
                Some(AppOutputInfo {
                    id: info.id,
                    name: info.name.clone(),
                    description: info.description.clone(),
                    logical_size: info.logical_size,
                    logical_position: info.logical_position,
                    location: info.location,
                    scale_factor: info.scale_factor.max(1),
                    mode,
                })
            })
            .collect()
    }

    pub fn has_drag_source(&self) -> bool {
        self.has_drag_source || self.pending_start_drag.is_some()
    }

    pub fn start_drag(&mut self, drag: OutgoingDrag) {
        *self.pending_clear_drag = false;
        *self.pending_start_drag = Some(drag);
    }

    pub fn update_drag_icon(&mut self, icon: DragIcon) {
        *self.pending_update_drag_icon = Some(icon);
    }

    pub fn clear_drag_source(&mut self) {
        *self.pending_start_drag = None;
        *self.pending_update_drag_icon = None;
        *self.pending_clear_drag = true;
    }
}

/// Application trait implemented by first-party Aurora Wayland clients.
pub trait AuroraApp: Sized + 'static {
    /// Called once after the initial Wayland roundtrip (outputs and seats bound)
    /// and before the window's first commit/configure.
    fn on_startup(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called whenever Wayland outputs are added, updated, or removed.
    fn on_outputs_changed(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Build the current logical scene tree for `(ctx.width(), ctx.height())`.
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode;

    /// Optional coordinate transform applied before passing pointer positions
    /// into [`crate::Feedback`] (e.g. zoom-fitted pages such as Settings).
    fn feedback_pointer_pos(&self, x: f64, y: f64) -> (f64, f64) {
        (x, y)
    }

    /// Called right after `build` has been presented onto the surface (useful
    /// for syncing IME cursor rectangles or emitting `AURORA_LAYOUT_DUMP`).
    fn after_present(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called whenever the window logical size changes.
    fn on_resize(&mut self, _ctx: &mut AppContext<'_>, _width: i32, _height: i32) {}

    /// Called on pointer enter, motion, press, release, axis, or leave.
    fn on_pointer(&mut self, _ctx: &mut AppContext<'_>, _event: PointerInput) {}

    /// Called on touch down, motion, up, or cancel.
    fn on_touch(&mut self, _ctx: &mut AppContext<'_>, _event: TouchInput) {}

    /// Space activates controls in most windows. Only opt in for text entry.
    fn repeat_space(&self) -> bool {
        false
    }

    /// Called on keyboard press, key repeat, or release.
    fn on_key(&mut self, _ctx: &mut AppContext<'_>, _event: KeyInput) {}

    /// Called when keyboard focus enters the window.
    fn on_focus_gained(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called when keyboard focus leaves the window.
    fn on_focus_lost(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Supplies the current offer to clients that paste non-text data.
    /// Request its bytes only in response to an explicit paste action.
    fn on_selection(&mut self, _offer: Option<AppSelection>) {}

    /// Called when a requested clipboard paste completes.
    fn on_paste(&mut self, _ctx: &mut AppContext<'_>, _text: String) {}

    /// Called on external drag enter/motion to decide whether the offered MIME
    /// is accepted at `(x, y)`. Default accepts any supported MIME anywhere.
    fn on_drag_accept(
        &mut self,
        _ctx: &mut AppContext<'_>,
        mime: Option<&str>,
        _x: f64,
        _y: f64,
    ) -> bool {
        mime.is_some()
    }

    /// Called while an external drag hovers or leaves the window.
    fn on_drop_hover(&mut self, _ctx: &mut AppContext<'_>, _x: f64, _y: f64, _active: bool) {}

    /// Called when an external drag leaves the window without dropping.
    fn on_drop_leave(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called when an external drag-and-drop payload finishes reading.
    fn on_drop(&mut self, _ctx: &mut AppContext<'_>, _payload: DropPayload) {}

    /// Called when the application's own outgoing drag moves over or leaves its window.
    fn on_own_drag_motion(&mut self, _ctx: &mut AppContext<'_>, _x: f64, _y: f64, _inside: bool) {}

    /// Called when the application's own outgoing drag drops back on its window.
    fn on_own_drag_drop(&mut self, _ctx: &mut AppContext<'_>) {}

    /// Called when a drop destination requests payload bytes for `mime`.
    fn on_drag_send(&mut self, _mime: &str, _pipe: std::os::fd::OwnedFd) {}

    /// Called on outgoing drag source lifecycle events.
    fn on_drag_source_event(&mut self, _ctx: &mut AppContext<'_>, _event: DragSourceEvent) {}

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

    /// Optional dynamic dispatch timeout override (e.g. while animating).
    fn tick_timeout(&self, default: Duration) -> Duration {
        default
    }

    /// Called when the compositor asks the window to close. Return `true` to exit.
    fn on_close_requested(&mut self, _ctx: &mut AppContext<'_>) -> bool {
        true
    }

    /// Override cursor shape resolution; defaults to the hit node's `CursorHint`.
    fn cursor_hint(&self, hit: Option<&HitInfo>) -> CursorHint {
        hit.map_or(CursorHint::Default, |h| h.cursor)
    }

    /// Override cursor shape resolution with logical pointer coordinates.
    fn cursor_hint_at(&self, hit: Option<&HitInfo>, _x: f64, _y: f64) -> CursorHint {
        self.cursor_hint(hit)
    }
}

/// Run a single-window first-party Aurora application until exit and return
/// the final application state (useful for dialogs returning an outcome).
pub fn run_app<A: AuroraApp>(config: AppConfig, app: A) -> Result<A> {
    let settings = config.settings.clone().unwrap_or_else(Settings::load);
    i18n::set_language(settings.language);

    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<Runner<A>>(&connection)?;
    let qh = queue.handle();
    let mut events: EventLoop<Runner<A>> = EventLoop::try_new()?;

    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let outputs = OutputState::new(&globals, &qh);
    // Bind wl_seat before creating the toplevel so seat capabilities (and
    // wl_seat.get_pointer) arrive before xdg_surface.configure.
    let seats = SeatState::new(&globals, &qh);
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
    if config.fullscreen {
        window.set_fullscreen(None);
    }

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
    let clipboard = if config.enable_clipboard || config.enable_drop {
        WaylandClipboard::bind(&globals, &qh).ok()
    } else {
        None
    };
    let (drop_tx, drop_rx) = mpsc::channel();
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
        compositor,
        registry: RegistryState::new(&globals),
        outputs,
        outputs_changed: false,
        seats,
        shm,
        window,
        scene,
        cursor_shape,
        feedback: crate::Feedback::default(),
        animator: Animator::new(),
        pressed_control: None,
        frame_pending: false,
        frame_deadline: None,
        key_repeat: KeyRepeat::default(),
        keyboard: None,
        pointer: None,
        touch: None,
        modifiers: Modifiers::default(),
        focused: false,
        clipboard,
        drop_tx,
        drop_rx,
        drop_pos: (0.0, 0.0),
        drop_active: false,
        drop_mime: None,
        drop_action: DndAction::Copy,
        drag_source: None,
        drag_icon: None,
        drag_icon_buffer: None,
        drag_icon_pool: None,
        ime,
        fonts: TextRenderer::new(),
        settings,
        last_settings: Settings::mtime(),
        data_watch,
        width: init_w,
        height: init_h,
        configured: false,
        resize_pending: false,
        resizing: false,
        configure_pending: false,
        app_size: (init_w, init_h),
        last_configure: (None, None),
        dirty: true,
        frame_redraw: false,
        exit: false,
        pending_copy: None,
        pending_paste: false,
        pending_start_drag: None,
        pending_update_drag_icon: None,
        pending_clear_drag: false,
    };

    // One roundtrip populates `wl_output` geometry and seat capabilities
    // before the initial commit/configure.
    queue.roundtrip(&mut runner)?;
    runner.outputs_changed = false;
    runner.with_ctx(|app, ctx| app.on_startup(ctx));
    runner.flush_clipboard();
    if runner.exit {
        return Ok(runner.app);
    }
    runner.window.commit();
    WaylandSource::new(connection.clone(), queue).insert(events.handle())?;

    let mut last_poll = Instant::now();
    while !runner.exit {
        let timeout = runner.key_repeat.timeout(runner.next_dispatch_timeout());
        events.dispatch(timeout, &mut runner)?;
        if runner.focused
            && let Some((serial, event)) = runner.key_repeat.due()
        {
            let input = KeyInput {
                keysym: event.keysym,
                raw_code: event.raw_code,
                utf8: event.utf8,
                modifiers: runner.modifiers,
                pressed: true,
                repeat: true,
                serial,
            };
            runner.with_ctx(|app, ctx| app.on_key(ctx, input));
        }
        if runner.frame_pending
            && runner
                .frame_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            runner.frame_pending = false;
            runner.frame_deadline = None;
            if runner.is_animating() {
                runner.dirty = true;
            }
        }
        if runner.is_animating() && !runner.frame_pending {
            runner.dirty = true;
        }
        if runner.exit {
            break;
        }
        runner.flush_clipboard();
        if std::mem::take(&mut runner.outputs_changed) {
            runner.with_ctx(|app, ctx| app.on_outputs_changed(ctx));
            runner.flush_clipboard();
        }
        if let Some(text) = runner
            .clipboard
            .as_mut()
            .and_then(WaylandClipboard::take_paste)
        {
            runner.with_ctx(|app, ctx| app.on_paste(ctx, text));
            runner.flush_clipboard();
        }
        while let Ok(payload) = runner.drop_rx.try_recv() {
            runner.with_ctx(|app, ctx| app.on_drop(ctx, payload));
            runner.flush_clipboard();
        }
        if last_poll.elapsed() >= Duration::from_millis(150) {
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
        // Drain the Wayland batch before committing. SCTK has acknowledged
        // every serial, but only the newest geometry is useful for this frame.
        if !runner.exit
            && runner.configured
            && (runner.dirty || (runner.frame_redraw && !runner.frame_pending))
            && !(runner.resizing && runner.frame_pending)
        {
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
    compositor: CompositorState,
    registry: RegistryState,
    outputs: OutputState,
    outputs_changed: bool,
    seats: SeatState,
    shm: Shm,
    window: Window,
    scene: SceneSurface,
    cursor_shape: CursorShapeClient,
    feedback: crate::Feedback,
    animator: Animator,
    pressed_control: Option<String>,
    frame_pending: bool,
    frame_deadline: Option<Instant>,
    key_repeat: KeyRepeat,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    touch: Option<WlTouch>,
    modifiers: Modifiers,
    focused: bool,
    clipboard: Option<WaylandClipboard>,
    drop_tx: Sender<DropPayload>,
    drop_rx: Receiver<DropPayload>,
    drop_pos: (f64, f64),
    drop_active: bool,
    drop_mime: Option<&'static str>,
    drop_action: DndAction,
    drag_source: Option<DragSource>,
    drag_icon: Option<WlSurface>,
    drag_icon_buffer: Option<ShmBuffer>,
    drag_icon_pool: Option<SlotPool>,
    ime: TextInputSession,
    fonts: TextRenderer,
    settings: Settings,
    last_settings: Option<SystemTime>,
    data_watch: Option<Watch>,
    width: i32,
    height: i32,
    configured: bool,
    resize_pending: bool,
    resizing: bool,
    configure_pending: bool,
    app_size: (i32, i32),
    last_configure: (Option<NonZeroU32>, Option<NonZeroU32>),
    dirty: bool,
    frame_redraw: bool,
    exit: bool,
    pending_copy: Option<(String, Option<u32>)>,
    pending_paste: bool,
    pending_start_drag: Option<OutgoingDrag>,
    pending_update_drag_icon: Option<DragIcon>,
    pending_clear_drag: bool,
}

impl<A: AuroraApp> Runner<A> {
    fn with_ctx<R>(&mut self, f: impl FnOnce(&mut A, &mut AppContext<'_>) -> R) -> R {
        let theme = Theme::from(&self.settings);
        let mut ctx = AppContext {
            width: self.width,
            height: self.height,
            focused: self.focused,
            settings: &mut self.settings,
            theme,
            fonts: &mut self.fonts,
            scene: &self.scene,
            outputs: &self.outputs,
            window: &self.window,
            feedback: &mut self.feedback,
            animator: &mut self.animator,
            ime: &mut self.ime,
            dirty: &mut self.dirty,
            frame_redraw: &mut self.frame_redraw,
            exit: &mut self.exit,
            pending_copy: &mut self.pending_copy,
            pending_paste: &mut self.pending_paste,
            has_drag_source: self.drag_source.is_some(),
            pending_start_drag: &mut self.pending_start_drag,
            pending_update_drag_icon: &mut self.pending_update_drag_icon,
            pending_clear_drag: &mut self.pending_clear_drag,
        };
        f(&mut self.app, &mut ctx)
    }

    fn clear_drag_source_now(&mut self) {
        self.drag_source = None;
        self.drag_icon_buffer = None;
        if let Some(icon) = self.drag_icon.take() {
            icon.destroy();
        }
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
        if self.pending_clear_drag {
            self.pending_clear_drag = false;
            self.clear_drag_source_now();
        }
        if let Some(drag) = self.pending_start_drag.take()
            && self.drag_source.is_none()
            && let Some(cb) = &self.clipboard
            && let Some(device) = cb.data_device()
        {
            let icon = drag.icon.and_then(|icon| {
                let width = icon.surface.width.max(1);
                let height = icon.surface.height.max(1);
                let stride = width * 4;
                let pool = self.drag_icon_pool.get_or_insert_with(|| {
                    SlotPool::new((stride * height).max(320 * 48 * 4) as usize, &self.shm)
                        .expect("drag icon shm pool")
                });
                let (buffer, shm_canvas) = pool
                    .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
                    .ok()?;
                icon.surface.write_argb8888(shm_canvas).ok()?;
                let surface = self.compositor.create_surface(&self.qh);
                if buffer.attach_to(&surface).is_err() {
                    surface.destroy();
                    return None;
                }
                surface.offset(icon.offset.0, icon.offset.1);
                self.drag_icon_buffer = Some(buffer);
                Some(surface)
            });
            let source = cb.data_device_manager().create_drag_and_drop_source(
                &self.qh,
                drag.mimes,
                drag.actions,
            );
            source.start_drag(device, self.window.wl_surface(), icon.as_ref(), drag.serial);
            if let Some(icon) = icon.as_ref() {
                icon.commit();
            }
            let _ = self.connection.flush();
            self.drag_source = Some(source);
            self.drag_icon = icon;
        }
        if let Some(icon) = self.pending_update_drag_icon.take()
            && let Some(surface) = self.drag_icon.as_ref()
        {
            let width = icon.surface.width.max(1);
            let height = icon.surface.height.max(1);
            let stride = width * 4;
            let pool = self.drag_icon_pool.get_or_insert_with(|| {
                SlotPool::new((stride * height).max(320 * 48 * 4) as usize, &self.shm)
                    .expect("drag icon shm pool")
            });
            if let Ok((buffer, shm_canvas)) =
                pool.create_buffer(width, height, stride, wl_shm::Format::Argb8888)
                && icon.surface.write_argb8888(shm_canvas).is_ok()
                && buffer.attach_to(surface).is_ok()
            {
                surface.offset(icon.offset.0, icon.offset.1);
                surface.damage_buffer(0, 0, width, height);
                surface.commit();
                self.drag_icon_buffer = Some(buffer);
                let _ = self.connection.flush();
            }
        }
    }

    fn can_present_input(&self) -> bool {
        !self.exit && self.configured && self.dirty && !self.configure_pending && !self.resizing
    }

    fn is_animating(&self) -> bool {
        self.feedback.animating() || self.animator.animating()
    }

    fn next_dispatch_timeout(&self) -> Duration {
        let idle = self.app.tick_timeout(self.config.tick_interval);
        if self.is_animating() || self.frame_redraw || (self.resizing && self.dirty) {
            if self.frame_pending {
                let remaining = self
                    .frame_deadline
                    .map(|d| d.saturating_duration_since(Instant::now()))
                    .unwrap_or(Duration::from_millis(50));
                idle.min(remaining)
            } else {
                Duration::ZERO
            }
        } else {
            idle
        }
    }

    fn present(&mut self) -> Result<()> {
        let configured = std::mem::take(&mut self.configure_pending);
        let frame_redraw = std::mem::take(&mut self.frame_redraw);
        let size = (self.width, self.height);
        if self.app_size != size {
            self.app_size = size;
            self.with_ctx(|app, ctx| app.on_resize(ctx, size.0, size.1));
        }
        self.animator.begin_frame(self.settings.reduce_motion);
        let mut root = self.with_ctx(|app, ctx| app.build(ctx));
        let theme = Theme::from(&self.settings);
        crate::widgets::motion::apply_widget_motion(
            &mut root,
            &mut self.animator,
            &theme,
            self.pressed_control.as_deref(),
        );
        self.animator.end_frame();
        let requested_frame =
            (self.is_animating() || self.resizing || frame_redraw) && !self.frame_pending;
        if requested_frame {
            let surface = self.window.wl_surface();
            surface.frame(&self.qh, surface.clone());
        }
        let report = self.scene.present_node(
            self.window.wl_surface(),
            &root,
            &theme,
            Some(&self.fonts),
            self.width,
            self.height,
        )?;
        // Release can have exactly the last drawn size. Commit its ack even
        // when the presenter skips an identical buffer, ending the grab.
        if !report.presented && (requested_frame || configured) {
            self.window.wl_surface().commit();
        }
        if requested_frame {
            self.frame_pending = true;
            self.frame_deadline = Some(Instant::now() + Duration::from_millis(50));
        }
        let _ = self.connection.flush();
        self.dirty = false;
        self.with_ctx(|app, ctx| app.after_present(ctx));
        Ok(())
    }
}

fn clamp_floating_size(
    size: (i32, i32),
    min_size: Option<(i32, i32)>,
    max_floating_size: Option<(i32, i32)>,
) -> (i32, i32) {
    let (mut w, mut h) = (size.0.max(1), size.1.max(1));
    if let Some((min_w, min_h)) = min_size {
        w = w.max(min_w.max(1));
        h = h.max(min_h.max(1));
    }
    if let Some((max_w, max_h)) = max_floating_size {
        let min_w = min_size.map_or(1, |(mw, _)| mw.max(1));
        let min_h = min_size.map_or(1, |(_, mh)| mh.max(1));
        w = w.min(max_w.max(min_w));
        h = h.min(max_h.max(min_h));
    }
    (w, h)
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
        } else if self.config.initial_size_from_output.is_some() {
            const COMPOSITOR_DEFAULT: (i32, i32) = (800, 520);
            let requested = config
                .new_size
                .0
                .zip(config.new_size.1)
                .map(|(w, h)| (w.get() as i32, h.get() as i32));
            let explicit_initial =
                !self.configured && requested.is_some_and(|size| size != COMPOSITOR_DEFAULT);
            let sized = expanded
                || config.is_resizing()
                || self.resize_pending
                || explicit_initial
                || (self.configured && config.new_size != self.last_configure);
            if let Some(size) = requested
                && sized
            {
                (self.width, self.height) = if expanded {
                    size
                } else {
                    clamp_floating_size(size, self.config.min_size, self.config.max_floating_size)
                };
            } else if !self.configured
                && let Some(chooser) = self.config.initial_size_from_output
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
            }
        } else if let (Some(w), Some(h)) = config.new_size {
            let size = (w.get() as i32, h.get() as i32);
            (self.width, self.height) = if expanded {
                size
            } else {
                clamp_floating_size(size, self.config.min_size, self.config.max_floating_size)
            };
        } else if !self.configured
            && let Some((w, h)) = config.suggested_bounds
        {
            self.width = self.width.min(w as i32);
            self.height = self.height.min(h as i32);
        }

        self.last_configure = config.new_size;
        self.resize_pending = config.is_resizing() || expanded;
        self.configured = true;
        self.dirty = true;
        self.resizing = config.is_resizing();
        self.configure_pending = true;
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

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if surface == self.window.wl_surface() {
            self.frame_pending = false;
            self.frame_deadline = None;
            if self.is_animating() {
                self.dirty = true;
            }
        }
    }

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
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.outputs_changed = true;
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.outputs_changed = true;
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.outputs_changed = true;
    }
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
        if capability == Capability::Touch && self.touch.is_none() {
            self.touch = self.seats.get_touch(qh, &seat).ok();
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
                self.key_repeat = KeyRepeat::default();
                keyboard.release();
            }
            if self.config.enable_ime {
                self.ime.unbind();
            }
        }
        if capability == Capability::Touch
            && let Some(touch) = self.touch.take()
        {
            touch.release();
            self.with_ctx(|app, ctx| app.on_touch(ctx, TouchInput::Cancel));
            self.flush_clipboard();
        }
    }
}

impl<A: AuroraApp> TouchHandler for Runner<A> {
    fn down(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        _: u32,
        surface: WlSurface,
        id: i32,
        (x, y): (f64, f64),
    ) {
        if surface != *self.window.wl_surface() {
            return;
        }
        self.with_ctx(|app, ctx| app.on_touch(ctx, TouchInput::Down { id, x, y }));
        self.flush_clipboard();
        if self.can_present_input() {
            let _ = self.present();
        }
    }

    fn up(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: u32, _: u32, id: i32) {
        self.with_ctx(|app, ctx| app.on_touch(ctx, TouchInput::Up { id }));
        self.flush_clipboard();
        if self.can_present_input() {
            let _ = self.present();
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        id: i32,
        (x, y): (f64, f64),
    ) {
        self.with_ctx(|app, ctx| app.on_touch(ctx, TouchInput::Motion { id, x, y }));
        self.flush_clipboard();
        if self.can_present_input() {
            let _ = self.present();
        }
    }

    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: i32,
        _: f64,
        _: f64,
    ) {
    }

    fn orientation(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: i32, _: f64) {}

    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch) {
        self.with_ctx(|app, ctx| app.on_touch(ctx, TouchInput::Cancel));
        self.flush_clipboard();
        if self.can_present_input() {
            let _ = self.present();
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
            let fb_pos = self.app.feedback_pointer_pos(x, y);
            self.feedback.pointer(&event.kind, fb_pos);
            let hit = self.scene.hit_test(x, y);
            match event.kind {
                PointerEventKind::Press { button: 0x110, .. } => {
                    let next = hit.as_ref().and_then(|h| h.name.clone());
                    if next != self.pressed_control {
                        self.pressed_control = next;
                        self.dirty = true;
                    }
                }
                PointerEventKind::Release { button: 0x110, .. }
                | PointerEventKind::Leave { .. }
                    if self.pressed_control.take().is_some() =>
                {
                    self.dirty = true;
                }
                _ => {}
            }
            let app_hint = self.app.cursor_hint_at(hit.as_ref(), x, y);
            let hint = if app_hint == CursorHint::Default {
                self.feedback.cursor_hint()
            } else {
                app_hint
            };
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
        if self.can_present_input()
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
        self.focused = true;
        self.with_ctx(|app, ctx| app.on_focus_gained(ctx));
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        self.key_repeat.cancel();
        self.focused = false;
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
        self.key_repeat
            .press(serial, &event, self.modifiers, self.app.repeat_space());
        let input = KeyInput {
            keysym: event.keysym,
            raw_code: event.raw_code,
            utf8: event.utf8,
            modifiers: self.modifiers,
            pressed: true,
            repeat: false,
            serial,
        };
        self.with_ctx(|app, ctx| app.on_key(ctx, input));
        self.flush_clipboard();
        if self.can_present_input()
            && let Err(err) = self.present()
        {
            tracing::error!("aurora-ui present failed on key press: {err:#}");
            self.exit = true;
        }
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        info: smithay_client_toolkit::seat::keyboard::RepeatInfo,
    ) {
        self.key_repeat.update(info);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.key_repeat.release(event.raw_code);
        let input = KeyInput {
            keysym: event.keysym,
            raw_code: event.raw_code,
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
        self.key_repeat.cancel();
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
        device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        if !self.config.enable_drop || surface != self.window.wl_surface() {
            return;
        }
        self.drop_pos = (x, y);
        let Some(offer) = self
            .clipboard
            .as_ref()
            .and_then(|cb| cb.data_device())
            .filter(|d| d.inner() == device)
            .and_then(|d| d.data().drag_offer())
        else {
            return;
        };
        if self.drag_source.is_some() {
            let has_uri = offer
                .with_mime_types(|types| types.iter().any(|mime| mime.as_str() == "text/uri-list"));
            offer.accept_mime_type(offer.serial, has_uri.then(|| "text/uri-list".to_string()));
            if has_uri {
                let preferred = if self.modifiers.ctrl {
                    DndAction::Copy
                } else {
                    DndAction::Move
                };
                offer.set_actions(DndAction::Move | DndAction::Copy, preferred);
            }
            self.with_ctx(|app, ctx| app.on_own_drag_motion(ctx, x, y, true));
            self.flush_clipboard();
            return;
        }
        let mime = pick_drop_mime(&offer, self.config.enable_desktop_transfer);
        let accepted = self.with_ctx(|app, ctx| app.on_drag_accept(ctx, mime, x, y));
        let chosen = accepted.then_some(mime).flatten();
        offer.accept_mime_type(offer.serial, chosen.map(str::to_string));
        let (allowed, preferred) = drop_actions_for_mime(chosen, self.modifiers.ctrl);
        offer.set_actions(allowed, preferred);
        self.drop_action = preferred;
        self.drop_mime = mime;
        self.drop_active = chosen.is_some();
        let active = self.drop_active;
        self.with_ctx(|app, ctx| app.on_drop_hover(ctx, x, y, active));
        self.flush_clipboard();
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        if !self.config.enable_drop {
            return;
        }
        self.drop_pos = (x, y);
        if self.drag_source.is_some() {
            self.with_ctx(|app, ctx| app.on_own_drag_motion(ctx, x, y, true));
            self.flush_clipboard();
            return;
        }
        if let Some(mime) = self.drop_mime {
            let accepted = self.with_ctx(|app, ctx| app.on_drag_accept(ctx, Some(mime), x, y));
            if let Some(offer) = self
                .clipboard
                .as_ref()
                .and_then(|cb| cb.data_device())
                .filter(|d| d.inner() == device)
                .and_then(|d| d.data().drag_offer())
            {
                offer.accept_mime_type(offer.serial, accepted.then(|| mime.to_string()));
                let (allowed, preferred) =
                    drop_actions_for_mime(accepted.then_some(mime), self.modifiers.ctrl);
                offer.set_actions(allowed, preferred);
            }
            self.drop_active = accepted;
        }
        let active = self.drop_active;
        self.with_ctx(|app, ctx| app.on_drop_hover(ctx, x, y, active));
        self.flush_clipboard();
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if self.drag_source.is_some() {
            let (x, y) = self.drop_pos;
            self.with_ctx(|app, ctx| app.on_own_drag_motion(ctx, x, y, false));
            self.flush_clipboard();
            return;
        }
        let had_offer = self.drop_mime.take().is_some() || self.drop_active;
        if self.drop_active {
            self.drop_active = false;
            let (x, y) = self.drop_pos;
            self.with_ctx(|app, ctx| app.on_drop_hover(ctx, x, y, false));
        }
        if had_offer {
            self.with_ctx(|app, ctx| app.on_drop_leave(ctx));
            self.flush_clipboard();
        }
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        if !self.config.enable_drop {
            return;
        }
        if self.drag_source.is_some() {
            if let Some(offer) = self
                .clipboard
                .as_ref()
                .and_then(|cb| cb.data_device())
                .filter(|d| d.inner() == device)
                .and_then(|d| d.data().drag_offer())
            {
                offer.finish();
            }
            self.with_ctx(|app, ctx| app.on_own_drag_drop(ctx));
            self.clear_drag_source_now();
            self.flush_clipboard();
            return;
        }
        let accepted = self.drop_active;
        let active_mime = self.drop_mime.take();
        self.drop_active = false;
        let (x, y) = self.drop_pos;
        self.with_ctx(|app, ctx| app.on_drop_hover(ctx, x, y, false));
        let Some(offer) = self
            .clipboard
            .as_ref()
            .and_then(|cb| cb.data_device())
            .filter(|d| d.inner() == device)
            .and_then(|d| d.data().drag_offer())
        else {
            return;
        };
        if !accepted {
            offer.accept_mime_type(offer.serial, None);
            offer.finish();
            offer.destroy();
            return;
        }
        let Some(mime) =
            active_mime.or_else(|| pick_drop_mime(&offer, self.config.enable_desktop_transfer))
        else {
            offer.finish();
            return;
        };
        let uri_list = mime == "text/uri-list" || mime == DESKTOP_TRANSFER_MIME;
        let action = self.drop_action;
        let mime_owned = mime.to_string();
        if mime == DESKTOP_TRANSFER_MIME {
            use std::os::{fd::AsFd, unix::net::UnixStream};
            if let Ok((mut read, write)) = UnixStream::pair() {
                offer.inner().receive(mime_owned.clone(), write.as_fd());
                drop(write);
                let tx = self.drop_tx.clone();
                std::thread::spawn(move || {
                    let _ = read.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let _ = (&mut read).take(256 * 1024).read_to_end(&mut buf);
                    if let Ok(text) = String::from_utf8(buf) {
                        let _ = tx.send(DropPayload {
                            uri_list,
                            mime: mime_owned,
                            text,
                            action,
                            x,
                            y,
                        });
                    }
                    offer.finish();
                });
            } else {
                offer.finish();
            }
        } else if let Ok(mut pipe) = offer.receive(mime_owned.clone()) {
            let tx = self.drop_tx.clone();
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = (&mut pipe).take(256 * 1024).read_to_end(&mut buf);
                if let Ok(text) = String::from_utf8(buf) {
                    let _ = tx.send(DropPayload {
                        uri_list,
                        mime: mime_owned,
                        text,
                        action,
                        x,
                        y,
                    });
                }
                offer.finish();
            });
        } else {
            offer.finish();
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        if let Some(cb) = &mut self.clipboard {
            cb.on_selection(device);
            let offer = cb
                .data_device()
                .filter(|d| d.inner() == device)
                .and_then(|d| d.data().selection_offer());
            self.app.on_selection(offer);
        }
    }
}

const DESKTOP_TRANSFER_MIME: &str = "application/x-aurora-desktop-transfer";

fn drop_actions_for_mime(mime: Option<&str>, ctrl: bool) -> (DndAction, DndAction) {
    match mime {
        Some(DESKTOP_TRANSFER_MIME) => {
            let preferred = if ctrl {
                DndAction::Copy
            } else {
                DndAction::Move
            };
            (DndAction::Copy | DndAction::Move, preferred)
        }
        Some(_) => (DndAction::Copy, DndAction::Copy),
        None => (DndAction::empty(), DndAction::empty()),
    }
}

fn pick_drop_mime(offer: &DragOffer, allow_desktop_transfer: bool) -> Option<&'static str> {
    offer.with_mime_types(|types| pick_drop_mime_from_list(types, allow_desktop_transfer))
}

fn pick_drop_mime_from_list(
    types: &[String],
    allow_desktop_transfer: bool,
) -> Option<&'static str> {
    if allow_desktop_transfer && types.iter().any(|m| m == DESKTOP_TRANSFER_MIME) {
        Some(DESKTOP_TRANSFER_MIME)
    } else if types.iter().any(|m| m == "text/uri-list") {
        Some("text/uri-list")
    } else if types.iter().any(|m| m == "text/plain;charset=utf-8") {
        Some("text/plain;charset=utf-8")
    } else if types.iter().any(|m| m == "text/plain") {
        Some("text/plain")
    } else {
        None
    }
}

impl<A: AuroraApp> DataOfferHandler for Runner<A> {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _: DndAction,
    ) {
        if !self.config.enable_drop {
            return;
        }
        let mime = if self.drag_source.is_some() {
            Some("text/uri-list")
        } else if self.drop_active {
            self.drop_mime
                .or_else(|| pick_drop_mime(offer, self.config.enable_desktop_transfer))
        } else {
            None
        };
        if let Some(mime) = mime {
            offer.accept_mime_type(offer.serial, Some(mime.to_string()));
            let (allowed, preferred) = drop_actions_for_mime(Some(mime), self.modifiers.ctrl);
            offer.set_actions(allowed, preferred);
        }
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        action: DndAction,
    ) {
        if !action.is_empty() {
            self.drop_action = action;
        }
    }
}

impl<A: AuroraApp> DataSourceHandler for Runner<A> {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: Option<String>,
    ) {
        if self
            .drag_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
            && let Some(mime) = mime
        {
            self.with_ctx(|app, ctx| {
                app.on_drag_source_event(ctx, DragSourceEvent::AcceptMime(mime))
            });
        }
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .drag_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.with_ctx(|app, ctx| app.on_drag_source_event(ctx, DragSourceEvent::DropPerformed));
        }
    }

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .drag_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.clear_drag_source_now();
            self.with_ctx(|app, ctx| app.on_drag_source_event(ctx, DragSourceEvent::Finished));
            self.flush_clipboard();
        }
    }

    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        action: DndAction,
    ) {
        if self
            .drag_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.with_ctx(|app, ctx| {
                app.on_drag_source_event(ctx, DragSourceEvent::Action(action))
            });
        }
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        mut pipe: WritePipe,
    ) {
        if self
            .drag_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.app.on_drag_send(&mime, pipe.into());
            return;
        }
        if let Some(cb) = &self.clipboard {
            cb.on_send(source, &mime, &mut pipe);
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .drag_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.clear_drag_source_now();
            self.with_ctx(|app, ctx| app.on_drag_source_event(ctx, DragSourceEvent::Cancelled));
            self.flush_clipboard();
            return;
        }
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
delegate_touch!(@<A: AuroraApp> Runner<A>);
delegate_data_device!(@<A: AuroraApp> Runner<A>);
delegate_shm!(@<A: AuroraApp> Runner<A>);
delegate_xdg_shell!(@<A: AuroraApp> Runner<A>);
delegate_xdg_window!(@<A: AuroraApp> Runner<A>);
delegate_registry!(@<A: AuroraApp> Runner<A>);

#[cfg(test)]
mod tests {
    use super::{DESKTOP_TRANSFER_MIME, clamp_floating_size, pick_drop_mime_from_list};

    #[test]
    fn pick_drop_mime_gates_desktop_transfer_to_opt_in_apps() {
        let desktop_offer = vec![
            "text/uri-list".to_string(),
            "text/plain".to_string(),
            DESKTOP_TRANSFER_MIME.to_string(),
        ];
        assert_eq!(
            pick_drop_mime_from_list(&desktop_offer, false),
            Some("text/uri-list")
        );
        assert_eq!(
            pick_drop_mime_from_list(&desktop_offer, true),
            Some(DESKTOP_TRANSFER_MIME)
        );
    }

    #[test]
    fn clamp_floating_size_enforces_min_and_max_bounds() {
        assert_eq!(
            clamp_floating_size((448, 194), Some((420, 320)), Some((640, 480))),
            (448, 320)
        );
        assert_eq!(
            clamp_floating_size((300, 150), Some((420, 320)), Some((640, 480))),
            (420, 320)
        );
        assert_eq!(
            clamp_floating_size((800, 520), Some((420, 320)), Some((640, 480))),
            (640, 480)
        );
        assert_eq!(
            clamp_floating_size((300, 150), Some((420, 320)), None),
            (420, 320)
        );
        assert_eq!(
            clamp_floating_size((500, 400), Some((500, 400)), Some((300, 200))),
            (500, 400)
        );
    }
}
