//! Keep Smithay's protocol state machines, interposing only on the requests
//! needed to protect sensitive fields and detect a stalled keyboard grab.
use super::{
    App, InputMethodManagerState, InputMethodManagerV2, KeyState, Keycode, ShellEvent,
    TextInputManagerState, VirtualKeyboardManagerState, VirtualKeyboardManagerV1,
};
use smithay::{
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, Resource, WEnum,
        backend::{ClientId, ObjectId},
        delegate_dispatch, delegate_global_dispatch,
    },
    wayland::{
        input_method::{
            InputMethodKeyboardGrab, InputMethodKeyboardUserData, InputMethodManagerGlobalData,
            InputMethodPopupSurfaceUserData, InputMethodUserData,
        },
        text_input::{TextInputSeat, TextInputUserData},
        virtual_keyboard::{VirtualKeyboardManagerGlobalData, VirtualKeyboardUserData},
    },
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentPurpose, Request as TextRequest, ZwpTextInputV3},
};
use wayland_protocols_misc::{
    zwp_input_method_v2::server::{
        zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
        zwp_input_method_v2::{Request as ImeRequest, ZwpInputMethodV2},
        zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
    },
    zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_v1::{
        Request as VirtualRequest, ZwpVirtualKeyboardV1,
    },
};

delegate_global_dispatch!(App: [ZwpTextInputManagerV3: ()] => TextInputManagerState);
delegate_dispatch!(App: [ZwpTextInputManagerV3: ()] => TextInputManagerState);
delegate_global_dispatch!(App: [InputMethodManagerV2: InputMethodManagerGlobalData] => InputMethodManagerState);
delegate_dispatch!(App: [InputMethodManagerV2: ()] => InputMethodManagerState);
delegate_dispatch!(App: [ZwpInputMethodKeyboardGrabV2: InputMethodKeyboardUserData<Self>] => InputMethodManagerState);
delegate_dispatch!(App: [ZwpInputPopupSurfaceV2: InputMethodPopupSurfaceUserData] => InputMethodManagerState);
delegate_global_dispatch!(App: [VirtualKeyboardManagerV1: VirtualKeyboardManagerGlobalData] => VirtualKeyboardManagerState);
delegate_dispatch!(App: [VirtualKeyboardManagerV1: ()] => VirtualKeyboardManagerState);

const TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Guard {
    sensitive: HashSet<ObjectId>,
    protected: Option<ObjectId>,
    pending_enabled: HashMap<ObjectId, bool>,
    committed_enabled: Option<ObjectId>,
    pending_cursor: HashMap<ObjectId, aurora_common::ipc::ImeRect>,
    committed_cursor: Option<(ObjectId, aurora_common::ipc::ImeRect)>,
    pending: Vec<(Keycode, KeyState)>,
    since: Option<Instant>,
    stalled: bool,
}

impl Guard {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.since.map(|t| t + TIMEOUT)
    }

    pub(super) fn focus_changed(&mut self) {
        self.protected = None;
        self.committed_enabled = None;
        self.committed_cursor = None;
        self.stalled = false;
        self.responded();
    }

    fn responded(&mut self) {
        self.pending.clear();
        self.since = None;
    }

    fn observe(
        &mut self,
        key: Keycode,
        state: KeyState,
        chord_modifier: bool,
        panel_visible: bool,
    ) {
        // XKB codes for Ctrl, Shift, Alt, Caps/Num/Scroll Lock and Super.
        if matches!(
            key.raw(),
            37 | 50 | 62 | 64 | 66 | 77 | 78 | 105 | 108 | 133 | 134
        ) {
            return;
        }
        if state == KeyState::Pressed {
            // IME trigger/control chords (Ctrl+Space, Ctrl+Shift+Space, Ctrl+~,
            // Alt+Shift, Ctrl+1, etc.) are legitimately consumed by fcitx5
            // without any input-method-v2 or virtual-keyboard-v1 request. Do
            // not arm the stall watchdog on them unless an earlier unmodified
            // key press is already awaiting a response.
            if chord_modifier && self.since.is_none() {
                return;
            }
            // While the candidate panel is open, candidate navigation and
            // paging keys (Up, Down, Page_Up, Page_Down, -, =) may be consumed
            // without altering the Wayland preedit string (e.g. at the first or
            // last candidate/page, or when only the kimpanel lookup table moves).
            if panel_visible
                && self.since.is_none()
                && matches!(key.raw(), 20 | 21 | 111 | 112 | 116 | 117)
            {
                return;
            }
            self.since.get_or_insert_with(Instant::now);
        }
        if self.since.is_some() {
            self.pending.push((key, state));
        }
    }
}

