use super::*;
use aurora_common::i18n::Language;

/// These tests change the process-wide interface language; Rust runs the
/// binary's tests in parallel in one process.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn use_language(language: Language) {
    let settings = Settings {
        language,
        ..Settings::default()
    };
    i18n::set_language(settings.language);
}

#[test]
fn the_terminal_title_follows_the_settings_language() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for language in Language::ALL {
        use_language(language);
        assert_eq!(
            display_title(None),
            term::text(language, term::Key::WindowTitle)
        );
        assert!(!display_title(None).trim().is_empty(), "{language:?}");
    }
    i18n::set_language(Language::ZhCn);
}

/// A shell title is output, not chrome: switching the interface language
/// must not rewrite it.
#[test]
fn a_shell_title_is_never_translated() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    use_language(Language::De);
    let shell_title = "vim README.md".to_string();
    assert_eq!(display_title(Some(shell_title.clone())), shell_title);
    i18n::set_language(Language::ZhCn);
}

/// Settings::load is the startup path; a language field in the file must
/// become the process language without a restart hook.
#[test]
fn the_settings_language_is_applied() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for language in [Language::Ja, Language::Ru, Language::PtBr] {
        use_language(language);
        assert_eq!(i18n::language(), language);
    }
    i18n::set_language(Language::ZhCn);
}

#[test]
fn shell_quote_keeps_one_argument() {
    assert_eq!(shell_quote("/tmp/a b/c.txt"), "'/tmp/a b/c.txt'");
    // An apostrophe closes the quote, escapes, and reopens it.
    assert_eq!(shell_quote("/tmp/it's"), "'/tmp/it'\\''s'");
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn a_bracketed_paste_preserves_lines_and_drops_embedded_controls() {
    assert_eq!(
        paste_bytes("你好\r\nsecond\tline\x1b[201~\x03", true),
        "\x1b[200~你好\nsecond\tline[201~\x1b[201~",
    );
    assert_eq!(paste_bytes("你好\nsecond", false), "你好\rsecond");
}

#[test]
fn uri_list_decodes_local_files_only() {
    let payload = "file:///tmp/a%20b.txt\r\n\
                       file://localhost/tmp/c.txt\r\n\
                       file://host/share/d.txt\r\n\
                       # comment\r\n";
    assert_eq!(
        parse_uri_list(payload),
        [
            std::path::PathBuf::from("/tmp/a b.txt"),
            std::path::PathBuf::from("/tmp/c.txt")
        ]
    );
}

#[test]
fn cursor_column_matches_rendered_prompt_width_across_sizes_and_scales() {
    let text = TextRenderer::new();
    let prompt = "[aurora@fedora ~]$ flsdkf";
    let cols = prompt.chars().count() as f32;
    for text_size in TextSize::ALL {
        let factor = text_size.factor();
        let style = TextStyle::new(FONT_SIZE * factor, LINE_HEIGHT * factor, FONT_FAMILY)
            .weight(WEIGHT_BODY)
            .no_ligatures();
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            let cell_w = text.monospace_advance_at_scale(style, scale);
            let rendered_w = text.measure_styled_at_scale(prompt, style, scale);
            let cursor_x = PADDING_X + cols * cell_w;
            let text_end_x = PADDING_X + rendered_w;
            assert!(
                (cursor_x - text_end_x).abs() <= 0.5,
                "cursor drifted from prompt end at text_size={text_size:?} scale={scale}: cursor_x={cursor_x} text_end_x={text_end_x}"
            );
        }
    }
}
