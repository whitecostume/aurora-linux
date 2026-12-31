use super::*;

fn event(keysym: Keysym, text: &str) -> KeyEvent {
    KeyEvent {
        time: 0,
        raw_code: 14,
        keysym,
        utf8: Some(text.to_owned()),
    }
}

#[test]
fn release_disable_and_focus_loss_cancel_held_keys() {
    let mut repeat = KeyRepeat::default();
    let key = event(Keysym::BackSpace, "\x08");
    repeat.update(RepeatInfo::Repeat {
        delay: 0,
        rate: 30.try_into().unwrap(),
    });
    repeat.press(42, &key, Modifiers::default(), false);
    repeat.release(15);
    assert_eq!(repeat.due().unwrap().0, 42);
    repeat.release(14);
    assert!(repeat.held.is_none());
    repeat.press(42, &key, Modifiers::default(), false);
    repeat.cancel();
    assert!(repeat.due().is_none());
    repeat.press(42, &key, Modifiers::default(), false);
    repeat.update(RepeatInfo::Disable);
    repeat.press(42, &key, Modifiers::default(), false);
    assert!(repeat.due().is_none());
}

#[test]
fn editing_repeats_but_shortcuts_and_activation_do_not() {
    let mut repeat = KeyRepeat::default();
    repeat.update(RepeatInfo::Repeat {
        delay: 500,
        rate: 30.try_into().unwrap(),
    });
    for key in [
        event(Keysym::a, "a"),
        event(Keysym::Left, ""),
        event(Keysym::Delete, "\x7f"),
        event(Keysym::space, " "),
    ] {
        repeat.press(1, &key, Modifiers::default(), true);
        assert!(repeat.held.is_some());
        repeat.press(
            1,
            &key,
            Modifiers {
                ctrl: true,
                shift: true,
                ..Default::default()
            },
            true,
        );
        assert!(repeat.held.is_none());
    }
    for key in [
        event(Keysym::Return, "\r"),
        event(Keysym::space, " "),
        event(Keysym::Tab, "\t"),
    ] {
        repeat.press(1, &key, Modifiers::default(), false);
        assert!(repeat.held.is_none());
    }
}
