use super::*;
use crate::input::MemoryClipboard;

fn doc(text: &str) -> Document {
    Document::from_text(text)
}

#[test]
fn text_round_trips_and_preserves_the_trailing_newline() {
    let with_newline = doc("one\ntwo\n");
    assert_eq!(with_newline.lines(), ["one", "two"]);
    assert_eq!(with_newline.text(), "one\ntwo\n");

    let mut without = doc("one\ntwo");
    assert_eq!(without.text(), "one\ntwo");
    without.move_caret(Move::DocumentEnd, false);
    assert!(without.insert_text("!"));
    assert_eq!(without.text(), "one\ntwo!");

    // A file of one empty line is not two lines.
    let empty = doc("");
    assert_eq!(empty.line_count(), 1);
    assert_eq!(empty.line(0), "");
}

#[test]
fn typing_inserts_at_the_caret_and_splits_on_newline() {
    let mut document = doc("");
    for character in "hello".chars() {
        assert!(document.insert_char(character));
    }
    assert_eq!(document.line(0), "hello");
    assert_eq!(document.cursor(), Position::new(0, 5));
    document.newline();
    document.insert_text("world");
    assert_eq!(document.lines(), ["hello", "world"]);
    assert_eq!(document.cursor(), Position::new(1, 5));
    assert!(document.modified());
}

#[test]
fn backspace_joins_lines_and_delete_forward_joins_the_next() {
    let mut document = doc("abc\ndef");
    document.set_caret(Position::new(1, 0), false);
    assert!(document.backspace());
    assert_eq!(document.lines(), ["abcdef"]);
    assert_eq!(document.cursor(), Position::new(0, 3));

    // Delete-forward at a line end pulls the next line up.
    let mut document = doc("abc\ndef");
    document.set_caret(Position::new(0, 3), false);
    assert!(document.delete_forward());
    assert_eq!(document.lines(), ["abcdef"]);
    assert_eq!(document.cursor(), Position::new(0, 3));

    // At the very end of the document there is nothing to delete.
    document.move_caret(Move::DocumentEnd, false);
    assert!(!document.delete_forward());
}

#[test]
fn vertical_movement_keeps_the_column_and_clamps_short_lines() {
    let mut document = doc("long line\nshort\nx");
    document.set_caret(Position::new(0, 8), false);
    document.move_caret(Move::Down, false);
    assert_eq!(document.cursor(), Position::new(1, 5), "clamped to 'short'");
    document.move_caret(Move::Down, false);
    assert_eq!(document.cursor(), Position::new(2, 1));
    document.move_caret(Move::Up, false);
    assert_eq!(document.cursor(), Position::new(1, 1));
}

#[test]
fn left_and_right_cross_line_boundaries() {
    let mut document = doc("ab\ncd");
    document.set_caret(Position::new(0, 0), false);
    document.move_caret(Move::Left, false);
    assert_eq!(document.cursor(), Position::new(0, 0), "at the very start");
    document.set_caret(Position::new(0, 2), false);
    document.move_caret(Move::Right, false);
    assert_eq!(
        document.cursor(),
        Position::new(1, 0),
        "wraps to the next line"
    );
    document.set_caret(Position::new(1, 0), false);
    document.move_caret(Move::Left, false);
    assert_eq!(document.cursor(), Position::new(0, 2), "wraps back");
}

#[test]
fn selection_spans_lines_and_typing_replaces_it() {
    let mut document = doc("hello\nworld");
    document.set_caret(Position::new(0, 2), false);
    document.move_caret(Move::DocumentEnd, true);
    assert_eq!(document.selected_text().as_deref(), Some("llo\nworld"));
    document.insert_char('X');
    assert_eq!(document.lines(), ["heX"]);
    assert_eq!(document.cursor(), Position::new(0, 3));
    assert!(!document.has_selection());
}

#[test]
fn shift_movement_extends_and_collapses_the_selection() {
    let mut document = doc("abcdef");
    document.set_caret(Position::new(0, 1), false);
    document.move_caret(Move::Right, true);
    document.move_caret(Move::Right, true);
    assert_eq!(document.selected_text().as_deref(), Some("bc"));
    document.move_caret(Move::Left, true);
    assert_eq!(document.selected_text().as_deref(), Some("b"));
    document.move_caret(Move::Left, true);
    assert_eq!(document.selection(), None, "crossing the anchor clears it");
    document.move_caret(Move::Right, false);
    assert_eq!(document.selection(), None, "plain movement drops it");
}

#[test]
fn word_movement_skips_punctuation() {
    let mut document = doc("one two-three");
    document.set_caret(Position::new(0, 13), false);
    document.move_caret(Move::WordLeft, false);
    assert_eq!(document.cursor().column, 8);
    document.move_caret(Move::WordLeft, false);
    assert_eq!(document.cursor().column, 4);
    document.move_caret(Move::WordRight, false);
    assert_eq!(document.cursor().column, 7);
}

#[test]
fn a_run_of_typed_characters_undoes_as_one_step() {
    let mut document = doc("");
    for character in "abc".chars() {
        document.insert_char(character);
    }
    document.insert_char('!');
    assert_eq!(document.line(0), "abc!");
    assert!(document.undo());
    assert_eq!(document.line(0), "", "the whole run is one undo step");
    assert!(!document.undo());
    assert!(document.redo());
    assert_eq!(document.line(0), "abc!");
}

