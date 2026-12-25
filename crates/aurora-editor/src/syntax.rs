//! Document language selection for the status bar.

use std::path::Path;

/// The status bar's language slot.
///
/// The delivery shows `Markdown` for a Markdown document; this editor opens
/// plain text, so every other extension (and an untitled buffer) is `Text`.
pub(super) fn document_language(path: Option<&Path>) -> &'static str {
    let Some(extension) = path
        .and_then(Path::extension)
        .and_then(|extension| extension.to_str())
    else {
        return "Text";
    };
    if extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown") {
        "Markdown"
    } else {
        "Text"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_language_slot_separates_markdown_and_plain_text() {
        assert_eq!(document_language(Some(Path::new("notes.md"))), "Markdown");
        assert_eq!(
            document_language(Some(Path::new("NOTES.MARKDOWN"))),
            "Markdown"
        );
        assert_eq!(document_language(Some(Path::new("notes.txt"))), "Text");
        assert_eq!(document_language(None), "Text");
    }
}
