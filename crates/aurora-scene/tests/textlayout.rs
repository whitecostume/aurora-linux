//! Link and exercise SkParagraph without relying on the host font inventory.
#![cfg(feature = "skia")]

use skia_safe::{
    FontMgr, icu,
    textlayout::{
        FontCollection, ParagraphBuilder, ParagraphStyle, TextStyle, TypefaceFontProvider,
    },
};

#[test]
fn shipped_font_shapes_latin_and_cjk_with_no_system_fallback() {
    icu::init();
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/assets/fonts/NotoSansSC-VF.ttf"
    ))
    .unwrap();
    let face = FontMgr::custom_empty()
        .unwrap()
        .new_from_bytes(&data, None)
        .unwrap();
    let mut provider = TypefaceFontProvider::new();
    provider.register_typeface(face, Some("Fixture"));
    let mut fonts = FontCollection::new();
    fonts.set_asset_font_manager(Some(provider.into()));
    fonts.disable_font_fallback();
    let mut style = TextStyle::new();
    style.set_font_families(&["Fixture"]).set_font_size(16.);
    let mut paragraph = ParagraphStyle::new();
    paragraph.set_text_style(&style);
    let mut builder = ParagraphBuilder::new(&paragraph, fonts);
    builder.add_text("Aurora\n\u{6781}\u{5149}");
    let mut text = builder.build();
    text.layout(512.);
    assert_eq!(text.unresolved_glyphs(), Some(0));
    assert_eq!(text.line_number(), 2);
    assert!(text.longest_line() > 0.);
}
