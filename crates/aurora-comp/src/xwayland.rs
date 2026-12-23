//! XWayland integration.
//!
//! X11 applications all live inside one XWayland server. Smithay splits the
//! job in two:
//!
//! * [`XWayland::spawn`] starts the server and yields a privileged X11
//!   connection once it is ready.
//! * [`X11Wm::start_wm`] acts as the X11 window manager. It needs a running
//!   calloop event loop and turns X11 windows into Wayland surfaces.
//!
//! Aurora's compositor drives frames from three hand-written backend loops
//! rather than one calloop loop, so this module owns a *separate* calloop
//! `EventLoop<App>` that the frame loop pumps once per frame
//! ([`X11State::dispatch`]). That keeps X11 window state on the compositor
//! thread — `xwayland-shell` surface association happens through the
//! compositor's own Wayland dispatch — while X11 protocol events are serviced
//! by the nested loop.
//!
//! `App` implements [`XwmHandler`] and [`XWaylandShellHandler`]; those impls
//! live in `main.rs` next to the other protocol handlers.

use std::{process::Stdio, time::Duration};

use anyhow::{Context, Result};
use smithay::{
    reexports::{calloop::EventLoop, wayland_server::DisplayHandle},
    xwayland::{XWayland, XWaylandEvent},
};
use tracing::warn;

use crate::App;

/// The compositor's X11 side: a dedicated calloop loop plus the X11 WM.
pub struct X11State {
    pub(super) event_loop: EventLoop<'static, App>,
    pub(super) display: u32,
    pub(super) started: std::time::Instant,
    pub(super) ready: bool,
    /// The nested loop's handle, installed into `App` so `start_wm` can run
    /// from the Ready callback.
    pub(super) loop_handle: smithay::reexports::calloop::LoopHandle<'static, App>,
    /// XWayland's Wayland client, handed to `start_wm`.
    pub(super) client: smithay::reexports::wayland_server::Client,
}

impl X11State {
    pub fn wake_fd(&self) -> std::io::Result<std::os::fd::OwnedFd> {
        use std::os::fd::AsFd;
        self.event_loop.as_fd().try_clone_to_owned()
    }

    /// Spawn XWayland and prepare the X11 WM.
    ///
    /// The `xwayland-shell` global must already be registered on
    /// `display_handle` (see `setup_session`) and `wayland_socket` must be the
    /// compositor's listening socket name so XWayland can connect back.
    pub fn start(
        display_handle: &DisplayHandle,
        wayland_socket: &str,
        display: Option<u32>,
    ) -> Result<Self> {
        let event_loop: EventLoop<'static, App> =
            EventLoop::try_new().context("creating the X11 event loop")?;
        let loop_handle = event_loop.handle();

        // XWayland connects back to the compositor as a normal Wayland client.
        let (xwayland, client) = XWayland::spawn(
            display_handle,
            display,
            [("WAYLAND_DISPLAY", wayland_socket)],
            false,
            Stdio::null(),
            Stdio::null(),
            |_| {},
        )
        .context("spawning XWayland (is `Xwayland` on PATH?)")?;

        // Forward XWayland lifecycle events into the loop.
        let (tx, rx) = calloop::channel::channel::<XWaylandEvent>();
        loop_handle
            .insert_source(xwayland, move |event, _, _state| {
                let _ = tx.send(event);
            })
            .map_err(|err| anyhow::anyhow!("registering the XWayland source: {err}"))?;
        loop_handle
            .insert_source(rx, |event, _, state| {
                let calloop::channel::Event::Msg(event) = event else {
                    return;
                };
                state.handle_x11_event(event);
            })
            .map_err(|err| anyhow::anyhow!("registering the XWayland event channel: {err}"))?;

        Ok(Self {
            event_loop,
            ready: false,
            display: display.unwrap_or(0),
            started: std::time::Instant::now(),
            loop_handle,
            client,
        })
    }

    /// Pump X11 protocol events. Called once per frame from every backend.
    pub fn dispatch(&mut self, state: &mut App) {
        if let Err(err) = self.event_loop.dispatch(Duration::ZERO, state) {
            warn!(%err, "dispatching the X11 event loop failed");
        }
        if !self.ready && state.x11_wm_ready() {
            // The WM lives on `App`; mirror readiness so the timeout below
            // stops firing.
            self.ready = true;
        }
        if !self.ready && self.started.elapsed() > Duration::from_secs(10) {
            warn!("XWayland has not become ready yet");
            self.started = std::time::Instant::now();
        }
    }

    /// Install the loop handle and XWayland client into the compositor so the
    /// Ready callback can start the X11 WM.
    pub fn install(&self, state: &mut App) {
        state.set_x11_loop(self.loop_handle.clone(), self.client.clone());
    }

    /// The X display number, for launching X11 clients.
    #[allow(dead_code)]
    pub fn display(&self) -> u32 {
        self.display
    }

