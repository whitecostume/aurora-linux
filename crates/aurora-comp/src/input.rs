//! Pointer, keyboard, touch, touchpad gestures, grabs, IME and clipboard/DnD.

use super::*;

/// Map an xkb keycode to the media key it represents.
///
/// These are the kernel's `KEY_VOLUME*` / `KEY_BRIGHTNESS*` evdev codes plus
/// the XKB offset of 8, the same convention as the other shortcuts in this
/// file. Only the keys a desktop has to handle itself are listed: play/pause
/// and the track keys belong to the media player, and intercepting them here
/// would break that.
pub(super) fn media_key(code: u32) -> Option<MediaKey> {
    match code {
        123 => Some(MediaKey::VolumeUp),       // KEY_VOLUMEUP (115) + 8
        122 => Some(MediaKey::VolumeDown),     // KEY_VOLUMEDOWN (114) + 8
        121 => Some(MediaKey::VolumeMute),     // KEY_MUTE (113) + 8
        232 => Some(MediaKey::BrightnessDown), // KEY_BRIGHTNESSDOWN (224) + 8
        233 => Some(MediaKey::BrightnessUp),   // KEY_BRIGHTNESSUP (225) + 8
        _ => None,
    }
}

/// Touchpad travel (logical pixels) before a swipe commits to an axis. Below
/// it the gesture is too ambiguous to move a workspace or the overview.
pub(super) const TOUCHPAD_SWIPE_THRESHOLD: f64 = 24.0;
/// Vertical travel that opens or closes the overview on release.
pub(super) const TOUCHPAD_SWIPE_COMMIT: f64 = 60.0;
/// Share of the output width that commits a workspace swipe on release.
pub(super) const WORKSPACE_SWIPE_COMMIT_PROGRESS: f32 = 0.28;
/// A flick this fast commits even when it travelled less than the threshold.
pub(super) const WORKSPACE_SWIPE_COMMIT_VELOCITY: f32 = 500.0;
/// How long a gesture's last movement still counts as momentum on release.
pub(super) const GESTURE_STALE_MS: u32 = 120;

/// How far the wallpaper trails the workspace slide during a switch.
///
/// The design's motion table gives the workspace switch a full-width slide
/// with the wallpaper moving only 30 px in the same direction: the desktop
/// reads as parallax layers rather than one sheet of paper. 30 px over a
/// 1440 px output is subtle by design — it is a depth cue, not a transition.
pub(super) const WORKSPACE_PARALLAX: f32 = 30.0;

/// The wallpaper's horizontal offset during a workspace transition.
///
/// The wallpaper does not swap at the midpoint like the windows do: it slides
/// 30 px opposite to the content and holds, then snaps back at the end, which
/// reads as the background lagging behind. Returning the offset rather than
/// mutating state keeps this testable and lets both render paths share it.
pub(super) fn workspace_parallax(direction: i32, progress: f32) -> i32 {
    // The same `-direction` convention as `gesture_seed_delta`: direction 1
    // slides the content left, so the wallpaper drifts right-to-left too but
    // only by a fraction of the distance.
    let travel = (-direction as f32) * progress.clamp(0.0, 1.0) * WORKSPACE_PARALLAX;
    travel.round() as i32
}

/// Signed gesture velocity along the direction the gesture is travelling.
/// A release that reverses at the last moment has a negative value and must
/// not count as a flick toward the next workspace.
pub(super) fn directed_gesture_velocity(velocity: f32, direction: i32) -> f32 {
    -velocity * direction as f32
}

/// Displacement that corresponds to a visual progress when a gesture catches
/// an in-flight switch. Direction 1 moves content left, so the finger starts
/// to the right of the anchor and `delta` is negative.
pub(super) fn gesture_seed_delta(direction: i32, progress: f32, width: f32) -> f32 {
    -direction as f32 * progress * width
}

pub(super) fn workspace_gesture_commits(
    allow: bool,
    progress: f32,
    directed_velocity: f32,
) -> bool {
    allow
        && (directed_velocity >= WORKSPACE_SWIPE_COMMIT_VELOCITY
            || (directed_velocity > -WORKSPACE_SWIPE_COMMIT_VELOCITY
                && progress >= WORKSPACE_SWIPE_COMMIT_PROGRESS))
}

/// Fragment shader that masks a pre-composited window texture to a rounded
/// rectangle with one pixel of analytic anti-aliasing.
pub(super) const ROUNDED_WINDOW_SHADER: &str = r#"
#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
uniform vec2 size;
uniform float radius;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

void main() {
    vec2 p = v_coords * size;
    vec2 half_size = size * 0.5;
    float r = min(radius, min(half_size.x, half_size.y));
    vec2 q = abs(p - half_size) - (half_size - vec2(r));
    // Most fragments are fully covered, even on a fractional output.
    float coverage = 1.0;
    float straight = max(q.x, q.y);
    if (straight > r - 0.5 || min(q.x, q.y) > 0.0) {
        float distance = length(max(q, vec2(0.0))) + min(straight, 0.0) - r;
        coverage = clamp(0.5 - distance, 0.0, 1.0);
    }

    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0) * alpha;
#else
    color = color * alpha;
#endif
#if defined(DEBUG_FLAGS)
    if (tint == 1.0) {
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
    }
#endif
    gl_FragColor = color * coverage;
}
"#;

/// Acrylic composite: the blurred backdrop, a saturation lift, the material
/// tint, subtle grain, clipped to the layer's rounded rectangle.
pub(super) const ACRYLIC_SHADER: &str = r#"
#version 100

//_DEFINES_

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

uniform sampler2D tex;
uniform float alpha;
uniform vec2 size;
uniform float radius;
uniform vec4 tint;
uniform float noise_amount;
uniform float saturation;
varying vec2 v_coords;

float acrylic_hash(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

void main() {
    vec4 color = texture2D(tex, v_coords);
    float luma = dot(color.rgb, vec3(0.2126, 0.7152, 0.0722));
    color.rgb = clamp(mix(vec3(luma), color.rgb, saturation), 0.0, 1.0);
    color.rgb = mix(color.rgb, tint.rgb, tint.a);
    color.rgb += (acrylic_hash(v_coords * size) - 0.5) * noise_amount;

    vec2 p = v_coords * size;
    vec2 half_size = size * 0.5;
    float r = min(radius, min(half_size.x, half_size.y));
    vec2 q = abs(p - half_size) - (half_size - vec2(r));
    float dist = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    float coverage = clamp(0.5 - dist, 0.0, 1.0);

    gl_FragColor = vec4(color.rgb * alpha, alpha) * coverage;
}
"#;

pub(super) const BUTTON_SIZE: i32 = titlebar::CONTROL;
pub(super) const CURSOR_WIDTH: i32 = 20;
pub(super) const CURSOR_HEIGHT: i32 = 24;

#[derive(Clone, Debug)]
pub(super) enum Grab {
    Move {
        surface: WlSurface,
        offset: Point<i32, Logical>,
    },
    Resize {
        surface: WlSurface,
        edges: ResizeEdges,
        start_pointer: Point<f64, Logical>,
        start_position: Point<i32, Logical>,
        start_content: Size<i32, Logical>,
    },
}

/// The Wayland implicit pointer grab for one button press.
///
/// Without it the pointer focus follows the hit-test on every motion, so a
/// client loses the surface the moment the pointer leaves its window. A client
/// cannot start a drag out of its own window in that world — and Smithay's
/// `wl_data_device.start_drag` refuses the request unless the serial belongs
/// to an active pointer grab. Keeping the pressed surface focused until the
/// release also gives the client surface-local coordinates outside its own
/// bounds, which is what lets it decide to become a drag source.
pub(super) struct ImplicitGrab {
    pub(super) start: PointerGrabStartData<App>,
}

impl PointerGrab<App> for ImplicitGrab {
    fn motion(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        let Some((surface, origin)) = self.start.focus.clone() else {
            handle.unset_grab(self, data, event.serial, event.time, false);
            return;
        };
        if surface.is_alive() {
            // The origin is the one captured at the press, so the client sees
            // the pointer moving past its own edge instead of a leave.
            handle.motion(data, Some((surface, origin)), event);
        } else {
            // The pressed surface disappeared mid-grab; there is nothing
            // left to deliver the release to.
            handle.unset_grab(self, data, event.serial, event.time, false);
        }
    }

    fn relative_motion(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            handle.unset_grab(self, data, event.serial, event.time, true);
        }
    }

    fn axis(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut App, handle: &mut PointerInnerHandle<'_, App>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &PointerGrabStartData<App> {
        &self.start
    }

    fn unset(&mut self, _data: &mut App) {}
}

pub(super) type LayerHit = (WlSurface, Point<i32, Logical>, Point<f64, Logical>);

