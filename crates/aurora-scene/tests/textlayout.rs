//! Link and exercise SkParagraph without relying on the host font inventory.
#![cfg(feature = "skia")]

use skia_safe::{
    FontMgr, icu,
    textlayout::{
        FontCollection, ParagraphBuilder, ParagraphStyle, TextStyle, TypefaceFontProvider,
    },
};

use aurora_scene::text::SkiaTextRenderer;
use aurora_text::{Canvas, TextColor, WEIGHT_TITLE};

#[test]
fn text_and_theme_changes_repaint_only_the_clipped_label() {
    use aurora_common::{settings::Settings, theme::Theme};
    use aurora_scene::{Label, Node, Rect, Scene};

    let mut settings = Settings::default();
    let mut root = Node::new(0, Rect::new(0, 0, 160, 80));
    let mut label = Node::new(1, Rect::new(10, 20, 180, 60));
    label.label = Some(Label {
        text: "Aurora".into(),
        style: aurora_text::TextStyle::new(24., 32., "Inter"),
    });
    root.children.push(label);
    let mut scene = Scene::new(root, Theme::from(&settings));
    let before = scene.snapshot();
    scene
        .edit(&[0], |n| n.label.as_mut().unwrap().text.push('!'))
        .unwrap();
    let after = scene.snapshot();
    let clipped = [Rect::new(10, 20, 160, 60)];
    assert_eq!(after.damage_since(&before), clipped);
    settings.dark = !settings.dark;
    scene.set_theme(Theme::from(&settings));
    assert_eq!(scene.snapshot().damage_since(&after), clipped);
}

#[test]
fn adapter_respects_weight_tracking_and_bitmap_contract() {
    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/assets/fonts/NotoSansSC-VF.ttf"
    ));
    let renderer = SkiaTextRenderer::from_files(&[("Noto Sans SC", path)]).unwrap();
    let body = aurora_text::TextStyle::new(24., 32., "Noto Sans SC");
    let title = body.weight(WEIGHT_TITLE);
    let text = "Aurora 0123";
    let rgba = [255, 255, 255, 128];
    let regular = renderer.rasterize_styled(text, body, rgba, 240.);
    let bold = renderer.rasterize_styled(text, title, rgba, 240.);
    assert_eq!((bold.width, bold.height), (240, 36));
    assert!(bold.pixels != regular.pixels);
    assert!(
        bold.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] > 0 && p[3] < 128 && p[0] > 240)
    );
    assert_eq!(renderer.measure_styled("", body), 0.);
    let width = renderer.measure_styled(text, body);
    assert!(width > 0. && renderer.measure_styled(text, body.tracking(0.10)) > width + 10.);
    let mut canvas = Canvas::new_transparent(240, 100);
    let wrapped = "Aurora\n0123";
    let height = renderer.draw_styled(
        &mut canvas,
        wrapped,
        0,
        0,
        240.,
        body,
        TextColor::rgb(255, 255, 255),
    );
    assert_eq!(height, renderer.measure_wrapped_styled(wrapped, body, 240.));
    assert_eq!(height, 64);
}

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