    /// True once the X11 WM is running.
    #[allow(dead_code)]
    pub fn is_ready(&self) -> bool {
        self.ready
    }
}

/// The system desktop launcher opts in explicitly. Nested and headless
/// compositor runs must not replace the host desktop's activation environment.
pub fn publish_session_display(display: u32) {
    let Some(path) = std::env::var_os("AURORA_XWAYLAND_DISPLAY_FILE").map(std::path::PathBuf::from)
    else {
        return;
    };
    std::thread::spawn(move || {
        let display = format!(":{display}");
        let status = std::process::Command::new("dbus-update-activation-environment")
            .args(["--systemd", "DISPLAY"])
            .env("DISPLAY", &display)
            .status();
        if !matches!(status, Ok(status) if status.success()) {
            warn!(
                ?status,
                "publishing XWayland DISPLAY to the user session failed"
            );
        }
        let temporary = path.with_extension("new");
        if let Err(error) =
            std::fs::write(&temporary, display).and_then(|()| std::fs::rename(&temporary, &path))
        {
            warn!(%error, "writing the XWayland display marker failed");
        }
    });
}

use super::*;

impl XWaylandShellHandler for App {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    /// XWayland paired an X11 window with a `wl_surface`; from now on it can be
    /// drawn like any other client surface.
    fn surface_associated(&mut self, _xwm: XwmId, wl_surface: WlSurface, surface: X11Surface) {
        if surface.is_override_redirect() {
            // A menu, tooltip or combo popup. It is not a toplevel: no id,
            // titlebar, focus, taskbar entry or Mica. MapNotify (which can be
            // earlier or later than this association) owns the visible state.
            let window = surface.window_id();
            self.sync_x11_popup(&surface, Some(wl_surface), None);
            info!(window, "X11 popup surface associated");
            return;
        }
        self.adopt_x11_toplevel(wl_surface, surface);
    }
}

impl XwmHandler for App {
    // X11 clients share an X server. A running XWayland instance by itself
    // must not give background applications access to Wayland selections.
    fn allow_selection_access(&mut self, xwm: XwmId, target: SelectionTarget) -> bool {
        target == SelectionTarget::Clipboard
            && !self.locked
            && !self.display_blanked
            && !self.drm_session_inactive()
            && self.x11_wm.as_ref().is_some_and(|wm| wm.id() == xwm)
            && self.keyboard.current_focus().is_some_and(|focus| {
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .any(|window| {
                        window.surface == focus
                            && self.active_id() == Some(window.id)
                            && self.window_on_active_workspace(window)
                            && !window.x11.is_minimized()
                    })
            })
    }

    fn send_selection(
        &mut self,
        xwm: XwmId,
        target: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        let mime = if mime_type == "text/plain;charset=utf-8"
            && !self.x11_clipboard_formats.contains(&mime_type)
        {
            "text/plain; charset=utf-8".to_string()
        } else {
            mime_type
        };
        if self.allow_selection_access(xwm, target)
            && self.x11_clipboard_formats.contains(&mime)
            && let Err(err) = request_data_device_client_selection(&self.seat, mime, fd)
        {
            debug!(?err, "Wayland clipboard offer expired");
        }
    }

    fn new_selection(&mut self, xwm: XwmId, target: SelectionTarget, mime_types: Vec<String>) {
        if self.allow_selection_access(xwm, target) && !mime_types.is_empty() {
            self.x11_clipboard_formats.clear();
            set_data_device_selection(&self.display_handle, &self.seat, mime_types, xwm);
        }
    }