pub(super) struct WorkspaceGesture {
    pub(super) output: usize,
    pub(super) from: u32,
    pub(super) to: u32,
    pub(super) direction: i32,
    pub(super) progress: f32,
    pub(super) start_x: f32,
    /// Signed displacement at the previous update, for instantaneous velocity.
    pub(super) last_delta: f32,
    pub(super) last_time: u32,
    pub(super) velocity: f32,
    /// Set when the gesture caught an in-flight switch. It may push that pair
    /// forward or pull it back to where it came from, but reversing past the
    /// origin would require rendering a third workspace, so it clamps there.
    pub(super) caught: Option<CaughtSwitch>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CaughtSwitch {
    pub(super) direction: i32,
    pub(super) to: u32,
}

/// A libinput touchpad swipe. Swipes with three or more fingers belong to the
/// compositor; the axis is chosen once travel passes a threshold.
pub(super) struct TouchpadSwipe {
    pub(super) output: usize,
    pub(super) fingers: u32,
    /// Signed displacement from the start of the gesture.
    pub(super) dx: f64,
    pub(super) dy: f64,
    pub(super) mode: TouchpadSwipeMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TouchpadSwipeMode {
    /// Not enough travel to tell a horizontal workspace swipe from a vertical
    /// overview swipe.
    Undecided,
    Workspace,
    Overview,
}

impl GlobalDispatch<InputMethodManagerV2, ()> for App {
    fn bind(
        _state: &mut App,
        display_handle: &DisplayHandle,
        client: &Client,
        resource: New<InputMethodManagerV2>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_ime_client(client, display_handle) {
            data_init.init(resource, ());
        } else {
            warn!("rejecting input-method manager bind from an untrusted client");
            data_init.post_error(resource, 0u32, "input-method is a trusted-only capability");
        }
    }
}

impl GlobalDispatch<VirtualKeyboardManagerV1, ()> for App {
    fn bind(
        _state: &mut App,
        display_handle: &DisplayHandle,
        client: &Client,
        resource: New<VirtualKeyboardManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_ime_client(client, display_handle) {
            data_init.init(resource, ());
        } else {
            warn!("rejecting virtual-keyboard manager bind from an untrusted client");
            data_init.post_error(
                resource,
                0u32,
                "virtual-keyboard is a trusted-only capability",
            );
        }
    }
}

impl InputMethodHandler for App {
    fn new_popup(&mut self, surface: ImePopupSurface) {
        info!("input method popup shown");
        self.ime_popups.retain(|popup| popup != &surface);
        self.ime_popups.push(surface);
    }

    fn dismiss_popup(&mut self, surface: ImePopupSurface) {
        info!("input method popup dismissed");
        self.ime_popups.retain(|popup| popup != &surface);
    }

    fn popup_repositioned(&mut self, _surface: ImePopupSurface) {}

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        // Input-method popups are positioned relative to the text-input
        // surface. Windows render their content below the SSD titlebar, so
        // report the content rectangle rather than the outer frame.
        if let Some(window) = self
            .windows
            .iter()
            .filter_map(ManagedWindow::as_xdg)
            .find(|window| window.surface() == parent)
        {
            return Rectangle::new(window.visual_surface_origin(), window.content_size);
        }
        if let Some(layer) = self
            .layers
            .iter()
            .find(|layer| layer.surface.wl_surface() == parent)
        {
            return Rectangle::new(layer.position, layer.size);
        }
        Rectangle::default()
    }
}

impl SelectionHandler for App {
    type SelectionUserData = XwmId;

    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        // XWayland owns only a proxy for CLIPBOARD. Primary selection stays
        // local, and the bytes are requested lazily on an actual paste.
        if target != SelectionTarget::Clipboard {
            return;
        }
        let has_source = source.is_some();
        self.x11_clipboard_formats = source
            .map(|source| source.mime_types())
            .filter(|types| {
                !types.iter().any(|mime| {
                    matches!(
                        mime.as_str(),
                        "x-kde-passwordManagerHint" | "application/x-keepassxc"
                    )
                })
            })
            .unwrap_or_default();
        // Smithay maps the no-space spelling to X11's UTF8_STRING atom.
        let mut formats = self.x11_clipboard_formats.clone();
        if formats
            .iter()
            .any(|mime| mime == "text/plain; charset=utf-8")
            && !formats
                .iter()
                .any(|mime| mime == "text/plain;charset=utf-8")
        {
            formats.push("text/plain;charset=utf-8".into());
        }
        // Claim an empty offer for sensitive copies. Clearing only our own
        // proxy would leave the previous X11 application serving stale data.
        let offer = has_source.then_some(formats);
        if let Some(wm) = &mut self.x11_wm
            && let Err(err) = wm.new_selection(target, offer)
        {
            warn!(%err, "publishing the clipboard to XWayland failed");
        }
    }

    fn send_selection(
        &mut self,
        target: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        owner: &XwmId,
    ) {
        if target == SelectionTarget::Clipboard
            && !self.locked
            && !self.display_blanked
            && !self.drm_session_inactive()
            && let Some(wm) = &mut self.x11_wm
            && wm.id() == *owner
            && let Some(handle) = self.x11_loop_handle.clone()
            && let Err(err) = wm.send_selection(target, mime_type, fd, handle)
        {
            warn!(%err, "requesting the XWayland clipboard failed");
        }
    }
}

impl DataControlHandler for App {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control_state
    }
}

impl App {
    /// Abandon the client drag in progress.
    ///
    /// Smithay 0.7 exposes no cancel entry point on `ClientDndGrabHandler`:
    /// a drag grab ends through a button release. Moving the pointer off
    /// every surface first clears the DnDGrab's offer, so the teardown below
    /// takes the unvalidated path — the target receives `leave` and no
    /// `drop`, and the source receives `wl_data_source.cancelled`.
    pub(super) fn cancel_dnd(&mut self) {
        if !self.dnd_active {
            return;
        }
        let serial = self.next_serial();
        let time = self.now_ms();
        let location = self.pointer_location;
        let pointer = self.pointer.clone();
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
        pointer.unset_grab(self, serial, time);
        self.dnd_source = None;
        self.dnd_icon = None;
        self.dnd_active = false;
        self.dnd_needs_focus = false;
        self.dnd_focus_target = None;
        self.note_scene_change();
        info!("drag and drop cancelled");
    }

    /// A source that disconnects mid-drag leaves Smithay's grab holding a
    /// dead resource; tear it down before the next motion dereferences it.
    pub(super) fn poll_dnd_source(&mut self) {
        if self.dnd_active
            && self
                .dnd_source
                .as_ref()
                .is_some_and(|source| !source.is_alive())
        {
            debug!("the drag source disconnected; cancelling the drag");
            self.cancel_dnd();
        }
    }
}

impl DataDeviceHandler for App {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }

    /// Choose the drag action.
    ///
    /// The design defines no drop-action menu, so a negotiation that would
    /// end in `ask` resolves to copy instead: a drag that leaves its source
    /// window must not delete anything by accident. Move survives when the
    /// source offers nothing else, which keeps a Move-only foreign client
    /// usable.
    fn action_choice(&mut self, available: DndAction, preferred: DndAction) -> DndAction {
        let preferred = if preferred == DndAction::Ask {
            DndAction::empty()
        } else {
            preferred
        };
        if !preferred.is_empty() && available.contains(preferred) {
            return preferred;
        }
        if available.contains(DndAction::Copy) {
            return DndAction::Copy;
        }
        if available.contains(DndAction::Move) {
            return DndAction::Move;
        }
        if available.contains(DndAction::Ask) {
            return DndAction::Ask;
        }
        DndAction::empty()
    }
}

impl ClientDndGrabHandler for App {
    fn started(
        &mut self,
        source: Option<WlDataSource>,
        icon: Option<WlSurface>,
        _seat: Seat<Self>,
    ) {
        // A client drag replaces any leftover state; the seat allows only one
        // pointer grab, so a second `started` cannot race the first.
        self.dnd_source = source;
        self.dnd_icon = icon;
        self.dnd_active = true;
        // The grab is installed after this callback returns; `frame_demand`
        // replays the pointer position once it exists.
        self.dnd_needs_focus = true;
        self.dnd_focus_target = None;
        self.dnd_icon_logged = false;
        self.note_scene_change();
        info!(icon = self.dnd_icon.is_some(), "drag and drop started");
    }

    fn dropped(&mut self, target: Option<WlSurface>, validated: bool, _seat: Seat<Self>) {
        self.dnd_source = None;
        self.dnd_icon = None;
        self.dnd_active = false;
        self.dnd_needs_focus = false;
        self.note_scene_change();
        if validated && let Some(target) = target.as_ref() {
            // Dropping onto a window activates it, the same way clicking it
            // would. Defer it: this callback runs inside `DnDGrab::drop`,
            // while Smithay holds a `RefCell` borrow of the seat data that
            // `set_data_device_focus` would need mutably.
            self.dnd_focus_target = Some(target.clone());
        }
        info!(
            validated,
            target = ?target.as_ref().map(|surface| surface.id()),
            "drag and drop ended"
        );
    }
}

impl ServerDndGrabHandler for App {
    fn send(&mut self, _mime_type: String, _fd: std::os::unix::io::OwnedFd, _seat: Seat<Self>) {}
}

impl SeatHandler for App {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, _seat: &Seat<Self>, focused: Option<&WlSurface>) {
        self.ime.focus_changed();
        debug!(focused = ?focused.map(|surface| surface.id()), "keyboard focus changed");
    }

    fn cursor_image(
        &mut self,
        _seat: &Seat<Self>,
        image: smithay::input::pointer::CursorImageStatus,
    ) {
        self.timing.set_cursor(image);
        self.note_scene_change();
    }
}

