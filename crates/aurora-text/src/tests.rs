use super::*;

#[test]
fn measuring_a_label_is_independent_of_its_drawing_width() {
    // `rasterize` returns a bitmap exactly `max_width` wide, so a caller
    // that right-aligns by `bitmap.width` is off by the whole drawing
    // surface. `measure` is the real width, and it must not depend on what
    // the caller would have wrapped into.
    let renderer = TextRenderer::new();
    let short = renderer.measure("应用", 8.0, "Inter");
    let long = renderer.measure("最近的网络・已连接", 8.0, "Inter");
    assert!(
        short > 0.0,
        "an empty measurement would right-align to the anchor"
    );
    assert!(long > short, "a longer label must measure wider");
    // A CJK glyph is about one em, so two characters at 8 px are near 16.
    assert!(
        (14.0..=20.0).contains(&short),
        "two CJK glyphs measure {short}"
    );
    assert_eq!(renderer.measure("", 8.0, "Inter"), 0.0);
}

#[test]
fn a_styled_weight_is_heavier_than_the_default_body_weight() {
    let renderer = TextRenderer::new();
    let base = TextStyle::new(13.0, 18.0, "Inter");
    let body = renderer.rasterize_styled("Aurora 设计", base, [255; 4], 220.0);
    let title =
        renderer.rasterize_styled("Aurora 设计", base.weight(WEIGHT_TITLE), [255; 4], 220.0);
    let ink = |bitmap: &TextBitmap| -> u64 {
        bitmap
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| u64::from(pixel[3]))
            .sum()
    };
    assert!(
        ink(&title) > ink(&body),
        "650 weight must put more ink on the canvas than 400 ({} vs {})",
        ink(&title),
        ink(&body)
    );
}

#[test]
fn tracking_widens_a_styled_label() {
    let renderer = TextRenderer::new();
    let style = TextStyle::new(13.0, 18.0, "Inter");
    let tight = renderer.measure_styled("IIII", style);
    let tracked = renderer.measure_styled("IIII", style.tracking(0.2));
    assert!(
        tracked > tight,
        "0.2em tracking must widen the run ({tracked} vs {tight})"
    );
}

#[test]
fn rasterized_title_has_visible_light_pixels() {
    let mut renderer = TextRenderer::new();
    let bitmap = renderer.rasterize(
        "Aurora Test Client",
        13.0,
        18.0,
        "Inter",
        [0xDC, 0xE1, 0xEE, 0xFF],
        280.0,
    );

    let pixels = bitmap.pixels.as_chunks::<4>().0;
    let max_alpha = pixels.iter().map(|pixel| pixel[3]).max().unwrap_or(0);
    let max_red = pixels.iter().map(|pixel| pixel[0]).max().unwrap_or(0);
    println!(
        "title bitmap {}x{} max_alpha={} max_red={}",
        bitmap.width, bitmap.height, max_alpha, max_red
    );
    assert!(max_alpha > 0);
    assert!(max_red > 100, "text RGB should be light, got {max_red}");

    let premultiplied = bitmap.premultiplied_rgba();
    assert_eq!(premultiplied.len(), bitmap.pixels.len());
    for (source, premul) in bitmap
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(premultiplied.as_chunks::<4>().0)
    {
        assert_eq!(source[3], premul[3], "alpha must be preserved");
        for channel in 0..3 {
            let expected = (source[channel] as u32 * source[3] as u32 + 127) / 255;
            assert_eq!(premul[channel] as u32, expected);
        }
    }
    assert!(max_alpha > 0);
    assert!(max_red > 100, "text RGB should be light, got {max_red}");
}

#[test]
fn a_wrapped_body_is_measured_and_painted_at_the_same_height() {
    let mut renderer = TextRenderer::new();
    let body =
        "aurora-image: 29 components staged, including the compositor and every first-party app";
    let lines = renderer.wrap_lines(body, 8.5, 12.0, "Inter", 220.0, 2);
    assert_eq!(lines, 2, "the long body must be capped at two lines");
    let bitmap =
        renderer.rasterize_wrapped(body, 8.5, 12.0, "Inter", [0xFF, 0xFF, 0xFF, 0xFF], 220.0, 2);
    // Two 12 px lines plus the 4 px slack every rasterized bitmap carries.
    assert_eq!(bitmap.height, 28);
    assert_eq!(bitmap.width, 220);
    let max_alpha = bitmap
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .max()
        .unwrap_or(0);
    assert!(max_alpha > 0, "the wrapped body painted nothing");
}

