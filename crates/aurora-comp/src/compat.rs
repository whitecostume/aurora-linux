//! Round 5 (A6) third-party application compatibility protocols:
//! - `wp_security_context_manager_v1` (kernel-unforgeable sandbox identity)
//! - `zwp_idle_inhibit_manager_v1` (prevent blank/suspend while video/game runs)
//! - `xdg_activation_v1` (cross-client window focus/raise activation)
//! - `zwp_pointer_constraints_v1` + `zwp_relative_pointer_manager_v1` (games/3D)
//! - `zwp_primary_selection_device_manager_v1` (middle-click paste)
//! - `ext_data_control_manager_v1` (trusted clipboard managers alongside wlr-data-control)
//! - `zxdg_exporter_v2` / `zxdg_importer_v2` (cross-window modal/transient dialogs)
//! - `zwp_keyboard_shortcuts_inhibit_manager_v1` (fullscreen games/VMs)
//! - `zwp_tablet_manager_v2` (drawing tablets / styluses)

use super::*;
use smithay::{
    delegate_ext_data_control, delegate_idle_inhibit, delegate_keyboard_shortcuts_inhibit,
    delegate_pointer_constraints, delegate_primary_selection, delegate_relative_pointer,
    delegate_security_context, delegate_tablet_manager, delegate_xdg_activation,
    delegate_xdg_foreign,
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::calloop::EventLoop,
    wayland::{
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState,
            KeyboardShortcutsInhibitor,
        },
        pointer_constraints::{
            PointerConstraint, PointerConstraintsHandler, PointerConstraintsState,
            with_pointer_constraint,
        },
        relative_pointer::RelativePointerManagerState,
        security_context::{
            SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
            SecurityContextState,
        },
        selection::{
            ext_data_control::{
                DataControlHandler as ExtDataControlHandler,
                DataControlState as ExtDataControlState,
            },
            primary_selection::{PrimarySelectionHandler, PrimarySelectionState},
        },
        tablet_manager::TabletManagerState,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
    },
};

pub(super) struct Compat {
    #[allow(dead_code)]
    security_context: SecurityContextState,
    sec_loop: EventLoop<'static, Vec<(UnixStream, SecurityContext)>>,
    #[allow(dead_code)]
    idle_inhibit: IdleInhibitManagerState,
    idle_inhibitors: Vec<WlSurface>,
    xdg_activation: XdgActivationState,
    #[allow(dead_code)]
    pointer_constraints: PointerConstraintsState,
    #[allow(dead_code)]
    relative_pointer: RelativePointerManagerState,
    primary_selection: PrimarySelectionState,
    ext_data_control: ExtDataControlState,
    xdg_foreign: XdgForeignState,
    keyboard_shortcuts_inhibit: KeyboardShortcutsInhibitState,
    shortcut_inhibitors: Vec<KeyboardShortcutsInhibitor>,
    #[allow(dead_code)]
    tablet_manager: TabletManagerState,
}

impl Compat {
    pub(super) fn new(dh: &DisplayHandle) -> Self {
        let security_context =
            SecurityContextState::new::<App, _>(dh, |client| !trust::sandboxed_client(client));
        let sec_loop = EventLoop::try_new().expect("creating security-context calloop");
        let idle_inhibit = IdleInhibitManagerState::new::<App>(dh);
        let xdg_activation = XdgActivationState::new::<App>(dh);
        let pointer_constraints = PointerConstraintsState::new::<App>(dh);
        let relative_pointer = RelativePointerManagerState::new::<App>(dh);
        let primary_selection = PrimarySelectionState::new::<App>(dh);
        let ext_data_control = ExtDataControlState::new::<App, _>(
            dh,
            Some(&primary_selection),
            trust::trusted_clipboard_client,
        );
        let xdg_foreign = XdgForeignState::new::<App>(dh);
        let keyboard_shortcuts_inhibit = KeyboardShortcutsInhibitState::new::<App>(dh);
        let tablet_manager = TabletManagerState::new::<App>(dh);
        Self {
            security_context,
            sec_loop,
            idle_inhibit,
            idle_inhibitors: Vec::new(),
            xdg_activation,
            pointer_constraints,
            relative_pointer,
            primary_selection,
            ext_data_control,
            xdg_foreign,
            keyboard_shortcuts_inhibit,
            shortcut_inhibitors: Vec::new(),
            tablet_manager,
        }
    }

