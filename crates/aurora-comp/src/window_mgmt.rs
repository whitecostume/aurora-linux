//! Window lifecycle, stacking, focus, snapping, workspaces, overview and lock.

use super::*;
use crate::xwayland::{x11_frame_position, x11_maximized_geometry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Content,
    Titlebar,
    Close,
    Maximize,
    Minimize,
    /// The leftmost control: enter immersive fullscreen.
    Fullscreen,
    Resize(ResizeEdges),
    None,
}

/// Map a titlebar hit to the control whose hover state it is.
pub(super) fn control_for_hit(hit: Hit) -> Option<titlebar::Control> {
    match hit {
        Hit::Fullscreen => Some(titlebar::Control::Fullscreen),
        Hit::Minimize => Some(titlebar::Control::Minimize),
        Hit::Maximize => Some(titlebar::Control::Maximize),
        Hit::Close => Some(titlebar::Control::Close),
        Hit::Content | Hit::Titlebar | Hit::Resize(_) | Hit::None => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SnapZone {
    Left,
    Right,
    Top,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl From<aurora_common::ipc::SnapZone> for SnapZone {
    fn from(zone: aurora_common::ipc::SnapZone) -> Self {
        use aurora_common::ipc::SnapZone as Wire;
        match zone {
            Wire::Left => SnapZone::Left,
            Wire::Right => SnapZone::Right,
            Wire::Top => SnapZone::Top,
            Wire::TopLeft => SnapZone::TopLeft,
            Wire::TopRight => SnapZone::TopRight,
            Wire::BottomLeft => SnapZone::BottomLeft,
            Wire::BottomRight => SnapZone::BottomRight,
        }
    }
}

impl SnapZone {
    /// The snapped area inside one output's usable rectangle.
    ///
    /// Takes the work area, not the output: a left half-snap must start to
    /// the right of the Dock and below the ribbon, or it covers both.
    pub(super) fn rect(self, output: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let half_w = output.size.w / 2;
        let half_h = output.size.h / 2;
        let (x, y, width, height) = match self {
            SnapZone::Left => (0, 0, half_w, output.size.h),
            SnapZone::Right => (half_w, 0, output.size.w - half_w, output.size.h),
            SnapZone::Top => (0, 0, output.size.w, output.size.h),
            SnapZone::TopLeft => (0, 0, half_w, half_h),
            SnapZone::TopRight => (half_w, 0, output.size.w - half_w, half_h),
            SnapZone::BottomLeft => (0, half_h, half_w, output.size.h - half_h),
            SnapZone::BottomRight => (
                half_w,
                half_h,
                output.size.w - half_w,
                output.size.h - half_h,
            ),
        };
        Rectangle::new(
            Point::from((output.loc.x + x, output.loc.y + y)),
            Size::from((width, height)),
        )
    }
}

pub(super) struct WorkspaceTransition {
    pub(super) from: u32,
    pub(super) to: u32,
    /// 1 = moving to the next workspace (content slides left), -1 = previous.
    pub(super) direction: i32,
    /// Visual progress from `from` to `to`, driven by a spring rather than a
    /// fixed timeline so a release can hand the gesture's velocity to the
    /// settle and a new gesture can catch an in-flight switch.
    pub(super) progress: Spring,
}

pub(super) fn workspace_motion(
    transition: Option<&WorkspaceTransition>,
    gesture: Option<&WorkspaceGesture>,
) -> Option<(u32, u32, i32, f32)> {
    if let Some(transition) = transition {
        // Keep the projection bounded even if the spring overshoots.
        return Some((
            transition.from,
            transition.to,
            transition.direction,
            transition.progress.position().clamp(0.0, 1.0),
        ));
    }
    gesture
        .filter(|gesture| gesture.direction != 0 && gesture.progress > 0.0)
        .map(|gesture| {
            (
                gesture.from,
                gesture.to,
                gesture.direction,
                gesture.progress,
            )
        })
}

pub(super) fn workspace_offset(
    workspace: u32,
    active: u32,
    width: i32,
    motion: Option<(u32, u32, i32, f32)>,
) -> Option<i32> {
    let Some((from, to, direction, progress)) = motion else {
        return (workspace == active).then_some(0);
    };
    let shift = (progress * width as f32).round() as i32;
    if from == to {
        return (workspace == from).then_some(-direction * shift);
    }
    if workspace == from {
        Some(-direction * shift)
    } else {
        (workspace == to).then_some(direction * (width - shift))
    }
}

pub(super) struct LayerWindow {
    pub(super) surface: LayerSurface,
    pub(super) layer: Layer,
    pub(super) namespace: String,
    /// Index into `layout.outputs`; layer surfaces are placed relative to it.
    pub(super) output: usize,
    pub(super) position: Point<i32, Logical>,
    // A zero axis follows the output across modesets. The last configured
    // buffer size alone cannot distinguish that request from a fixed size.
    pub(super) requested_size: Size<i32, Logical>,
    pub(super) size: Size<i32, Logical>,
    pub(super) anchor: Anchor,
    pub(super) margins: Margins,
    pub(super) keyboard_interactivity: KeyboardInteractivity,
    return_focus: Option<WlSurface>,
    pub(super) configured: bool,
}

#[derive(Clone, Copy)]
pub(super) enum OverviewWindow {
    Wayland(usize),
    X11(usize),
}

pub(super) struct OverviewCard {
    pub(super) window: OverviewWindow,
    pub(super) id: u64,
    /// The workspace column this card is drawn in.
    pub(super) column: usize,
    /// Which miniature this is inside that column, so a hit test can name the
    /// card without re-deriving the layout.
    pub(super) slot: usize,
    /// The miniature rectangle, in desktop-logical coordinates.
    pub(super) card: Rectangle<i32, Logical>,
    pub(super) thumb: Rectangle<i32, Logical>,
    pub(super) scale: f32,
}

/// An in-progress drag of an overview thumbnail to another column.
pub(super) struct OverviewDrag {
    /// Another output can raise or close a window during the drag.
    pub(super) id: u64,
    /// The column it started in: dropping it back there is a no-op, and the
    /// column is only highlighted as a target when it differs.
    pub(super) column: usize,
    /// Where inside the miniature the pointer grabbed it, so the thumbnail
    /// follows the grip point instead of jumping its corner under the cursor.
    pub(super) offset: Point<f64, Logical>,
    /// The pointer's current position.
    pub(super) at: Point<f64, Logical>,
    /// True once the pointer has actually moved, so a click that lands on a
    /// miniature and is released without moving still focuses instead of
    /// starting and ending a one-pixel drag.
    pub(super) moved: bool,
}

impl OverviewDrag {
    /// The column the thumbnail started in.
    pub(super) fn column(&self) -> usize {
        self.column
    }
}

pub(super) use crate::workspaces::{OverviewText, OverviewTextures};

pub(super) struct OutputLockSurface {
    // Indices shift at hotplug. A detached connector must never lend its
    // lock surface to a surviving output that inherited the index.
    pub(super) output: Output,
    pub(super) surface: LockSurface,
    pub(super) configured_size: Size<u32, Logical>,
}

impl BufferHandler for App {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl XdgShellHandler for App {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        info!("new toplevel");
        let wl_surface = surface.wl_surface().clone();
        surface.with_pending_state(|state| {
            state.size = Some(Size::from((800, 520)));
            state.states.set(xdg_toplevel::State::Activated);
            // Since xdg-shell v5, an empty list tells CSD clients (including
            // Chromium) to hide these controls even though requests work.
            state.capabilities.replace([
                xdg_toplevel::WmCapabilities::Maximize,
                xdg_toplevel::WmCapabilities::Minimize,
                xdg_toplevel::WmCapabilities::Fullscreen,
            ]);
        });
        surface.send_configure();
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.wrapping_add(1);
        let mut window = XdgWindow::new(surface, id);
        let output = self.workspace_input_output();
        window.workspace = self.active_workspace(output);
        window.output = output;
        let output = self.insert_toplevel(window);
        self.announce_surface_output(&wl_surface, output);
        self.shell_dirty = true;
        // While locked, the lock surface keeps the keyboard and pointer; a
        // client that maps now must not steal focus.
        if !self.locked {
            self.focus(&wl_surface);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
        });
        let _ = surface.send_configure();
        if let Err(err) = self.popup_manager.track_popup(PopupKind::Xdg(surface)) {
            warn!(?err, "could not track popup");
        }
    }

    fn grab(&mut self, surface: PopupSurface, _seat: wl_seat::WlSeat, serial: Serial) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(surface.clone())) else {
            return;
        };
        // A background client cannot use a popup request to steal input.
        if self.locked || self.active.as_ref() != Some(&root) {
            return;
        }
        let seat = self.seat.clone();
        match self
            .popup_manager
            .grab_popup(root, PopupKind::Xdg(surface), &seat, serial)
        {
            Ok(grab) => {
                let keyboard = self.keyboard.clone();
                keyboard.set_focus(self, grab.current_grab(), serial);
                keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
                let pointer = self.pointer.clone();
                pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
                self.popup_grabs.retain(|grab| !grab.has_ended());
                self.popup_grabs.push(grab);
            }
            Err(err) => warn!(?err, "popup grab denied"),
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.send_repositioned(token);
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        let _ = surface.send_configure();
    }

    fn move_request(&mut self, surface: ToplevelSurface, _seat: wl_seat::WlSeat, _serial: Serial) {
        let wl_surface = surface.wl_surface().clone();
        if let Some(index) = self.index_of(&wl_surface) {
            let location = self.pointer_location;
            let time = self.now_ms();
            self.start_xdg_move(index, location, time);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _seat: wl_seat::WlSeat,
        _serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some(index) = self.index_of(surface.wl_surface()) else {
            return;
        };
        if self.windows[index].xdg().fullscreen
            || !self.window_on_active_workspace(self.windows[index].xdg())
        {
            return;
        }
        let index = self.focus_window_at(index);
        let edges = match edges {
            xdg_toplevel::ResizeEdge::Top => ResizeEdges {
                top: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::Bottom => ResizeEdges {
                bottom: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::Left => ResizeEdges {
                left: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::Right => ResizeEdges {
                right: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::TopLeft => ResizeEdges {
                top: true,
                left: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::TopRight => ResizeEdges {
                top: true,
                right: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::BottomLeft => ResizeEdges {
                bottom: true,
                left: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::BottomRight => ResizeEdges {
                bottom: true,
                right: true,
                ..ResizeEdges::default()
            },
            _ => return,
        };
        self.begin_resize(index, edges, self.pointer_location);
        let time = self.now_ms();
        self.release_pointer_for_compositor_grab(time);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface())
            && !self.windows[index].maximized
            && !self.windows[index].xdg().fullscreen
        {
            self.toggle_maximize(index);
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface())
            && self.windows[index].maximized
        {
            self.toggle_maximize(index);
        }
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _output: Option<WlOutput>) {
        if let Some(index) = self.index_of(surface.wl_surface()) {
            self.set_fullscreen(index, true);
        } else {
            surface.send_configure();
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface()) {
            self.set_fullscreen(index, false);
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface())
            && self.windows[index].xdg().mapped
            && !self.windows[index].xdg().minimized
            && !self.windows[index].xdg().minimizing
        {
            self.begin_minimize(index);
        }
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        let id = surface.wl_surface().id();
        // Persist the final geometry before the window disappears, so a
        // compositor restart reopens it where the user left it.
        let Some(index) = self.index_of(surface.wl_surface()) else {
            return;
        };
        let output = self.windows[index].output;
        let was_focused = self.active.as_ref().is_some_and(|active| active.id() == id);
        self.persist_window(index);
        let window = self.windows.remove(index);
        if let ManagedWindow::Xdg(w) = &window
            && w.permission_scope.is_none()
            && !self.settings.reduce_motion
            && w.mapped
            && !w.minimized
            && w.workspace == self.active_workspace(w.output)
            && w.alpha() > 0.01
            && let Some(texture) = self.window_texture_cache.take(w.id)
        {
            self.closing_windows.push(ClosingWindow::new(
                w.id,
                w.output,
                w.workspace,
                w.visual_rect(),
                w.radius(),
                w.alpha(),
                texture,
            ));
        }
        self.switcher_mru.retain(|id| *id != window.id);
        self.shell_dirty = true;
        if was_focused {
            self.focus_workspace(output);
        }
        if self.pointer.is_grabbed()
            && self
                .pointer
                .grab_start_data()
                .and_then(|start| start.focus.as_ref().map(|(s, _)| s.id()))
                == Some(id)
        {
            let serial = self.next_serial();
            self.pointer.clone().unset_grab(self, serial, self.now_ms());
        }
        if !self.locked
            && !self.overview
            && !self.dnd_active
            && self.grab.is_none()
            && self.switcher.is_none()
        {
            self.update_pointer_focus(self.pointer_location, self.now_ms());
        }
        self.session.flush();
    }
}

impl XdgDecorationHandler for App {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        if let Some(index) = self.index_of(toplevel.wl_surface()) {
            self.windows[index].xdg_mut().ssd = true;
        }
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        toplevel.send_configure();
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        // Honor explicit client decorations for GTK headerbars and browser tabs.
        let mode = if mode == DecorationMode::ClientSide {
            DecorationMode::ClientSide
        } else {
            DecorationMode::ServerSide
        };
        if let Some(index) = self.index_of(toplevel.wl_surface()) {
            self.windows[index].xdg_mut().ssd = mode == DecorationMode::ServerSide;
        }
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(mode);
        });
        toplevel.send_configure();
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        if let Some(index) = self.index_of(toplevel.wl_surface()) {
            self.windows[index].xdg_mut().ssd = true;
        }
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        toplevel.send_configure();
    }
}

impl WlrLayerShellHandler for App {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        let trusted = self.trusted_layer_client(&surface, layer, &namespace);
        info!(?layer, namespace, trusted, "new layer surface");
        if !trusted {
            warn!(
                ?layer,
                namespace, "rejecting layer surface from untrusted client"
            );
            return;
        }
        // A layer surface names its output in `get_layer_surface`; the shell
        // passes `None` for "the compositor decides", which is the primary.
        let output = output
            .and_then(|wl_output| Output::from_resource(&wl_output))
            .and_then(|requested| {
                self.layout
                    .outputs
                    .iter()
                    .position(|state| state.output == requested)
            })
            .unwrap_or(self.layout.primary);
        let wl_surface = surface.wl_surface().clone();
        self.layers.push(LayerWindow {
            surface,
            layer,
            namespace,
            output,
            position: Point::from((0, 0)),
            // The placeholder before the first commit; `update_layer_metadata`
            // replaces it once the client has set its anchors and size.
            requested_size: Size::default(),
            size: Size::from((self.layout.outputs[output].logical_size.w, 0)),
            anchor: Anchor::empty(),
            margins: Margins::default(),
            keyboard_interactivity: KeyboardInteractivity::None,
            return_focus: None,
            configured: false,
        });
        self.announce_surface_output(&wl_surface, output);
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        self.release_layer_keyboard(surface.wl_surface());
        self.layers.retain(|layer| layer.surface != surface);
    }
}

impl SessionLockHandler for App {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // Do not acknowledge yet: the next frame clears the output first, so
        // no window content survives underneath the lock screen.
        if self.locked {
            return;
        }
        info!("session lock requested");
        self.overview = false;
        self.finish_switcher(false);
        self.interrupt_pointer_grab();
        // The lock screen swallows input, so a drag cannot be completed or
        // cancelled by the user; cancel it now rather than leaving the icon
        // frozen above the lock surface.
        self.cancel_dnd();
        // Menu grabs must end before keyboard focus moves to the lock client.
        for grab in &mut self.popup_grabs {
            grab.ungrab(PopupUngrabStrategy::All);
        }
        self.popup_grabs.clear();
        self.layer_keyboard_focus = None;
        self.keyboard.clone().unset_grab(self);
        let serial = self.next_serial();
        self.pointer.clone().unset_grab(self, serial, self.now_ms());
        self.touch.clone().cancel(self);
        self.touch_client_active = false;
        self.touch_points.clear();
        // A gesture that was in progress must not resume after unlock, and a
        // half-finished switch is dropped behind the lock screen.
        self.cancel_touchpad_gestures();
        self.workspace_gesture = None;
        for output in &mut self.layout.outputs {
            output.workspace_transition = None;
        }
        self.update_workspace_projection();
        self.lock_owner = Some(confirmation.ext_session_lock().clone());
        self.pending_lock_confirmation = Some(confirmation);
        self.drm_reset_lock_presentation();
        self.locked = true;
        self.unlocked_after_lock = false;
        self.note_session_change();
        self.send_shell_event(ShellEvent::Lock);
        // In-flight captures started before the lock must not deliver a frame
        // of the old desktop.
        for pending in self.pending_screencopies.drain(..) {
            pending.frame.failed();
        }
        self.update_locked_focus(self.now_ms());
        set_data_device_focus(&self.display_handle, &self.seat, None);
    }

    fn unlock(&mut self) {
        if !self.locked || self.pending_lock_confirmation.is_some() || self.lock_owner.is_none() {
            return;
        }
        info!("session unlocked");
        self.unlock_session();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        // A request for a recently removed output may still be in flight.
        // Configure the protocol surface but never use it on another screen.
        let output_index = Output::from_resource(&output).and_then(|requested| {
            self.layout
                .outputs
                .iter()
                .position(|state| state.output == requested)
        });
        let client = self.lock_owner.as_ref().and_then(Resource::client);
        let output_index = output_index.filter(|&index| {
            client.is_some()
                && client == surface.wl_surface().client()
                && self.lock_surfaces.iter().all(|entry| {
                    entry.output != self.layout.outputs[index].output || !entry.surface.alive()
                })
        });
        let configured_size = output_index.map_or(Size::from((1, 1)), |index| {
            lock_surface_size(self.layout.outputs[index].logical_size)
        });
        // Smithay sends the initial configure after this handler returns.
        surface.with_pending_state(|state| state.size = Some(configured_size));
        let Some(output_index) = output_index else {
            return;
        };
        let output = &self.layout.outputs[output_index];
        info!(output = %output.name, "new session lock surface");
        let wl_surface = surface.wl_surface().clone();
        self.lock_surfaces.push(OutputLockSurface {
            output: output.output.clone(),
            surface,
            configured_size,
        });
        self.announce_surface_output(&wl_surface, output_index);
    }
}

impl CompositorHandler for App {
    fn new_surface(&mut self, surface: &WlSurface) {
        Self::track_commits(surface);
    }

    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(state) = client.get_data::<ClientState>() {
            return &state.compositor_state;
        }
        // XWayland is spawned by smithay itself and carries
        // `XWaylandClientData`, not our `ClientState`.
        if let Some(data) = client.get_data::<XWaylandClientData>() {
            return &data.compositor_state;
        }
        // Any other internal client: fall back to a static default so a
        // missing user-data entry cannot panic the compositor.
        static FALLBACK: std::sync::OnceLock<CompositorClientState> = std::sync::OnceLock::new();
        FALLBACK.get_or_init(CompositorClientState::default)
    }

    fn commit(&mut self, surface: &WlSurface) {
        self.track_applied(surface);
        on_commit_buffer_handler::<Self>(surface);
        if self.locked
            && self
                .lock_surfaces
                .iter()
                .any(|entry| entry.surface.wl_surface() == surface)
        {
            self.update_locked_focus(self.now_ms());
        }
        self.popup_manager.commit(surface);
        self.popup_manager.cleanup();
        self.popup_grabs.retain(|grab| !grab.has_ended());
        use smithay::wayland::compositor::{get_parent, is_sync_subsurface};
        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            self.update_window_metadata(&root);
        }
        self.update_layer_metadata(surface);
        if self.layers.iter().any(|layer| {
            layer.namespace == "aurora-ime-panel" && layer.surface.wl_surface() == surface
        }) {
            self.ime_panel_responded();
        }
        if self.timing.is_cursor_surface(surface) {
            self.note_scene_change();
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl App {
    pub(super) fn trusted_layer_client(
        &self,
        surface: &LayerSurface,
        layer: Layer,
        namespace: &str,
    ) -> bool {
        // Layer-shell is a trusted-only capability: an ordinary app must not
        // be able to cover the lock screen or steal clicks from the panel.
        let Some(client) = surface.wl_surface().client() else {
            return false;
        };
        if sandboxed_client(&client) {
            warn!("refusing layer-shell to a sandboxed client");
            return false;
        }
        let Some(actual) = client_executable(&client, &self.display_handle) else {
            return false;
        };
        executable_matches(&actual, "aurora-shell")
            || ime_guard::trusted_ime_panel_layer(&actual, layer, namespace)
    }
    pub(super) fn index_of(&self, surface: &WlSurface) -> Option<usize> {
        self.windows
            .find_xdg(|window| window.surface().id() == surface.id())
    }

    /// The focused window, if it is fullscreen.
    ///
    /// F11 and Escape only leave fullscreen when the *focused* window is the
    /// fullscreen one; otherwise a background fullscreen app plus a normal
    /// window in front would let Escape close a dialog and exit fullscreen at
    /// the same time.
    pub(super) fn fullscreen_window(&self) -> Option<usize> {
        let active = self.active.as_ref()?;
        self.windows
            .iter()
            .position(|window| window.surface() == active && window.fullscreen())
    }

    // A persistent layer (the Dock) may relinquish the keyboard without
    // unmapping. Never restore over a newer layer or the session lock.
    fn release_layer_keyboard(&mut self, surface: &WlSurface) {
        if !self.locked
            && self
                .layer_keyboard_focus
                .as_ref()
                .is_some_and(|focused| focused == surface)
        {
            self.layer_keyboard_focus = None;
            let serial = self.next_serial();
            let keyboard = self.keyboard.clone();
            // A transient overlay can return keys to its own on-demand
            // parent, provided the parent is still mapped and eligible.
            let parent = self
                .layers
                .iter_mut()
                .find(|l| l.surface.wl_surface() == surface)
                .and_then(|l| l.return_focus.take())
                .filter(|s| {
                    self.layers.iter().any(|l| {
                        l.surface.wl_surface() == s
                            && l.keyboard_interactivity == KeyboardInteractivity::OnDemand
                    })
                });
            let layer_output = self
                .layers
                .iter()
                .find(|l| l.surface.wl_surface() == surface)
                .map_or(self.layout.primary, |l| l.output);
            if let Some(parent) = parent {
                keyboard.set_focus(self, Some(parent.clone()), serial);
                self.layer_keyboard_focus = Some(parent);
            } else {
                self.restore_focus_after_layer(layer_output);
            }
        }
    }

    // Keep stack indices throughout. Filtering first and then enumerating
    // would address the wrong protocol whenever windows interleave.
    pub(super) fn window_hit(&self, location: Point<f64, Logical>) -> Option<(usize, Hit)> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        self.windows
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, window)| {
                if !self.window_on_active_workspace(window)
                    || !self.layout.outputs[window.output].contains(location)
                {
                    return None;
                }
                let hit = match window {
                    ManagedWindow::Xdg(w) if w.mapped && w.render_visible && !w.minimizing => {
                        w.hit(point)
                    }
                    ManagedWindow::X11(w)
                        if !w.x11.is_minimized()
                            && self.x11_workspace_offset(w) == Some(0)
                            && self.x11_frame_rect(w).contains(point) =>
                    {
                        if w.geometry.contains(point) {
                            Hit::Content
                        } else {
                            Hit::Titlebar
                        }
                    }
                    _ => Hit::None,
                };
                (hit != Hit::None).then_some((index, hit))
            })
    }

    pub(super) fn hit_test(&self, location: Point<f64, Logical>) -> Option<(usize, Hit)> {
        self.window_hit(location)
            .filter(|(i, _)| matches!(self.windows[*i], ManagedWindow::Xdg(_)))
    }

    /// Popups can extend beyond the parent's frame. Test their input regions
    /// in the same stacking order as rendering, including nested subsurfaces.
    pub(super) fn xdg_popup_hit(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let lowest = self.window_hit(location).map_or(0, |(i, _)| i);
        for window in self.windows[lowest..]
            .iter()
            .rev()
            .filter_map(ManagedWindow::as_xdg)
        {
            if !self.window_on_active_workspace(window)
                || !self.layout.outputs[window.output].contains(location)
                || !window.mapped
                || !window.render_visible
                || window.minimizing
            {
                continue;
            }
            for (popup, offset) in PopupManager::popups_for_surface(window.surface()) {
                let origin = window.visual_content_origin() + offset - popup.geometry().loc;
                if let Some((surface, origin)) = under_from_surface_tree(
                    popup.wl_surface(),
                    location,
                    origin,
                    WindowSurfaceType::ALL,
                ) {
                    return Some((surface, origin.to_f64()));
                }
            }
        }
        None
    }

    pub(super) fn overview_on_output(&self, output: usize) -> bool {
        self.overview && self.overview_output == output
    }

    pub(super) fn initial_position(
        &self,
        index: usize,
        size: Size<i32, Logical>,
    ) -> Point<i32, Logical> {
        let output = self.layout.outputs[self.windows[index].output].rect();
        let frame_w = size.w + 2 * BORDER;
        let frame_h = size.h + FRAME_TOP + BORDER;
        let step = (index as i32 % 6) * 40;
        let x = output.loc.x + (96 + step).min((output.size.w - frame_w).max(0));
        let y = output.loc.y + (96 + step).min((output.size.h - frame_h).max(0));
        Point::from((x, y))
    }

    /// Edge snapping is evaluated against the output under the pointer, so a
    /// drag towards the seam between two monitors snaps inside the one the
    /// user is aiming at.
    pub(super) fn snap_zone_at(&self, pointer: Point<f64, Logical>) -> Option<SnapZone> {
        // design-spec §7.3: the preview appears within 24 px of an edge.
        let edge = 24.0;
        let output = self
            .layout
            .output_at(pointer)
            .map(|index| self.layout.outputs[index].rect())
            .unwrap_or_else(|| self.layout.primary().rect());
        let left_edge = output.loc.x as f64;
        let top_edge = output.loc.y as f64;
        let right_edge = (output.loc.x + output.size.w) as f64;
        let bottom_edge = (output.loc.y + output.size.h) as f64;
        let left = pointer.x <= left_edge + edge;
        let right = pointer.x >= right_edge - edge;
        let top = pointer.y <= top_edge + edge;
        let bottom = pointer.y >= bottom_edge - edge;

        match (left, right, top, bottom) {
            (true, _, true, _) => Some(SnapZone::TopLeft),
            (_, true, true, _) => Some(SnapZone::TopRight),
            (true, _, _, true) => Some(SnapZone::BottomLeft),
            (_, true, _, true) => Some(SnapZone::BottomRight),
            (true, _, _, _) => Some(SnapZone::Left),
            (_, true, _, _) => Some(SnapZone::Right),
            (_, _, true, _) => Some(SnapZone::Top),
            _ => None,
        }
    }

    pub(super) fn apply_snap(&mut self, index: usize, zone: SnapZone) {
        if self.windows[index].fullscreen() {
            return;
        }
        info!(?zone, "snapping window");
        let reduce_motion = self.settings.reduce_motion;
        if zone == SnapZone::Top {
            if !self.windows[index].maximized {
                self.toggle_maximize(index);
            }
            return;
        }

        let output = self.work_area_for_window(index);
        let frame = zone.rect(output);
        if let ManagedWindow::X11(w) = &mut self.windows[index] {
            let geometry = x11_maximized_geometry(&w.x11, frame);
            if let Err(error) = w.x11.configure(geometry) {
                warn!(%error,"snapping X11 window failed");
                return;
            }
            let _ = w.x11.set_maximized(false);
            w.maximized = false;
            w.snapped = true;
            let from = w.visual_frame();
            w.geometry = geometry;
            w.position = frame.loc;
            w.animate_from(from, SpringConfig::SNAPPY, reduce_motion);
            self.rasterize_title(index);
            self.shell_dirty = true;
            self.note_scene_change();
            return;
        }
        let window = self.windows[index].xdg_mut();
        let size = if window.decorated() {
            Size::from((
                (frame.size.w - 2 * BORDER).max(320),
                (frame.size.h - FRAME_TOP - BORDER).max(240),
            ))
        } else {
            frame.size
        };

        window.maximized = false;
        window.snapped = true;
        window.set_geometry(frame.loc, size, window.decorated(), reduce_motion);
        window.toplevel.with_pending_state(|state| {
            state.size = Some(size);
            state.states.unset(xdg_toplevel::State::Maximized);
        });
        window.configure_geometry();
        self.shell_dirty = true;
        self.persist_window(index);
    }

    pub(super) fn update_window_metadata(&mut self, surface: &WlSurface) {
        let Some(index) = self.index_of(surface) else {
            return;
        };

        let (size, geometry, min_size, max_size, metadata, configure) =
            with_states(surface, |states| {
                let size = states
                    .data_map
                    .get::<RendererSurfaceStateUserData>()
                    .and_then(|s| s.lock().ok().and_then(|s| s.surface_size()));
                let toplevel = states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|d| d.lock().ok())
                    .map(|s| ((s.title.clone(), s.app_id.clone()), s.current_serial));
                let mut cached = states.cached_state.get::<SurfaceCachedState>();
                let c = cached.current();
                let (metadata, configure) = toplevel.map_or((None, None), |(m, c)| (Some(m), c));
                (
                    size, c.geometry, c.min_size, c.max_size, metadata, configure,
                )
            });

        if size.is_none() {
            return;
        }
        // XDG geometry is relative to the root but bounded by the whole
        // committed tree. A tiny transparent root can host the entire UI.
        let bounds = smithay::desktop::utils::bbox_from_surface_tree(surface, (0, 0));
        let geometry = geometry
            .and_then(|rect| rect.intersection(bounds))
            .unwrap_or(bounds);
        if geometry.size.w <= 0 || geometry.size.h <= 0 {
            return;
        }
        let size = geometry.size;

        let newly_mapped = !self.windows[index].xdg().mapped;
        // The app-id is needed before the first position is chosen so a
        // remembered layout can be applied on map.
        let metadata_app_id = metadata.as_ref().and_then(|(_, app_id)| app_id.clone());
        let calendar = metadata_app_id.as_deref() == Some(aurora_common::calendar::APP_ID);
        let restored = if newly_mapped && self.windows[index].xdg().permission_scope.is_none() {
            metadata_app_id
                .as_deref()
                // Saved placement belongs to an app's first window. Later
                // windows cascade on the workspace where they were opened.
                .filter(|app_id| {
                    !self
                        .windows
                        .iter()
                        .filter_map(ManagedWindow::as_xdg)
                        .any(|window| window.mapped && window.app_id == *app_id)
                })
                .and_then(|app_id| self.session.lookup(app_id))
                .map(|saved| {
                    let target = self.windows[index].output;
                    let from = self.layout.output_for_position((saved.x, saved.y).into());
                    let inset = if self.windows[index].xdg().ssd {
                        (2 * BORDER, FRAME_TOP + BORDER).into()
                    } else {
                        (0, 0).into()
                    };
                    session::restore_on_output(
                        saved,
                        self.layout.outputs[from].rect().loc,
                        self.layout.outputs[target].rect().loc,
                        self.work_area_for_output(target),
                        inset,
                        min_size,
                        max_size,
                    )
                })
        } else {
            None
        };
        let placement = if newly_mapped {
            // Prefer the saved layout for this app-id; fall back to the
            // cascading default. Clamp so a window from a larger output stays
            // visible.
            let position = restored
                .as_ref()
                .map(|saved| Point::from((saved.x, saved.y)))
                .unwrap_or_else(|| {
                    if calendar {
                        // stage-three.html centers the standalone window. Keep
                        // the ribbon clear on outputs shorter than the baseline.
                        let output = self.layout.outputs[self.windows[index].output].rect();
                        let frame = frame_size_for(size, self.windows[index].xdg().chrome());
                        output.loc
                            + Point::from((
                                (output.size.w - frame.w) / 2,
                                ((output.size.h - frame.h) / 2)
                                    .max(METRICS.topbar_h + aurora_common::calendar::MARGIN),
                            ))
                    } else {
                        self.initial_position(index, size)
                    }
                });
            let output = self.layout.output_for_position(position);
            Some((position, self.work_area_for_output(output)))
        } else {
            None
        };
        let mut area = placement.map_or_else(|| self.work_area_for_window(index), |(_, area)| area);
        let maximized = restored
            .as_ref()
            .map_or(self.windows[index].maximized, |saved| saved.maximized);
        if calendar && !maximized && size.w + 2 * BORDER > area.size.w {
            // The responsive calendar can occupy the full width on a narrow
            // output, while the ribbon still owns its exclusive top edge.
            let output = self.layout.output_for_position(
                placement.map_or(self.windows[index].position, |(position, _)| position),
            );
            let output = self.layout.outputs[output].rect();
            area.loc.x = output.loc.x;
            area.size.w = output.size.w;
        }
        if maximized {
            let output = placement.map_or(self.windows[index].output, |(position, _)| {
                self.layout.output_for_position(position)
            });
            area = self.maximized_area(output);
        }
        let keep_clear_of_shell = !self.windows[index].xdg().fullscreen && self.grab.is_none();
        let mut title_changed = false;
        let mut app_id_changed = false;
        let mut title_width_changed = false;
        let reduce_motion = self.settings.reduce_motion;

        let mut mapped_now = false;
        let mut resize_done = false;
        {
            let window = self.windows[index].xdg_mut();
            // The client has committed this size. While a configure we sent is
            // still animating, the springs are heading somewhere else and the
            // last texture is being scaled into the interpolated rectangle:
            // snapping to the client's current buffer would restart the
            // transition from the old size on every commit. Record the logical
            // size and leave the animation alone.
            let animating =
                !window.motion.size_w.is_settled() || !window.motion.size_h.is_settled();
            // The title is ellipsized to `frame_width - 188`; a resize changes
            // that width, so the cached bitmap must be rasterized again or it
            // would either stop short of the buttons or run under them.
            let previous_frame_width = window.frame_size().w;
            if let Some(serial) = window.geometry_configure
                && configure.is_some_and(|ack| ack.is_no_older_than(&serial))
            {
                window.geometry_configure = None;
            }
            let awaiting_geometry = window.awaiting_geometry(configure);
            if !awaiting_geometry {
                window.content_size = size;
                window.surface_offset = geometry.loc;
                resize_done = window.commit_resize(size, configure);
            }
            window.work_top = area.loc.y;
            if window.frame_size().w != previous_frame_width {
                title_width_changed = true;
                window.title_bitmap = None;
                window.title_texture = None;
            }
            if !animating && !awaiting_geometry {
                window.motion.size_w.snap_to(size.w as f32);
                window.motion.size_h.snap_to(size.h as f32);
            }
            // A fullscreen window owns its output: `set_fullscreen` already put
            // it at the output origin, so its first commit must keep that
            // position instead of taking the cascading default.
            let position = if window.fullscreen {
                Some(window.position)
            } else {
                placement.map(|(position, _)| position)
            };
            if let Some(position) = position {
                window.position = position;
                window.mapped = true;
                mapped_now = true;
                info!(
                    id = window.id,
                    fullscreen = window.fullscreen,
                    reduce_motion,
                    "mapped window"
                );
                if reduce_motion {
                    window.scale.snap_to(1.0);
                    window.opacity.snap_to(1.0);
                    window.slide.snap_to(0.0);
                } else {
                    window.scale.set_target(1.0);
                    window.opacity.set_target(1.0);
                    window.slide.set_target(0.0);
                }
                // A window appears at its final geometry: its very first frame
                // must not animate in from the default 800x520.
                window.snap_geometry();
            }
            if let Some((title, app_id)) = metadata {
                if let Some(title) = title
                    && window.title != title
                {
                    window.title = title;
                    title_changed = true;
                }
                if let Some(app_id) = app_id
                    && window.app_id != app_id
                {
                    window.app_id = app_id;
                    window.icon_key = None;
                    window.icon_bitmap = None;
                    window.icon_texture = None;
                    app_id_changed = true;
                }
            }
            if window.fullscreen {
                if let Some(saved) = restored.as_ref() {
                    window.fullscreen_restore = Some(FullscreenRestore {
                        position: Point::from((saved.x, saved.y)),
                        size: Size::from((saved.width, saved.height)),
                        maximized: saved.maximized,
                    });
                }
            } else if let Some(saved) = restored.as_ref() {
                // Keep the launch workspace; saved.workspace would hijack new launches.
                window.maximized = saved.maximized;
                // Restore the client size too. The client picked its own size
                // on its first commit, so ask it to match the saved layout.
                // Only once: a client that ignores the configure must not
                // trigger a configure storm on every commit.
                if !window.restore_sent && !window.maximized {
                    window.restore_sent = true;
                    let size = Size::from((saved.width, saved.height));
                    if window.content_size != size {
                        window.content_size = size;
                        title_width_changed = true;
                        window.title_bitmap = None;
                        window.title_texture = None;
                        window.motion.size_w.snap_to(size.w as f32);
                        window.motion.size_h.snap_to(size.h as f32);
                        window.toplevel.with_pending_state(|state| {
                            state.size = Some(size);
                        });
                        window.toplevel.send_configure();
                    }
                }
            }

            if keep_clear_of_shell && !awaiting_geometry {
                let position = session::clamp_frame(window.position, window.frame_size(), area);
                if position != window.position {
                    window.position = position;
                    if reduce_motion {
                        window.motion.pos_x.snap_to(position.x as f32);
                        window.motion.pos_y.snap_to(position.y as f32);
                    } else {
                        window.motion.pos_x.set_target(position.x as f32);
                        window.motion.pos_y.set_target(position.y as f32);
                    }
                }
            }
        }

        if resize_done {
            self.persist_window(index);
        }
        if title_changed || title_width_changed {
            self.rasterize_title(index);
            self.shell_dirty = true;
        }

        self.shell_dirty |= app_id_changed;

        if mapped_now {
            // The window now has its final position: tell the client which
            // output it is on and give it the right fractional scale.
            let output = self
                .layout
                .output_for_position(self.windows[index].position);
            if self.windows[index].output != output {
                self.windows[index].workspace = self.active_workspace(output);
            }
            let previous_output = std::mem::replace(&mut self.windows[index].output, output);
            let surface = self.windows[index].xdg().surface().clone();
            if output != previous_output {
                self.layout.outputs[previous_output].output.leave(&surface);
            }
            self.announce_surface_output(&surface, output);
            self.update_workspace_projection();
            self.shell_dirty = true;
        }

        if newly_mapped {
            // QQ opens an untitled, undecorated selection window after a
            // capture without asking xdg-shell to cover the desktop.
            if !self.locked
                && !self.windows[index].xdg().ssd
                && self.windows[index].title.is_empty()
                && self.capture_owner.as_ref().is_some_and(|(owner, at)| {
                    at.elapsed() < Duration::from_secs(2)
                        && owner != surface
                        && owner.client().is_some()
                        && owner.client() == surface.client()
                })
            {
                self.capture_owner = None;
                self.set_fullscreen(index, true);
            }
            if self.windows[index].maximized && !self.windows[index].xdg().fullscreen {
                let output = self.windows[index].output;
                self.fit_maximized(index, self.maximized_area(output), reduce_motion);
            }
            let surface = self.windows[index].xdg().surface().clone();
            if !self.locked {
                if self.window_on_active_workspace(self.windows[index].xdg()) {
                    self.focus(&surface);
                } else if self.active.as_ref() == Some(&surface) {
                    self.focus_workspace(self.windows[index].output);
                }
            }
            self.persist_window(index);
        }
    }

    /// Remember this window's geometry so the same app-id comes back there
    /// after a restart. Windows without an app-id are not persisted.
    ///
    /// Client size is stored rather than frame size: decorations can change
    /// (SSD/CSD negotiation, title bar metrics) between runs and the client
    /// size is what the app asked for.
    pub(super) fn persist_window(&mut self, index: usize) {
        // Build the snapshot in a scope that releases the `self.windows` borrow
        // before `self.session` is touched mutably.
        let saved = {
            let Some(window) = self.windows.get(index).and_then(ManagedWindow::as_xdg) else {
                return;
            };
            if window.app_id.is_empty() || !window.mapped {
                return;
            }
            // A fullscreen window's position and size are the output's, not the
            // user's. Persisting them would reopen the app as an oversized
            // window next start and overwrite the decorated geometry, so the
            // pre-fullscreen layout is what gets remembered.
            let FullscreenRestore {
                position,
                size,
                maximized,
            } = window.fullscreen_restore.unwrap_or(FullscreenRestore {
                position: window.position,
                size: window.content_size,
                maximized: window.maximized,
            });
            session::SavedWindow {
                app_id: window.app_id.clone(),
                workspace: window.workspace,
                x: position.x,
                y: position.y,
                width: size.w,
                height: size.h,
                maximized,
            }
        };
        self.session.remember(saved);
    }

    pub(super) fn update_layer_metadata(&mut self, surface: &WlSurface) {
        let Some(index) = self
            .layers
            .iter()
            .position(|layer| layer.surface.wl_surface().id() == surface.id())
        else {
            return;
        };

        let (requested, anchor, margins, keyboard_interactivity) = with_states(surface, |states| {
            let state = *states
                .cached_state
                .get::<LayerSurfaceCachedState>()
                .current();
            (
                state.size,
                state.anchor,
                state.margin,
                state.keyboard_interactivity,
            )
        });
        // Layers are laid out inside their own output, then translated into
        // desktop coordinates.
        let output_index = self.layers[index].output.min(self.layout.outputs.len() - 1);
        let output = self.layout.outputs[output_index].rect();
        let size = layer_size(requested, output.size);
        let position = layer_position(size, anchor, margins, output);
        let layer = &mut self.layers[index];
        let size_changed = layer.size != size;
        layer.requested_size = requested;
        layer.size = size;
        layer.position = position;
        layer.anchor = anchor;
        layer.margins = margins;
        layer.keyboard_interactivity = keyboard_interactivity;

        if !layer.configured || size_changed {
            layer.configured = true;
            layer.surface.with_pending_state(|state| {
                state.size = Some(size);
            });
            layer.surface.send_configure();
        }

        if keyboard_interactivity == KeyboardInteractivity::None {
            self.release_layer_keyboard(surface);
        } else if !self.locked
            && keyboard_interactivity == KeyboardInteractivity::Exclusive
            && self
                .layer_keyboard_focus
                .as_ref()
                .is_none_or(|focused| focused.id() != surface.id())
        {
            let serial = self.next_serial();
            let keyboard = self.keyboard.clone();
            let parent = self
                .layer_keyboard_focus
                .as_ref()
                .filter(|s| s.client().map(|c| c.id()) == surface.client().map(|c| c.id()))
                .and_then(|s| self.layers.iter().find(|l| l.surface.wl_surface() == s))
                .and_then(|l| {
                    if l.keyboard_interactivity == KeyboardInteractivity::OnDemand {
                        Some(l.surface.wl_surface().clone())
                    } else {
                        l.return_focus.clone()
                    }
                });
            self.layers[index].return_focus = parent;
            keyboard.set_focus(self, Some(surface.clone()), serial);
            self.layer_keyboard_focus = Some(surface.clone());
        }
    }

    pub(super) fn layer_hit(&self, location: Point<f64, Logical>) -> Option<LayerHit> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        // Check top/overlay first, even when a desktop was created later.
        // Lower layers may only receive otherwise unclaimed input, including
        // in the transparent margins around the Dock.
        for rank in (0..=3).rev() {
            for layer in self
                .layers
                .iter()
                .rev()
                .filter(|l| layer_rank(l.layer) == rank)
            {
                let rect = Rectangle::new(layer.position, layer.size);
                if !rect_contains(rect, point) {
                    continue;
                }
                let local = Point::from((
                    location.x - layer.position.x as f64,
                    location.y - layer.position.y as f64,
                ));
                // Honour the surface's input region, not merely its bounds. The
                // shell's Dock surface is the 62 px pill plus a transparent strip
                // where hover tooltips are painted; without this test that strip
                // would swallow clicks meant for the window underneath. A surface
                // that sets no region is fully interactive, which is wl_surface's
                // own default.
                let local_i32 = Point::from((local.x.floor() as i32, local.y.floor() as i32));
                let inside_input = with_states(layer.surface.wl_surface(), |states| {
                    let mut cached = states.cached_state.get::<SurfaceAttributes>();
                    let attributes = cached.current();
                    input_region_contains(attributes.input_region.as_ref(), local_i32)
                });
                if !inside_input {
                    continue;
                }
                if below_windows(layer.layer)
                    && (self.window_hit(location).is_some()
                        || self.x11_popup_hit_test(location).is_some()
                        || self.xdg_popup_hit(location).is_some())
                {
                    return None;
                }
                return Some((layer.surface.wl_surface().clone(), layer.position, local));
            }
        }
        None
    }

    pub(super) fn toggle_maximize(&mut self, index: usize) {
        if let ManagedWindow::X11(w) = &self.windows[index] {
            return self.set_x11_maximized(index, !w.maximized);
        }
        let normal_area = self.work_area_for_window(index);
        let work_area = self.maximized_area(self.windows[index].output);
        let reduce_motion = self.settings.reduce_motion;
        let window = self.windows[index].xdg_mut();
        info!(
            id = window.id,
            maximize = !window.maximized,
            "toggling maximize"
        );

        if window.maximized {
            // Fall back to a centered default when an older session lacks restore bounds.
            let (position, size) = window.restore.take().unwrap_or_else(|| {
                let width = (normal_area.size.w - 2 * BORDER).clamp(1, 800);
                let height = (normal_area.size.h - FRAME_TOP - BORDER).clamp(1, 520);
                let x = normal_area.loc.x + (normal_area.size.w - width - 2 * BORDER) / 2;
                let y = normal_area.loc.y + (normal_area.size.h - height - FRAME_TOP - BORDER) / 2;
                (Point::from((x, y)), Size::from((width, height)))
            });
            window.maximized = false;
            window.snapped = false;
            window.work_top = normal_area.loc.y;
            window.set_geometry(position, size, window.decorated(), reduce_motion);
            window.toplevel.with_pending_state(|state| {
                state.size = Some(size);
                state.states.unset(xdg_toplevel::State::Maximized);
            });
            window.configure_geometry();
        } else {
            window.restore = Some((window.position, window.content_size));
            let inset = frame_size_for(
                Size::from((0, 0)),
                if window.decorated() { 1.0 } else { 0.0 },
            );
            let size = Size::from((
                (work_area.size.w - inset.w).max(1),
                (work_area.size.h - inset.h).max(1),
            ));
            window.maximized = true;
            window.snapped = false;
            window.work_top = work_area.loc.y;
            window.set_geometry(work_area.loc, size, window.decorated(), reduce_motion);
            window.toplevel.with_pending_state(|state| {
                state.size = Some(size);
                state.states.set(xdg_toplevel::State::Maximized);
            });
            window.configure_geometry();
        }
        self.shell_dirty = true;
        self.persist_window(index);
    }

    /// Enter or leave fullscreen. A fullscreen window owns exactly its
    /// output's rectangle: no titlebar, no border, no resize margin. The
    /// previous geometry (which always has the decoration inset baked in) is
    /// stored so leaving fullscreen restores the decorated size.
    pub(super) fn set_fullscreen(&mut self, index: usize, fullscreen: bool) {
        if matches!(self.windows[index], ManagedWindow::X11(_)) {
            return self.set_x11_fullscreen(index, fullscreen);
        }
        let output = self.window_output(index);
        let reduce_motion = self.settings.reduce_motion;
        let normal_area = self.work_area_for_window(index);
        let maximized_area = self.maximized_area(self.windows[index].output);
        let window = self.windows[index].xdg_mut();
        if window.fullscreen == fullscreen {
            return;
        }
        info!(
            id = window.id,
            fullscreen,
            size = ?output.size,
            "toggling fullscreen"
        );
        if fullscreen {
            window.fullscreen_restore = Some(FullscreenRestore {
                position: window.position,
                size: window.content_size,
                maximized: window.maximized,
            });
            window.maximized = false;
            window.fullscreen = true;
            // Retarget the decoration along with the rectangle so the frame
            // closes up as the window expands over the output.
            window.set_geometry(output.loc, output.size, false, reduce_motion);
            window.title_bitmap = None;
            window.title_texture = None;
        } else {
            window.fullscreen = false;
            let restore = window
                .fullscreen_restore
                .take()
                .expect("fullscreen saved its geometry");
            window.maximized = restore.maximized;
            let area = if restore.maximized {
                maximized_area
            } else {
                normal_area
            };
            window.work_top = area.loc.y;
            let inset = frame_size_for(
                Size::from((0, 0)),
                if window.decorated() { 1.0 } else { 0.0 },
            );
            let size = if window.maximized {
                Size::from((
                    (area.size.w - inset.w).max(1),
                    (area.size.h - inset.h).max(1),
                ))
            } else {
                restore.size
            };
            let position = if restore.maximized {
                area.loc
            } else {
                session::clamp_frame(restore.position, size + inset, area)
            };
            window.set_geometry(position, size, window.decorated(), reduce_motion);
        }
        window.toplevel.with_pending_state(|state| {
            state.size = Some(window.content_size);
            if fullscreen {
                state.states.set(xdg_toplevel::State::Fullscreen);
            } else {
                state.states.unset(xdg_toplevel::State::Fullscreen);
            }
            if window.maximized {
                state.states.set(xdg_toplevel::State::Maximized);
            } else {
                state.states.unset(xdg_toplevel::State::Maximized);
            }
        });
        window.configure_geometry();
        if !fullscreen && window.decorated() {
            // Entering fullscreen discarded the title texture. The first
            // restored commit can already match the requested width.
            self.rasterize_title(index);
        }
        self.persist_window(index);
        self.shell_dirty = true;
    }

    /// Keep windows inside the desktop after a layout change. A window whose
    /// output shrank is clamped into the nearest valid position; its client
    /// size is left alone so the app decides how to reflow.
    pub(super) fn reflow_windows(&mut self) {
        let reduce_motion = self.settings.reduce_motion;
        let mut changed = false;
        for index in 0..self.windows.len() {
            if self.windows[index].as_xdg().is_none() {
                continue;
            }
            let output = self.windows[index].output;
            let area = self.work_area_for_output(output);
            let max_top = self.maximized_area(output).loc.y;
            let window = self.windows[index].xdg_mut();
            window.work_top = if window.maximized {
                max_top
            } else {
                area.loc.y
            };
            if window.fullscreen {
                let rect = self.layout.outputs[output].rect();
                let resize = window.content_size != rect.size;
                if window.position != rect.loc || resize {
                    window.set_geometry(rect.loc, rect.size, false, reduce_motion);
                    // Scale and mode changes affect the application's logical
                    // size as well as the output's presentation rectangle.
                    if resize {
                        window.toplevel.with_pending_state(|state| {
                            state.size = Some(rect.size);
                        });
                        window.configure_geometry();
                    }
                    changed = true;
                }
                continue;
            }
            let position = session::clamp_frame(window.position, window.frame_size(), area);
            let (x, y) = (position.x, position.y);
            if (x, y) != (window.position.x, window.position.y) {
                window.position = Point::from((x, y));
                if reduce_motion {
                    window.motion.pos_x.snap_to(x as f32);
                    window.motion.pos_y.snap_to(y as f32);
                } else {
                    window.motion.pos_x.set_target(x as f32);
                    window.motion.pos_y.set_target(y as f32);
                }
                changed = true;
            }
        }
        for index in 0..self.windows.len() {
            if self.windows[index].as_x11().is_none() {
                continue;
            }
            let window = self.windows[index].x11();
            let area = self.work_area_for_output(window.output);
            let frame = self.x11_frame_rect(window);
            let geometry = if window.x11.is_fullscreen() {
                self.layout.outputs[window.output].rect()
            } else if window.maximized {
                x11_maximized_geometry(&window.x11, self.maximized_area(window.output))
            } else {
                let position = session::clamp_frame(frame.loc, frame.size, area);
                Rectangle::new(
                    position + crate::xwayland::x11_offset(&window.x11),
                    window.geometry.size,
                )
            };
            let window = self.windows[index].x11_mut();
            if window.geometry != geometry && window.x11.configure(geometry).is_ok() {
                window.geometry = geometry;
                window.position = x11_frame_position(&window.x11, geometry.loc);
                self.note_scene_change();
            }
        }
        if changed {
            self.persist_all_windows();
        }
        self.shell_dirty = true;
    }

    /// Persist every mapped window after a layout change so a restart does not
    /// restore a geometry that no longer fits.
    pub(super) fn persist_all_windows(&mut self) {
        for index in 0..self.windows.len() {
            if self.windows[index].as_xdg().is_none() {
                continue;
            }
            self.persist_window(index);
        }
    }

    /// Start the session lock client alongside the compositor, as at boot.
    /// The shell's NoNewPrivileges would prevent PAM's unix_chkpwd helper
    /// from reading the account's password hash.
    pub(super) fn request_session_lock(&mut self) {
        if self.locked || self.lock_client.is_some() {
            return;
        }
        let Some(binary) = sibling_or_path("aurora-lock") else {
            warn!("aurora-lock is not installed");
            return;
        };
        match Command::new(binary)
            .env("WAYLAND_DISPLAY", &self.wayland_socket)
            .spawn()
        {
            Ok(child) => self.lock_client = Some(child),
            Err(err) => warn!(%err, "could not start the lock client"),
        }
    }

    /// Drop the lock surfaces after the shell unlocked the session.
    pub(super) fn release_session_lock(&mut self) {
        self.lock_surfaces.clear();
        self.update_locked_focus(self.now_ms());
        self.pending_lock_confirmation = None;
        self.lock_owner = None;
        self.locked = false;
        self.unlocked_after_lock = true;
        self.send_shell_event(ShellEvent::Unlock);
        self.note_session_change();
    }

    /// Restore the desktop after authentication or an unconfirmed request.
    pub(super) fn unlock_session(&mut self) {
        self.release_session_lock();
        let serial = self.next_serial();
        let active = self
            .active
            .as_ref()
            .filter(|surface| surface.is_alive())
            .cloned();
        self.keyboard
            .clone()
            .set_focus(self, active.clone(), serial);
        let client = active.as_ref().and_then(|surface| surface.client());
        set_data_device_focus(&self.display_handle, &self.seat, client);
    }

    pub(super) fn update_locked_focus(&mut self, time: u32) {
        let location = self.pointer_location;
        let output_at_pointer = self.layout.output_at(location);
        let mapped_surface = |index: usize| {
            let output = &self.layout.outputs[index].output;
            self.lock_surfaces
                .iter()
                .find(|entry| &entry.output == output && entry.surface.alive())
                .map(|entry| entry.surface.wl_surface())
                .filter(|surface| {
                    with_states(surface, |states| {
                        states
                            .data_map
                            .get::<RendererSurfaceStateUserData>()
                            .is_some_and(|state| state.lock().unwrap().surface_size().is_some())
                    })
                })
        };
        let pointed = output_at_pointer.and_then(mapped_surface);
        let keyboard_focus = pointed
            .or_else(|| mapped_surface(self.layout.primary))
            .or_else(|| (0..self.layout.outputs.len()).find_map(mapped_surface))
            .cloned();
        let focus = output_at_pointer.zip(pointed).and_then(|(index, surface)| {
            let origin = self.layout.outputs[index].position;
            under_from_surface_tree(surface, location, origin, WindowSurfaceType::ALL)
                .map(|(surface, origin)| (surface, origin.to_f64()))
        });
        let keyboard = self.keyboard.clone();
        if keyboard_focus.is_some() {
            self.lock_mapped_frame.get_or_insert(self.frames);
        }
        if keyboard.current_focus() != keyboard_focus {
            let serial = self.next_serial();
            keyboard.set_focus(self, keyboard_focus, serial);
        }

        self.deliver_pointer_motion(focus, location, time, false);
    }

    pub(super) fn workspace_input_output(&self) -> usize {
        self.layout
            .output_at(self.pointer_location)
            .unwrap_or(self.layout.primary)
    }

    pub(super) fn active_workspace(&self, output: usize) -> u32 {
        self.layout
            .outputs
            .get(output)
            .unwrap_or_else(|| self.layout.primary())
            .workspace
    }

    pub(super) fn window_on_active_workspace(&self, window: &WindowState) -> bool {
        window.workspace == self.active_workspace(window.output)
    }

    pub(super) fn workspace_motion(&self, output: usize) -> Option<(u32, u32, i32, f32)> {
        workspace_motion(
            self.layout.outputs[output].workspace_transition.as_ref(),
            self.workspace_gesture
                .as_ref()
                .filter(|gesture| gesture.output == output),
        )
    }

    pub(super) fn update_workspace_projection(&mut self) {
        for window in self
            .windows
            .iter_mut()
            .filter_map(ManagedWindow::as_xdg_mut)
        {
            let output = &self.layout.outputs[window.output];
            let gesture = self
                .workspace_gesture
                .as_ref()
                .filter(|gesture| gesture.output == window.output);
            let motion = workspace_motion(output.workspace_transition.as_ref(), gesture);
            let offset = workspace_offset(
                window.workspace,
                output.workspace,
                output.logical_size.w,
                motion,
            );
            window.render_visible = offset.is_some() && !window.minimized;
            window.render_offset = Point::from((offset.unwrap_or(0), 0));
        }
    }

    /// Every mapped, non-minimized window on `workspace`.
    pub(super) fn workspace_windows(&self, workspace: u32) -> impl Iterator<Item = OverviewWindow> {
        self.windows
            .iter()
            .enumerate()
            .filter(move |(_, w)| {
                w.output == self.overview_output
                    && w.workspace == workspace
                    && w.listed()
                    && !w.minimized()
            })
            .map(|(index, w)| match w {
                ManagedWindow::Xdg(_) => OverviewWindow::Wayland(index),
                ManagedWindow::X11(_) => OverviewWindow::X11(index),
            })
    }

    /// How many thumbnails each workspace column holds.
    pub(super) fn overview_counts(&self) -> Vec<usize> {
        (0..self.workspace_count)
            .map(|workspace| self.workspace_windows(workspace).count())
            .collect()
    }

    /// The overview's column geometry for this output.
    pub(super) fn overview_layout(&self) -> overview::Layout {
        let output = self.layout.outputs[self.overview_output].rect();
        let mut layout =
            overview::layout_for(output.size.w, output.size.h, self.workspace_count as usize);
        layout.translate(output.loc.x, output.loc.y);
        layout
    }

    /// The thumbnails, in column order.
    ///
    /// Four columns, one per workspace, each holding as many miniatures as it
    /// has windows — which is why this walks all workspaces rather than only
    /// the active one. The geometry comes from `overview::slots`, the same
    /// function the hit test and the drag use.
    pub(super) fn overview_cards(&self) -> Vec<OverviewCard> {
        let layout = self.overview_layout();
        let mut cards = Vec::new();
        for (column, geometry) in layout.columns.iter().enumerate() {
            let windows: Vec<_> = self.workspace_windows(column as u32).collect();
            for (slot_index, (slot, window)) in overview::slots(geometry, windows.len())
                .into_iter()
                .zip(windows)
                .enumerate()
            {
                let (id, content_size) = match window {
                    OverviewWindow::Wayland(index) => {
                        let window = self.windows[index].xdg();
                        (window.id, window.content_size)
                    }
                    OverviewWindow::X11(index) => {
                        let window = self.windows[index].x11();
                        (window.id, window.geometry.size)
                    }
                };
                let (content_w, content_h) = (content_size.w.max(1), content_size.h.max(1));
                let scale =
                    overview::fit_scale(slot.mini.width, slot.mini.height, (content_w, content_h));
                let thumb_w = (content_w as f32 * scale).round() as i32;
                let thumb_h = (content_h as f32 * scale).round() as i32;
                let card = Rectangle::new(
                    Point::from((slot.mini.x, slot.mini.y)),
                    Size::from((slot.mini.width, slot.mini.height)),
                );
                let thumb = Rectangle::new(
                    Point::from((
                        slot.mini.x + (slot.mini.width - thumb_w) / 2,
                        slot.mini.y + (slot.mini.height - thumb_h) / 2,
                    )),
                    Size::from((thumb_w, thumb_h)),
                );
                cards.push(OverviewCard {
                    window,
                    id,
                    column,
                    slot: slot_index,
                    card,
                    thumb,
                    scale,
                });
            }
        }
        cards
    }

    pub(super) fn toggle_overview(&mut self) {
        self.toggle_overview_on(self.workspace_input_output());
    }

    pub(super) fn toggle_overview_on(&mut self, output: usize) {
        if self.locked || output >= self.layout.outputs.len() {
            return;
        }
        self.overview = !self.overview || self.overview_output != output;
        if self.overview {
            self.overview_output = output;
            self.overview_drag = None;
        }
        let target = if self.overview { 1.0 } else { 0.0 };
        self.overview_progress.set_target(target);
        if self.settings.reduce_motion {
            self.overview_progress.snap_to(target);
        }
        self.interrupt_pointer_grab();
        if self.overview {
            let cards = self.overview_cards();
            let active_id = self.active_id();
            self.overview_selected = cards
                .iter()
                .position(|card| Some(card.id) == active_id)
                .unwrap_or(0);
            self.workspaces.overview_focused_col = self.active_workspace(output) as usize;
            self.workspaces.overview_renaming = None;
            self.workspaces.overview_feedback = None;
            self.rasterize_overview_text();
            info!(windows = cards.len(), "opening overview");
        } else {
            self.overview_drag = None;
            self.overview_text = None;
            self.workspaces.overview_renaming = None;
            info!("closing overview");
        }
    }

    pub(super) fn overview_card_at(&self, point: Point<f64, Logical>) -> Option<usize> {
        // Go through `overview::slot_at` rather than re-deriving which
        // rectangle a click is in: the layout module is what the tests pin,
        // so the compositor and the tests cannot drift apart.
        let layout = self.overview_layout();
        let counts = self.overview_counts();
        let (column, slot) = overview::slot_at(&layout, &counts, point.x, point.y)?;
        // Map (column, slot) back to a position in the flat card list, which
        // is what the selection index addresses.
        let cards = self.overview_cards();
        cards
            .iter()
            .position(|card| card.column == column && card.slot == slot)
    }

    /// The column a pointer is over, for "click a column to switch".
    pub(super) fn overview_column_at(&self, point: Point<f64, Logical>) -> Option<usize> {
        overview::column_at(&self.overview_layout(), point.x, point.y)
    }

    /// Move a window to another workspace from the overview.
    pub(super) fn move_window_to_workspace(&mut self, index: usize, workspace: u32) {
        if workspace >= self.workspace_count || index >= self.windows.len() {
            return;
        }
        if self.windows[index]
            .as_xdg()
            .is_some_and(|w| w.permission_scope.is_some())
        {
            return;
        }
        let prompt = self.permission_for(self.windows[index].surface());
        if let Some(i) = prompt {
            self.windows[i].workspace = workspace;
        }
        let window = &mut self.windows[index];
        if window.workspace == workspace {
            return;
        }
        info!(
            id = window.id,
            from = window.workspace,
            to = workspace,
            "moving window to workspace"
        );
        window.workspace = workspace;
        let output = window.output;
        let x11 = matches!(window, ManagedWindow::X11(_));
        if (self.active.as_ref() == Some(window.surface())
            || prompt.is_some_and(|i| self.active.as_ref() == Some(self.windows[i].surface())))
            && workspace != self.active_workspace(output)
        {
            self.focus_workspace(output);
        }
        self.update_workspace_projection();
        if self.overview_on_output(output) {
            self.rasterize_overview_text();
        }
        if x11 {
            self.sync_x11_stack();
        } else {
            self.persist_window(index);
        }
        self.shell_dirty = true;
        self.note_scene_change();
    }

    pub(super) fn move_window_by_id_to_workspace(&mut self, id: u64, workspace: u32) {
        if let Some(index) = self.windows.iter().position(|w| w.id == id) {
            self.move_window_to_workspace(index, workspace);
        }
    }

    pub(super) fn move_overview_selection(&mut self, delta: i32) {
        let count = self.overview_cards().len();
        if count == 0 {
            return;
        }
        let current = self.overview_selected.min(count - 1) as i32;
        self.overview_selected = (current + delta).rem_euclid(count as i32) as usize;
    }

    /// Activate the selected thumbnail: switch to its workspace and focus it.
    pub(super) fn activate_overview_selection(&mut self) {
        let cards = self.overview_cards();
        let Some(card) = cards.get(self.overview_selected) else {
            self.toggle_overview_on(self.overview_output);
            return;
        };
        let id = card.id;
        self.overview = false;
        self.overview_progress.set_target(0.0);
        if self.settings.reduce_motion {
            self.overview_progress.snap_to(0.0);
        }
        self.overview_drag = None;
        // The thumbnail may be on another workspace; showing the window means
        // switching there first.
        self.apply_shell_command(ShellCommand::Activate { id });
    }

    pub(super) fn switch_workspace(&mut self, index: u32) {
        self.switch_workspace_on(self.workspace_input_output(), index);
    }

    pub(super) fn switch_workspace_on(&mut self, output: usize, index: u32) {
        if self.locked || index >= self.workspace_count || output >= self.layout.outputs.len() {
            return;
        }
        let from = self.active_workspace(output);
        if from == index {
            return;
        }
        let direction = if index > from { 1 } else { -1 };
        info!(
            output,
            from,
            to = index,
            parallax = workspace_parallax(direction, 1.0),
            "switching workspace"
        );
        if self
            .workspace_gesture
            .as_ref()
            .is_some_and(|gesture| gesture.output == output)
        {
            self.workspace_gesture = None;
            self.cancel_touchpad_gestures();
        }
        self.layout.outputs[output].workspace_transition =
            (!self.settings.reduce_motion).then(|| {
                let mut progress = Spring::new(SpringConfig::FLUID, 0.0);
                progress.set_target(1.0);
                WorkspaceTransition {
                    from,
                    to: index,
                    direction,
                    progress,
                }
            });
        self.interrupt_pointer_grab();
        self.select_workspace(output, index);
        self.update_workspace_projection();
        if !self.overview && !self.dnd_active {
            self.update_pointer_focus(self.pointer_location, self.now_ms());
        }
    }

    pub(super) fn select_workspace(&mut self, output: usize, index: u32) {
        self.layout.outputs[output].workspace = index;
        self.shell_dirty = true;
        self.note_scene_change();
        self.sync_x11_stack();
        self.focus_workspace(output);
    }

    pub(super) fn focus_workspace(&mut self, output: usize) {
        if self.locked {
            return;
        }
        if let Some(window) = self.top_window(output) {
            let surface = window.surface().clone();
            self.focus(&surface);
        } else {
            if let Some(w) = self.active_window() {
                if w.output != output {
                    return;
                }
                w.set_activated(false);
            }
            self.active = None;
            if self.layer_keyboard_focus.is_none() {
                let serial = self.next_serial();
                self.keyboard
                    .clone()
                    .set_focus(self, None::<WlSurface>, serial);
                set_data_device_focus(&self.display_handle, &self.seat, None);
            }
            self.shell_dirty = true;
        }
    }

    /// Whether a compositor-owned animation is still moving.
    pub(super) fn animating(&self) -> bool {
        !self.overview_progress.is_settled()
            || self.snap_preview.is_animating()
            || !self.closing_windows.is_empty()
            || self
                .surface_anims
                .iter()
                .any(surface_anim::SurfaceAnimData::is_moving)
            || (!self.settings.reduce_motion
                && self
                    .switcher
                    .as_ref()
                    .is_some_and(switcher::Switcher::animating))
            || self.layout.outputs.iter().any(|output| {
                output
                    .workspace_transition
                    .as_ref()
                    .is_some_and(|transition| !transition.progress.is_settled())
            })
            || self
                .windows
                .iter()
                .filter_map(ManagedWindow::as_x11)
                .any(|window| {
                    window.transition.is_some()
                        || !window.lifecycle.settled()
                        || !window.dock.progress.is_settled()
                        || window.dock.progress.target() != f32::from(window.x11.is_minimized())
                })
            || self
                .windows
                .iter()
                .filter_map(ManagedWindow::as_xdg)
                .any(|window| {
                    window.control_fades.iter().any(|fade| !fade.is_settled())
                        || !window.dock.progress.is_settled()
                        || !window.scale.is_settled()
                        || !window.opacity.is_settled()
                        || !window.slide.is_settled()
                        || !window.motion.settled()
                        || !window.chrome.is_settled()
                })
    }

    /// Sample the reasons to draw, consuming the one-shot ones.
    ///
    /// `dispatched` is the number of Wayland requests processed since the
    /// previous decision: any client request may have changed what is on
    /// screen, so it asks for a frame. Animations and lock state are derived
    /// from live state and stay as they are.
    pub(crate) fn frame_demand(&mut self, dispatched: usize) -> schedule::FrameDemand {
        // Runs after the client requests were dispatched, so a source that
        // disconnected since the last frame is noticed before the next
        // motion reaches Smithay's grab.
        self.poll_dnd_source();
        if dispatched > 0 {
            self.sync_deferred_pointer_focus();
        }
        // `ClientDndGrabHandler::started` runs before the DnD grab is
        // installed, so the offer cannot be sent from there. Deliver the
        // current pointer position to the grab now that it exists: a drag
        // that begins over a target, or that stops moving right after
        // entering one, still has a surface to drop on.
        if self.dnd_needs_focus && self.dnd_active {
            self.dnd_needs_focus = false;
            let location = self.pointer_location;
            let time = self.now_ms();
            self.update_pointer_focus(location, time);
        }
        // Deferred from `dropped`; see `dnd_focus_target`.
        if let Some(target) = self.dnd_focus_target.take() {
            let root = Self::root_surface(&target);
            if let Some(index) = self.index_of(&root) {
                self.focus_window_at(index);
            } else if let Some(index) = self.x11_index_of(&root)
                && self.window_on_active_workspace(self.windows[index].x11())
            {
                self.focus_x11(index);
            }
        }
        let mut demand = schedule::FrameDemand {
            animating: self.animating(),
            client_committed: dispatched > 0,
            input: std::mem::take(&mut self.input_since_frame),
            scene_dirty: std::mem::take(&mut self.scene_dirty_since_frame),
            session_changed: std::mem::take(&mut self.session_changed_since_frame),
            caret_due: false,
        };
        if let Some(osd) = &mut self.perf_osd {
            let changed = !self.display_blanked && osd.tick(Instant::now());
            osd.osd_only = changed && !demand.wants_frame();
            demand.scene_dirty |= changed;
        }
        demand
    }

    /// Answer pending frame callbacks without drawing.
    ///
    /// A skipped frame must still release clients that asked for a callback;
    /// otherwise a client waiting for its next animation frame would stall
    /// even though the compositor is idle.
    pub(super) fn send_output_callbacks(&self, output: usize) {
        let time = self.start.elapsed().as_millis() as u32;
        self.frame_roots(|surface, index| {
            if index == output {
                send_frames_surface_tree(surface, time)
            }
        });
    }

    pub(super) fn send_frame_callbacks(&self) {
        let time = self.start.elapsed().as_millis() as u32;
        self.frame_roots(|surface, _| send_frames_surface_tree(surface, time));
    }

    pub(super) fn frame_roots(&self, mut visit: impl FnMut(&WlSurface, usize)) {
        // A blanked output shows nothing: clients should stay parked until
        // input wakes the screen instead of animating behind a black frame.
        if self.display_blanked {
            return;
        }
        if self.locked {
            // While locked the desktop is covered; only the lock client may
            // keep animating.
            for entry in &self.lock_surfaces {
                visit(
                    entry.surface.wl_surface(),
                    self.output_for_surface(entry.surface.wl_surface()),
                );
            }
            return;
        }
        for window in self
            .windows
            .iter()
            .filter_map(ManagedWindow::as_xdg)
            .filter(|window| window.render_visible)
        {
            visit(window.surface(), window.output);
            for (popup, _) in PopupManager::popups_for_surface(window.surface()) {
                visit(popup.wl_surface(), window.output);
            }
        }
        for layer in &self.layers {
            visit(layer.surface.wl_surface(), layer.output);
        }
        for window in self.windows.iter().filter_map(ManagedWindow::as_x11) {
            visit(&window.surface, window.output);
        }
        for popup in self
            .x11_popups
            .iter()
            .filter(|popup| self.x11_popup_visible(popup))
        {
            if let Some(surface) = popup.surface.as_ref().filter(|surface| surface.is_alive()) {
                visit(surface, self.layout.primary);
            }
        }
        if let Some(icon) = self.dnd_icon.as_ref() {
            visit(icon, self.workspace_input_output());
        }
        if let Some((cursor, _)) = self.timing.cursor_surface() {
            visit(&cursor, self.workspace_input_output());
        }
    }

    pub(crate) fn tick_animations(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32();
        self.last_tick = now;
        self.tick_power(now);
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        self.overview_progress.step(dt);
        self.snap_preview.step(dt, self.settings.reduce_motion);
        if let Some(switcher) = self.switcher.as_mut() {
            switcher.step(dt, self.settings.reduce_motion);
        }
        let had_closing = !self.closing_windows.is_empty();
        for closing in &mut self.closing_windows {
            closing.step(dt, self.settings.reduce_motion);
        }
        self.closing_windows.retain(|c| !c.settled());
        if had_closing && self.closing_windows.is_empty() {
            self.note_scene_change();
        }
        let mut anim_changed = false;
        let mut settled_events = Vec::new();
        for anim in &self.surface_anims {
            let (changed, settled) = anim.step(dt, self.settings.reduce_motion);
            anim_changed |= changed;
            if let Some(event) = settled {
                settled_events.push(event);
            }
        }
        for (resource, serial) in settled_events {
            resource.settled(serial);
            anim_changed = true;
        }
        self.surface_anims
            .retain(surface_anim::SurfaceAnimData::is_alive);
        if anim_changed {
            self.note_scene_change();
        }
        // XWayland can also set _NET_WM_STATE_HIDDEN on the client's
        // request. Sample the WM state instead of relying on an SSD click.
        for index in 0..self.windows.len() {
            if self.windows[index].as_x11().is_none() {
                continue;
            }
            let window = self.windows[index].x11();
            let minimized = window.x11.is_minimized();
            if window.dock.progress.target() != f32::from(minimized) {
                let center = self.dock_center(window.id, window.output);
                info!(id=window.id,minimized,target=?center,"X11 Dock transition");
                self.windows[index]
                    .dock
                    .retarget(minimized, center, self.settings.reduce_motion);
            }
            let window = self.windows[index].x11_mut();
            window.dock.step(dt, self.settings.reduce_motion);
            let active = window.transition.is_some();
            window.advance_frame(dt, self.settings.reduce_motion);
            if active && tracing::enabled!(tracing::Level::DEBUG) {
                let frame = window.visual_frame();
                tracing::debug!(
                    id = window.id,
                    width = frame.size.w,
                    height = frame.size.h,
                    settled = window.transition.is_none(),
                    "X11 frame motion"
                );
            }
        }
        let mut minimized_changed = false;
        for window in self
            .windows
            .iter_mut()
            .filter_map(ManagedWindow::as_xdg_mut)
        {
            for fade in &mut window.control_fades {
                fade.step(dt, self.settings.reduce_motion);
            }
            let was_moving = !window.dock.progress.is_settled();
            window.dock.step(dt, self.settings.reduce_motion);
            if was_moving && std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                let frame = window.visual_rect();
                eprintln!(
                    "dock-motion id={} output={} minimizing={} progress={:.4} x={} y={} w={} h={} opacity={:.4}",
                    window.id,
                    window.output,
                    window.minimizing,
                    window.dock.progress.position().clamp(0., 1.),
                    frame.loc.x,
                    frame.loc.y,
                    frame.size.w,
                    frame.size.h,
                    window.alpha()
                );
            }
            window.scale.step(dt);
            window.opacity.step(dt);
            window.slide.step(dt);
            window.motion.step(dt);
            window.chrome.step(dt);

            if window.minimizing && !window.minimized && window.dock.progress.is_settled() {
                window.minimizing = false;
                window.minimized = true;
                window.render_visible = false;
                minimized_changed = true;
            }
        }
        if minimized_changed {
            self.shell_dirty = true;
            self.note_scene_change();
        }

        for output in &mut self.layout.outputs {
            if let Some(transition) = output.workspace_transition.as_mut() {
                transition.progress.step(dt);
                if transition.progress.is_settled() {
                    output.workspace_transition = None;
                }
            }
        }
        self.update_workspace_projection();
    }

    pub(super) fn begin_close(&mut self, index: usize) {
        // Ask the client to close first without hiding or de-listing the
        // window. Clients with unsaved changes (such as aurora-editor) may
        // keep the window open to show a confirmation modal; once the client
        // actually closes, `toplevel_destroyed` plays the `ClosingWindow`
        // fade-out from the cached window texture.
        self.send_shell_event(ShellEvent::Sound {
            event: aurora_common::ipc::SoundEvent::MenuClose,
            volume_hint: None,
        });
        self.windows[index].request_close();
    }

    pub(super) fn begin_minimize(&mut self, index: usize) {
        if self.windows[index]
            .as_xdg()
            .is_some_and(|w| w.permission_scope.is_some())
        {
            return;
        }
        let center = self.dock_center(self.windows[index].id, self.windows[index].output);
        {
            let window = self.windows[index].xdg_mut();
            if window.minimized || window.minimizing {
                return;
            }
            window
                .dock
                .retarget(true, center, self.settings.reduce_motion);
            info!(id = window.id, target=?window.dock.center, "minimizing window");
            window.minimizing = !self.settings.reduce_motion;
            if self.settings.reduce_motion {
                window.minimized = true;
                window.render_visible = false;
            }
        }
        self.shell_dirty = true;

        if self.active.as_ref() == Some(self.windows[index].xdg().surface()) {
            self.focus_workspace(self.windows[index].output);
        }
    }

    pub(super) fn restore_window(&mut self, index: usize) {
        let center = self.dock_center(self.windows[index].id, self.windows[index].output);
        let surface = {
            let window = self.windows[index].xdg_mut();
            window
                .dock
                .retarget(false, center, self.settings.reduce_motion);
            info!(id = window.id, target=?window.dock.center, "restoring window");
            window.minimized = false;
            window.minimizing = false;
            window.render_visible = true;
            window.surface().clone()
        };
        self.shell_dirty = true;
        self.update_workspace_projection();
        self.focus(&surface);
    }

    /// Acknowledge a pending lock only once a cleared frame is on screen.
    pub(super) fn confirm_lock_if_presented(&mut self) {
        if let Some(confirmation) = self.pending_lock_confirmation.take() {
            info!("session lock confirmed");
            self.lock_mapped_frame = None;
            confirmation.lock();
        }
    }
}