    fn cleared_selection(&mut self, xwm: XwmId, target: SelectionTarget) {
        // A delayed X11 owner-loss event must not clear a newer native copy.
        let ours = target == SelectionTarget::Clipboard
            && current_data_device_selection_userdata(&self.seat)
                .is_some_and(|owner| *owner == xwm);
        if ours {
            clear_data_device_selection(&self.display_handle, &self.seat);
        }
    }

    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.x11_wm
            .as_mut()
            .expect("X11Wm accessed before start_wm")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}
    fn new_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        // The wl_surface usually does not exist yet; `surface_associated`
        // fills it in when XWayland completes the handshake.
        self.sync_x11_popup(&window, window.wl_surface(), None);
    }

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        // A window created as override-redirect can clear the flag before it
        // maps; XWM only sends MapRequest for managed windows. Promote a popup
        // record that was made for the earlier association, otherwise
        // `surface_associated` creates the toplevel when the pairing arrives.
        if self.x11_popup_index(window.window_id()).is_some() {
            if let Some(wl_surface) = window.wl_surface() {
                self.adopt_x11_toplevel(wl_surface, window.clone());
            } else if let Some(index) = self.x11_popup_index(window.window_id()) {
                self.x11_popups.remove(index);
                self.note_scene_change();
            }
        }
        if let Err(err) = window.set_mapped(true) {
            warn!(%err, "could not map an X11 window");
        }
    }

    fn map_window_notify(&mut self, _xwm: XwmId, _window: X11Surface) {}
    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let id = window.window_id();
        let index = self.sync_x11_popup(&window, window.wl_surface(), Some(true));
        self.raise_x11_popup(index);
        info!(window = id, "X11 popup mapped");
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(index) = self.x11_popup_index(window.window_id()) {
            // Menus are routinely unmapped and remapped. Keep the record so
            // the remap finds it; drawing is gated by `mapped` and by the
            // associated surface still being alive.
            if self.x11_popups[index].mapped {
                self.x11_popups[index].mapped = false;
                self.note_scene_change();
            }
            return;
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        self.forget_x11_window(&surface);
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let window_id = window.window_id();
        if let Some(index) = self.x11_popup_index(window_id) {
            self.x11_popups.remove(index);
            self.note_scene_change();
            return;
        }
        // Popups belong to the window they are transient for. X11 destroys a
        // client's windows together, but if the destroy callback for a menu
        // is delayed it must not stay drawn over the desktop.
        if self
            .x11_popups
            .iter()
            .any(|popup| popup.x11.is_transient_for() == Some(window_id))
        {
            self.x11_popups
                .retain(|popup| popup.x11.is_transient_for() != Some(window_id));
            self.note_scene_change();
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        self.forget_x11_window(&surface);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        if window.is_override_redirect() {
            // Override-redirect windows are not redirected, so X11 owns their
            // geometry; a ConfigureRequest naming one must not be reconfigured
            // through the WM path (Smithay rejects it for OR windows).
            return;
        }
        // Smithay sends the current configure after this callback. Allowing
        // app geometry here would let a fullscreen client shrink or leave
        // its output without going through the fullscreen state change.
        if window.is_fullscreen() {
            return;
        }
        let geometry = window.geometry();
        let rect = Rectangle::new(
            (x.unwrap_or(geometry.loc.x), y.unwrap_or(geometry.loc.y)).into(),
            (
                w.map(|value| value as i32).unwrap_or(geometry.size.w),
                h.map(|value| value as i32).unwrap_or(geometry.size.h),
            )
                .into(),
        );
        if let Err(err) = window.configure(Some(self.constrain_x11_content(&window, rect))) {
            warn!(%err, "configuring an X11 window failed");
        }
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        above: Option<smithay::xwayland::xwm::X11Window>,
    ) {
        // Override-redirect windows are not reparented, so ConfigureNotify is
        // the authoritative root-coordinate position and size, and `above`
        // carries the X11 stacking order of submenus and tooltips.
        if let Some(index) = self.x11_popup_index(window.window_id()) {
            let geometry_changed = self.x11_popups[index].geometry != geometry;
            self.x11_popups[index].geometry = geometry;
            self.stack_x11_popup(window.window_id(), above);
            if geometry_changed {
                let output = self.layout.output_for_position(geometry.loc);
                let surface = self.x11_popups[index]
                    .surface
                    .as_ref()
                    .filter(|surface| surface.is_alive())
                    .cloned();
                if let Some(surface) = surface {
                    self.announce_surface_output(&surface, output);
                }
            }
            // Configure events also arrive for unmapped menus that a client
            // prepares in advance; only a visible popup needs a new frame.
            if self.x11_popups[index].mapped {
                self.note_scene_change();
            }
            return;
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        if window.is_fullscreen() {
            // Fullscreen geometry follows the output. Notifications from an
            // earlier configure can arrive after entering fullscreen.
            return;
        }
        let constrained = self.constrain_x11_content(&window, geometry);
        if constrained != geometry
            && let Err(error) = window.configure(constrained)
        {
            warn!(%error, "keeping an X11 window below the ribbon failed");
        }
        if let Some(index) = self.x11_index_of(&surface) {
            let position = x11_frame_position(&window, constrained.loc);
            let output = self.layout.output_for_position(position);
            let workspace = self.active_workspace(output);
            let moving = matches!(&self.grab, Some(Grab::Move { surface: grabbed, .. }) if grabbed == &surface);
            let entry = self.windows[index].x11_mut();
            entry.geometry = constrained;
            entry.position = position;
            if entry.output != output && !moving {
                entry.output = output;
                entry.workspace = workspace;
                self.announce_surface_output(&surface, output);
                self.sync_x11_stack();
                self.shell_dirty = true;
            }
            self.note_scene_change();
        }
    }

    fn property_notify(&mut self, _xwm: XwmId, window: X11Surface, property: WmWindowProperty) {
        if !matches!(property, WmWindowProperty::Title | WmWindowProperty::Class) {
            return;
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        let title = window.title();
        let class = window.class();
        let instance = window.instance();
        let app_id = if class.is_empty() { instance } else { class };
        let mut output = None;
        let mut changed = None;
        if let Some((index, entry)) = self
            .windows
            .iter_mut()
            .enumerate()
            .filter_map(|(i, w)| w.as_x11_mut().map(|w| (i, w)))
            .find(|(_, entry)| entry.surface.id() == surface.id())
        {
            entry.title = title;
            entry.app_id = app_id;
            output = Some(entry.output);
            changed = Some(index);
        }
        if let Some(index) = changed {
            self.rasterize_title(index);
            self.note_scene_change();
            self.shell_dirty = true;
        }
        if let Some(output) = output {
            self.announce_surface_output(&surface, output);
        }
    }

    fn resize_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32, edges: ResizeEdge) {
        let Some(surface) = window.wl_surface() else {
            return;
        };
        let Some(index) = self.x11_index_of(&surface) else {
            return;
        };
        if window.is_fullscreen() || !self.window_on_active_workspace(self.windows[index].x11()) {
            return;
        }
        let edges = match edges {
            ResizeEdge::Top => ResizeEdges {
                top: true,
                ..ResizeEdges::default()
            },
            ResizeEdge::Bottom => ResizeEdges {
                bottom: true,
                ..ResizeEdges::default()
            },
            ResizeEdge::Left => ResizeEdges {
                left: true,
                ..ResizeEdges::default()
            },
            ResizeEdge::Right => ResizeEdges {
                right: true,
                ..ResizeEdges::default()
            },
            ResizeEdge::TopLeft => ResizeEdges {
                top: true,
                left: true,
                ..ResizeEdges::default()
            },
            ResizeEdge::TopRight => ResizeEdges {
                top: true,
                right: true,
                ..ResizeEdges::default()
            },
            ResizeEdge::BottomLeft => ResizeEdges {
                bottom: true,
                left: true,
                ..ResizeEdges::default()
            },
            ResizeEdge::BottomRight => ResizeEdges {
                bottom: true,
                right: true,
                ..ResizeEdges::default()
            },
        };
        let index = self.raise_x11_window(index, false);
        let entry = self.windows[index].x11();
        self.grab = Some(Grab::Resize {
            surface: entry.surface.clone(),
            edges,
            start_pointer: self.pointer_location,
            start_position: entry.position,
            start_content: entry.geometry.size,
        });
        self.snap_preview = None;
        let time = self.now_ms();
        self.release_pointer_for_compositor_grab(time);
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            let location = self.pointer_location;
            let time = self.now_ms();
            self.start_x11_move(index, location, time);
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_maximized(index, true);
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_maximized(index, false);
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_fullscreen(index, true);
        }
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_fullscreen(index, false);
        }
    }
}