    /// Epoll fd for `wp_security_context_v1` listener sockets so the DRM loop
    /// wakes immediately when a sandboxed client (such as a Flatpak) connects.
    pub(super) fn security_context_wake_fd(&self) -> std::io::Result<OwnedFd> {
        use std::os::fd::AsFd;
        self.sec_loop.as_fd().try_clone_to_owned()
    }

    /// Pump any client connections arriving on `wp_security_context_v1`
    /// listener sockets and tag them with their unforgeable `SecurityContext`.
    pub(super) fn accept_security_clients(&mut self, dh: &DisplayHandle) {
        let mut accepted = Vec::new();
        let _ = self.sec_loop.dispatch(Some(Duration::ZERO), &mut accepted);
        let mut dh = dh.clone();
        for (stream, context) in accepted {
            let state = Arc::new(ClientState::for_security_context(&stream, context));
            if let Err(err) = dh.insert_client(stream, state) {
                warn!(%err, "failed to insert security-context Wayland client");
            }
        }
    }

    /// True while any alive surface holds an active `zwp_idle_inhibitor_v1`.
    pub(super) fn has_active_idle_inhibitor(&mut self) -> bool {
        self.idle_inhibitors.retain(|s| s.is_alive());
        !self.idle_inhibitors.is_empty()
    }

    /// True when the focused surface holds an active keyboard shortcuts inhibitor.
    pub(super) fn shortcuts_inhibited_for(&mut self, surface: &WlSurface) -> bool {
        self.shortcut_inhibitors
            .retain(|inh| inh.wl_surface().is_alive());
        self.shortcut_inhibitors
            .iter()
            .any(|inh| inh.is_active() && inh.wl_surface() == surface)
    }
}

impl App {
    fn focused_surface_origin(&self, surface: &WlSurface) -> Point<f64, Logical> {
        let mut offset = Point::<i32, Logical>::from((0, 0));
        let mut root = surface.clone();
        while let Some(parent) = smithay::wayland::compositor::get_parent(&root) {
            offset += with_states(&root, |states| {
                states
                    .cached_state
                    .get::<smithay::wayland::compositor::SubsurfaceCachedState>()
                    .current()
                    .location
            });
            root = parent;
        }
        if let Some(window) = self.windows.iter().find(|w| w.surface() == &root) {
            let pt = match window {
                ManagedWindow::Xdg(w) => w.visual_surface_origin(),
                ManagedWindow::X11(w) => w.geometry.loc,
            };
            return (pt + offset).to_f64();
        }
        if let Some(layer) = self.layers.iter().find(|l| l.surface.wl_surface() == &root) {
            return (layer.position + offset).to_f64();
        }
        Point::from((0.0, 0.0))
    }

    /// Emit `zwp_relative_pointer_v1` motion deltas and enforce any active
    /// `zwp_pointer_constraints_v1` lock/confinement on the focused surface.
    pub(super) fn apply_pointer_compat(
        &mut self,
        prev: Point<f64, Logical>,
        location: Point<f64, Logical>,
        time: u32,
    ) -> Point<f64, Logical> {
        let delta = location - prev;
        let pointer = self.pointer.clone();
        if let Some(focus) = pointer.current_focus() {
            let surface_origin = self.focused_surface_origin(&focus);
            if delta.x != 0.0 || delta.y != 0.0 {
                let event = RelativeMotionEvent {
                    delta,
                    delta_unaccel: delta,
                    utime: u64::from(time) * 1000,
                };
                pointer.relative_motion(self, Some((focus.clone(), surface_origin)), &event);
            }
            let mut next = location;
            with_pointer_constraint(&focus, &pointer, |constraint| {
                let Some(constraint) = constraint else {
                    return;
                };
                if !constraint.is_active() {
                    constraint.activate();
                }
                match &*constraint {
                    PointerConstraint::Locked(_) => {
                        next = prev;
                    }
                    PointerConstraint::Confined(confined) => {
                        if let Some(region) = confined.region() {
                            let local = Point::from((
                                (location.x - surface_origin.x).round() as i32,
                                (location.y - surface_origin.y).round() as i32,
                            ));
                            if !region.contains(local) {
                                next = prev;
                            }
                        }
                    }
                }
            });
            return next;
        }
        location
    }

