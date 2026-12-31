use super::*;

fn input(text: &str) -> TextInput {
    let mut input = TextInput::new();
    input.set_text(text);
    input
}

#[test]
fn typing_moves_the_caret_and_respects_the_filter() {
    let mut field = TextInput::new().with_filter(CharFilter::Account);
    assert!(field.insert('a'));
    assert!(field.insert('1'));
    assert!(!field.insert(' '));
    assert_eq!(field.text(), "a1");
    assert_eq!(field.cursor(), 2);
}

#[test]
fn account_fields_fold_case() {
    let mut field = TextInput::new()
        .with_filter(CharFilter::Account)
        .with_lowercase(true);
    assert!(field.insert('A'));
    assert_eq!(field.text(), "a");
    let mut clipboard = MemoryClipboard::new();
    clipboard.set("MiXeD_Name");
    field.set_text("");
    assert!(field.paste(&mut clipboard));
    assert_eq!(field.text(), "mixed_name");
}

#[test]
fn backspace_removes_the_character_before_the_caret() {
    let mut field = input("abc");
    field.move_caret(Movement::Left, false);
    assert!(field.backspace());
    assert_eq!(field.text(), "ac");
    assert_eq!(field.cursor(), 1);
    assert!(!input("").backspace());
}

#[test]
fn a_selection_replaces_itself_on_typing() {
    let mut field = input("hello");
    field.move_caret(Movement::Home, false);
    field.move_caret(Movement::Right, true);
    field.move_caret(Movement::Right, true);
    assert_eq!(field.selection(), Some((0, 2)));
    field.insert('J');
    assert_eq!(field.text(), "Jllo");
    assert_eq!(field.cursor(), 1);
    assert!(!field.has_selection());
}

#[test]
fn shift_selection_extends_from_the_anchor() {
    let mut field = input("abcdef");
    field.move_caret(Movement::Home, false);
    field.move_caret(Movement::Right, true);
    field.move_caret(Movement::Right, true);
    field.move_caret(Movement::Right, true);
    assert_eq!(field.selected_text().as_deref(), Some("abc"));
    field.move_caret(Movement::Left, true);
    assert_eq!(field.selected_text().as_deref(), Some("ab"));
    field.move_caret(Movement::Left, true);
    field.move_caret(Movement::Left, true);
    assert_eq!(field.selection(), None, "crossing the anchor clears it");
}

#[test]
fn word_movement_skips_punctuation_and_word_bodies() {
    let mut field = input("one two-three");
    field.move_caret(Movement::End, false);
    field.move_caret(Movement::WordLeft, false);
    assert_eq!(field.cursor(), 8, "start of 'three'");
    field.move_caret(Movement::WordLeft, false);
    assert_eq!(field.cursor(), 4, "start of 'two'");
    field.move_caret(Movement::WordRight, false);
    assert_eq!(field.cursor(), 7, "end of 'two'");
    field.move_caret(Movement::Home, false);
    assert_eq!(field.cursor(), 0);
}

#[test]
fn copy_cut_and_paste_round_trip_through_the_clipboard() {
    let mut clipboard = MemoryClipboard::new();
    let mut field = input("secret");
    field.select_all();
    assert_eq!(field.copy(&mut clipboard).as_deref(), Some("secret"));
    assert_eq!(field.text(), "secret", "copy must not modify the field");

    assert_eq!(field.cut(&mut clipboard).as_deref(), Some("secret"));
    assert_eq!(field.text(), "");
    assert_eq!(field.cursor(), 0);

    assert!(field.paste(&mut clipboard));
    assert_eq!(field.text(), "secret");
    assert_eq!(field.cursor(), 6);
}

#[test]
fn paste_filters_and_drops_control_characters() {
    let mut clipboard = MemoryClipboard::new();
    let mut field = TextInput::new()
        .with_filter(CharFilter::Account)
        .with_lowercase(true);
    clipboard.set("ab\nCD ef");
    assert!(field.paste(&mut clipboard));
    // The newline and the space are dropped; upper case is folded.
    assert_eq!(field.text(), "abcdef");
}

#[test]
fn max_chars_stops_input_but_not_replacement() {
    let mut field = TextInput::new().with_max_chars(3);
    assert!(field.insert('a'));
    assert!(field.insert('b'));
    assert!(field.insert('c'));
    assert!(!field.insert('d'));
    assert_eq!(field.text(), "abc");
    field.select_all();
    assert!(
        field.insert('z'),
        "a selection can be replaced at the limit"
    );
    assert_eq!(field.text(), "z");
}

#[test]
fn masked_fields_mask_dots_per_character() {
    let mut field = TextInput::new().with_masked(true);
    field.insert_str("päss");
    assert_eq!(field.text(), "päss");
    assert_eq!(field.display_text(), "••••");
    assert_eq!(field.len(), 4);
    field.backspace();
    assert_eq!(field.text(), "päs", "one caret step per character");
}

#[test]
fn pointer_press_and_drag_select_a_range() {
    let mut field = input("abcdef");
    field.pointer_press(2, false);
    assert_eq!(field.selection(), None);
    assert_eq!(field.cursor(), 2);
    field.pointer_drag(5);
    assert_eq!(field.selected_text().as_deref(), Some("cde"));
    // Dragging back past the press keeps the press as the anchor.
    field.pointer_drag(1);
    assert_eq!(field.selected_text().as_deref(), Some("b"));
    // A drag past the end is clamped, not a panic.
    field.pointer_drag(99);
    assert_eq!(field.selection(), Some((2, 6)));
}

#[test]
fn typing_after_a_click_does_not_leave_a_phantom_selection() {
    let mut field = input("abc");
    field.pointer_press(1, false);
    // No drag: the press anchor equals the caret, so nothing is selected.
    assert!(!field.has_selection());
    field.insert('X');
    assert_eq!(field.text(), "aXbc");
    assert!(!field.has_selection(), "editing must clear the drag anchor");
    assert_eq!(field.cursor(), 2);
}

#[test]
fn shift_click_keeps_the_existing_anchor() {
    let mut field = input("abcdef");
    field.pointer_press(1, false);
    field.pointer_press(4, true);
    assert_eq!(field.selected_text().as_deref(), Some("bcd"));
}

#[test]
fn the_caret_blinks_on_a_half_second_clock() {
    let mut field = input("x");
    assert!(field.caret_visible());
    field.tick(CARET_BLINK_MS);
    assert!(!field.caret_visible());
    field.tick(CARET_BLINK_MS);
    assert!(field.caret_visible());
    // Editing resets the blink so the caret is solid while typing.
    field.tick(CARET_BLINK_MS);
    field.insert('y');
    assert!(field.caret_visible());
}

#[test]
fn clear_drops_text_and_selection() {
    let mut field = input("abc");
    field.select_all();
    field.clear();
    assert_eq!(field.text(), "");
    assert_eq!(field.cursor(), 0);
    assert!(!field.has_selection());
    assert_eq!(field.display_text(), "");
}