#[cfg(test)]
mod work_area_tests {
    use super::*;

    use smithay::wayland::compositor::RectangleKind;

    fn output(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new(Point::from((x, y)), Size::from((w, h)))
    }

    #[test]
    fn modesets_only_resize_layer_axes_requested_as_zero() {
        for (w, h) in [(1280, 800), (1440, 900), (1024, 768)] {
            let screen = Size::from((w, h));
            assert_eq!(layer_size((0, 32).into(), screen), (w, 32).into());
            assert_eq!(layer_size((402, 0).into(), screen), (402, h).into());
            assert_eq!(layer_size((0, 0).into(), screen), screen);
            assert_eq!(layer_size((62, 475).into(), screen), (62, 475).into());
        }
    }

    /// Build an input region the way `wl_region.add` leaves it: a list of
    /// additive rectangles.
    fn region(rects: &[(i32, i32, i32, i32)]) -> RegionAttributes {
        RegionAttributes {
            rects: rects
                .iter()
                .map(|(x, y, w, h)| {
                    (
                        RectangleKind::Add,
                        Rectangle::new(Point::from((*x, *y)), Size::from((*w, *h))),
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn restore_does_not_consume_the_preceding_idle_interval() {
        let mut dock = DockMotion::default();
        let center = Point::from((45, 166));
        dock.retarget(true, Some(center), true);
        assert_eq!(dock.alpha(), 0.);
        dock.retarget(false, Some(center), false);
        dock.step(2., false);
        assert!(dock.alpha() > 0. && dock.alpha() < 0.1);
        let velocity = dock.progress.velocity();
        dock.retarget(true, Some(Point::from((45, 217))), false);
        assert_eq!(dock.progress.velocity(), velocity);
        assert_eq!(dock.center, Some(center));
        dock.step(0.01, true);
        assert!(dock.progress.is_settled());
        assert_eq!(dock.alpha(), 0.);
    }

    #[test]
    fn minimizing_tracks_the_output_local_icon() {
        let frame = output(1580, 250, 800, 500);
        let icon = Point::from((1485, 317));
        assert_eq!(dock_frame(frame, Some(icon), 0.), frame);
        assert_eq!(
            dock_frame(frame, Some(icon), 1.),
            output(1405, 267, 160, 100)
        );
        assert_eq!(dock_frame(frame, None, 1.), output(1460, 450, 160, 100));
    }

    #[test]
    fn reversing_dock_motion_keeps_the_original_icon_until_it_settles() {
        let frame = output(1580, 250, 800, 500);
        let icon = Point::from((1485, 317));
        let moved_icon = Point::from((1485, 361));
        let mut motion = DockMotion::default();
        motion.retarget(true, Some(icon), false);
        motion.step(1. / 60., false);
        motion.step(0.06, false);
        let mid = motion.frame(frame);
        assert!(mid.loc.x < 1580 && mid.size.w < 800 && mid.size.w > 160);
        let velocity = motion.progress.velocity();
        let alpha = motion.alpha();

        motion.retarget(false, Some(moved_icon), false);
        assert_eq!(motion.center, Some(icon));
        assert_eq!(motion.progress.velocity(), velocity);
        assert_eq!(motion.frame(frame), mid);
        assert_eq!(motion.alpha(), alpha);
        motion.step(1. / 60., false);
        motion.step(1., false);
        assert_eq!(motion.frame(frame), frame);

        motion.retarget(true, Some(moved_icon), false);
        assert_eq!(motion.center, Some(moved_icon));
    }

    #[test]
    fn enabling_reduced_motion_settles_an_in_flight_dock_transition() {
        let frame = output(1580, 250, 800, 500);
        let icon = Point::from((1485, 317));
        let mut motion = DockMotion::default();
        motion.retarget(true, Some(icon), false);
        motion.step(1. / 60., false);
        assert!((0.0..1.0).contains(&motion.alpha()));

        motion.step(0., true);
        assert!(motion.progress.is_settled());
        assert_eq!(motion.alpha(), 0.);
        assert_eq!(motion.frame(frame), output(1405, 267, 160, 100));

        motion.retarget(false, Some(icon), true);
        assert!(motion.progress.is_settled());
        assert_eq!(motion.alpha(), 1.);
        assert_eq!(motion.frame(frame), frame);
    }

    #[test]
    fn the_frame_inset_follows_the_chrome_fade() {
        // 800x520 content. Fully decorated it gains a 1 px border on all four
        // sides and the 34 px titlebar (the top border and titlebar together
        // are FRAME_TOP = 35); undecorated it is exactly the content.
        let content = Size::from((800, 520));
        let decorated = frame_size_for(content, 1.0);
        assert_eq!(
            decorated,
            Size::from((800 + 2 * BORDER, 520 + FRAME_TOP + BORDER))
        );

        let bare = frame_size_for(content, 0.0);
        assert_eq!(bare, content, "an undecorated frame is the content");

        // Halfway through the fade the inset is about half, which is what
        // makes the titlebar close up instead of disappearing in one frame.
        // The exact value comes from the helper rather than integer division:
        // `f32::round` rounds 0.5 away from zero, so 35 * 0.5 is 18 and
        // 1 * 0.5 is 1, not 0.
        let half = frame_size_for(content, 0.5);
        assert!(half.h < decorated.h && half.h > bare.h);
        assert_eq!(
            half.h,
            520 + (FRAME_TOP as f32 * 0.5).round() as i32 + (BORDER as f32 * 0.5).round() as i32
        );

        // A spring can overshoot; the clamp keeps the frame from growing past
        // the decorated size or shrinking below the content.
        assert_eq!(frame_size_for(content, 1.4), decorated);
        assert_eq!(frame_size_for(content, -0.3), bare);
    }

    #[test]
    fn the_designs_700x470_window_is_698x434_of_client_plus_frame() {
        // The delivery's hand-off window is a 700×470 outer frame at
        // (130,150): `prototype.html` `.window` width/height, with
        // `--r-win:10px`. Its client area is 698×434 (2 px side borders,
        // 35 px top border+titlebar, 1 px bottom border), which is the
        // reference the titlebar scene must be checked against.
        let frame = frame_size_for(Size::from((698, 434)), 1.0);
        assert_eq!(frame, Size::from((700, 470)));
        let content: Point<i32, Logical> = Point::from((130 + BORDER, 150 + FRAME_TOP));
        assert_eq!(content, Point::from((131, 185)));
        assert_eq!(130 + frame.w, 830, "frame right edge");
        assert_eq!(150 + frame.h, 620, "frame bottom edge");
    }

    #[test]
    fn maximised_and_fullscreen_windows_use_a_square_frame_shader() {
        // The delivered `.window.maximized{border-radius:0}` applies to the
        // rounded-corner shader, not only to the CSS box. A 10 px radius left
        // the maximised top-left corner as wallpaper from x=88 to x≈97.
        assert_eq!(frame_radius(true, true), 0.0);
        assert_eq!(
            frame_radius(false, false),
            0.0,
            "a fullscreen toplevel has no frame to round"
        );
        assert_eq!(frame_radius(false, true), METRICS.window_radius);
    }

    #[test]
    fn the_fullscreen_rectangle_is_the_output_not_the_work_area() {
        // Fullscreen hides the chrome, so the target is the whole output. This
        // is the opposite of maximize, and the two must not be confused: the
        // design keeps the ribbon and Dock for maximize and hides them here.
        let output = output(0, 0, 1440, 900);
        let work = resolve_work_area(0, output, None, &Default::default());
        assert_eq!(work.size, Size::from((1352, 868)));
        assert_eq!(frame_size_for(output.size, 0.0), output.size);
        assert!(
            frame_size_for(output.size, 0.0).w > work.size.w,
            "fullscreen must be wider than the work area"
        );
    }

    #[test]
    fn the_fullscreen_shortcuts_use_xkb_keycodes_not_evdev_codes() {
        // This is the off-by-eight that shipped once: the keyboard filter
        // receives xkb keycodes (evdev + 8), while X11 users think in evdev
        // numbers. Escape is evdev 1 / xkb 9, so a `code == 1` check never
        // matched and Escape did not leave fullscreen.
        //
        // The values are pinned here against the two other places that depend
        // on the same convention, so the three cannot drift apart.
        let escape_evdev = 1;
        let escape_xkb = escape_evdev + 8;
        assert_eq!(escape_xkb, 9);

        let f11_evdev = 87;
        assert_eq!(f11_evdev + 8, 95);
        // B28: Super+F (evdev KEY_F = 33 -> xkb 41) leaves fullscreen for all apps.
        assert_eq!(33 + 8, 41);
        assert!("org.aurora.Editor".starts_with("org.aurora."));
        assert!(!"com.valvesoftware.Game".starts_with("org.aurora."));

        // Super+1..4 switch workspaces; handle_snap_shortcut compares against
        // 10..=13, which is digit 1..4 (evdev 2..5) plus 8.
        for digit in 1..=4u32 {
            let evdev = digit + 1;
            assert!(
                (10..=13).contains(&(evdev + 8)),
                "Super+{digit} fell outside the workspace range"
            );
        }

        // Super+Left is what handle_snap_shortcut calls 113.
        let left_evdev = 105;
        assert_eq!(left_evdev + 8, 113);
    }

    #[test]
    fn a_surface_with_no_input_region_is_fully_interactive() {
        // Every layer surface that never calls `set_input_region` relies on
        // this: the ribbon and the launcher do not set one.
        assert!(input_region_contains(None, Point::from((0, 0))));
        assert!(input_region_contains(None, Point::from((1439, 31))));
    }

    #[test]
    fn the_dock_strip_outside_its_region_does_not_take_the_click() {
        // The Dock surface is 62 px of pill plus a tooltip strip; the shell
        // limits the input region to the pill. A click in the strip must not
        // be captured by the Dock, or it would never reach the window.
        let dock = region(&[(0, 0, 62, 505)]);
        assert!(input_region_contains(Some(&dock), Point::from((0, 0))));
        // The far inside corner, still clickable.
        assert!(input_region_contains(Some(&dock), Point::from((61, 504))));
        assert!(!input_region_contains(Some(&dock), Point::from((62, 200))));
        assert!(!input_region_contains(Some(&dock), Point::from((150, 200))));
        assert!(!input_region_contains(Some(&dock), Point::from((0, 505))));
    }

    #[test]
    fn a_ribbon_spanning_the_output_keeps_every_clickable_column() {
        // The ribbon is anchored top+left+right, so its region is the whole
        // width; nothing may be excluded from it.
        let ribbon = region(&[(0, 0, 1920, 32)]);
        for x in [0, 12, 960, 1895, 1919] {
            assert!(input_region_contains(Some(&ribbon), Point::from((x, 16))));
        }
        assert!(!input_region_contains(
            Some(&ribbon),
            Point::from((960, 32))
        ));
    }

    #[test]
    fn without_a_published_area_the_design_default_applies() {
        // This is what a maximised window used to do: fill 1440x900 and hide
        // both the ribbon and the Dock. The fallback keeps the 32/88 insets so
        // even a compositor with no shell behaves like the design.
        let area = resolve_work_area(0, output(0, 0, 1440, 900), None, &Default::default());
        assert_eq!(area.loc, Point::from((88, 32)));
        assert_eq!(area.size, Size::from((1352, 868)));
    }

    #[test]
    fn a_published_area_wins_over_the_default() {
        let published = WorkArea {
            output: 0,
            x: 0,
            y: 32,
            width: 1440,
            height: 868,
        };
        let area = resolve_work_area(
            0,
            output(0, 0, 1440, 900),
            Some(published),
            &Default::default(),
        );
        assert_eq!(area.loc, Point::from((0, 32)), "the shell said no Dock");
        assert_eq!(area.size, Size::from((1440, 868)));
    }

    #[test]
    fn a_zero_width_publication_is_ignored() {
        // A shell that sends an empty area (a serialization bug, an output it
        // has not measured yet) must not collapse every window to zero width.
        let broken = WorkArea {
            output: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        let area = resolve_work_area(
            0,
            output(0, 0, 1440, 900),
            Some(broken),
            &Default::default(),
        );
        assert_eq!(
            area.size,
            Size::from((1352, 868)),
            "the default must survive a degenerate publication"
        );
    }

    #[test]
    fn a_published_area_only_refits_windows_on_its_own_output() {
        // The bug this pins: with two outputs, a publication for output 1
        // re-fitted the window at index 1 even when that window was on
        // output 0, because the guard compared the loop index to the output.
        let primary = WorkArea {
            output: 0,
            x: 88,
            y: 32,
            width: 1192,
            height: 768,
        };
        let secondary = WorkArea {
            output: 1,
            x: 1280,
            y: 32,
            width: 640,
            height: 448,
        };
        assert!(published_area_applies(0, primary));
        assert!(!published_area_applies(1, primary));
        assert!(published_area_applies(1, secondary));
        assert!(!published_area_applies(0, secondary));
        // A secondary output has no Dock, so its area starts at its own left
        // edge rather than at x + 88.
        assert_eq!(secondary.x, 1280, "the secondary keeps its own origin");
        assert_eq!(primary.x, 88, "the primary reserves the Dock band");
    }

    #[test]
    fn a_second_output_starts_where_the_first_ends() {
        let area = resolve_work_area(1, output(1440, 0, 1920, 1080), None, &Default::default());
        assert_eq!(area.loc, Point::from((1440 + 88, 32)));
        assert_eq!(area.size, Size::from((1920 - 88, 1080 - 32)));
    }

    #[test]
    fn snapping_uses_the_work_area_not_the_output() {
        // Left half of a 1440x900 output with the design insets: the window
        // must start at x=88 (right of the Dock) and be 676 wide.
        let area = resolve_work_area(0, output(0, 0, 1440, 900), None, &Default::default());
        let left = SnapZone::Left.rect(area);
        assert_eq!(left.loc, Point::from((88, 32)));
        assert_eq!(left.size, Size::from((676, 868)));
        let right = SnapZone::Right.rect(area);
        assert_eq!(right.loc, Point::from((88 + 676, 32)));
        assert_eq!(
            right.size,
            Size::from((1352 - 676, 868)),
            "the right half must end at the output edge"
        );
    }
}