pub(super) fn trusted_acrylic_client(client: &Client) -> bool {
    super::trusted_binary_client(
        client,
        &["aurora-shell", "aurora-portal", "aurora-ime-panel"],
    )
}

pub(super) fn trusted_ime_panel_layer(
    actual: &std::path::Path,
    layer: super::Layer,
    namespace: &str,
) -> bool {
    let allowed = super::executable_matches(actual, "aurora-ime-panel")
        && matches!(layer, super::Layer::Top | super::Layer::Overlay)
        && matches!(namespace, "aurora-ime-panel" | "aurora-ime-capsule");
    if allowed && namespace == "aurora-ime-panel" {
        tracing::info!("input method panel shown");
    } else if allowed && namespace == "aurora-ime-capsule" {
        tracing::info!("input method capsule shown");
    }
    allowed
}

impl App {
    pub(super) fn handle_ime_cursor_control(&mut self, mut stream: std::os::unix::net::UnixStream) {
        if crate::trust::control_executable(&stream)
            .is_some_and(|path| super::executable_matches(&path, "aurora-ime-panel"))
        {
            self.ime_panel_responded();
        }
        let data = serde_json::to_string(&self.ime_cursor_snapshot()).unwrap_or_default();
        crate::control::respond_control_data(&mut stream, &data);
    }

    /// A trusted `aurora-ime-panel` update proves fcitx5 processed the key over
    /// its kimpanel D-Bus channel even when the Wayland preedit text is unchanged.
    pub(super) fn ime_panel_responded(&mut self) {
        if !self.ime.stalled && self.ime.protected.is_none() && !self.locked {
            self.ime.responded();
        }
    }

    fn ime_grab(&self) -> bool {
        self.keyboard
            .with_grab(|_, grab| grab.is::<InputMethodKeyboardGrab>())
            .unwrap_or(false)
    }

    fn release_ime(&mut self) {
        if self.ime_grab() {
            self.keyboard.clone().unset_grab(self);
        }
    }

    pub(super) fn guard_ime(&mut self) {
        if self.locked || self.ime.protected.is_some() || self.ime.stalled {
            self.ime.responded();
            self.release_ime();
        }
    }

    pub(super) fn ime_cursor_snapshot(&self) -> aurora_common::ipc::ImeCursorSnapshot {
        use aurora_common::ipc::{ImeCursorSnapshot, ImeRect};

        let sensitive = self.locked || self.ime.protected.is_some();
        let focused_surface = self.seat.text_input().focus();
        let mut output_idx = self.layout.primary;
        let mut surface_origin = (0i32, 0i32);
        let mut focused_app_id = None;

        if let Some(surface) = focused_surface.as_ref() {
            if let Some(win) = self.windows.iter().find(|w| w.surface() == surface) {
                let origin = win
                    .as_xdg()
                    .map(|xdg| xdg.visual_surface_origin())
                    .unwrap_or(win.position);
                surface_origin = (origin.x, origin.y);
                output_idx = win.output;
                focused_app_id = Some(win.app_id.clone());
            } else if let Some(layer) = self
                .layers
                .iter()
                .find(|layer| layer.surface.wl_surface() == surface)
            {
                surface_origin = (layer.position.x, layer.position.y);
                output_idx = layer.output;
                focused_app_id = Some(layer.namespace.clone());
            }
        }

        let work = self.work_area_for_output(output_idx);
        let scale_120 = self
            .layout
            .outputs
            .get(output_idx)
            .map(|o| (o.scale * 120.0).round().clamp(60.0, 480.0) as u32)
            .unwrap_or(120);

        let has_focus = focused_app_id.is_some();
        let cursor = if sensitive || !has_focus {
            None
        } else {
            self.ime.committed_cursor.as_ref().map(|(_, r)| ImeRect {
                x: surface_origin.0 + r.x,
                y: surface_origin.1 + r.y,
                width: r.width.max(1),
                height: r.height.max(1),
            })
        };

        let active =
            !sensitive && has_focus && (self.ime.committed_enabled.is_some() || cursor.is_some());

        ImeCursorSnapshot {
            cursor,
            output: ImeRect {
                x: work.loc.x,
                y: work.loc.y,
                width: work.size.w,
                height: work.size.h,
            },
            scale_120,
            sensitive,
            active,
            focused_app_id,
        }
    }