#[test]
fn a_caret_move_ends_the_typing_run() {
    let mut document = doc("");
    document.insert_char('a');
    document.insert_char('b');
    document.move_caret(Move::Left, false);
    document.move_caret(Move::Right, false);
    document.insert_char('c');
    // Two steps: the "ab" run and the "c" after the move.
    assert!(document.undo());
    assert_eq!(document.line(0), "ab");
    assert!(document.undo());
    assert_eq!(document.line(0), "");
}

#[test]
fn undo_and_redo_cover_deletes_and_pastes() {
    let mut document = doc("abc");
    document.set_caret(Position::new(0, 3), false);
    document.backspace();
    assert_eq!(document.line(0), "ab");
    assert!(document.undo());
    assert_eq!(document.line(0), "abc");
    assert!(document.redo());
    assert_eq!(document.line(0), "ab");
    assert!(!document.can_redo() || document.redo());

    let mut clipboard = MemoryClipboard::new();
    clipboard.set("XY");
    document.paste(&mut clipboard);
    assert_eq!(document.line(0), "abXY");
    assert!(document.undo());
    assert_eq!(document.line(0), "ab");
}

#[test]
fn copy_cut_and_paste_use_the_clipboard() {
    let mut clipboard = MemoryClipboard::new();
    let mut document = doc("hello world");
    document.set_caret(Position::new(0, 6), false);
    document.move_caret(Move::LineEnd, true);
    assert_eq!(document.copy(&mut clipboard).as_deref(), Some("world"));
    assert_eq!(document.line(0), "hello world", "copy does not edit");

    assert_eq!(document.cut(&mut clipboard).as_deref(), Some("world"));
    assert_eq!(document.line(0), "hello ");
    document.set_caret(Position::new(0, 0), false);
    assert!(document.paste(&mut clipboard));
    assert_eq!(document.line(0), "worldhello ");
}

#[test]
fn unicode_columns_are_characters_not_bytes() {
    let mut document = doc("你好世界");
    document.set_caret(Position::new(0, 2), false);
    assert!(document.insert_char('X'));
    assert_eq!(document.line(0), "你好X世界");
    assert_eq!(document.cursor().column, 3);
    assert!(document.backspace());
    assert_eq!(document.line(0), "你好世界");
    assert_eq!(document.selected_text(), None);
    // Joining lines with CJK content keeps the caret on a character edge.
    let mut document = doc("你好\nworld");
    document.set_caret(Position::new(1, 0), false);
    document.backspace();
    assert_eq!(document.lines(), ["你好world"]);
    assert_eq!(document.cursor(), Position::new(0, 2));
}

#[test]
fn find_is_case_insensitive_and_wraps() {
    let mut document = doc("Alpha beta\nalpha gamma\nalpha");
    document.set_find_query("ALPHA");
    assert_eq!(document.find_matches().len(), 3);
    assert_eq!(document.find_current(), Some(0));
    assert!(document.find_next(true));
    assert_eq!(document.find_matches()[1].line, 1);
    assert_eq!(document.selected_text().as_deref(), Some("alpha"));
    assert!(document.find_next(true));
    assert!(document.find_next(true), "wraps to the first match");
    assert_eq!(document.find_current(), Some(0));
    assert!(document.find_next(false));
    assert_eq!(document.find_current(), Some(2));
}

#[test]
fn find_results_follow_edits() {
    let mut document = doc("one\ntwo");
    document.set_find_query("two");
    assert_eq!(document.find_matches().len(), 1);
    document.set_caret(Position::new(1, 3), false);
    document.backspace();
    document.refresh_find();
    assert_eq!(
        document.find_matches().len(),
        0,
        "the text no longer matches"
    );
    assert_eq!(document.find_current(), None);
}

#[test]
fn an_empty_query_matches_nothing() {
    let mut document = doc("anything");
    document.set_find_query("");
    assert!(document.find_matches().is_empty());
    assert!(!document.find_next(true));
}

#[test]
fn save_writes_the_file_and_clears_modified() {
    let dir = std::env::temp_dir().join(format!(
        "aurora-editor-doc-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("note.txt");
    std::fs::write(&path, "hello\n").unwrap();

    let mut document = Document::open(&path).unwrap();
    assert!(!document.modified());
    document.set_caret(Position::new(0, 5), false);
    document.insert_text("!");
    assert!(document.modified());
    document.save().unwrap();
    assert!(!document.modified());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello!\n");

    let saved_as = dir.join("copy.txt");
    document.save_as(&saved_as).unwrap();
    assert_eq!(document.path(), Some(saved_as.as_path()));
    assert_eq!(std::fs::read_to_string(&saved_as).unwrap(), "hello!\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_a_pathless_document_needs_save_as() {
    let mut document = doc("x");
    assert!(document.save().is_err());
}

#[test]
fn reset_drops_history_and_marks_clean() {
    let mut document = doc("a");
    document.insert_text("b");
    assert!(document.can_undo());
    document.reset("fresh\n");
    assert_eq!(document.text(), "fresh\n");
    assert!(!document.can_undo());
    assert!(!document.modified());
    assert_eq!(document.cursor(), Position::default());
}

#[test]
fn caret_line_column_is_one_based() {
    let mut document = doc("ab\ncd");
    document.set_caret(Position::new(1, 1), false);
    assert_eq!(document.caret_line_column(), (2, 2));
}