pub(super) fn x11_frame_position(
    surface: &X11Surface,
    content: Point<i32, Logical>,
) -> Point<i32, Logical> {
    if surface.is_fullscreen() {
        content
    } else {
        content - Point::from((BORDER, FRAME_TOP))
    }
}

pub(super) fn x11_maximized_geometry(area: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(
        area.loc + Point::from((BORDER, FRAME_TOP)),
        Size::from((
            (area.size.w - 2 * BORDER).max(1),
            (area.size.h - FRAME_TOP - BORDER).max(1),
        )),
    )
}

impl App {
    /// Called from the nested X11 event loop when XWayland is ready or fails.
    pub(super) fn handle_x11_event(&mut self, event: XWaylandEvent) {
        match event {
            XWaylandEvent::Ready {
                x11_socket,
                display_number,
            } => {
                let Some(loop_handle) = self.x11_loop_handle.clone() else {
                    warn!("XWayland ready but the event loop handle is missing");
                    return;
                };
                let Some(client) = self.x11_client.take() else {
                    warn!("XWayland ready but its client handle is missing");
                    return;
                };
                match X11Wm::start_wm(loop_handle, x11_socket, client) {
                    Ok(wm) => {
                        info!(display = display_number, "X11 window manager started");
                        self.x11_wm = Some(wm);
                        xwayland::publish_session_display(display_number);
                    }
                    Err(err) => warn!(%err, "starting the X11 window manager failed"),
                }
            }
            XWaylandEvent::Error => warn!("XWayland exited"),
        }
    }

    /// X11Wm is not Clone; hand out a reference for readiness checks.
    pub(super) fn x11_wm_ready(&self) -> bool {
        self.x11_wm.is_some()
    }

    pub(super) fn set_x11_loop(
        &mut self,
        loop_handle: smithay::reexports::calloop::LoopHandle<'static, App>,
        client: Client,
    ) {
        self.x11_loop_handle = Some(loop_handle);
        self.x11_client = Some(client);
    }
}

impl App {
    pub(super) fn x11_index_of(&self, surface: &WlSurface) -> Option<usize> {
        self.windows
            .find_x11(|window| window.surface.id() == surface.id())
    }

