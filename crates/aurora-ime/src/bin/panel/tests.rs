use super::*;
use aurora_common::ipc::ImeRect;

fn snap(app: Option<&str>, active: bool, sensitive: bool) -> ImeCursorSnapshot {
    ImeCursorSnapshot {
        cursor: active.then_some(ImeRect {
            x: 200,
            y: 200,
            width: 2,
            height: 20,
        }),
        output: ImeRect {
            x: 88,
            y: 32,
            width: 1352,
            height: 868,
        },
        scale_120: 120,
        sensitive,
        active,
        focused_app_id: app.map(str::to_owned),
    }
}

#[test]
fn clears_ime_session_on_window_close_app_switch_or_disable() {
    let editor = snap(Some("org.aurora.Editor"), true, false);
    let empty = snap(None, false, false);
    let files = snap(Some("org.aurora.Files"), false, false);
    let editor_modal = snap(Some("org.aurora.Editor"), false, false);
    let password = snap(Some("org.aurora.Settings"), false, true);

    assert!(should_clear_ime_session(Some(&editor), &empty));
    assert!(should_clear_ime_session(Some(&editor), &files));
    assert!(should_clear_ime_session(Some(&editor), &editor_modal));
    assert!(should_clear_ime_session(Some(&editor), &password));

    // Staying in the same focused app (including X11/XIM apps where
    // Wayland text-input `active` stays false) must not clear the session.
    let x11 = snap(Some("x11-chat"), false, false);
    assert!(!should_clear_ime_session(Some(&x11), &x11));
    assert!(!should_clear_ime_session(Some(&editor), &editor));
}

#[test]
fn clear_active_session_resets_panel_and_capsule_state() {
    let mut st = SharedPanelState {
        visible: true,
        preedit_shown: true,
        kimpanel_enabled: true,
        spot_rect: Some(CursorRect {
            x: 10,
            y: 20,
            width: 2,
            height: 18,
        }),
        ..Default::default()
    };
    st.candidate.preedit = "nihao".into();
    st.candidate.candidates.push(CandidateItem {
        label: "1.".into(),
        text: "你好".into(),
        ..Default::default()
    });

    st.clear_active_session();
    assert!(!st.visible);
    assert!(!st.preedit_shown);
    assert!(!st.kimpanel_enabled);
    assert!(st.spot_rect.is_none());
    assert!(st.candidate.candidates.is_empty());
    assert!(st.candidate.preedit.is_empty());
    assert!(st.dirty);
    assert!(st.capsule_dirty);
}

#[test]
fn capsule_shows_only_when_non_english_ime_is_active_and_focused() {
    // Plain English (`keyboard-us`) must never show the floating capsule
    // even when a text input is focused.
    assert!(!should_show_capsule(true, false, true, false, false, false));
    assert!(!should_show_capsule(true, false, true, true, false, false));
    // Password / unfocused states stay hidden even when Pinyin is active.
    assert!(!should_show_capsule(true, true, true, true, true, true));
    assert!(!should_show_capsule(false, false, true, true, true, true));
    assert!(!should_show_capsule(true, false, false, false, false, true));
    // Active Pinyin/Rime with a focused text input shows the capsule.
    assert!(should_show_capsule(true, false, true, false, false, true));
    assert!(should_show_capsule(true, false, false, true, false, true));
}

#[test]
fn fcitx_and_kimpanel_updates_distinguish_keyboard_us_from_rime_submodes() {
    let mut st = SharedPanelState::default();

    // Fcitx5 inactive / keyboard-us disables the engine and hides capsule.
    assert!(apply_fcitx_controller_state(
        &mut st,
        "keyboard-us".into(),
        1
    ));
    assert!(!st.ime_engine_active);
    assert!(!st.chinese_active);

    // Ctrl+Space activates Rime: engine and Chinese mode become active.
    assert!(apply_fcitx_controller_state(&mut st, "rime".into(), 2));
    assert!(st.ime_engine_active);
    assert!(st.chinese_active);

    // Shift inside Rime switches to ASCII submode (`icon` is rime, not
    // keyboard): `chinese_active` flips to false while Rime stays active so
    // Shift can switch back to Chinese.
    assert!(apply_kimpanel_property(
        &mut st,
        "/Fcitx/im:En:fcitx-rime:Rime:"
    ));
    assert!(st.ime_engine_active);
    assert!(!st.chinese_active);

    // Periodic controller poll with unchanged active Rime preserves Shift
    // ASCII state instead of clobbering it.
    assert!(!apply_fcitx_controller_state(&mut st, "rime".into(), 2));
    assert!(st.ime_engine_active);
    assert!(!st.chinese_active);

    // Switching back to English keyboard (`input-keyboard` icon) hides the
    // capsule immediately without waiting for the controller poll.
    assert!(apply_kimpanel_property(
        &mut st,
        "/Fcitx/im:英语（美国）:input-keyboard:English (US):"
    ));
    assert!(!st.ime_engine_active);
    assert!(!st.chinese_active);
}