#[test]
fn a_short_body_still_occupies_the_reserved_lines() {
    let mut renderer = TextRenderer::new();
    assert_eq!(
        renderer.wrap_lines("Done", 8.5, 12.0, "Inter", 220.0, 2),
        1,
        "a short body is one line, not zero"
    );
    // The bitmap keeps the reserved height so the caller's layout does not
    // depend on how much text happened to arrive.
    let bitmap = renderer.rasterize_wrapped("Done", 8.5, 12.0, "Inter", [0xFF; 4], 220.0, 2);
    assert_eq!(bitmap.height, 28);
    // Zero lines is not a crash; it is simply nothing to draw.
    assert_eq!(renderer.wrap_lines("Done", 8.5, 12.0, "Inter", 220.0, 0), 0);
}

#[test]
fn a_weighted_label_paints_more_ink_than_a_regular_one() {
    // `rasterize_weighted` exists so the toast title can be semibold while
    // every other label keeps using `rasterize`. If the weight were dropped
    // the two bitmaps would be identical, which is what this pins.
    let mut renderer = TextRenderer::new();
    let ink = |bitmap: &TextBitmap| {
        bitmap
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[3] as u32)
            .sum::<u32>()
    };
    let regular = renderer.rasterize("Build finished", 10.0, 13.0, "Inter", [0xFF; 4], 200.0);
    let bold = renderer.rasterize_weighted(
        "Build finished",
        10.0,
        13.0,
        "Inter",
        Weight::SEMIBOLD,
        [0xFF; 4],
        200.0,
    );
    assert!(
        ink(&bold) > ink(&regular),
        "semibold should carry more ink: regular {} bold {}",
        ink(&regular),
        ink(&bold)
    );
}

#[test]
fn a_scaled_blit_shrinks_the_source_and_averages_instead_of_sampling() {
    // A 4x4 source: the left half opaque white, the right half transparent.
    // At 0.5x the destination is 2x2, and each destination pixel covers a
    // 2x2 source block — all four of which are the same colour, so the
    // average is exact. This is the case that must be right for a page
    // background to stay uniform.
    let mut source = RasterSurface::new_transparent(4, 4);
    for y in 0..4 {
        for x in 0..2 {
            source.fill_rect(x, y, 1, 1, Color::rgba(255, 255, 255, 255));
        }
    }
    let mut target = RasterSurface::new_transparent(4, 4);
    target.draw_surface_scaled(&source, 0, 0, 0.5);
    let pixel = |canvas: &RasterSurface, x: i32, y: i32| {
        let index = ((y * canvas.width + x) * 4) as usize;
        [
            canvas.rgba()[index],
            canvas.rgba()[index + 1],
            canvas.rgba()[index + 2],
            canvas.rgba()[index + 3],
        ]
    };
    assert_eq!(pixel(&target, 0, 0), [255, 255, 255, 255], "white half");
    assert_eq!(pixel(&target, 1, 0)[3], 0, "transparent half");
    // Nothing was drawn outside the scaled rectangle.
    assert_eq!(pixel(&target, 3, 3)[3], 0);

    // A half-covered destination pixel must come out half-transparent, not
    // snap to either side. 0.75x puts a destination pixel over 1.33 source
    // columns, so the middle one straddles the edge.
    let mut target = RasterSurface::new_transparent(8, 8);
    target.draw_surface_scaled(&source, 0, 0, 0.75);
    let edge = pixel(&target, 0, 0)[3];
    assert!(edge > 0, "the covered pixel must have ink");
    let last = pixel(&target, 2, 0)[3];
    assert!(
        last < 255,
        "the straddling pixel must be partial, got {last}"
    );
}

