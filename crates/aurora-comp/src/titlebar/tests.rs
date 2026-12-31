use super::*;
use aurora_text::Rect;

#[test]
fn a_700_px_window_places_icon_title_and_controls_from_the_design_css() {
    let layout = layout(0, 0, 700);
    // 1 px border + 11 px padding.
    assert_eq!(layout.icon, Rect::new(12.0, 9.0, 16.0, 16.0));
    // Icon right edge + the 7 px `.win-app` gap; line box 17 px tall.
    assert_eq!(layout.title, Rect::new(35.0, 9.0, 512.0, 17.0));
    assert_eq!(
        layout.title.right() + TITLE_GAP as f32,
        layout.controls[0].cell.x
    );
    // W - 145 = the cluster's left edge; four adjacent 34 px cells.
    assert_eq!(layout.controls[0].cell, Rect::new(555.0, 1.0, 34.0, 33.0));
    assert_eq!(layout.controls[3].cell, Rect::new(657.0, 1.0, 34.0, 33.0));
    assert_eq!(layout.controls[3].cell.right(), 691.0);
    for pair in layout.controls.windows(2) {
        assert_eq!(pair[0].cell.right(), pair[1].cell.x);
        assert_eq!(pair[0].cell.width, 34.0);
        assert_eq!(pair[0].cell.height, 33.0);
    }
    // Titlebar content and hairline are inside the border.
    assert_eq!(layout.titlebar, Rect::new(1.0, 1.0, 698.0, 33.0));
    assert_eq!(layout.hairline, Rect::new(1.0, 34.0, 698.0, 1.0));
}

#[test]
fn a_1352_px_maximised_window_keeps_the_cluster_at_the_right_edge() {
    let layout = layout(88, 32, 1352);
    assert_eq!(layout.icon, Rect::new(100.0, 41.0, 16.0, 16.0));
    assert_eq!(layout.title, Rect::new(123.0, 41.0, 1164.0, 17.0));
    assert_eq!(layout.controls[0].cell, Rect::new(1295.0, 33.0, 34.0, 33.0));
    assert_eq!(layout.controls[3].cell, Rect::new(1397.0, 33.0, 34.0, 33.0));
    // 1440 - 1 border - 8 padding.
    assert_eq!(layout.controls[3].cell.right(), 1431.0);
    assert_eq!(
        layout.controls[3].glyph,
        Rect::new(1409.0, 44.0, 10.0, 10.0)
    );
}

#[test]
fn the_measured_reference_rects_are_pinned() {
    // 700×470 frame at (130,150) from the design hand-off.
    let reference = layout(130, 150, 700);
    assert_eq!(reference.icon, Rect::new(142.0, 159.0, 16.0, 16.0));
    assert_eq!(reference.title, Rect::new(165.0, 159.0, 512.0, 17.0));
    let cells: Vec<Rect> = reference.controls.iter().map(|rects| rects.cell).collect();
    assert_eq!(
        cells,
        vec![
            Rect::new(685.0, 151.0, 34.0, 33.0),
            Rect::new(719.0, 151.0, 34.0, 33.0),
            Rect::new(753.0, 151.0, 34.0, 33.0),
            Rect::new(787.0, 151.0, 34.0, 33.0),
        ]
    );
    let glyphs: Vec<Rect> = reference.controls.iter().map(|rects| rects.glyph).collect();
    assert_eq!(
        glyphs,
        vec![
            Rect::new(697.0, 162.0, 10.0, 10.0),
            Rect::new(731.0, 162.0, 10.0, 10.0),
            Rect::new(765.0, 162.0, 10.0, 10.0),
            Rect::new(799.0, 162.0, 10.0, 10.0),
        ]
    );

    // 1352×868 maximised at (88,32).
    let maximised = layout(88, 32, 1352);
    assert_eq!(maximised.icon, Rect::new(100.0, 41.0, 16.0, 16.0));
    assert_eq!(maximised.title, Rect::new(123.0, 41.0, 1164.0, 17.0));
    assert_eq!(
        maximised
            .controls
            .iter()
            .map(|rects| rects.cell)
            .collect::<Vec<_>>(),
        vec![
            Rect::new(1295.0, 33.0, 34.0, 33.0),
            Rect::new(1329.0, 33.0, 34.0, 33.0),
            Rect::new(1363.0, 33.0, 34.0, 33.0),
            Rect::new(1397.0, 33.0, 34.0, 33.0),
        ]
    );
    assert_eq!(
        maximised
            .controls
            .iter()
            .map(|rects| rects.glyph)
            .collect::<Vec<_>>(),
        vec![
            Rect::new(1307.0, 44.0, 10.0, 10.0),
            Rect::new(1341.0, 44.0, 10.0, 10.0),
            Rect::new(1375.0, 44.0, 10.0, 10.0),
            Rect::new(1409.0, 44.0, 10.0, 10.0),
        ]
    );
}

#[test]
fn glyphs_are_centred_horizontally_and_sit_on_the_measured_top() {
    let layout = layout(0, 0, 700);
    for control in Control::ALL {
        let rects = layout.controls[control.index()];
        assert_eq!(rects.glyph.x, rects.cell.x + 12.0);
        assert_eq!(rects.glyph.y, 12.0);
        assert_eq!(rects.glyph.width, 10.0);
        assert_eq!(rects.glyph.height, 10.0);
        assert_eq!(rects.glyph.center_x(), rects.cell.center_x());
    }
}

#[test]
fn a_narrow_window_never_lets_the_title_run_under_the_controls() {
    let layout = layout(0, 0, 80);
    assert_eq!(layout.title.width, 0.0);
}