impl App {
    /// Move the pointer to `location` and tell the surface underneath.
    ///
    /// Returns the focused surface and its origin when the pointer landed on
    /// a client surface; the press path uses them to install the implicit
    /// grab, so the client keeps focus until the release.
    pub(super) fn update_pointer_focus(
        &mut self,
        location: Point<f64, Logical>,
        time: u32,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        // The shell draws the fullscreen capsule at the top right, and reaching
        // the top edge is what summons it. The capsule cannot report that
        // itself: while hidden it is click-through, so the compositor — which
        // owns the pointer — is the only one that can see the approach. Send
        // the band crossing edge-triggered so a moving pointer is one event,
        // not one per pixel.
        let edge = self.layout.output_at(location).filter(|&index| {
            self.fullscreen_published
                .get(index)
                .is_some_and(Option::is_some)
                && aurora_common::theme::pointer_at_top_edge(
                    location.y - f64::from(self.layout.outputs[index].position.y),
                )
        });
        if edge != self.fullscreen_edge {
            self.fullscreen_edge = edge;
            if let Some(index) = edge {
                self.send_shell_event(ShellEvent::FullscreenEdge {
                    output_name: self.layout.outputs[index].name.clone(),
                });
            }
        }
        // prototype.html's maximized Dock uses the first 2 logical pixels
        // for dwell and an 88 px corridor for moving into the Dock. The shell
        // needs the local y to match the dwell strip to its configured pill.
        let (edge, corridor) = self
            .layout
            .output_at(location)
            .map_or((None, None), |index| {
                let area = self.layout.outputs[index].rect();
                let x = location.x - f64::from(area.loc.x);
                let output = index as u32;
                (
                    (x < 2.0).then(|| (output, (location.y - f64::from(area.loc.y)) as i32)),
                    (x < f64::from(aurora_common::theme::METRICS.work_left)).then_some(output),
                )
            });
        if self.dock_pointer != (edge, corridor) {
            self.dock_pointer = (edge, corridor);
            self.send_shell_event(ShellEvent::DockEdge { edge, corridor });
        }
        let focus = if let Some((surface, origin, _)) = self.layer_hit(location) {
            Some((surface, origin.to_f64()))
        } else if let Some(focus) = self.x11_popup_hit_test(location).and_then(|index| {
            let popup = &self.x11_popups[index];
            popup
                .surface
                .clone()
                .map(|surface| (surface, popup.geometry.loc.to_f64()))
        }) {
            // Menus and tooltips are drawn above the toplevels, so the pointer
            // must enter the popup surface, not the window underneath it.
            Some(focus)
        } else if let Some(index) = self.x11_hit_test(location) {
            let window = self.windows[index].x11();
            let offset: Point<i32, Logical> = if window.x11.is_fullscreen() {
                Point::from((0, 0))
            } else {
                Point::from((BORDER, FRAME_TOP))
            };
            self.x11_resize_edges(index, location)
                .is_none()
                .then(|| (window.surface.clone(), (window.position + offset).to_f64()))
        } else if let Some(focus) = self.xdg_popup_hit(location) {
            Some(focus)
        } else {
            match self.hit_test(location) {
                Some((index, Hit::Content)) => {
                    let window = self.windows[index].xdg();
                    let origin = window.visual_surface_origin();
                    Some((window.surface().clone(), origin.to_f64()))
                }
                _ => None,
            }
        };

        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        let prev_surface = pointer.current_focus();
        if prev_surface.as_ref() != focus.as_ref().map(|(s, _)| s) {
            self.timing
                .set_cursor(smithay::input::pointer::CursorImageStatus::Named(
                    smithay::input::pointer::CursorIcon::Default,
                ));
        }
        pointer.motion(
            self,
            focus.clone(),
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
        focus
    }

    /// Milliseconds since the compositor started, for synthetic input events.
    pub(super) fn now_ms(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    pub(super) fn handle_pointer_axis<B: InputBackend>(&mut self, event: impl PointerAxisEvent<B>) {
        let source = event.source();
        let mut frame = AxisFrame::new(event.time_msec()).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let steps = event.amount_v120(axis);
            // Winit's wheel events only have line steps. Wayland clients
            // using an older pointer version still need a logical delta.
            let amount = event
                .amount(axis)
                .unwrap_or_else(|| steps.unwrap_or_default() / 120.0 * 15.0);
            if amount != 0.0 {
                frame = frame
                    .value(axis, amount)
                    .relative_direction(axis, event.relative_direction(axis));
            } else if source == AxisSource::Finger && event.amount(axis).is_some() {
                frame = frame.stop(axis);
            }
            if let Some(steps) = steps.filter(|steps| steps.round() != 0.0) {
                frame = frame.v120(axis, steps.round() as i32);
            }
        }
        self.on_pointer_axis(frame);
    }

    /// Forward smooth scroll from the RemoteDesktop portal.
    pub(super) fn inject_pointer_axis(&mut self, dx: f64, dy: f64, time: u32) {
        let mut frame = AxisFrame::new(time).source(AxisSource::Continuous);
        if dx != 0.0 {
            frame = frame.value(Axis::Horizontal, dx);
        }
        if dy != 0.0 {
            frame = frame.value(Axis::Vertical, dy);
        }
        self.on_pointer_axis(frame);
    }

    pub(super) fn on_pointer_axis(&mut self, frame: AxisFrame) {
        self.note_input();
        self.last_input_at = Instant::now();
        if self.display_blanked {
            self.unblank_display();
            return;
        }
        if (self.overview
            && self.layout.outputs[self.overview_output].contains(self.pointer_location))
            || self.switcher.is_some()
            || self.grab.is_some()
        {
            return;
        }
        let pointer = self.pointer.clone();
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    /// Keep a smoothed pointer velocity while a window is being dragged. On
    /// release it is handed to the position springs, so the window continues into
    /// its snap with the same momentum the hand gave it.
    pub(super) fn track_drag_velocity(&mut self, location: Point<f64, Logical>, time: u32) {
        let Some((last, last_time)) = self.drag_last else {
            self.drag_last = Some((location, time));
            return;
        };
        let dt = time.saturating_sub(last_time) as f64 / 1000.0;
        if dt > 0.0005 {
            let vx = (location.x - last.x) / dt;
            let vy = (location.y - last.y) / dt;
            // Low-pass so one jittery event does not define the release.
            self.drag_velocity = Point::from((
                self.drag_velocity.x * 0.6 + vx * 0.4,
                self.drag_velocity.y * 0.6 + vy * 0.4,
            ));
            self.drag_last = Some((location, time));
        }
    }

    /// Give the position springs the drag's momentum before a snap retargets
    /// them. Only called when an animation is about to start; seeding a spring
    /// whose target equals its position would make the window drift.
    pub(super) fn hand_off_drag_velocity(&mut self, index: usize, time: u32) {
        if self.settings.reduce_motion {
            return;
        }
        // A pointer that rested before the release has no momentum left.
        let fresh = self
            .drag_last
            .is_some_and(|(_, last)| time.saturating_sub(last) <= GESTURE_STALE_MS);
        if !fresh {
            return;
        }
        // A hand cannot move a window faster than this; clamping keeps a
        // stalled event stream from turning into an enormous spring kick.
        let vx = (self.drag_velocity.x as f32).clamp(-2500.0, 2500.0);
        let vy = (self.drag_velocity.y as f32).clamp(-2500.0, 2500.0);
        let window = self.windows[index].xdg_mut();
        window.motion.pos_x.set_velocity(vx);
        window.motion.pos_y.set_velocity(vy);
    }

    /// Track which window control is under the pointer.
    ///
    /// Hover is stored on the window rather than the app so the cached window
    /// texture and the direct fallback draw the same state. A drag, a layer
    /// surface, an X11 popup or an X11 toplevel above the window clears it, so
    /// a button never lights up through something else.
    pub(super) fn update_titlebar_hover(&mut self, location: Point<f64, Logical>) {
        let mut next: Option<(u64, titlebar::Control)> = None;
        if !self.locked
            && !self.overview
            && self.grab.is_none()
            && self.layer_hit(location).is_none()
            && self.x11_popup_hit_test(location).is_none()
            && self.x11_hit_test(location).is_none()
            && let Some((index, hit)) = self.hit_test(location)
            && let Some(control) = control_for_hit(hit)
        {
            next = Some((self.windows[index].id, control));
        }
        let mut changed = false;
        for window in self
            .windows
            .iter_mut()
            .filter_map(ManagedWindow::as_xdg_mut)
        {
            let value = match next {
                Some((id, control)) if id == window.id => Some(control),
                _ => None,
            };
            if window.hovered_control != value {
                window.hovered_control = value;
                for control in titlebar::Control::ALL {
                    window.control_fades[control.index()].retarget(value == Some(control));
                }
                changed = true;
            }
        }
        if changed {
            self.note_scene_change();
        }
    }

    pub(super) fn on_pointer_motion(&mut self, location: Point<f64, Logical>, time: u32) {
        let only_motion = !self.input_since_frame || self.pointer_only;
        self.note_input();
        self.pointer_only = only_motion;
        // Backends deliver pointer events outside the display dispatch; a
        // source that died there must not reach the grab's metadata lookup.
        self.poll_dnd_source();
        let prev = self.pointer_location;
        let location = self.apply_pointer_compat(prev, location, time);
        self.pointer_location = location;
        self.pointer_visible = true;
        self.unblank_display();
        if self.switcher.is_some() {
            self.note_scene_change();
            return;
        }
        self.update_titlebar_hover(location);

        if self.locked {
            self.update_locked_focus(time);
            return;
        }

        if self.overview
            && (self.overview_drag.is_some()
                || self.layout.outputs[self.overview_output].contains(location))
            && self.grab.is_none()
        {
            // A drag in progress follows the pointer; otherwise hovering a
            // thumbnail selects it, which is what the accent border tracks.
            if let Some(drag) = self.overview_drag.as_mut() {
                drag.at = location;
                drag.moved = true;
                // The column under the pointer is the drop target, so the
                // highlight follows the cursor rather than the release.
                self.note_scene_change();
                return;
            }
            if let Some(slot) = self.overview_card_at(location)
                && slot != self.overview_selected
            {
                self.overview_selected = slot;
                self.note_scene_change();
            }
            return;
        }

        if let Some(Grab::Move { surface, offset }) = self.grab.clone() {
            self.track_drag_velocity(location, time);
            if let Some(index) = self.windows.iter().position(|w| w.surface() == &surface) {
                let frame = match &self.windows[index] {
                    ManagedWindow::Xdg(w) => w.frame_size(),
                    ManagedWindow::X11(w) => self.x11_frame_rect(w).size,
                };
                let desktop = self.output_size();
                let x = (location.x as i32 - offset.x).clamp(0, (desktop.w - frame.w).max(0));
                let y = (location.y as i32 - offset.y).clamp(0, (desktop.h - frame.h).max(0));
                let output = self.layout.output_for_position(Point::from((x, y)));
                let top = self.work_area_for_output(output).loc.y;
                let position = Point::from((x, y.max(top)));
                if self.windows[index].move_frame(position, top) {
                    self.note_scene_change();
                }
            }
            self.snap_preview = self.snap_zone_at(location).map(|zone| {
                let output = self
                    .layout
                    .output_at(location)
                    .map(|index| self.layout.outputs[index].rect())
                    .unwrap_or_else(|| self.layout.primary().rect());
                zone.rect(output)
            });

            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: Point::from((0.0, 0.0)),
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            return;
        }

        if let Some(Grab::Resize {
            surface,
            edges,
            start_pointer,
            start_position,
            start_content,
        }) = self.grab.clone()
        {
            let dx = (location.x - start_pointer.x).round() as i32;
            let dy = (location.y - start_pointer.y).round() as i32;
            let start = Rectangle::new(start_position, start_content);
            if let Some(index) = self.index_of(&surface) {
                let top = self.work_area_for_window(index).loc.y;
                let geometry = edges.drag(
                    start,
                    dx,
                    dy.max(top - start_position.y),
                    (320, 200).into(),
                    (i32::MAX, i32::MAX).into(),
                );
                let window = self.windows[index].xdg_mut();
                window.maximized = false;
                window.set_geometry(geometry.loc, geometry.size, window.decorated(), true);
                window.toplevel.with_pending_state(|state| {
                    state.size = Some(geometry.size);
                });
                window.toplevel.send_configure();
                info!(
                    id = window.id,
                    width = geometry.size.w,
                    height = geometry.size.h,
                    "resizing window"
                );
                return;
            }
            if let Some(index) = self.x11_index_of(&surface) {
                let top = self.work_area_for_output(self.windows[index].output).loc.y;
                let window = self.windows[index].x11_mut();
                let min = window.x11.min_size().unwrap_or_else(|| (1, 1).into());
                let max = window
                    .x11
                    .max_size()
                    .unwrap_or_else(|| (i16::MAX as i32, i16::MAX as i32).into());
                let geometry = edges.drag(start, dx, dy.max(top - start_position.y), min, max);
                let content = Rectangle::new(
                    geometry.loc + Point::from((BORDER, FRAME_TOP)),
                    geometry.size,
                );
                if content != window.geometry {
                    match window.x11.configure(content) {
                        Ok(()) => {
                            window.geometry = content;
                            window.position = geometry.loc;
                            self.note_scene_change();
                        }
                        Err(err) => warn!(%err, "resizing an X11 window failed"),
                    }
                }
                return;
            }
        }

        self.snap_preview = None;
        self.update_pointer_focus(location, time);
    }

    pub(super) fn touch_focus(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if let Some((surface, origin, _)) = self.layer_hit(location) {
            return Some((surface, Point::from((origin.x as f64, origin.y as f64))));
        }
        if let Some(index) = self.x11_popup_hit_test(location) {
            let popup = &self.x11_popups[index];
            if let Some(surface) = popup.surface.clone() {
                return Some((surface, popup.geometry.loc.to_f64()));
            }
        }
        if let Some(focus) = self.xdg_popup_hit(location) {
            return Some(focus);
        }
        if let Some((index, Hit::Content)) = self.window_hit(location) {
            let w = &self.windows[index];
            let origin = match w {
                ManagedWindow::Xdg(w) => w.visual_surface_origin(),
                ManagedWindow::X11(w) => w.geometry.loc,
            };
            return Some((w.surface().clone(), origin.to_f64()));
        }
        None
    }

    pub(super) fn average_touch_x(&self) -> Option<f32> {
        if self.touch_points.is_empty() {
            return None;
        }
        let sum: f64 = self.touch_points.values().map(|point| point.x).sum();
        Some((sum / self.touch_points.len() as f64) as f32)
    }

    /// Take the visual state a new workspace gesture should start from.
    ///
    /// If a switch is already animating, the gesture catches it where it is
    /// instead of snapping to either end; the returned `seed` is the signed
    /// displacement that corresponds to that progress, so both touch and
    /// touchpad deltas can be anchored without a jump. The transition is
    /// consumed because the gesture now owns the projection.
    pub(super) fn workspace_gesture_seed(
        &mut self,
        output: usize,
    ) -> (u32, u32, i32, f32, f32, Option<CaughtSwitch>) {
        let width = self.layout.outputs[output].logical_size.w.max(1) as f32;
        if let Some(transition) = self.layout.outputs[output].workspace_transition.take() {
            let progress = transition.progress.position().clamp(0.0, 1.0);
            let direction = transition.direction;
            (
                transition.from,
                transition.to,
                direction,
                progress,
                gesture_seed_delta(direction, progress, width),
                Some(CaughtSwitch {
                    direction,
                    to: transition.to,
                }),
            )
        } else {
            let active = self.active_workspace(output);
            (active, active, 0, 0.0, 0.0, None)
        }
    }

    /// End any client implicit pointer grab and send `wl_pointer.leave` when
    /// the compositor takes ownership of a move or resize grab. Without this,
    /// `ImplicitGrab` keeps delivering synthetic `(0, 0)` motion events to the
    /// client (such as `xwayland-satellite`), breaking CSD / Electron drags.
    pub(super) fn release_pointer_for_compositor_grab(&mut self, time: u32) {
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.unset_grab(self, serial, time);
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location: Point::from((0.0, 0.0)),
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    pub(super) fn start_xdg_move(
        &mut self,
        index: usize,
        location: Point<f64, Logical>,
        time: u32,
    ) {
        if self.windows[index].xdg().fullscreen
            || !self.window_on_active_workspace(self.windows[index].xdg())
        {
            return;
        }
        let index = self.focus_window_at(index);
        if self.windows[index].maximized {
            let old_pos = self.windows[index].position;
            let old_w = self.windows[index].xdg().frame_size().w.max(1);
            let ratio = ((location.x - f64::from(old_pos.x)) / f64::from(old_w)).clamp(0.1, 0.9);
            self.toggle_maximize(index);
            let restored = self.windows[index].xdg();
            let new_w = restored.frame_size().w.max(1);
            let top = self.work_area_for_window(index).loc.y;
            let new_pos = Point::from((
                (location.x - ratio * f64::from(new_w)).round() as i32,
                (location.y as i32 - (FRAME_TOP / 2)).max(top),
            ));
            self.windows[index].move_frame(new_pos, top);
        }
        let window = self.windows[index].xdg();
        let surface = window.surface().clone();
        let offset = Point::from((
            location.x as i32 - window.position.x,
            location.y as i32 - window.position.y,
        ));
        self.drag_velocity = Point::from((0.0, 0.0));
        self.drag_last = Some((location, time));
        self.grab = Some(Grab::Move { surface, offset });
        self.release_pointer_for_compositor_grab(time);
    }

    pub(super) fn start_x11_move(
        &mut self,
        index: usize,
        location: Point<f64, Logical>,
        time: u32,
    ) {
        let window = self.windows[index].x11();
        if window.x11.is_fullscreen() || !self.window_on_active_workspace(window) {
            return;
        }
        let index = self.raise_x11_window(index, false);
        if self.windows[index].maximized {
            let old_pos = self.windows[index].position;
            let old_w = self.x11_frame_rect(self.windows[index].x11()).size.w.max(1);
            let ratio = ((location.x - f64::from(old_pos.x)) / f64::from(old_w)).clamp(0.1, 0.9);
            self.set_x11_maximized(index, false);
            let new_w = self.x11_frame_rect(self.windows[index].x11()).size.w.max(1);
            let top = self.work_area_for_output(self.windows[index].output).loc.y;
            let new_pos = Point::from((
                (location.x - ratio * f64::from(new_w)).round() as i32,
                (location.y as i32 - (FRAME_TOP / 2)).max(top),
            ));
            self.windows[index].move_frame(new_pos, top);
        }
        let window = self.windows[index].x11();
        let surface = window.surface.clone();
        let offset = Point::from((
            location.x as i32 - window.position.x,
            location.y as i32 - window.position.y,
        ));
        self.drag_velocity = Point::from((0.0, 0.0));
        self.drag_last = Some((location, time));
        self.grab = Some(Grab::Move { surface, offset });
        self.release_pointer_for_compositor_grab(time);
    }

    /// A compositor gesture takes priority over a pointer grab. Persist the
    /// dragged window first so ending the drag this way is the same as
    /// releasing the button, then let the gesture take over.
    pub(super) fn interrupt_pointer_grab(&mut self) {
        let dragged = self.grab.as_ref().map(|grab| match grab {
            Grab::Move { surface, .. } | Grab::Resize { surface, .. } => surface.clone(),
        });
        if let Some(surface) = dragged
            && let Some(index) = self.index_of(&surface)
        {
            self.persist_window(index);
        }
        self.grab = None;
        self.snap_preview = None;
    }

    /// Advance the active workspace gesture. `delta` is the signed horizontal
    /// displacement, negative toward the next workspace, measured from the
    /// anchoring point chosen when the gesture began.
    pub(super) fn workspace_gesture_motion(&mut self, delta: f32, time: u32) {
        let count = self.workspace_count as i32;
        let Some(gesture) = self.workspace_gesture.as_mut() else {
            return;
        };
        let width = self.layout.outputs[gesture.output].logical_size.w.max(1) as f32;
        // Instantaneous velocity, not displacement over the whole gesture:
        // a gesture that catches an in-flight switch starts with non-zero
        // progress but zero speed.
        let dt = time.saturating_sub(gesture.last_time).max(1) as f32 / 1000.0;
        gesture.velocity = (delta - gesture.last_delta) / dt;
        gesture.last_delta = delta;
        gesture.last_time = time;
        if let Some(caught) = gesture.caught {
            // Keep the caught pair. Pulling back past the origin would need
            // a third workspace on screen, so it stops there until release.
            let toward = if delta < 0.0 { 1 } else { -1 };
            if delta.abs() < 12.0 || toward != caught.direction {
                gesture.direction = 0;
                gesture.to = gesture.from;
                gesture.progress = 0.0;
            } else {
                gesture.direction = caught.direction;
                gesture.to = caught.to;
                gesture.progress = (delta.abs() / width).clamp(0.0, 1.0);
            }
        } else if delta.abs() < 12.0 {
            gesture.direction = 0;
            gesture.to = gesture.from;
            gesture.progress = 0.0;
        } else {
            let direction = if delta < 0.0 { 1 } else { -1 };
            let candidate = gesture.from as i32 + direction;
            if candidate < 0 || candidate >= count {
                gesture.direction = 0;
                gesture.to = gesture.from;
                gesture.progress = 0.0;
            } else {
                gesture.direction = direction;
                gesture.to = candidate as u32;
                gesture.progress = (delta.abs() / width).clamp(0.0, 1.0);
            }
        }
        self.update_workspace_projection();
    }

    pub(super) fn on_touch_down(&mut self, slot: i32, location: Point<f64, Logical>, time: u32) {
        self.note_input();
        self.touch_points.insert(slot, location);
        if self.locked {
            // Touch belongs to the lock surface only; no workspace swipe.
            return;
        }
        if self.workspace_gesture.is_some() || self.touchpad_swipe.is_some() {
            return;
        }
        if self.touch_points.len() == 3 {
            // A three-finger gesture belongs to the compositor. Cancel the
            // client's touch sequence and any pointer drag before handling it
            // ourselves, so the swipe and the drag cannot both move content.
            let touch = self.touch.clone();
            touch.cancel(self);
            self.touch_client_active = false;
            self.interrupt_pointer_grab();
            let average = self.average_touch_x().unwrap_or(location.x as f32);
            let output = self
                .layout
                .output_at(location)
                .unwrap_or(self.layout.primary);
            let (from, to, direction, progress, seed, caught) = self.workspace_gesture_seed(output);
            self.workspace_gesture = Some(WorkspaceGesture {
                output,
                from,
                to,
                direction,
                progress,
                start_x: average - seed,
                last_delta: seed,
                last_time: time,
                velocity: 0.0,
                caught,
            });
            return;
        }
        let focus = self.touch_focus(location);
        let serial = self.next_serial();
        let touch = self.touch.clone();
        touch.down(
            self,
            focus,
            &TouchDownEventData {
                slot: Some(slot.max(0) as u32).into(),
                location,
                serial,
                time,
            },
        );
        touch.frame(self);
        self.touch_client_active = true;
    }

    pub(super) fn on_touch_motion(&mut self, slot: i32, location: Point<f64, Logical>, time: u32) {
        self.note_input();
        if !self.touch_points.contains_key(&slot) {
            return;
        }
        self.touch_points.insert(slot, location);
        if self.workspace_gesture.is_some() {
            let Some(average) = self.average_touch_x() else {
                return;
            };
            let Some(gesture) = self.workspace_gesture.as_ref() else {
                return;
            };
            let delta = average - gesture.start_x;
            self.workspace_gesture_motion(delta, time);
            return;
        }
        if self.touch_client_active {
            let focus = self.touch_focus(location);
            let touch = self.touch.clone();
            touch.motion(
                self,
                focus,
                &TouchMotionEventData {
                    slot: Some(slot.max(0) as u32).into(),
                    location,
                    time,
                },
            );
            touch.frame(self);
        }
    }

    pub(super) fn on_touch_up(&mut self, slot: i32, time: u32) {
        self.note_input();
        self.touch_points.remove(&slot);
        if self.workspace_gesture.is_some() {
            if self.touch_points.is_empty() {
                self.finish_workspace_gesture(true, Some(time));
            }
            return;
        }
        if self.touch_client_active {
            let serial = self.next_serial();
            let touch = self.touch.clone();
            touch.up(
                self,
                &TouchUpEventData {
                    slot: Some(slot.max(0) as u32).into(),
                    serial,
                    time,
                },
            );
            touch.frame(self);
        }
        if self.touch_points.is_empty() {
            self.touch_client_active = false;
        }
    }

    pub(super) fn on_touch_cancel(&mut self) {
        self.touch_points.clear();
        if self.workspace_gesture.is_some() {
            // Cancelled by the device: settle without inheriting momentum.
            self.finish_workspace_gesture(false, None);
        }
        if self.touch_client_active {
            let touch = self.touch.clone();
            touch.cancel(self);
            self.touch_client_active = false;
        }
    }

    pub(super) fn finish_workspace_gesture(
        &mut self,
        allow_commit: bool,
        release_time: Option<u32>,
    ) {
        let Some(gesture) = self.workspace_gesture.take() else {
            return;
        };
        // The gesture owns the workspace; no drag preview survives it.
        self.snap_preview = None;
        self.grab = None;
        let output = gesture.output;
        let width = self.layout.outputs[output].logical_size.w.max(1) as f32;
        // The gesture's velocity along the direction it is travelling, in
        // logical pixels per second. A finger that stopped before lifting
        // has no momentum left, even though the last update did.
        let directed_velocity = release_time
            .filter(|time| time.saturating_sub(gesture.last_time) <= GESTURE_STALE_MS)
            .map(|_| directed_gesture_velocity(gesture.velocity, gesture.direction))
            .unwrap_or(0.0);
        let commit = workspace_gesture_commits(
            allow_commit && gesture.direction != 0,
            gesture.progress,
            directed_velocity,
        );
        // A gesture that never moved still settles on the workspace it started
        // from. That matters when it caught an in-flight keyboard switch:
        // `active_workspace` was already advanced to the target, and the
        // gesture is what decides whether it stays there.
        let target_workspace = if commit { gesture.to } else { gesture.from };
        if target_workspace != self.active_workspace(output) {
            self.select_workspace(output, target_workspace);
        }
        info!(
            from = gesture.from,
            to = target_workspace,
            commit,
            progress = gesture.progress,
            velocity = gesture.velocity,
            "workspace touch gesture"
        );
        if self.settings.reduce_motion || gesture.direction == 0 {
            self.layout.outputs[output].workspace_transition = None;
        } else {
            // Hand the gesture's momentum to the settle: a flick keeps its
            // speed and a catch-up from an in-flight switch continues from
            // the progress it was caught at.
            let mut progress = Spring::new(SpringConfig::GENTLE, gesture.progress);
            progress.set_velocity(directed_velocity / width);
            progress.set_target(if commit { 1.0 } else { 0.0 });
            self.layout.outputs[output].workspace_transition = Some(WorkspaceTransition {
                from: gesture.from,
                to: gesture.to,
                direction: gesture.direction,
                progress,
            });
        }
        self.update_workspace_projection();
    }

    /// Touchpad pinch: forward to the focused surface through
    /// `pointer-gestures-v1`. The compositor has no zoom of its own, so apps
    /// (image viewers, browsers, maps) decide what the gesture means.
    pub(super) fn on_touchpad_pinch_begin(&mut self, fingers: u32, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_begin(
            self,
            &GesturePinchBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    pub(super) fn on_touchpad_pinch_update(
        &mut self,
        delta: Point<f64, Logical>,
        scale: f64,
        rotation: f64,
        time: u32,
    ) {
        if self.locked {
            return;
        }
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_update(
            self,
            &GesturePinchUpdateEvent {
                time,
                delta,
                scale,
                rotation,
            },
        );
    }

    pub(super) fn on_touchpad_pinch_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_end(
            self,
            &GesturePinchEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    /// Touchpad hold: forward like pinch. A client uses it for a press-and-
    /// hold (context menu, drag lock) without the compositor guessing.
    pub(super) fn on_touchpad_hold_begin(&mut self, fingers: u32, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_hold_begin(
            self,
            &GestureHoldBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    pub(super) fn on_touchpad_hold_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_hold_end(
            self,
            &GestureHoldEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    /// Touchpad swipe. Three or more fingers are the compositor's: horizontal
    /// travel switches workspaces and vertical travel opens or closes the
    /// overview. Fewer fingers are forwarded so apps can interpret them.
    pub(super) fn on_touchpad_swipe_begin(&mut self, fingers: u32, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        if fingers >= 3 {
            // One compositor gesture at a time; a second device cannot start
            // a competing swipe.
            if self.workspace_gesture.is_some() || self.touchpad_swipe.is_some() {
                return;
            }
            self.interrupt_pointer_grab();
            self.touchpad_swipe = Some(TouchpadSwipe {
                output: self.workspace_input_output(),
                fingers,
                dx: 0.0,
                dy: 0.0,
                mode: TouchpadSwipeMode::Undecided,
            });
            return;
        }
        if self.touchpad_swipe.is_some() {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_swipe_begin(
            self,
            &GestureSwipeBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    pub(super) fn on_touchpad_swipe_update(&mut self, dx: f64, dy: f64, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let Some(swipe) = self.touchpad_swipe.as_mut() else {
            let pointer = self.pointer.clone();
            pointer.gesture_swipe_update(
                self,
                &GestureSwipeUpdateEvent {
                    time,
                    delta: Point::from((dx, dy)),
                },
            );
            return;
        };
        swipe.dx += dx;
        swipe.dy += dy;
        if swipe.mode == TouchpadSwipeMode::Undecided
            && swipe.dx.abs().max(swipe.dy.abs()) >= TOUCHPAD_SWIPE_THRESHOLD
        {
            swipe.mode = if swipe.dx.abs() >= swipe.dy.abs() {
                TouchpadSwipeMode::Workspace
            } else {
                TouchpadSwipeMode::Overview
            };
        }
        let (mode, mut horizontal) = (swipe.mode, swipe.dx);
        if mode != TouchpadSwipeMode::Workspace {
            return;
        }
        let started = self.workspace_gesture.is_none();
        if started {
            let output = self
                .touchpad_swipe
                .as_ref()
                .map_or(self.layout.primary, |swipe| swipe.output);
            let (from, to, direction, progress, seed, caught) = self.workspace_gesture_seed(output);
            horizontal += seed as f64;
            if let Some(swipe) = self.touchpad_swipe.as_mut() {
                swipe.dx = horizontal;
            }
            self.workspace_gesture = Some(WorkspaceGesture {
                output,
                from,
                to,
                direction,
                progress,
                start_x: 0.0,
                last_delta: horizontal as f32,
                last_time: time,
                velocity: 0.0,
                caught,
            });
        }
        // The first update only anchors the seeded progress; later updates
        // carry real velocity into the gesture.
        self.workspace_gesture_motion(horizontal as f32, time);
        if started && let Some(gesture) = self.workspace_gesture.as_ref() {
            info!(
                from = gesture.from,
                to = gesture.to,
                direction = gesture.direction,
                progress = gesture.progress,
                caught = gesture.caught.is_some(),
                fingers = self
                    .touchpad_swipe
                    .as_ref()
                    .map(|swipe| swipe.fingers)
                    .unwrap_or_default(),
                "touchpad workspace swipe begins"
            );
        }
    }

    pub(super) fn on_touchpad_swipe_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        if let Some(swipe) = self.touchpad_swipe.take() {
            match swipe.mode {
                TouchpadSwipeMode::Workspace => {
                    self.finish_workspace_gesture(!cancelled, (!cancelled).then_some(time))
                }
                TouchpadSwipeMode::Overview if !cancelled => {
                    // Up opens when closed, down closes when open. A swipe in
                    // the direction that would overshoot does nothing.
                    let open = swipe.dy <= -TOUCHPAD_SWIPE_COMMIT && !self.overview;
                    let close = swipe.dy >= TOUCHPAD_SWIPE_COMMIT && self.overview;
                    if open || close {
                        self.toggle_overview_on(if close {
                            self.overview_output
                        } else {
                            swipe.output
                        });
                    }
                }
                _ => {}
            }
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_swipe_end(
            self,
            &GestureSwipeEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    pub(super) fn on_pointer_button(&mut self, button: u32, state: ButtonState, time: u32) {
        self.note_input();
        const BTN_LEFT: u32 = 0x110;
        let location = self.pointer_location;
        self.last_input_at = Instant::now();
        // Any input wakes the display before the button reaches a window, so
        // the click that wakes the screen does not also click what is under
        // the pointer.
        if self.display_blanked && state == ButtonState::Pressed {
            self.unblank_display();
            return;
        }

        if state == ButtonState::Released && self.switcher_buttons.remove(&button) {
            return;
        }
        if self.switcher.is_some() {
            if state == ButtonState::Pressed {
                self.switcher_buttons.insert(button);
                if button == BTN_LEFT {
                    self.switcher_click(location);
                }
            }
            return;
        }

        if self.locked {
            // The lock UI owns every button; nothing reaches a window, the
            // shell panel or the compositor's own grabs.
            self.update_locked_focus(time);
            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.button(
                self,
                &ButtonEvent {
                    serial,
                    time,
                    button,
                    state,
                },
            );
            pointer.frame(self);
            return;
        }

        if self.popup_grabs.iter().any(|grab| !grab.has_ended())
            || self.xdg_popup_hit(location).is_some()
        {
            // Do not replace the menu grab with a toplevel's implicit grab,
            // or an outside click will neither dismiss nor reach the menu.
            self.update_pointer_focus(location, time);
            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.button(
                self,
                &ButtonEvent {
                    serial,
                    time,
                    button,
                    state,
                },
            );
            pointer.frame(self);
            return;
        }

        if self.dnd_active {
            // The drag grab owns the pointer until the release. Handling a
            // stray press as a new click would replace the grab and strand
            // the source.
            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.button(
                self,
                &ButtonEvent {
                    serial,
                    time,
                    button,
                    state,
                },
            );
            pointer.frame(self);
            return;
        }

        if self.overview
            && button == BTN_LEFT
            && (self.overview_drag.is_some()
                || self.layout.outputs[self.overview_output].contains(location))
            && self.grab.is_none()
        {
            match state {
                ButtonState::Pressed => {
                    // A press on a miniature starts a drag; the release decides
                    // between "moved to another column" and "focused it". A
                    // press anywhere else in a column switches to that
                    // workspace, which is the design's "click a column to
                    // switch"; outside the columns it closes the overview.
                    if let Some(slot) = self.overview_card_at(location) {
                        self.overview_selected = slot;
                        let card = self.overview_cards().into_iter().nth(slot);
                        if let Some(card) = card {
                            let offset = Point::from((
                                location.x - f64::from(card.card.loc.x),
                                location.y - f64::from(card.card.loc.y),
                            ));
                            self.overview_drag = Some(OverviewDrag {
                                id: card.id,
                                column: card.column,
                                offset,
                                at: location,
                                moved: false,
                            });
                        }
                    } else if let Some(column) = self.overview_column_at(location) {
                        self.switch_workspace_on(self.overview_output, column as u32);
                        self.overview = false;
                        self.overview_progress.set_target(0.0);
                        if self.settings.reduce_motion {
                            self.overview_progress.snap_to(0.0);
                        }
                    } else {
                        self.toggle_overview_on(self.overview_output);
                    }
                }
                ButtonState::Released => {
                    if let Some(drag) = self.overview_drag.take() {
                        if drag.moved {
                            // The drop column is the one under the pointer at
                            // release, not the one it started in.
                            if let Some(target) = self.overview_column_at(location) {
                                self.move_window_by_id_to_workspace(drag.id, target as u32);
                            }
                        } else {
                            self.activate_overview_selection();
                        }
                    }
                }
            }
            return;
        }

        let mut x11_click = false;
        // The surface a left press landed on, if any. After the press has
        // done its focus/raise work, the implicit grab is installed with the
        // same serial the button event carries, so a client's `start_drag`
        // (which quotes the press serial) is accepted.
        let mut pressed_focus = None;
        let layer_under_pointer = self.layer_hit(location);
        if state == ButtonState::Pressed {
            let outside_calendar = self
                .layers
                .iter()
                .any(|layer| layer.namespace == "aurora-calendar" && layer.configured)
                && !self.layers.iter().any(|layer| {
                    (layer.namespace == "aurora-calendar"
                        || layer.namespace.starts_with("aurora-ribbon"))
                        && layer_under_pointer
                            .as_ref()
                            .is_some_and(|(surface, _, _)| surface == layer.surface.wl_surface())
                });
            if outside_calendar {
                self.send_shell_event(ShellEvent::DismissCalendar);
            }
            if layer_under_pointer.is_some() {
                self.update_pointer_focus(location, time);
            }
        }
        // A left press on an X11 popup belongs to the popup surface: the
        // window underneath must not be raised, focused or dragged. Layer
        // surfaces are checked first so the shell panel keeps priority, and
        // the pointer focus installs the implicit grab like any other client.
        if button == BTN_LEFT
            && state == ButtonState::Pressed
            && self.layer_hit(location).is_none()
            && let Some(index) = self.x11_popup_hit_test(location)
        {
            // X11 menus rely on an X grab inside XWayland; that can only route
            // keys while the owning toplevel has the compositor's keyboard
            // focus. An override-redirect window is never focused directly.
            let parent = self.x11_popups[index].x11.is_transient_for();
            if let Some(parent) = parent
                && let Some(window_index) = self
                    .windows
                    .find_x11(|window| window.x11.window_id() == parent)
                && self.active_id() != Some(self.windows[window_index].id)
            {
                self.focus_x11(window_index);
            }
            pressed_focus = self.update_pointer_focus(location, time);
            x11_click = true;
        }
        if !x11_click
            && layer_under_pointer.is_none()
            && button == BTN_LEFT
            && state == ButtonState::Pressed
            && let Some(index) = self.x11_hit_test(location)
        {
            if self.keyboard.modifier_state().logo {
                self.start_x11_move(index, location, time);
                return;
            }
            // A click on the parent must still let XWayland raise its dialogs.
            let index = self.raise_x11_window(index, false);
            if let Some(edges) = self.x11_resize_edges(index, location) {
                let window = self.windows[index].x11();
                self.grab = Some(Grab::Resize {
                    surface: window.surface.clone(),
                    edges,
                    start_pointer: location,
                    start_position: window.position,
                    start_content: window.geometry.size,
                });
                return;
            }
            let (position, fullscreen) = {
                let window = self.windows[index].x11();
                (window.position, window.x11.is_fullscreen())
            };
            let point: Point<i32, Logical> =
                Point::from((location.x.floor() as i32, location.y.floor() as i32));
            if !fullscreen && point.y < position.y + FRAME_TOP {
                let window = self.windows[index].x11();
                let layout =
                    titlebar::layout(position.x, position.y, self.x11_frame_rect(window).size.w);
                if let Some(control) = titlebar::Control::ALL.into_iter().find(|control| {
                    let cell = layout.controls[control.index()].cell;
                    (cell.x..cell.right()).contains(&(point.x as f32))
                        && (cell.y..cell.bottom()).contains(&(point.y as f32))
                }) {
                    match control {
                        titlebar::Control::Fullscreen => self.set_x11_fullscreen(index, true),
                        titlebar::Control::Maximize => {
                            self.set_x11_maximized(index, !window.maximized)
                        }
                        titlebar::Control::Close => {
                            if let Err(err) = window.x11.close() {
                                warn!(%err, "closing an X11 window failed");
                            }
                        }
                        titlebar::Control::Minimize => {
                            if let Err(err) = window.x11.set_suspended(true) {
                                warn!(%err, "minimizing an X11 window failed");
                            } else {
                                let _ = window.x11.set_activated(false);
                                let output = window.output;
                                self.windows[..=index].rotate_right(1);
                                self.sync_x11_stack();
                                self.focus_workspace(output);
                            }
                        }
                    }
                    self.note_scene_change();
                    self.shell_dirty = true;
                    return;
                }
                // The titlebar is the move handle for X11 windows.
                self.start_x11_move(index, location, time);
                return;
            }
            pressed_focus = self.update_pointer_focus(location, time);
            x11_click = true;
        }

        if !x11_click
            && layer_under_pointer.is_none()
            && button == BTN_LEFT
            && state == ButtonState::Pressed
            && let Some((index, hit)) = self.hit_test(location)
        {
            if self.keyboard.modifier_state().logo && hit != Hit::None {
                self.start_xdg_move(index, location, time);
                return;
            }
            let index = self.focus_window_at(index);
            match hit {
                Hit::Close => {
                    self.begin_close(index);
                    self.grab = None;
                    return;
                }
                Hit::Maximize => {
                    self.toggle_maximize(index);
                    self.grab = None;
                    return;
                }
                Hit::Minimize => {
                    self.begin_minimize(index);
                    self.grab = None;
                    return;
                }
                Hit::Fullscreen => {
                    // The titlebar's fullscreen button toggles, so a second
                    // click leaves fullscreen instead of re-entering it. While
                    // fullscreen the titlebar is not drawn, so the button is
                    // unreachable then; F11 and Escape cover the way back.
                    self.set_fullscreen(index, true);
                    self.grab = None;
                    return;
                }
                Hit::Resize(edges) => {
                    let window = self.windows[index].xdg();
                    self.grab = Some(Grab::Resize {
                        surface: window.surface().clone(),
                        edges,
                        start_pointer: location,
                        start_position: window.position,
                        start_content: window.content_size,
                    });
                    self.snap_preview = None;
                    return;
                }
                Hit::Titlebar => {
                    let surface = self.windows[index].xdg().surface().clone();
                    let now = Instant::now();
                    let double_click =
                        self.last_title_click
                            .as_ref()
                            .is_some_and(|(last_surface, last_time)| {
                                last_surface.id() == surface.id()
                                    && now.duration_since(*last_time) < Duration::from_millis(400)
                            });
                    if double_click {
                        self.last_title_click = None;
                        self.toggle_maximize(index);
                        self.grab = None;
                        return;
                    }
                    self.last_title_click = Some((surface, now));
                    self.start_xdg_move(index, location, time);
                    return;
                }
                Hit::Content => {
                    pressed_focus = self.update_pointer_focus(location, time);
                }
                Hit::None => {}
            }
        }

        let serial = self.next_serial();
        if let Some((surface, origin)) = pressed_focus {
            // One serial for both the grab and the button event: the client
            // quotes the button serial in `wl_data_device.start_drag`, and
            // Smithay accepts it only while a grab with that serial is active.
            let pointer = self.pointer.clone();
            pointer.set_grab(
                self,
                ImplicitGrab {
                    start: PointerGrabStartData {
                        focus: Some((surface, origin)),
                        button,
                        location,
                    },
                },
                serial,
                Focus::Keep,
            );
        }
        let pointer = self.pointer.clone();
        pointer.button(
            self,
            &ButtonEvent {
                serial,
                time,
                button,
                state,
            },
        );
        pointer.frame(self);

        if state == ButtonState::Released {
            if let Some(Grab::Move { surface, .. }) = self.grab.clone()
                && let Some(index) = self.windows.iter().position(|w| w.surface() == &surface)
            {
                // The pointer can reach the new output before the left edge.
                let old = self.windows[index].output;
                let output = self.layout.output_at(location).unwrap_or(old);
                let area = if self.windows[index].maximized {
                    self.maximized_area(output)
                } else {
                    self.work_area_for_output(output)
                };
                let frame = match &self.windows[index] {
                    ManagedWindow::Xdg(w) => w.frame_size(),
                    ManagedWindow::X11(w) => self.x11_frame_rect(w).size,
                };
                let position = session::clamp_frame(self.windows[index].position, frame, area);
                if self.windows[index].move_frame(position, area.loc.y) {
                    if old != output {
                        self.layout.outputs[old].output.leave(&surface);
                        self.windows[index].output = output;
                        self.windows[index].workspace = self.active_workspace(output);
                        self.announce_surface_output(&surface, output);
                        self.sync_x11_stack();
                        self.shell_dirty = true;
                    }
                    if let Some(zone) = self.snap_zone_at(location) {
                        if matches!(self.windows[index], ManagedWindow::Xdg(_)) {
                            self.hand_off_drag_velocity(index, time);
                        }
                        self.apply_snap(index, zone);
                    }
                }
            }
            // A finished drag or resize is the moment worth persisting.
            if let Some(surface) = self
                .grab
                .as_ref()
                .map(|grab| match grab {
                    Grab::Move { surface, .. } | Grab::Resize { surface, .. } => surface.clone(),
                })
                .or_else(|| self.active.clone())
                && let Some(index) = self.index_of(&surface)
            {
                self.persist_window(index);
            }
            self.snap_preview = None;
            self.grab = None;
            self.drag_last = None;
        }
    }

    pub(super) fn handle_snap_shortcut(&mut self, keycode: u32) -> bool {
        if (10..=13).contains(&keycode) {
            self.switch_workspace(keycode - 10);
            return true;
        }

        let Some(index) = self
            .windows
            .iter()
            .position(|w| Some(w.surface()) == self.active.as_ref())
        else {
            return false;
        };
        match keycode {
            113 => {
                self.apply_snap(index, SnapZone::Left);
                true
            }
            114 => {
                self.apply_snap(index, SnapZone::Right);
                true
            }
            111 => {
                self.apply_snap(index, SnapZone::Top);
                true
            }
            116 => {
                if self.windows[index].maximized {
                    self.toggle_maximize(index);
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn handle_winit_event(&mut self, event: WinitEvent) {
        match event {
            WinitEvent::CloseRequested => self.exit_requested = true,
            // A resize, a focus change or an expose means the host window
            // content is stale even though no client or animation changed.
            WinitEvent::Focus(false) => self.finish_switcher(false),
            WinitEvent::Resized { .. } | WinitEvent::Redraw | WinitEvent::Focus(true) => {
                self.note_scene_change();
            }
            WinitEvent::Input(InputEvent::Keyboard { event }) => {
                self.handle_key_event(event.key_code(), event.state());
            }
            WinitEvent::Input(InputEvent::PointerMotionAbsolute { event }) => {
                let location = Point::from((event.x(), event.y()));
                let time = (event.time() / 1000) as u32;
                self.on_pointer_motion(location, time);
            }
            WinitEvent::Input(InputEvent::PointerButton { event }) => {
                let time = (event.time() / 1000) as u32;
                self.on_pointer_button(event.button_code(), event.state(), time);
            }
            WinitEvent::Input(InputEvent::PointerAxis { event }) => {
                self.handle_pointer_axis(event);
            }
            WinitEvent::Input(InputEvent::TouchDown { event }) => {
                let slot = i32::from(event.slot());
                let location = event.position_transformed(self.output_size());
                let time = (event.time() / 1000) as u32;
                self.on_touch_down(slot, location, time);
            }
            WinitEvent::Input(InputEvent::TouchMotion { event }) => {
                let slot = i32::from(event.slot());
                let location = event.position_transformed(self.output_size());
                let time = (event.time() / 1000) as u32;
                self.on_touch_motion(slot, location, time);
            }
            WinitEvent::Input(InputEvent::TouchUp { event }) => {
                let slot = i32::from(event.slot());
                let time = (event.time() / 1000) as u32;
                self.on_touch_up(slot, time);
            }
            WinitEvent::Input(InputEvent::TouchCancel { event }) => {
                let _ = event.slot();
                self.on_touch_cancel();
            }
            _ => {}
        }
    }

    /// Route one physical key through the seat, including Aurora's compositor
    /// shortcuts. Shared by winit and the libinput/DRM backend.
    pub(super) fn handle_key_event(&mut self, keycode: Keycode, key_state: KeyState) {
        self.note_input();
        // A key wakes a blanked display and is consumed: the keystroke that
        // wakes the screen must not also type into whatever has focus.
        if self.display_blanked {
            self.unblank_display();
            if key_state == KeyState::Pressed {
                return;
            }
        }
        self.last_input_at = Instant::now();
        let serial = self.next_serial();
        let keyboard = self.keyboard.clone();
        self.guard_ime();
        let hit = keyboard.input::<(), _>(self, keycode, key_state, serial, 0, |state, mods, _| {
            let code: u32 = keycode.into();
            if key_state == KeyState::Released && state.switcher_keys.remove(&code) {
                return FilterResult::Intercept(());
            }
            if state.locked {
                // No shortcut may escape the lock screen; the digits only
                // matter for the lock UI itself, which is a Wayland client.
                return FilterResult::Forward;
            }
            if key_state == KeyState::Released && state.switcher.is_some() && !mods.alt {
                state.finish_switcher(true);
                return FilterResult::Forward;
            }
            if key_state == KeyState::Pressed
                && mods.alt
                && !mods.ctrl
                && !mods.logo
                && code == 23
                && !state.overview
                && !state.dnd_active
                && !state.popup_grabs.iter().any(|grab| !grab.has_ended())
            {
                state.move_switcher(mods.shift);
                state.switcher_keys.insert(code);
                return FilterResult::Intercept(());
            }
            if key_state == KeyState::Pressed && state.switcher.is_some() {
                state.switcher_keys.insert(code);
                match code {
                    9 => state.finish_switcher(false),
                    36 | 104 => state.finish_switcher(true),
                    113 => state.move_switcher(true),
                    114 => state.move_switcher(false),
                    _ => {}
                }
                return FilterResult::Intercept(());
            }
            if key_state == KeyState::Pressed && state.overview {
                match code {
                    9 => state.toggle_overview_on(state.overview_output),
                    36 => state.activate_overview_selection(),
                    113 | 111 => state.move_overview_selection(-1),
                    114 | 116 => state.move_overview_selection(1),
                    _ => {}
                }
                return FilterResult::Intercept(());
            }
            // Escape abandons a client drag before it reaches the focused
            // window: the drag owns the pointer, so the key would otherwise
            // type into the source while the icon kept following the cursor.
            if key_state == KeyState::Pressed && code == 9 && state.dnd_active {
                state.cancel_dnd();
                return FilterResult::Intercept(());
            }
            if state.shortcuts_inhibited() {
                return FilterResult::Forward;
            }
            // B28 (`developer-guide.md` §5.5): F11 (xkb 95) and Super+F (xkb 41)
            // always leave fullscreen (except the live-ISO installer kiosk).
            // Escape (xkb 9) only leaves fullscreen for first-party Aurora apps
            // (`org.aurora.*`), so third-party games and browsers receive Escape.
            if key_state == KeyState::Pressed
                && !state.installer_kiosk
                && let Some(index) = state.fullscreen_window()
            {
                let universal = code == 95 || (mods.logo && code == 41);
                let first_party_esc =
                    code == 9 && state.windows[index].app_id.starts_with("org.aurora.");
                if universal || first_party_esc {
                    state.set_fullscreen(index, false);
                    return FilterResult::Intercept(());
                }
            }
            if key_state == KeyState::Pressed
                && mods.ctrl
                && (mods.alt || mods.logo)
                && matches!(code, 113 | 114)
            {
                let output = state.workspace_input_output();
                let index = state.active_workspace(output);
                let index = if code == 113 {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                state.switch_workspace_on(output, index);
                return FilterResult::Intercept(());
            }
            if key_state == KeyState::Pressed && mods.logo {
                // Super+Alt+D opens the ribbon clock without a pointer (evdev 32 + 8).
                if mods.alt && !mods.ctrl && code == 40 {
                    state.send_shell_event(ShellEvent::ToggleCalendar);
                    return FilterResult::Intercept(());
                }
                if state.handle_snap_shortcut(code) {
                    return FilterResult::Intercept(());
                }
                if code == 65 {
                    state.send_shell_event(ShellEvent::ToggleLauncher);
                    return FilterResult::Intercept(());
                }
                if code == 23 {
                    state.toggle_overview();
                    return FilterResult::Intercept(());
                }
                // Super+L locks the session, matching the Windows shortcut.
                if code == 46 {
                    state.request_session_lock();
                    return FilterResult::Intercept(());
                }
                // Super+A opens quick settings (evdev 30 + 8).
                if code == 38 {
                    state.send_shell_event(ShellEvent::ToggleControlCentre);
                    return FilterResult::Intercept(());
                }
                // Super+N opens the notification pane, the shortcut the
                // design lists for the bell. Evdev 49 is `n`.
                if code == 57 {
                    state.send_shell_event(ShellEvent::ToggleSmartCentre);
                    return FilterResult::Intercept(());
                }
                // Super+V opens the clipboard history. The clipboard is one of
                // the few things a compositor is the only component able to
                // read, so the popover is the shell's and this is the key that
                // reaches it. Evdev 47 maps to XKB 55 for `v`.
                if code == 55 {
                    state.send_shell_event(ShellEvent::ToggleClipboard);
                    return FilterResult::Intercept(());
                }
            }
            // The media keys. They are handled by the shell, which owns the
            // level caches and the OSD, so the compositor only maps the keycode
            // and forwards the intent. Intercepting them here is also what
            // stops a focused video player from acting on the same press: the
            // design has one volume, and it is the system's.
            //
            // xkb keycodes are evdev + 8, so these are the XF86 keys as the
            // kernel numbers them + 8.
            if key_state == KeyState::Pressed
                && let Some(key) = media_key(code)
            {
                state.send_shell_event(ShellEvent::MediaKey { key });
                return FilterResult::Intercept(());
            }
            FilterResult::Forward
        });
        if hit.is_none() {
            self.observe_ime_key(keycode, key_state);
        }
    }

    /// Note that an input event asks for the next frame.
    pub(super) fn note_input(&mut self) {
        self.input_since_frame = true;
        self.pointer_only = false;
    }
}

#[cfg(test)]
mod gesture_tests {
    use super::*;

    #[test]
    fn the_wallpaper_trails_the_workspace_slide_by_thirty_pixels() {
        // The design's motion table: the content moves a whole output width,
        // the wallpaper 30 px. At rest it is exactly at zero, so a settled
        // workspace has no offset to leave behind.
        assert_eq!(workspace_parallax(1, 0.0), 0);
        assert_eq!(workspace_parallax(-1, 0.0), 0);
        // Halfway through, the wallpaper has moved half its 30 px.
        assert_eq!(workspace_parallax(1, 0.5), -15);
        assert_eq!(workspace_parallax(-1, 0.5), 15);
        // Fully across, it has moved its whole allowance.
        assert_eq!(workspace_parallax(1, 1.0), -30);
        assert_eq!(workspace_parallax(-1, 1.0), 30);
    }

    #[test]
    fn the_wallpaper_parallax_never_exceeds_its_allowance() {
        // A spring overshoot must not push the wallpaper further than the
        // design's 30 px, and a negative progress (a caught gesture) must not
        // move it the wrong way.
        assert_eq!(workspace_parallax(1, 1.4), -30);
        assert_eq!(workspace_parallax(1, -0.5), 0);
        assert_eq!(workspace_parallax(-1, 2.0), 30);
        assert_eq!(workspace_parallax(0, 0.7), 0, "no direction, no movement");
    }

    #[test]
    fn a_reversing_flick_does_not_commit() {
        // Moving back toward the current workspace has negative directed
        // velocity even when the raw speed is high.
        assert!(!workspace_gesture_commits(true, 0.2, -900.0));
        // Past the distance threshold a fast reversal still cancels.
        assert!(!workspace_gesture_commits(true, 0.6, -900.0));
        assert!(workspace_gesture_commits(true, 0.6, 100.0));
    }

    #[test]
    fn progress_or_a_forward_flick_commits() {
        assert!(workspace_gesture_commits(true, 0.05, 800.0));
        assert!(workspace_gesture_commits(true, 0.3, 0.0));
        assert!(!workspace_gesture_commits(true, 0.1, 100.0));
        // A cancelled gesture never commits, however far it travelled.
        assert!(!workspace_gesture_commits(false, 0.9, 2000.0));
    }

    #[test]
    fn seed_delta_is_opposite_to_the_gesture_direction() {
        assert_eq!(gesture_seed_delta(1, 0.5, 1000.0), -500.0);
        assert_eq!(gesture_seed_delta(-1, 0.5, 1000.0), 500.0);
        assert_eq!(gesture_seed_delta(1, 0.0, 1000.0), 0.0);
    }

    #[test]
    fn directed_velocity_flips_with_the_direction() {
        // Finger moving left: negative delta velocity, direction 1.
        assert_eq!(directed_gesture_velocity(-800.0, 1), 800.0);
        assert_eq!(directed_gesture_velocity(800.0, -1), 800.0);
        assert_eq!(directed_gesture_velocity(800.0, 1), -800.0);
    }
}