#[test]
fn a_scaled_blit_at_one_is_the_plain_blit() {
    // The settings window draws at 1.0 in a large window; that path must
    // not go through the box filter and change any pixel.
    let mut source = RasterSurface::new_transparent(3, 3);
    source.fill_rect(1, 1, 1, 1, Color::rgba(40, 110, 255, 200));
    let mut scaled = RasterSurface::new_transparent(3, 3);
    scaled.draw_surface_scaled(&source, 0, 0, 1.0);
    let mut plain = RasterSurface::new_transparent(3, 3);
    plain.draw_surface(&source, 0, 0);
    assert_eq!(scaled.into_pixels(), plain.into_pixels());
}

#[test]
fn blended_rgba_is_clipped_and_opaque_pixels_are_copied() {
    let mut canvas = RasterSurface::new(4, 4, Palette::DARK);
    let before = canvas.rgba();
    // Two opaque red pixels at (1, 1) and (2, 1).
    let source = [
        255, 0, 0, 255, 255, 0, 0, 255, //
        255, 0, 0, 255, 255, 0, 0, 255,
    ];
    canvas.blend_rgba(&source, 2, 2, 1, 1);
    let pixel = |x: i32, y: i32| {
        let index = ((y * 4 + x) * 4) as usize;
        [
            canvas.rgba()[index],
            canvas.rgba()[index + 1],
            canvas.rgba()[index + 2],
            canvas.rgba()[index + 3],
        ]
    };
    assert_eq!(pixel(1, 1), [255, 0, 0, 255], "opaque pixels replace");
    assert_eq!(pixel(2, 1), [255, 0, 0, 255], "the second column too");
    assert_eq!(pixel(0, 0), before[0..4], "outside the blit is untouched");
    // Off-canvas coordinates clip instead of panicking.
    canvas.blend_rgba(&source, 2, 2, -1, 3);
    canvas.blend_rgba(&source, 2, 2, 3, 3);
}

#[test]
fn input_metrics_give_a_monotonic_caret_per_character() {
    let mut renderer = TextRenderer::new();
    let metrics = renderer.measure_input("abc", 13.0, 18.0, "Inter", 200.0);
    assert_eq!(
        metrics.caret_x.len(),
        4,
        "one entry per character plus the end"
    );
    assert_eq!(metrics.caret_x[0], 0.0, "the caret starts at the left edge");
    for pair in metrics.caret_x.windows(2) {
        assert!(
            pair[1] >= pair[0],
            "caret positions must not go backwards: {:?}",
            metrics.caret_x
        );
    }
    assert!(metrics.width > 0.0);
    assert!(
        *metrics.caret_x.last().unwrap() >= metrics.width - 0.5,
        "the final caret sits at the end of the run"
    );
}

#[test]
fn input_metrics_of_an_empty_field_are_a_single_position() {
    let mut renderer = TextRenderer::new();
    let metrics = renderer.measure_input("", 13.0, 18.0, "Inter", 200.0);
    assert_eq!(metrics.caret_x, vec![0.0]);
    assert_eq!(metrics.width, 0.0);
}

#[test]
fn a_drawn_text_input_paints_background_text_and_caret() {
    use crate::input::TextInput;
    let mut renderer = TextRenderer::new();
    let mut canvas = RasterSurface::new_transparent(300, 60);
    let mut input = TextInput::new();
    input.set_text("hello");
    let style = InputStyle {
        font_size: 13.0,
        line_height: 18.0,
        family: "Inter",
        text: TextColor::rgb(0xFF, 0xFF, 0xFF),
        placeholder: TextColor::rgb(0x80, 0x80, 0x80),
        background: TextColor::rgb(0x20, 0x20, 0x20),
        border: TextColor::rgb(0x40, 0x40, 0x40),
        accent: TextColor::rgb(0x40, 0x6E, 0xFF),
        radius: 8.0,
        padding: 10.0,
    };
    draw_text_input(
        &mut canvas,
        &mut renderer,
        &mut input,
        InputRect::new(10, 10, 200, 36),
        &style,
        true,
        "Password",
    );
    let pixels = canvas.into_pixels();
    let lit = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] > 0 && pixel[0] as u32 + pixel[1] as u32 + pixel[2] as u32 > 240)
        .count();
    assert!(lit > 40, "the field painted only {lit} lit pixels");
    let accent = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[2] as u32 > 150 && pixel[2] as u32 > pixel[0] as u32 + 40)
        .count();
    assert!(accent > 20, "no accent caret/focus ring ({accent} px)");
}

