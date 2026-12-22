//! Link and exercise SkParagraph without relying on the host font inventory.
#![cfg(feature = "skia")]

use skia_safe::{
    FontMgr, icu,
    textlayout::{
        FontCollection, ParagraphBuilder, ParagraphStyle, TextStyle, TypefaceFontProvider,
    },
};

use aurora_scene::text::SkiaTextRenderer;
use aurora_text::{RasterSurface, TextColor, WEIGHT_TITLE};

#[test]
fn text_and_theme_changes_repaint_only_the_clipped_label() {
    use aurora_common::{settings::Settings, theme::Theme};
    use aurora_scene::{Label, Node, Rect, Scene};

    let mut settings = Settings::default();
    let mut root = Node::new(0, Rect::new(0, 0, 160, 80));
    let mut label = Node::new(1, Rect::new(10, 20, 180, 60));
    label.label = Some(Label::new(
        "Aurora",
        aurora_text::TextStyle::new(24., 32., "Inter"),
    ));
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
    let mut canvas = RasterSurface::new_transparent(240, 100);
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

#[test]
fn wrapped_labels_and_input_share_the_packaged_text_engine() {
    use aurora_text::{
        InputRect, InputRenderer, InputStyle, TextInput, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_MEDIUM,
        WEIGHT_STRONG, WEIGHT_THIN, draw_text_input,
    };
    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/assets/fonts/NotoSansSC-VF.ttf"
    ));
    let mut engine = SkiaTextRenderer::from_files(&[("Noto Sans SC", path)]).unwrap();
    for weight in [
        WEIGHT_THIN,
        WEIGHT_BODY,
        WEIGHT_MEDIUM,
        WEIGHT_LABEL,
        WEIGHT_TITLE,
        WEIGHT_STRONG,
    ] {
        let style = aurora_text::TextStyle::new(16., 24., "Noto Sans SC").weight(weight);
        let text = "Aurora 极光\n第二行\n第三行";
        let (bitmap, lines) = engine.rasterize_wrapped_styled(text, style, [255; 4], 160., 2);
        assert_eq!((lines, bitmap.height), (2, 52));
        assert_eq!(engine.measure_wrapped_styled(text, style, 160.), 72);
        assert!(
            engine
                .layout(text, style, [255; 4], 160., true)
                .did_exceed_max_lines()
        );
    }
    let style = InputStyle {
        font_size: 16.,
        line_height: 24.,
        family: "Noto Sans SC",
        text: TextColor::rgb(255, 255, 255),
        placeholder: TextColor::rgb(130, 130, 130),
        background: TextColor::rgb(20, 20, 20),
        border: TextColor::rgb(80, 80, 80),
        accent: TextColor::rgb(0, 140, 250),
        radius: 4.,
        padding: 6.,
    };
    assert_eq!(engine.input_metrics("", &style, 80.).caret_x, [0.]);
    let text = "A极𠀀光B  ";
    let m = engine.input_metrics(text, &style, 20.);
    assert_eq!(m.caret_x.len(), text.chars().count() + 1);
    assert!(m.caret_x.windows(2).all(|x| x[0] <= x[1]));
    assert!(m.caret_x[4] > m.caret_x[3] && m.caret_x[7] > m.caret_x[5]);
    let mut input = TextInput::new();
    input.set_text("Aurora 极光 Aurora 极光");
    let mut canvas = RasterSurface::new_transparent(120, 40);
    let rect = InputRect::new(4, 4, 100, 32);
    let x = draw_text_input(&mut canvas, &mut engine, &mut input, rect, &style, true, "");
    assert!(input.scroll() > 0. && (10..=98).contains(&x));
    input.pointer_press(0, false);
    input.pointer_press(2, true);
    assert_eq!(input.selection(), Some((0, 2)));
    let x = draw_text_input(&mut canvas, &mut engine, &mut input, rect, &style, true, "");
    assert!((10..=98).contains(&x));
}

#[test]
fn skia_input_handles_combining_marks_long_scroll_and_preedit_underline() {
    use aurora_text::{
        InputRect, InputRenderer, InputStyle, TextInput, draw_text_input_with_preedit,
    };

    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/assets/fonts/NotoSansSC-VF.ttf"
    ));
    let mut engine = SkiaTextRenderer::from_files(&[("Noto Sans SC", path)]).unwrap();
    let style = InputStyle {
        font_size: 14.,
        line_height: 20.,
        family: "Noto Sans SC",
        text: TextColor::rgb(255, 255, 255),
        placeholder: TextColor::rgb(130, 130, 130),
        background: TextColor::rgba(0, 0, 0, 0),
        border: TextColor::rgba(0, 0, 0, 0),
        accent: TextColor::rgb(32, 200, 140),
        radius: 0.,
        padding: 4.,
    };

    // Combining acute accent after 'e' stays monotonic and bounded.
    let combining = "e\u{0301}极光";
    let metrics = engine.input_metrics(combining, &style, 200.);
    assert_eq!(metrics.caret_x.len(), combining.chars().count() + 1);
    assert!(metrics.caret_x.windows(2).all(|w| w[0] <= w[1]));
    assert!(metrics.width > 0.);

    // 500-char AI prompt scrolls horizontally while keeping caret inside viewport.
    let mut long = TextInput::new().with_max_chars(500);
    long.set_text("极光".repeat(250));
    let mut canvas = RasterSurface::new_transparent(240, 32);
    let rect = InputRect::new(0, 0, 240, 32);
    let caret = draw_text_input_with_preedit(
        &mut canvas,
        &mut engine,
        &mut long,
        rect,
        &style,
        true,
        "",
        None,
    );
    assert!(long.scroll() > 1000.);
    assert!((4..=236).contains(&caret));

    // Preedit range paints the underline at the bottom of the line box.
    let mut composing = TextInput::new();
    composing.set_text("找你好");
    let mut preedit_canvas = RasterSurface::new_transparent(160, 28);
    draw_text_input_with_preedit(
        &mut preedit_canvas,
        &mut engine,
        &mut composing,
        InputRect::new(0, 0, 160, 28),
        &style,
        false,
        "",
        Some(1..3),
    );
    let pixels = preedit_canvas.into_pixels();
    // text_y = (28 - 20)/2 = 4, underline y = 23.
    let underlined = (0..160)
        .filter(|&x| pixels[(23 * 160 + x) * 4 + 3] > 200)
        .count();
    assert!(
        underlined >= 20,
        "expected preedit underline pixels, got {underlined}"
    );
}
