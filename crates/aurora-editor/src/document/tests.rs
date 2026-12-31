use super::*;
#[test]
fn unicode_undo_keeps_save_boundary() {
    let mut d = Document::from_text("你好\n");
    d.jump(0, 2);
    d.insert("a");
    d.mark_saved();
    d.insert("b");
    d.insert("c");
    d.history(false);
    assert!(!d.modified());
    assert_eq!(d.body(), "你好a\n");
    d.history(false);
    assert!(d.modified());
}
#[test]
fn pairs_and_lines() {
    let mut d = Document::from_text("fn\n  ");
    d.jump(1, 2);
    d.type_text("{", true);
    assert_eq!(d.brackets(), Some((5, 6)));
    d.newline("  ", true);
    assert_eq!(d.body(), "fn\n  {\n    \n  }");
    d.move_line(true);
    assert_eq!(d.row(), 1);
    d.comment("// ");
    d.comment("// ");
    assert_eq!(d.body(), "fn\n    \n  {\n  }");
}
