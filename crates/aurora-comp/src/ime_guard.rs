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
    collections::HashSet,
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

const TIMEOUT: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(super) struct Guard {
    sensitive: HashSet<ObjectId>,
    protected: Option<ObjectId>,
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
        self.stalled = false;
        self.responded();
    }

    fn responded(&mut self) {
        self.pending.clear();
        self.since = None;
    }

    fn observe(&mut self, key: Keycode, state: KeyState) {
        // XKB codes for Ctrl, Shift, Alt, Caps/Num/Scroll Lock and Super.
        if matches!(
            key.raw(),
            37 | 50 | 62 | 64 | 66 | 77 | 78 | 105 | 108 | 133 | 134
        ) {
            return;
        }
        if state == KeyState::Pressed {
            self.since.get_or_insert_with(Instant::now);
        }
        if self.since.is_some() {
            self.pending.push((key, state));
        }
    }
}

impl App {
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

    pub(super) fn observe_ime_key(&mut self, code: Keycode, state: KeyState) {
        if self.ime_grab() {
            self.ime.observe(code, state);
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
                TextRequest::Disable => {
                    state.ime.sensitive.remove(&id);
                }
                TextRequest::Commit => {
                    if state.ime.sensitive.contains(&id) || state.locked {
                        // Replace pending enable *before* Smithay commits it.
                        // This also drops buffered surrounding text without
                        // sending even a transient activation to the IME.
                        state.ime.protected = Some(id);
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
                    } else if state.ime.protected.as_ref() == Some(&id) {
                        state.ime.protected = None;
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
        guard.observe(50u32.into(), KeyState::Pressed);
        assert!(guard.since.is_none());
        guard.observe(38u32.into(), KeyState::Pressed);
        let start = guard.since.unwrap();
        guard.observe(38u32.into(), KeyState::Released);
        guard.observe(39u32.into(), KeyState::Pressed);
        assert_eq!(guard.since, Some(start));
        guard.focus_changed();
        assert!(guard.since.is_none() && guard.pending.is_empty());
        guard.stalled = true;
        guard.focus_changed();
        assert!(!guard.stalled);
    }
}