    pub(super) fn report_power_failure(&mut self) {
        let lang = self.settings.language;
        self.send_shell_event(ShellEvent::Notification {
            title: aurora_i18n::common::text(lang, aurora_i18n::common::Key::PowerActionFailed),
            body: l10n::text(lang, l10n::Key::CompPowerFailedBody),
            app_id: String::new(),
            icon: String::new(),
            notification_id: String::new(),
            actions: Vec::new(),
        });
    }

    pub(super) fn invoke_notification_action(
        &mut self,
        app_id: &str,
        notification_id: &str,
        action_id: &str,
    ) {
        info!(%app_id, %notification_id, %action_id, "notification action invoked");
        if !app_id.is_empty()
            && let Some(id) = self
                .windows
                .iter()
                .find(|w| w.app_id == app_id)
                .map(|w| w.id)
        {
            self.apply_shell_command(ShellCommand::Activate { id });
        }
    }

    pub(super) fn shortcuts_inhibited(&mut self) -> bool {
        if self.locked || self.overview || self.switcher.is_some() {
            return false;
        }
        let Some(active) = self.active.clone() else {
            return false;
        };
        self.compat.shortcuts_inhibited_for(&active)
    }
}

impl SecurityContextHandler for App {
    fn context_created(&mut self, source: SecurityContextListenerSource, context: SecurityContext) {
        info!(
            sandbox_engine = ?context.sandbox_engine,
            app_id = ?context.app_id,
            "registered wp_security_context_v1 listener"
        );
        let _ = self
            .compat
            .sec_loop
            .handle()
            .insert_source(source, move |stream, _, pending| {
                pending.push((stream, context.clone()));
            });
    }
}

impl IdleInhibitHandler for App {
    fn inhibit(&mut self, surface: WlSurface) {
        if !self.compat.idle_inhibitors.contains(&surface) {
            self.compat.idle_inhibitors.push(surface);
        }
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.compat.idle_inhibitors.retain(|s| s != &surface);
    }
}

impl XdgActivationHandler for App {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.compat.xdg_activation
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        token_data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        if self.locked || token_data.timestamp.elapsed().as_secs() > 15 {
            self.compat.xdg_activation.remove_token(&token);
            return;
        }
        if let Some(index) = self.windows.iter().position(|w| w.surface() == &surface) {
            let output = self.windows[index].output;
            let workspace = self.windows[index].workspace;
            if self.active_workspace(output) != workspace {
                self.switch_workspace_on(output, workspace);
            }
            self.raise_window(index);
            self.focus(&surface);
            self.note_scene_change();
        }
        self.compat.xdg_activation.remove_token(&token);
    }
}

impl PointerConstraintsHandler for App {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        if pointer
            .current_focus()
            .is_some_and(|focus| focus == *surface)
        {
            with_pointer_constraint(surface, pointer, |constraint| {
                if let Some(constraint) = constraint {
                    constraint.activate();
                }
            });
        }
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        if let Some(focus) = pointer.current_focus()
            && focus == *surface
        {
            let origin = self.focused_surface_origin(&focus);
            self.pointer_location = origin + location;
            self.note_scene_change();
        }
    }
}

impl PrimarySelectionHandler for App {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.compat.primary_selection
    }
}