    pub(super) fn observe_ime_key(&mut self, code: Keycode, state: KeyState, chord_modifier: bool) {
        if self.ime_grab() {
            let panel_visible = self
                .layers
                .iter()
                .any(|layer| layer.namespace == "aurora-ime-panel");
            self.ime.observe(code, state, chord_modifier, panel_visible);
        }
    }

    pub(super) fn poll_ime(&mut self) {
        if !self
            .ime
            .since
            .is_some_and(|start| start.elapsed() >= TIMEOUT)
        {
            return;
        }
        if self.locked || self.ime.protected.is_some() || !self.ime_grab() {
            self.ime.responded();
            return;
        }
        self.release_ime();
        self.ime.stalled = true;
        self.ime.since = None;
        // XKB already saw the physical events. Only forward them to the
        // original focus. A focus change always clears this queue.
        for (code, state) in std::mem::take(&mut self.ime.pending) {
            let serial = self.next_serial();
            self.keyboard
                .clone()
                .input_forward(self, code, state, serial, 0, false);
        }
        tracing::warn!("input method timeout, switched to direct input");
        self.send_shell_event(ShellEvent::Notification {
            title: "Aurora".into(),
            body: aurora_i18n::common::ime_unavailable_for(self.settings.language),
            app_id: String::new(),
            icon: String::new(),
            notification_id: String::new(),
            actions: Vec::new(),
        });
    }
}

impl Dispatch<ZwpTextInputV3, TextInputUserData> for App {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpTextInputV3,
        request: TextRequest,
        data: &TextInputUserData,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let id = resource.id();
        if state
            .seat
            .text_input()
            .focus()
            .is_some_and(|s| s.id().same_client_as(&id))
        {
            match &request {
                TextRequest::SetContentType { purpose, .. } => {
                    if matches!(
                        purpose,
                        WEnum::Value(ContentPurpose::Password | ContentPurpose::Pin)
                    ) {
                        state.ime.sensitive.insert(id);
                    } else {
                        state.ime.sensitive.remove(&id);
                    }
                }
                TextRequest::SetCursorRectangle {
                    x,
                    y,
                    width,
                    height,
                } => {
                    state.ime.pending_cursor.insert(
                        id.clone(),
                        aurora_common::ipc::ImeRect {
                            x: *x,
                            y: *y,
                            width: *width,
                            height: *height,
                        },
                    );
                }
                TextRequest::Enable => {
                    state.ime.pending_enabled.insert(id, true);
                }
                TextRequest::Disable => {
                    state.ime.sensitive.remove(&id);
                    state.ime.pending_enabled.insert(id.clone(), false);
                    state.ime.pending_cursor.remove(&id);
                    if state.ime.committed_enabled.as_ref() == Some(&id) {
                        state.ime.committed_enabled = None;
                    }
                    if state
                        .ime
                        .committed_cursor
                        .as_ref()
                        .is_some_and(|(cid, _)| cid == &id)
                    {
                        state.ime.committed_cursor = None;
                    }
                }
                TextRequest::Commit => {
                    if let Some(rect) = state.ime.pending_cursor.get(&id).copied() {
                        state.ime.committed_cursor = Some((id.clone(), rect));
                    }
                    if state.ime.sensitive.contains(&id) || state.locked {
                        // Replace pending enable *before* Smithay commits it.
                        // This also drops buffered surrounding text without
                        // sending even a transient activation to the IME.
                        state.ime.protected = Some(id);
                        state.ime.committed_enabled = None;
                        state.ime.committed_cursor = None;
                        state.guard_ime();
                        TextInputManagerState::request(
                            state,
                            client,
                            resource,
                            TextRequest::Disable,
                            data,
                            dh,
                            init,
                        );
                    } else {
                        if let Some(&enabled) = state.ime.pending_enabled.get(&id) {
                            if enabled {
                                state.ime.committed_enabled = Some(id.clone());
                            } else if state.ime.committed_enabled.as_ref() == Some(&id) {
                                state.ime.committed_enabled = None;
                            }
                        }
                        if state.ime.protected.as_ref() == Some(&id) {
                            state.ime.protected = None;
                        }
                    }
                }
                _ => {}
            }
        }
        TextInputManagerState::request(state, client, resource, request, data, dh, init);
    }

    fn destroyed(
        state: &mut Self,
        client: ClientId,
        resource: &ZwpTextInputV3,
        data: &TextInputUserData,
    ) {
        let id = resource.id();
        state.ime.sensitive.remove(&id);
        state.ime.pending_enabled.remove(&id);
        state.ime.pending_cursor.remove(&id);
        if state.ime.committed_enabled.as_ref() == Some(&id) {
            state.ime.committed_enabled = None;
        }
        if state
            .ime
            .committed_cursor
            .as_ref()
            .is_some_and(|(cid, _)| cid == &id)
        {
            state.ime.committed_cursor = None;
        }
        if state.ime.protected.as_ref() == Some(&id) {
            state.ime.protected = None;
        }
        TextInputManagerState::destroyed(state, client, resource, data);
    }
}