    /// The X11 window's frame rectangle, including the Aurora titlebar unless
    /// the client is fullscreen.
    pub(super) fn x11_frame_rect(&self, window: &X11Window) -> Rectangle<i32, Logical> {
        window.frame_rect()
    }

    pub(super) fn x11_workspace_offset(&self, window: &X11Window) -> Option<i32> {
        let output = &self.layout.outputs[window.output];
        workspace_offset(
            window.workspace,
            output.workspace,
            output.logical_size.w,
            self.workspace_motion(window.output),
        )
    }

    /// The first hit in either protocol owns this point.
    pub(super) fn x11_hit_test(&self, location: Point<f64, Logical>) -> Option<usize> {
        let (index, _) = self.window_hit(location)?;
        self.windows[index].as_x11().map(|_| index)
    }

    pub(super) fn x11_resize_edges(
        &self,
        index: usize,
        location: Point<f64, Logical>,
    ) -> Option<ResizeEdges> {
        let window = self.windows[index].x11();
        if window.maximized || window.x11.is_fullscreen() {
            return None;
        }
        let frame = self.x11_frame_rect(window);
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        let edges = ResizeEdges::at(frame, point);
        edges.any().then_some(edges)
    }

    pub(super) fn x11_popup_index(&self, window: u32) -> Option<usize> {
        self.x11_popups
            .iter()
            .position(|popup| popup.window == window)
    }