fn ink(bitmap: &TextBitmap) -> Vec<(i32, i32, u8)> {
    let mut pixels = Vec::new();
    for (index, pixel) in bitmap.pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] > 0 {
            pixels.push((
                index as i32 % bitmap.width as i32,
                index as i32 / bitmap.width as i32,
                pixel[3],
            ));
        }
    }
    pixels
}

#[test]
fn glyphs_are_strokes_not_filled_blocks() {
    for control in Control::ALL {
        // The PNG path is the one that ships; the vector is the fallback.
        // Both must stay line art rather than a solid 10×10 tile.
        for bitmap in [
            glyph_bitmap(control, [255, 255, 255, 255], 1.0),
            vector_glyph_bitmap(control, [255, 255, 255, 255], 1.0),
        ] {
            let pixels = ink(&bitmap);
            assert!(!pixels.is_empty(), "{control:?} painted no pixels at all");
            assert!(
                pixels.len() < 80,
                "{control:?} painted {} pixels in a 10x10 cell; that is a filled block",
                pixels.len()
            );
        }
    }
}

#[test]
fn the_vector_fallback_has_the_delivered_shapes() {
    let max = vector_glyph_bitmap(Control::Maximize, [255; 4], 1.0);
    let centre = (5 * max.width as i32 + 5) as usize * 4;
    let edge = (5 * max.width as i32 + 2) as usize * 4;
    assert_eq!(max.pixels[centre + 3], 0, "maximise must be hollow");
    assert!(max.pixels[edge + 3] > 0, "maximise needs a visible border");

    let min = vector_glyph_bitmap(Control::Minimize, [255; 4], 1.0);
    let row = 5 * min.width as i32;
    assert!(min.pixels[(row as usize + 5) * 4 + 3] > 0);
    assert_eq!(min.pixels[(min.width as i32 + 5) as usize * 4 + 3], 0);

    let close = vector_glyph_bitmap(Control::Close, [255; 4], 1.0);
    assert!(close.pixels[(5 * close.width as i32 + 5) as usize * 4 + 3] > 0);
    assert_eq!(close.pixels[(close.width as i32 + 1) as usize * 4 + 3], 0);

    let full = vector_glyph_bitmap(Control::Fullscreen, [255; 4], 1.0);
    let centre = (5 * full.width as i32 + 5) as usize * 4;
    assert_eq!(full.pixels[centre + 3], 0, "corners leave the middle empty");
    assert!(full.pixels[(2 * full.width as i32 + 2) as usize * 4 + 3] > 0);
}

#[test]
fn the_delivered_16_px_glyph_is_the_primary_source() {
    for control in Control::ALL {
        let path = glyph_source(control)
            .unwrap_or_else(|| panic!("{control:?} has no delivered 16 px PNG"));
        // The installed theme stores it at `.../16x16/...`; the vendored
        // packaging fallback names the same raster `-16.png`. Both are the
        // delivered 16 px source, which is the fact under test.
        let rendered = path.to_string_lossy();
        assert!(
            rendered.ends_with(".png")
                && (rendered.contains("/16x16/") || rendered.ends_with("-16.png")),
            "the glyph mask must come from the 16 px raster, got {path:?}"
        );
        // Minimise is the documented exception: its PNG collapses to a
        // 6 px rule, so it is rasterized from the delivered path instead.
        if control == Control::Minimize {
            continue;
        }
        let bitmap = glyph_bitmap(control, [0xED, 0xF6, 0xF2, 0xFF], 1.0);
        let pixels = ink(&bitmap);
        assert!(!pixels.is_empty());
        // The baked colour, not the source PNG's white/dark tint.
        let sample = pixels[0];
        let index = (sample.1 as usize * bitmap.width as usize + sample.0 as usize) * 4;
        assert_eq!(&bitmap.pixels[index..index + 3], &[0xED, 0xF6, 0xF2]);
    }
}

#[test]
fn the_minimise_rule_is_the_delivered_8px_line() {
    // `screens/maximized.png` measures the rule at x=1342–1349 (8 px) and
    // y=49–50 (2 rows) for the 10 px box at (1341,44); end pixels are 30 %
    // and both rows 68 % coverage. The PNG resize gave 6 px, hence the
    // analytic path.
    let bitmap = minimize_bitmap([0xFF, 0xFF, 0xFF, 0xFF], 1.0);
    let pixels = ink(&bitmap);
    let xs: Vec<i32> = pixels.iter().map(|(x, _, _)| *x).collect();
    let ys: Vec<i32> = pixels.iter().map(|(_, y, _)| *y).collect();
    assert_eq!(*xs.iter().min().unwrap(), 1);
    assert_eq!(*xs.iter().max().unwrap(), 8, "the rule must be 8 px wide");
    assert_eq!(*ys.iter().min().unwrap(), 4);
    assert_eq!(*ys.iter().max().unwrap(), 5, "the rule must be 2 rows");
    // The horizontal edges are the stroke's round-cap antialiasing, not a
    // hard end: 0.292 × 0.375 ≈ 28/255 alpha. The core is 0.375 ≈ 96.
    let alpha = |x: i32, y: i32| bitmap.pixels[((y * 10 + x) * 4 + 3) as usize];
    assert_eq!(alpha(1, 4), 28);
    assert_eq!(alpha(8, 5), 28);
    assert_eq!(alpha(4, 4), 96);
    assert_eq!(alpha(4, 5), 96);
}

#[test]
fn a_2x_glyph_is_rasterized_at_twice_the_physical_size() {
    let bitmap = glyph_bitmap(Control::Close, [255; 4], 2.0);
    assert_eq!(bitmap.width, 20);
    assert_eq!(bitmap.height, 20);
    let pixels = ink(&bitmap);
    assert!(!pixels.is_empty());
    assert!(pixels.iter().all(|(x, y, _)| *x < 20 && *y < 20));
}