impl Dispatch<ZwpInputMethodV2, InputMethodUserData<App>> for App {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpInputMethodV2,
        request: ImeRequest,
        data: &InputMethodUserData<Self>,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if matches!(
            request,
            ImeRequest::SetPreeditString { .. }
                | ImeRequest::CommitString { .. }
                | ImeRequest::DeleteSurroundingText { .. }
                | ImeRequest::Commit { .. }
        ) {
            if state.ime.stalled || state.ime.protected.is_some() || state.locked {
                return;
            }
            state.ime.responded();
        }
        let grabbing = matches!(request, ImeRequest::GrabKeyboard { .. });
        InputMethodManagerState::request(state, client, resource, request, data, dh, init);
        if grabbing {
            state.guard_ime();
        }
    }

    fn destroyed(
        state: &mut Self,
        client: ClientId,
        resource: &ZwpInputMethodV2,
        data: &InputMethodUserData<Self>,
    ) {
        state.ime.responded();
        state.ime.stalled = false;
        InputMethodManagerState::destroyed(state, client, resource, data);
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, VirtualKeyboardUserData<App>> for App {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: VirtualRequest,
        data: &VirtualKeyboardUserData<Self>,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if matches!(request, VirtualRequest::Key { .. }) {
            if state.ime.stalled || state.locked || state.ime.protected.is_some() {
                return;
            }
            state.ime.responded();
        }
        VirtualKeyboardManagerState::request(state, client, resource, request, data, dh, init);
    }

    fn destroyed(
        state: &mut Self,
        client: ClientId,
        resource: &ZwpVirtualKeyboardV1,
        data: &VirtualKeyboardUserData<Self>,
    ) {
        VirtualKeyboardManagerState::destroyed(state, client, resource, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shift_never_arms_and_focus_change_discards_pending_input() {
        let mut guard = Guard::default();
        guard.observe(50u32.into(), KeyState::Pressed, false, false);
        assert!(guard.since.is_none());
        guard.observe(38u32.into(), KeyState::Pressed, false, false);
        let start = guard.since.unwrap();
        guard.observe(38u32.into(), KeyState::Released, false, false);
        guard.observe(39u32.into(), KeyState::Pressed, false, false);
        assert_eq!(guard.since, Some(start));
        guard.focus_changed();
        assert!(guard.since.is_none() && guard.pending.is_empty());
        guard.stalled = true;
        guard.focus_changed();
        assert!(!guard.stalled);
    }

    #[test]
    fn ctrl_space_and_candidate_navigation_do_not_arm_watchdog() {
        let mut guard = Guard::default();
        // Ctrl+Space toggles fcitx5 without emitting Wayland preedit/commit.
        guard.observe(37u32.into(), KeyState::Pressed, true, false);
        guard.observe(65u32.into(), KeyState::Pressed, true, false);
        guard.observe(37u32.into(), KeyState::Released, false, false);
        guard.observe(65u32.into(), KeyState::Released, false, false);
        assert!(guard.since.is_none());
        assert!(guard.pending.is_empty());

        // Candidate paging keys while the panel is visible do not arm either.
        for key in [20u32, 21, 111, 112, 116, 117] {
            guard.observe(key.into(), KeyState::Pressed, false, true);
            guard.observe(key.into(), KeyState::Released, false, true);
            assert!(guard.since.is_none(), "key {key} unexpectedly armed guard");
        }

        // Plain typing keys still arm the guard even when the panel is visible.
        guard.observe(57u32.into(), KeyState::Pressed, false, true);
        assert!(guard.since.is_some());
        guard.responded();
        assert!(guard.since.is_none());
    }
}