impl ExtDataControlHandler for App {
    fn data_control_state(&self) -> &ExtDataControlState {
        &self.compat.ext_data_control
    }
}

impl XdgForeignHandler for App {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.compat.xdg_foreign
    }
}

impl KeyboardShortcutsInhibitHandler for App {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.compat.keyboard_shortcuts_inhibit
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        inhibitor.activate();
        self.compat.shortcut_inhibitors.push(inhibitor);
    }

    fn inhibitor_destroyed(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        self.compat
            .shortcut_inhibitors
            .retain(|existing| existing != &inhibitor);
    }
}

delegate_security_context!(App);
delegate_idle_inhibit!(App);
delegate_xdg_activation!(App);
delegate_pointer_constraints!(App);
delegate_relative_pointer!(App);
delegate_primary_selection!(App);
delegate_ext_data_control!(App);
delegate_xdg_foreign!(App);
delegate_keyboard_shortcuts_inhibit!(App);
delegate_tablet_manager!(App);

impl App {
    /// Push pointer speed, acceleration and touchpad toggles onto live libinput devices.
    pub(super) fn apply_pointer_settings(&mut self) {
        let pointer = self.settings.pointer.clone();
        let applied = self
            .drm
            .borrow_mut()
            .as_mut()
            .map(|runtime| runtime.apply_pointer_settings(&pointer))
            .unwrap_or(0);
        if !pointer.is_default() || applied > 0 {
            info!(
                speed = pointer.clamped_speed(),
                adaptive = pointer.acceleration,
                natural_scroll = pointer.natural_scroll,
                tap_to_click = pointer.tap_to_click,
                devices = applied,
                "pointer settings applied"
            );
        }
    }

    pub(super) fn apply_keyboard_request(
        &mut self,
        repeat_rate: Option<i32>,
        repeat_delay: Option<i32>,
    ) -> String {
        let keyboard = &mut self.settings.keyboard;
        if let Some(rate) = repeat_rate {
            keyboard.repeat_rate = rate;
        }
        if let Some(delay) = repeat_delay {
            keyboard.repeat_delay = delay;
        }
        *keyboard = keyboard.normalized();
        self.keyboard
            .change_repeat_info(keyboard.repeat_rate, keyboard.repeat_delay);
        serde_json::to_string(keyboard).expect("integer keyboard settings")
    }

    /// Apply a live `pointer.apply` control request, updating only the fields
    /// present so partial requests retain prior settings.
    pub(super) fn apply_pointer_request(
        &mut self,
        req: aurora_common::ipc::ControlRequest,
    ) -> String {
        if let aurora_common::ipc::ControlRequest::PointerApply {
            speed,
            acceleration,
            natural_scroll,
            tap_to_click,
            mouse_natural_scroll,
            scroll_speed,
            touchpad_gestures,
            natural_gestures,
        } = req
        {
            if let Some(speed) = speed {
                self.settings.pointer.speed = speed;
            }
            if let Some(acceleration) = acceleration {
                self.settings.pointer.acceleration = acceleration;
            }
            if let Some(natural_scroll) = natural_scroll {
                self.settings.pointer.natural_scroll = natural_scroll;
            }
            if let Some(tap_to_click) = tap_to_click {
                self.settings.pointer.tap_to_click = tap_to_click;
            }
            if let Some(natural) = mouse_natural_scroll {
                self.settings.pointer.mouse_natural_scroll = natural;
            }
            if let Some(speed) = scroll_speed {
                self.settings.pointer.scroll_speed = speed;
            }
            if let Some(enabled) = touchpad_gestures {
                self.settings.pointer.touchpad_gestures = enabled;
            }
            if let Some(natural) = natural_gestures {
                self.settings.pointer.natural_gestures = natural;
            }
        }
        self.apply_pointer_settings();
        let devices = self
            .drm
            .borrow()
            .as_ref()
            .map(|runtime| runtime.pointer_device_names().len())
            .unwrap_or(0);
        format!(
            "{{\"speed\":{},\"acceleration\":{},\"natural_scroll\":{},\"tap_to_click\":{},\"mouse_natural_scroll\":{},\"scroll_speed\":{},\"touchpad_gestures\":{},\"natural_gestures\":{},\"devices\":{devices}}}",
            self.settings.pointer.clamped_speed(),
            self.settings.pointer.acceleration,
            self.settings.pointer.natural_scroll,
            self.settings.pointer.tap_to_click,
            self.settings.pointer.mouse_natural_scroll,
            self.settings.pointer.wheel_multiplier(),
            self.settings.pointer.touchpad_gestures,
            self.settings.pointer.natural_gestures
        )
    }
}