#[test]
fn scrolled_text_input_keeps_text_inside_the_field() {
    use crate::input::TextInput;
    let mut renderer = TextRenderer::new();
    let mut canvas = RasterSurface::new_transparent(400, 60);
    let mut input = TextInput::new();
    input.set_text("a very long value that cannot fit in the field");
    let style = InputStyle {
        font_size: 13.0,
        line_height: 18.0,
        family: "Inter",
        text: TextColor::rgb(0xFF, 0xFF, 0xFF),
        placeholder: TextColor::rgb(0x80, 0x80, 0x80),
        background: TextColor::rgb(0x20, 0x20, 0x20),
        border: TextColor::rgb(0x40, 0x40, 0x40),
        accent: TextColor::rgb(0x40, 0x6E, 0xFF),
        radius: 8.0,
        padding: 10.0,
    };
    draw_text_input(
        &mut canvas,
        &mut renderer,
        &mut input,
        InputRect::new(10, 10, 120, 36),
        &style,
        true,
        "",
    );
    {
        let pixels = canvas.into_pixels();
        // Nothing may be painted to the right of the field's 130 px edge.
        let mut outside = 0;
        for y in 0..60 {
            for x in 131..400 {
                let index = (y * 400 + x) * 4;
                if pixels[index..index + 4].iter().any(|byte| *byte > 0) {
                    outside += 1;
                }
            }
        }
        assert_eq!(outside, 0, "text leaked {outside} px outside the field");
        let glyph_pixels = (17..39)
            .flat_map(|y| (22..116).map(move |x| (y * 400 + x) * 4))
            .filter(|&index| pixels[index] > 160 && pixels[index + 1] > 160)
            .count();
        assert!(
            glyph_pixels > 20,
            "the scrolled suffix was clipped before painting"
        );
    }
    assert!(
        input.scroll() > 0.0,
        "a long value must scroll to keep the caret visible"
    );
}
#[test]
fn mask_combines_tint_and_coverage_and_clips_at_edges() {
    let mut target = RasterSurface::new_transparent(3, 1);
    let tint = Color::rgba(255, 0, 0, 128);
    target.blend_mask(&[0, 128, 255], (3, 1), (-1, 0), tint);
    target.blend_mask(&[255], (2, 1), (1, 0), tint);
    assert_eq!(
        target.into_pixels(),
        [255, 0, 0, 64, 255, 0, 0, 128, 0, 0, 0, 0]
    );
}
#[test]
fn a_gradient_fill_keeps_the_rounded_edge() {
    let mut canvas = RasterSurface::new_transparent(40, 40);
    canvas.fill_linear_gradient(
        Rect::new(4., 4., 32., 32.),
        8.,
        0.,
        [(0., Color::rgb(255, 255, 0)), (1., Color::rgb(255, 0, 255))],
    );

    let pixels = canvas.into_pixels();
    let at = |x: i32, y: i32| {
        let index = ((y * 40 + x) * 4) as usize;
        [
            pixels[index],
            pixels[index + 1],
            pixels[index + 2],
            pixels[index + 3],
        ]
    };

    // Inside the rect: the colour follows y, not x.
    let top = at(20, 8);
    let bottom = at(20, 32);
    assert_eq!(top[3], 255);
    assert_eq!(bottom[3], 255);
    assert!(top[1] > 200, "the top row should still be yellow: {top:?}");
    assert!(bottom[2] > 200, "the bottom row should be blue: {bottom:?}");

    // The corner outside the 8 px radius stays untouched.
    assert_eq!(at(4, 4)[3], 0, "the rounded corner was filled");
    assert_eq!(at(0, 20)[3], 0, "the fill escaped the rect");
}
#[test]
fn a_rounded_stroke_follows_the_arc_instead_of_squaring_it_off() {
    let mut canvas = RasterSurface::new_transparent(40, 40);
    canvas.stroke_rounded_rect(4.0, 4.0, 32.0, 32.0, 8.0, Color::rgba(255, 255, 255, 255));
    let pixels = canvas.into_pixels();
    let at = |x: i32, y: i32| {
        let index = ((y * 40 + x) * 4) as usize;
        pixels[index + 3]
    };

    // The middle of each edge is drawn.
    assert!(at(20, 4) > 0, "top edge");
    assert!(at(20, 35) > 0, "bottom edge");
    assert!(at(4, 20) > 0, "left edge");
    assert!(at(35, 20) > 0, "right edge");

    // The straight corner of the bounding box is *outside* the arc, so it
    // must stay empty. This is the difference from `stroke_rect`, which
    // would paint all four corners solid.
    assert_eq!(at(4, 4), 0, "the corner of the bounding box was painted");
    assert_eq!(at(35, 4), 0);
    assert_eq!(at(4, 35), 0);
    assert_eq!(at(35, 35), 0);

    // The interior is not filled: a ring, not a disc.
    assert_eq!(at(20, 20), 0, "the stroke filled the middle");
}

