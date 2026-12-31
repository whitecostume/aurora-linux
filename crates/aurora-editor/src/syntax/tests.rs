use super::*;
#[test]
fn language_by_extension() {
    assert_eq!(
        document_language(Some(Path::new("NOTES.MARKDOWN"))),
        "Markdown"
    );
    assert_eq!(document_language(None), "Text");
    assert_eq!(document_language(Some(Path::new("lib.rs"))), "Rust")
}
