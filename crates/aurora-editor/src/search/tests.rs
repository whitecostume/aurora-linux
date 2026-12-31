use super::*;
#[test]
fn options_and_undo() {
    let mut d = Document::from_text("你好 Cat cat cats\nCAT");
    let mut s = Search {
        open: true,
        word: true,
        ..Default::default()
    };
    s.query.set_text("cat");
    s.scan(&d);
    assert_eq!(s.hits, [3..6, 7..10, 16..19]);
    s.exact = true;
    s.scan(&d);
    assert_eq!(s.hits.len(), 1);
    s.regex = true;
    s.query.set_text("[");
    s.scan(&d);
    assert!(s.invalid && s.hits.is_empty());
    s.query.set_text("[Cc]at");
    s.scan(&d);
    d.replace(&s.hits, "猫");
    assert_eq!(d.body(), "你好 猫 猫 cats\nCAT");
    d.key(super::super::Keysym::z, true, false, 1);
    assert_eq!(d.body(), "你好 Cat cat cats\nCAT")
}