#[test]
fn a_stroke_hugs_its_fill() {
    // With the same geometry the ring must sit on the fill's edge, never
    // outside it: a fill of radius 8 and a ring of radius 8 share the arc.
    let mut filled = RasterSurface::new_transparent(40, 40);
    filled.fill_rounded_rect(4.0, 4.0, 32.0, 32.0, 8.0, Color::rgba(1, 1, 1, 255));
    let mut ringed = RasterSurface::new_transparent(40, 40);
    ringed.stroke_rounded_rect(4.0, 4.0, 32.0, 32.0, 8.0, Color::rgba(1, 1, 1, 255));
    let fill = filled.into_pixels();
    let ring = ringed.into_pixels();
    for y in 0..40 {
        for x in 0..40 {
            let index = ((y * 40 + x) * 4) as usize;
            if ring[index + 3] > 0 {
                assert!(
                    fill[index + 3] > 0,
                    "the ring painted ({x},{y}) outside the fill"
                );
            }
        }
    }
}

#[test]
fn preedit_underline_only_spans_the_composing_range() {
    struct FixedWidthRenderer;
    impl InputRenderer for FixedWidthRenderer {
        fn input_metrics(
            &mut self,
            text: &str,
            _style: &InputStyle<'_>,
            _width: f32,
        ) -> InputMetrics {
            let count = text.chars().count();
            InputMetrics {
                width: (count * 10) as f32,
                caret_x: (0..=count).map(|i| (i * 10) as f32).collect(),
            }
        }
        fn input_bitmap(
            &mut self,
            _text: &str,
            _style: &InputStyle<'_>,
            _color: TextColor,
            width: f32,
        ) -> TextBitmap {
            let w = width.ceil().max(1.0) as u32;
            TextBitmap {
                width: w,
                height: 16,
                pixels: vec![0; (w * 16 * 4) as usize],
            }
        }
    }

    let mut canvas = RasterSurface::new_transparent(120, 24);
    let mut input = TextInput::new();
    input.set_text("ab你好cd");
    let style = InputStyle {
        font_size: 13.0,
        line_height: 16.0,
        family: "Inter",
        text: Color::rgba(255, 255, 255, 255),
        placeholder: Color::rgba(150, 150, 150, 255),
        background: Color::rgba(0, 0, 0, 0),
        border: Color::rgba(0, 0, 0, 0),
        accent: Color::rgba(32, 200, 140, 255),
        radius: 0.0,
        padding: 4.0,
    };
    draw_text_input_with_preedit(
        &mut canvas,
        &mut FixedWidthRenderer,
        &mut input,
        InputRect::new(0, 0, 120, 24),
        &style,
        false,
        "",
        Some(2..4),
    );
    let pixels = canvas.into_pixels();
    let alpha = |x: usize, y: usize| pixels[(y * 120 + x) * 4 + 3];
    // text_y = (24 - 16)/2 = 4, underline y = 4 + 16 - 1 = 19.
    // Committed prefix "ab" spans x=4..24; preedit "你好" spans x=24..44; suffix "cd" spans x=44..64.
    assert_eq!(alpha(10, 19), 0, "committed prefix must not be underlined");
    assert!(alpha(30, 19) > 200, "preedit range must be underlined");
    assert_eq!(alpha(50, 19), 0, "committed suffix must not be underlined");
}