/// Apply speed, acceleration profile, natural scrolling and tap-to-click to
/// one libinput pointer/touchpad device. Returns true if any setting succeeded.
pub(crate) fn apply_libinput_pointer(
    device: &mut smithay::reexports::input::Device,
    pointer: &aurora_common::settings::PointerSettings,
) -> bool {
    use smithay::reexports::input::AccelProfile;

    let mut applied = false;
    if device.config_accel_is_available() {
        let profile = if pointer.acceleration {
            AccelProfile::Adaptive
        } else {
            AccelProfile::Flat
        };
        let _ = device.config_accel_set_profile(profile);
        if device
            .config_accel_set_speed(pointer.clamped_speed())
            .is_ok()
        {
            applied = true;
        }
    }
    // Tap capability is reported even when tap-to-click is switched off.
    let touchpad = device.config_tap_finger_count() > 0;
    let natural = if touchpad {
        pointer.natural_scroll
    } else {
        pointer.mouse_natural_scroll
    };
    if device.config_scroll_has_natural_scroll()
        && device
            .config_scroll_set_natural_scroll_enabled(natural)
            .is_ok()
    {
        applied = true;
    }
    if touchpad && device.config_tap_set_enabled(pointer.tap_to_click).is_ok() {
        applied = true;
    }
    applied
}

/// First-party binaries trusted to emit semantic system sound events over
/// `aurora-notify.sock` (UF39). Sandboxed peers are already refused at accept.
const TRUSTED_SOUND_BINARIES: &[&str] = &[
    "aurora-shell",
    "aurora-settings",
    "aurora-files",
    "aurora-editor",
    "aurora-store",
    "aurora-calendar",
    "aurora-term",
    "aurora-lock",
    "aurora-picker",
    "aurora-app-installer",
    "aurora-firstrun",
    "aurora-installer",
    "aurora-notify",
    "aurora-audio",
    "aurora-portal",
    "aurora-appd",
    "aurora-ai",
    "aurora-polkit-agent",
    "aurora-power",
];

/// True when `path` is a first-party session binary authenticated either by an
/// Ed25519 `.trust` manifest or by the signed read-only `/usr` image.
fn first_party_sound_binary(path: &std::path::Path, name: &str) -> bool {
    if crate::trust::executable_matches(path, name) {
        return true;
    }
    if crate::trust::trust_dir()
        .join(format!("{name}.trust"))
        .exists()
        || crate::trust::trust_anchor().is_err()
    {
        return false;
    }
    ["/usr/bin", "/usr/local/bin"]
        .into_iter()
        .filter_map(|dir| std::path::Path::new(dir).join(name).canonicalize().ok())
        .any(|candidate| candidate == path)
        || (crate::trust::development_unsigned()
            && crate::trust::sibling_binary(name).is_some_and(|candidate| candidate == path))
}

/// Return true if `stream` belongs to a trusted first-party session component
/// allowed to trigger `event` over `aurora-notify.sock`.
pub(super) fn sound_peer_trusted(
    stream: &std::os::unix::net::UnixStream,
    event: aurora_common::ipc::SoundEvent,
) -> bool {
    if crate::trust::sandboxed_peer(stream).is_some() {
        return false;
    }
    if let Some(path) = crate::trust::control_executable(stream) {
        if TRUSTED_SOUND_BINARIES
            .iter()
            .any(|name| first_party_sound_binary(&path, name))
        {
            return true;
        }
        return !event.is_privileged() && crate::trust::development_unsigned();
    }
    // WSL root cannot read `/proc/<pid>/exe`; allow only in unsigned dev runs.
    crate::trust::development_unsigned()
}