    /// Topmost mapped override-redirect X11 window under `location`.
    ///
    /// Popups draw above the X11 toplevels and the Wayland windows, so the
    /// pointer resolves them first. `layer_hit` is consulted before this in
    /// `update_pointer_focus`, so the shell's panel and drag icon still win.
    pub(super) fn x11_popup_hit_test(&self, location: Point<f64, Logical>) -> Option<usize> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        self.x11_popups
            .iter()
            .enumerate()
            .rev()
            .find(|(_, popup)| {
                self.x11_popup_visible(popup)
                    && popup.geometry.contains(point)
                    && popup
                        .surface
                        .as_ref()
                        .is_some_and(|surface| surface.is_alive())
            })
            .map(|(index, _)| index)
    }

    pub(super) fn x11_popup_visible(&self, popup: &X11Popup) -> bool {
        if !popup.mapped {
            return false;
        }
        if let Some(id) = popup.owner {
            return self
                .windows
                .iter()
                .filter_map(ManagedWindow::as_x11)
                .any(|window| {
                    window.id == id
                        && self.window_on_active_workspace(window)
                        && !window.x11.is_minimized()
                        && !self.overview_on_output(window.output)
                });
        }
        let output = self.layout.output_for_position(popup.geometry.loc);
        popup.workspace == self.active_workspace(output) && !self.overview_on_output(output)
    }

    /// Create or refresh the popup record for an override-redirect X11
    /// window.
    ///
    /// The `xwayland-shell` association and the X11 MapNotify can arrive in
    /// either order, so `mapped` is only passed by the map/unmap callbacks:
    /// a late association must not undo a map that was already reported.
    pub(super) fn sync_x11_popup(
        &mut self,
        x11: &X11Surface,
        surface: Option<WlSurface>,
        mapped: Option<bool>,
    ) -> usize {
        let window = x11.window_id();
        let geometry = x11.geometry();
        let output = self.layout.output_for_position(geometry.loc);
        let workspace = self.active_workspace(output);
        // Many override-redirect menus omit WM_TRANSIENT_FOR. Capture an
        // owner from the same X11 client on map, before a workspace switch
        // changes the active window.
        let owner = x11
            .is_transient_for()
            .and_then(|parent| {
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .find(|w| w.x11.window_id() == parent)
            })
            .map(|window| window.id)
            .or_else(|| {
                let pid = x11.get_client_pid().ok()?;
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .rev()
                    .find(|window| window.x11.get_client_pid().ok() == Some(pid))
                    .map(|window| window.id)
            });
        let index = match self.x11_popup_index(window) {
            Some(index) => {
                let popup = &mut self.x11_popups[index];
                popup.x11 = x11.clone();
                popup.geometry = geometry;
                if let Some(surface) = surface {
                    popup.surface = Some(surface);
                }
                if let Some(mapped) = mapped {
                    popup.mapped = mapped;
                    if mapped {
                        popup.owner = owner;
                        popup.workspace = workspace;
                    }
                }
                index
            }
            None => {
                self.x11_popups.push(X11Popup {
                    window,
                    x11: x11.clone(),
                    surface,
                    geometry,
                    mapped: mapped.unwrap_or(false),
                    owner,
                    workspace,
                });
                self.x11_popups.len() - 1
            }
        };
        let surface = self.x11_popups[index]
            .surface
            .as_ref()
            .filter(|surface| surface.is_alive())
            .cloned();
        if let Some(surface) = surface {
            self.announce_surface_output(&surface, output);
        }
        // An unmapped popup is invisible: creating or re-associating it must
        // not schedule a frame. The map callback notes the change that shows it.
        if self.x11_popups[index].mapped {
            self.note_scene_change();
        }
        index
    }

    /// Move a popup to the top of the popup stack. X11 menus map a submenu
    /// after its parent, so mapping order is the stacking order users expect;
    /// shell layer surfaces and the cursor stay outside this list and remain
    /// above every popup.
    pub(super) fn raise_x11_popup(&mut self, index: usize) {
        if index + 1 < self.x11_popups.len() {
            let popup = self.x11_popups.remove(index);
            self.x11_popups.push(popup);
        }
    }

    /// Follow an X11 restack report among popups.
    ///
    /// `above` is X11's `above_sibling`: the window directly *above* this one
    /// in stacking order, so the popup is inserted immediately before it in
    /// the bottom-to-top draw list. `None` means this window is topmost. A
    /// sibling that names a toplevel (or an untracked OR window) puts the
    /// popup above every tracked popup, which the flat list already
    /// guarantees because all popups draw above all toplevels.
    pub(super) fn stack_x11_popup(&mut self, window: u32, above: Option<u32>) {
        let Some(index) = self.x11_popup_index(window) else {
            return;
        };
        let above_index = above.and_then(|above| self.x11_popup_index(above));
        let popup = self.x11_popups.remove(index);
        // Removing `index` shifts a later sibling down by one; the popup goes
        // directly below that sibling, i.e. at its post-removal index.
        let target = match above_index {
            Some(above) if above > index => above - 1,
            Some(above) => above,
            None => self.x11_popups.len(),
        };
        let target = target.min(self.x11_popups.len());
        self.x11_popups.insert(target, popup);
    }

    /// Adopt an X11 window as a toplevel: allocate a shared id, place the
    /// Aurora frame and focus it.
    ///
    /// Also used when a window created as override-redirect clears the flag
    /// before mapping: the earlier association may already have classified it
    /// as a popup, and MapRequest is the point where X11 proves it is managed.
    pub(super) fn adopt_x11_toplevel(&mut self, wl_surface: WlSurface, surface: X11Surface) {
        if let Some(index) = self.x11_popup_index(surface.window_id()) {
            self.x11_popups.remove(index);
            self.note_scene_change();
        }
        let title = surface.title();
        let class = surface.class();
        let instance = surface.instance();
        let app_id = if class.is_empty() { instance } else { class };
        let mut geometry = self.constrain_x11_content(&surface, surface.geometry());
        let position = x11_frame_position(&surface, geometry.loc);
        let requested_output = self.layout.output_for_position(position);
        // A dialog opened by a background application belongs with its
        // parent, even if its requested root coordinates lie on another
        // monitor or a different workspace is selected.
        let (output, workspace) = surface
            .is_transient_for()
            .and_then(|parent| {
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .find(|w| w.x11.window_id() == parent)
            })
            .map_or_else(
                || (requested_output, self.active_workspace(requested_output)),
                |p| (p.output, p.workspace),
            );
        if output != requested_output {
            let area = self.work_area_for_output(output);
            let frame_size = geometry.size + Size::from((2 * BORDER, FRAME_TOP + BORDER));
            geometry.loc =
                session::clamp_frame(position, frame_size, area) + Point::from((BORDER, FRAME_TOP));
        }
        if geometry != surface.geometry()
            && let Err(error) = surface.configure(geometry)
        {
            warn!(%error, "placing X11 window in its work area failed");
        }
        let position = x11_frame_position(&surface, geometry.loc);
        if let Some(index) = self.x11_index_of(&wl_surface) {
            // MapRequest promoted the window before the association arrived;
            // refresh in place instead of adding a second entry.
            {
                let entry = self.windows[index].x11_mut();
                entry.x11 = surface;
                entry.title = title;
                entry.app_id = app_id;
                entry.geometry = geometry;
                entry.position = position;
                entry.output = output;
            }
            self.announce_surface_output(&wl_surface, output);
            self.rasterize_title(index);
            self.note_scene_change();
            return;
        }
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.wrapping_add(1);
        info!(id, %title, %app_id, "X11 window mapped");
        let decorated = !surface.is_fullscreen();
        self.windows.push(ManagedWindow::X11(Box::new(X11Window {
            transition: None,
            lifecycle: WindowLifecycle::opening(decorated, self.settings.reduce_motion),
            common: WindowState::new(id, output, workspace, position, title, app_id),
            surface: wl_surface.clone(),
            x11: surface,
            geometry,
            fullscreen_restore: None,
        })));
        self.announce_surface_output(&wl_surface, output);
        // The X11 WM has already mapped the window; make it the active one so
        // a freshly launched app receives keyboard input.
        let index = self.windows.len() - 1;
        self.rasterize_title(index);
        self.raise_x11_window(index, true);
        self.shell_dirty = true;
    }

    /// Focus an X11 window: keyboard, pointer and `_NET_ACTIVE_WINDOW`.
    pub(super) fn focus_x11(&mut self, index: usize) {
        if self.locked || !self.window_on_active_workspace(self.windows[index].x11()) {
            return;
        }
        let _ = self.windows[index].x11().x11.set_suspended(false);
        let surface = self.windows[index].x11().surface.clone();
        info!(id = self.windows[index].id, "X11 window focused");
        self.focus(&surface);
        self.note_scene_change();
        self.shell_dirty = true;
    }

    pub(super) fn x11_dialog_for(
        dialog: &X11Window,
        parent: &X11Window,
        toplevels: &[u32],
    ) -> bool {
        if dialog.id == parent.id || dialog.x11.is_minimized() {
            return false;
        }
        if let Some(transient_for) = dialog.x11.is_transient_for()
            && (transient_for == parent.x11.window_id() || toplevels.contains(&transient_for))
        {
            return transient_for == parent.x11.window_id();
        }
        // Qt also maps application-modal dialogs before the main window.
        // Its transient hint can name the X root until the parent is shown.
        dialog.x11.window_type() == Some(WmWindowType::Dialog)
            && matches!(parent.x11.window_type(), None | Some(WmWindowType::Normal))
            && dialog
                .x11
                .pid()
                .is_some_and(|pid| Some(pid) == parent.x11.pid())
            && dialog
                .x11
                .get_client_pid()
                .ok()
                .is_some_and(|pid| Some(pid) == parent.x11.get_client_pid().ok())
    }

    pub(super) fn raise_x11_window(&mut self, index: usize, focus_dialog: bool) -> usize {
        // Rendering, pointer hit testing and focus all follow this stack.
        // Raise owned dialogs with their window even if the parent mapped last.
        let toplevels: Vec<_> = self
            .windows
            .iter()
            .filter_map(ManagedWindow::as_x11)
            .map(|w| w.x11.window_id())
            .collect();
        let id = self.windows[index].id;
        let window = self.windows.remove(index);
        if let ManagedWindow::X11(w) = &window
            && w.x11.is_minimized()
        {
            let _ = w.x11.set_suspended(false);
        }
        let mut parent = vec![window];
        while let Some(window) = parent.pop() {
            let children: Vec<_> = self.windows.extract_if(.., |dialog| {
                matches!(dialog, ManagedWindow::X11(d) if Self::x11_dialog_for(d, window.x11(), &toplevels))
            }).collect();
            self.windows.push(window);
            parent.extend(children.into_iter().rev());
        }
        self.sync_x11_stack();
        let index = self
            .windows
            .find_x11(|window| window.id == id)
            .expect("raised X11 window is in the stack");
        let focus = if focus_dialog {
            self.windows.len() - 1
        } else {
            index
        };
        self.focus_x11(focus);
        index
    }

    pub(super) fn sync_x11_stack(&mut self) {
        // XWayland delivers the Wayland pointer coordinates through the X
        // server's own hit test. It must see the same stacking as the renderer.
        let visible = |window: &X11Window| {
            window.workspace == self.layout.outputs[window.output].workspace
                && !window.x11.is_minimized()
        };
        let order = self
            .windows
            .iter()
            .filter_map(ManagedWindow::as_x11)
            .filter(|window| !visible(window))
            .chain(
                self.windows
                    .iter()
                    .filter_map(ManagedWindow::as_x11)
                    .filter(|window| visible(window)),
            )
            .map(|window| &window.x11);
        if let Some(wm) = self.x11_wm.as_mut()
            && let Err(err) = wm.update_stacking_order_upwards(order)
        {
            warn!(%err, "restacking X11 windows failed");
        }
    }

    /// Drop an X11 window that unmapped or was destroyed. When it owned the
    /// focus, clear the active id and the keyboard focus so the taskbar and
    /// the seat do not point at a dead surface.
    pub(super) fn forget_x11_window(&mut self, surface: &WlSurface) {
        let Some(index) = self.x11_index_of(surface) else {
            return;
        };
        let was_active = self.active.as_ref() == Some(surface);
        let gone = self.windows.remove(index);
        if let ManagedWindow::X11(w) = &gone
            && !self.settings.reduce_motion
            && !w.x11.is_minimized()
            && w.workspace == self.active_workspace(w.output)
            && w.alpha() > 0.01
            && let Some(texture) = self.window_texture_cache.take(w.id)
        {
            self.closing_windows.push(ClosingWindow::new(
                w.id,
                w.output,
                w.workspace,
                w.visual_frame(),
                w.radius(),
                w.alpha(),
                texture,
            ));
        }
        self.switcher_mru.retain(|entry| *entry != gone.id);
        if was_active {
            self.active = None;
            self.focus_workspace(gone.output);
        }
        self.note_scene_change();
        self.shell_dirty = true;
    }

    /// Maximize an X11 window: reflect `_NET_WM_STATE` and give the client the
    /// output's work area inside the Aurora decorations.
    pub(super) fn set_x11_maximized(&mut self, index: usize, maximized: bool) {
        let output = {
            let window = self.windows[index].x11();
            if window.x11.is_fullscreen() {
                return;
            }
            self.maximized_area(window.output)
        };
        let window = self.windows[index].x11_mut();
        // A maximised window can be refitted to a new work area.
        if window.maximized == maximized && (!maximized || window.frame_rect() == output) {
            return;
        }
        let from = window.visual_frame();
        // Only animate geometry accepted by the X server. A rejected
        // restore must leave the old restore point available for retry.
        let (position, geometry) = if maximized {
            (output.loc, x11_maximized_geometry(output))
        } else if let Some((position, size)) = window.restore {
            (
                position,
                Rectangle::new(position + Point::from((BORDER, FRAME_TOP)), size),
            )
        } else {
            (window.position, window.geometry)
        };
        if let Err(error) = window.x11.set_maximized(maximized) {
            warn!(%error, "changing _NET_WM_STATE_MAXIMIZED failed");
            return;
        }
        if let Err(error) = window.x11.configure(geometry) {
            warn!(%error, "configuring X11 maximized geometry failed");
            let _ = window.x11.set_maximized(window.maximized);
            return;
        }
        if maximized {
            if window.restore.is_none() {
                window.restore = Some((window.position, window.geometry.size));
            }
        } else {
            window.restore = None;
        }
        window.maximized = maximized;
        window.position = position;
        window.geometry = geometry;
        window.animate_from(from, SpringConfig::SNAPPY, self.settings.reduce_motion);
        self.shell_dirty = true;
        self.note_scene_change();
    }

    /// Fullscreen an X11 window: no Aurora frame, the whole output, state
    /// reflected through `_NET_WM_STATE_FULLSCREEN`.
    pub(super) fn set_x11_fullscreen(&mut self, index: usize, fullscreen: bool) {
        if self.windows[index].x11().x11.is_fullscreen() == fullscreen {
            return;
        }
        let output_index = self.windows[index].output;
        let output = self.layout.outputs[output_index].rect();
        let area = self.work_area_for_output(output_index);
        let maximized_area = self.maximized_area(output_index);
        let window = self.windows[index].x11_mut();
        let from = window.visual_frame();
        let prev_position = window.position;
        let previous = (window.geometry, window.maximized, window.fullscreen_restore);
        if let Err(error) = window.x11.set_fullscreen(fullscreen) {
            warn!(%error, "changing _NET_WM_STATE_FULLSCREEN failed");
            return;
        }
        if fullscreen {
            window.fullscreen_restore = Some((
                FullscreenRestore {
                    position: window.position,
                    size: window.geometry.size,
                    maximized: window.maximized,
                },
                output,
            ));
            window.maximized = false;
            window.geometry = output;
            window.position = output.loc;
        } else {
            let (restore, old_output) = window.fullscreen_restore.take().unwrap_or((
                FullscreenRestore {
                    position: area.loc,
                    size: window.geometry.size,
                    maximized: window.x11.is_maximized(),
                },
                output,
            ));
            window.maximized = restore.maximized;
            if window.maximized {
                // The output may have changed size while the app was fullscreen.
                window.geometry = x11_maximized_geometry(maximized_area);
                window.position = maximized_area.loc;
            } else {
                window.position = if output == old_output {
                    restore.position
                } else {
                    let insets = Size::from((2 * BORDER, FRAME_TOP + BORDER));
                    let position = restore.position - old_output.loc + output.loc;
                    session::clamp_frame(position, restore.size + insets, area)
                };
                window.geometry = Rectangle::new(
                    window.position + Point::from((BORDER, FRAME_TOP)),
                    restore.size,
                );
            }
        }
        if let Err(error) = window.x11.configure(window.geometry) {
            warn!(%error, "configuring X11 fullscreen geometry failed");
            let _ = window.x11.set_fullscreen(!fullscreen);
            window.geometry = previous.0;
            window.position = prev_position;
            window.maximized = previous.1;
            window.fullscreen_restore = previous.2;
            return;
        }
        window
            .lifecycle
            .set_chrome(!fullscreen, self.settings.reduce_motion);
        window.animate_from(from, SpringConfig::GENTLE, self.settings.reduce_motion);
        self.shell_dirty = true;
        self.note_scene_change();
    }

    pub(super) fn constrain_x11_content(
        &self,
        surface: &X11Surface,
        mut geometry: Rectangle<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        if !surface.is_fullscreen() {
            let position = x11_frame_position(surface, geometry.loc);
            let output = self.layout.output_for_position(position);
            geometry.loc.y = geometry
                .loc
                .y
                .max(self.work_area_for_output(output).loc.y + FRAME_TOP);
        }
        geometry
    }
}
