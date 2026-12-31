use super::*;

#[test]
fn composition_keeps_query_private_and_marks_preedit_range() {
    let mut field = TextInput::new();
    field.set_text("a旧b");
    field.pointer_press(1, false);
    field.pointer_press(2, true);
    let session = TextInputSession {
        preedit: Some(("极𠀀光".into(), 7, 7)),
        ..Default::default()
    };
    let preview = session.preview(&field).unwrap();
    assert!(preview.show_caret);
    assert_eq!(preview.field.text(), "a极𠀀光b");
    assert_eq!(preview.field.cursor(), 3);
    assert_eq!(preview.preedit_range, 1..4);
    assert_eq!(field.text(), "a旧b");

    let mut session = session;
    session.pending.commit = Some("你好".into());
    let update = session.apply_pending(&mut field);
    assert!(update.committed);
    assert!(update.preedit_changed);
    assert!(!session.has_preedit());
    assert_eq!(field.text(), "a你好b");
}

#[test]
fn preedit_selection_and_hidden_caret_follow_protocol_offsets() {
    let mut field = TextInput::new();
    field.set_text("x");
    field.pointer_press(1, false);
    let session = TextInputSession {
        preedit: Some(("ni hao".into(), 0, 2)),
        ..Default::default()
    };
    let preview = session.preview(&field).unwrap();
    assert!(preview.show_caret);
    assert_eq!(preview.preedit_range, 1..7);
    assert_eq!(preview.field.selection(), Some((1, 3)));

    let hidden = TextInputSession {
        preedit: Some(("ni".into(), -1, -1)),
        ..Default::default()
    };
    let preview = hidden.preview(&field).unwrap();
    assert!(!preview.show_caret);
    assert_eq!(preview.preedit_range, 1..3);
}

#[test]
fn delete_uses_utf8_bytes_and_preserves_the_selection() {
    let mut field = TextInput::new();
    field.set_text("A极B光C");
    field.pointer_press(2, false);
    field.pointer_press(3, true);
    for n in [1, 3] {
        let mut batch = Batch {
            delete: Some((n, n)),
            ..Default::default()
        };
        batch.apply(&mut field);
        assert_eq!(field.text(), if n == 1 { "A极B光C" } else { "ABC" });
        assert_eq!(field.selected_text().as_deref(), Some("B"));
    }
}

#[test]
fn masked_fields_refuse_ime_preview_and_commits() {
    let mut field = TextInput::new().with_masked(true);
    field.set_text("secret");
    let mut session = TextInputSession {
        preedit: Some(("ni".into(), 2, 2)),
        pending: Batch {
            commit: Some("你好".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(session.preview(&field).is_none());
    let update = session.apply_pending(&mut field);
    assert!(!update.committed);
    assert_eq!(field.text(), "secret");
}

#[test]
fn surrounding_window_stays_within_protocol_byte_limit() {
    let mut field = TextInput::new();
    // 2000 CJK chars = 6000 UTF-8 bytes > 4000 byte Wayland limit.
    let long = "极".repeat(2000);
    field.set_text(long);
    field.pointer_press(1500, false);
    let (window, cursor, anchor) = surrounding_window(&field);
    assert!(window.len() <= MAX_SURROUNDING_BYTES);
    assert!(window.is_char_boundary(cursor as usize));
    assert!(window.is_char_boundary(anchor as usize));
    assert_eq!(cursor, anchor);
}

#[test]
fn take_raw_reports_preedit_transitions_and_exposes_inline_preedit() {
    let mut session = TextInputSession::default();
    session.pending.preedit = Some(("s'd'fa".into(), 6, 6));
    let (commit, changed) = session.take_raw();
    assert_eq!(commit, None);
    assert!(changed);
    assert_eq!(session.preedit(), Some(("s'd'fa", 6, 6)));

    session.pending.commit = Some("手动阀".into());
    let (commit, changed) = session.take_raw();
    assert_eq!(commit.as_deref(), Some("手动阀"));
    assert!(changed);
    assert_eq!(session.preedit(), None);
}