/// Convert a parsed `NotifyMessage` from `aurora-notify.sock` into the
/// corresponding `ShellEvent` for `aurora-shell`.
pub(super) fn notify_message_to_shell_event(
    mut message: aurora_common::ipc::NotifyMessage,
) -> ShellEvent {
    use aurora_common::ipc::{APP_CRASH_KIND, LAUNCH_FAILURE_KIND, LaunchFailure, SOUND_KIND};
    if message.kind == SOUND_KIND
        && let Some(event) = message.sound
    {
        return ShellEvent::Sound {
            event,
            volume_hint: (message.value > 0).then_some(message.value.min(100)),
        };
    }
    if message.kind == APP_CRASH_KIND || message.kind == LAUNCH_FAILURE_KIND {
        let failure = (message.kind == LAUNCH_FAILURE_KIND).then(|| {
            let parsed = serde_json::from_str::<LaunchFailure>(&message.body)
                .unwrap_or(LaunchFailure::Execution);
            message.body.clear();
            match parsed {
                LaunchFailure::Architecture(ref arch)
                    if arch.is_empty()
                        || arch.len() > 48
                        || !arch
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-/".contains(&b)) =>
                {
                    LaunchFailure::Execution
                }
                other => other,
            }
        });
        message.body.truncate(
            message
                .body
                .floor_char_boundary(aurora_common::ipc::MAX_CRASH_TRACE_BYTES),
        );
        ShellEvent::AppCrashed {
            report: aurora_common::ipc::AppCrash {
                failure,
                app_id: message.title,
                signal: message.value,
                trace: message.body,
            },
        }
    } else if message.kind.is_empty() {
        ShellEvent::Notification {
            title: message.title,
            body: message.body,
            app_id: message.app_id,
            icon: message.icon,
            notification_id: message.notification_id,
            actions: message.actions,
        }
    } else {
        ShellEvent::Osd {
            kind: message.kind,
            value: message.value,
        }
    }
}

/// Signal deterministic startup readiness over `AURORA_READY_FD` (if set by
/// `aurora-session` or `aurora-greeter`) once the Wayland and control sockets
/// are bound. Writing `READY=1\n` and closing the descriptor eliminates shell
/// `sleep` polling loops without leaking the fd to child processes.
pub(super) fn signal_ready_fd() {
    let Ok(raw) = std::env::var("AURORA_READY_FD") else {
        return;
    };
    let Ok(fd) = raw.trim().parse::<std::os::fd::RawFd>() else {
        return;
    };
    if fd <= 2 {
        return;
    }
    signal_ready_fd_to(fd);
}

fn signal_ready_fd_to(fd: std::os::fd::RawFd) {
    use std::{io::Write, os::fd::FromRawFd};
    // SAFETY: `AURORA_READY_FD` is a dedicated write-end descriptor (> 2)
    // opened for us by the session launcher; taking ownership closes it on drop
    // so neither XWayland nor spawned clients can inherit it.
    unsafe {
        let _ = libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        let mut file = std::fs::File::from_raw_fd(fd);
        let _ = file.write_all(b"READY=1\n");
        let _ = file.flush();
    }
}

#[cfg(test)]
mod ready_fd_tests {
    use super::signal_ready_fd_to;
    use std::{io::Read, os::fd::FromRawFd};

    #[test]
    fn ready_fd_writes_ready_line_and_closes() {
        let mut fds = [0 as libc::c_int; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        signal_ready_fd_to(fds[1]);
        let mut reader = unsafe { std::fs::File::from_raw_fd(fds[0]) };
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "READY=1\n");
    }
}
