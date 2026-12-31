use super::*;
use crate::WEIGHT_LABEL;

fn bounds(width: f32, height: f32) -> Rect {
    Rect::new(0.0, 0.0, width, height)
}

#[test]
fn fixed_items_keep_their_size_and_gap() {
    let items = [Item::fixed(16.0), Item::fixed(40.0)];
    let rects = row(
        bounds(300.0, 60.0),
        Edges::new(0.0, 8.0, 0.0, 11.0),
        7.0,
        &items,
        Align::Center,
        Justify::Start,
    );
    assert_eq!(rects.len(), 2);
    assert_eq!(rects[0].x, 11.0);
    assert_eq!(rects[0].width, 16.0);
    assert_eq!(rects[0].y, (60.0 - 16.0) / 2.0);
    assert_eq!(rects[1].x, 11.0 + 16.0 + 7.0);
    assert_eq!(rects[1].width, 40.0);
    // The second item is 40 px tall and centred, not stretched.
    assert_eq!(rects[1].height, 40.0);
    assert_eq!(rects[1].y, (60.0 - 40.0) / 2.0);
}

#[test]
fn flex_items_share_the_remaining_width_equally() {
    let items = [
        Item::fixed(100.0),
        Item::flex(),
        Item::flex(),
        Item::fixed(50.0),
    ];
    // 400 - 150 - 3*10 = 220, so each flex item gets 110.
    let rects = row(
        bounds(400.0, 40.0),
        Edges::default(),
        10.0,
        &items,
        Align::Stretch,
        Justify::Start,
    );
    assert_eq!(rects[0].width, 100.0);
    assert_eq!(rects[1].width, 110.0);
    assert_eq!(rects[2].width, 110.0);
    assert_eq!(rects[3].width, 50.0);
    assert_eq!(rects[1].x, 110.0);
    assert_eq!(rects[2].x, 230.0);
    assert_eq!(rects[3].x, 350.0);
    assert_eq!(rects[3].right(), 400.0);
}

#[test]
fn a_trailing_spacer_is_the_margin_left_auto_equivalent() {
    // The delivery's titlebar: icon, title, then the controls pushed to
    // the right edge by `margin-left:auto`.
    let items = [Item::fixed(16.0), Item::fixed(100.0), Item::spacer()];
    let rects = row(
        bounds(700.0, 34.0),
        Edges::new(0.0, 8.0, 0.0, 11.0),
        7.0,
        &items,
        Align::Center,
        Justify::Start,
    );
    assert_eq!(rects[0].x, 11.0);
    assert_eq!(rects[1].x, 34.0);
    // 700 - 11 - 8 - 16 - 100 - 2*7 = 551; the spacer ends at the right
    // padding edge.
    assert_eq!(rects[2].width, 551.0);
    assert_eq!(rects[2].right(), 692.0);
}

#[test]
fn a_chip_centres_its_label_by_measure_not_by_the_bitmap_width() {
    let mut renderer = TextRenderer::new();
    let style = TextStyle::new(11.5, 16.68, "Inter").weight(WEIGHT_LABEL);
    let label = "OK";
    let measured = renderer.measure_styled(label, style);

    let chip = Rect::new(100.0, 20.0, 60.0, 28.0);
    let placed = text_rect(&mut renderer, label, style, chip, Align::Center);
    assert!(
        (placed.center_x() - chip.center_x()).abs() <= 0.5,
        "label centre {} is not the chip centre {}",
        placed.center_x(),
        chip.center_x()
    );
    assert_eq!(placed.width, measured);
    assert_eq!(placed.height, style.line_height);

    // A chip only as wide as its label still centres: there is no fixed
    // left padding to fight with, and the 1 px rounding is symmetric.
    let tight = Rect::new(100.0, 20.0, measured.ceil(), 28.0);
    let tight_placed = text_rect(&mut renderer, label, style, tight, Align::Center);
    assert!(
        (tight_placed.center_x() - tight.center_x()).abs() <= 0.5,
        "tight chip centre {} is not {}",
        tight_placed.center_x(),
        tight.center_x()
    );
    assert!(tight_placed.x >= tight.x);

    // The rasterized bitmap is as wide as its drawing surface. Aligning
    // by that width would shift the label by half the chip; this is the
    // regression the helper exists to prevent.
    let bitmap = renderer.rasterize_styled(label, style, [255; 4], chip.width);
    assert_eq!(bitmap.width as f32, chip.width);
    assert_ne!(bitmap.width as f32, measured);
}

#[test]
fn a_right_aligned_label_ends_on_the_bounds_edge() {
    let mut renderer = TextRenderer::new();
    let style = TextStyle::new(11.0, 16.0, "Inter");
    let placed = text_rect(
        &mut renderer,
        "5 items",
        style,
        Rect::new(250.0, 10.0, 100.0, 24.0),
        Align::End,
    );
    assert!(
        (placed.right() - 350.0).abs() <= 0.5,
        "right edge {} should sit on 350",
        placed.right()
    );
    assert_eq!(placed.y, 10.0 + (24.0 - 16.0) / 2.0);
}

#[test]
fn a_footer_item_is_pinned_to_the_bottom_of_a_column() {
    let items = [Item::flex(), Item::fixed(20.0)];
    let rects = column(
        Rect::new(0.0, 0.0, 300.0, 500.0),
        Edges::all(14.0),
        0.0,
        &items,
        Align::Stretch,
        Justify::Start,
    );
    assert_eq!(rects[0].y, 14.0);
    assert_eq!(rects[0].height, 500.0 - 14.0 * 2.0 - 20.0);
    assert_eq!(rects[1].bottom(), 500.0 - 14.0);
    // A stretch item fills the inner width, not the outer border box.
    assert_eq!(rects[1].x, 14.0);
    assert_eq!(rects[1].width, 272.0);
}

#[test]
fn a_three_column_grid_distributes_the_rounded_remainder() {
    let rects = grid_columns(Rect::new(10.0, 20.0, 101.0, 80.0), Edges::default(), 8.0, 3);
    assert_eq!(rects.len(), 3);
    // Width 101, gaps 16, usable 85: 28.33 px per column. The 1 px
    // remainder must land inside one column, not after the last one.
    assert_eq!(rects.iter().map(|r| r.width).sum::<f32>(), 85.0);
    assert_eq!(rects[0].x, 10.0);
    assert_eq!(rects[2].right(), 111.0);
    assert!(rects.iter().any(|r| r.width == 29.0));
    for pair in rects.windows(2) {
        assert_eq!(pair[0].right() + 8.0, pair[1].x);
    }

    // A width that does not divide evenly leaves a ±1 px remainder; the
    // columns must still be contiguous and end on the inner edge.
    let rects = grid_columns(Rect::new(0.0, 0.0, 100.0, 80.0), Edges::default(), 8.0, 3);
    assert_eq!(rects.iter().map(|r| r.width).sum::<f32>() + 16.0, 100.0);
    for pair in rects.windows(2) {
        assert_eq!(pair[0].right() + 8.0, pair[1].x);
    }
    assert_eq!(rects[2].right(), 100.0);
}

#[test]
fn fractional_bounds_round_without_overflowing() {
    let rects = row(
        Rect::new(10.4, 5.7, 101.3, 33.2),
        Edges::new(1.2, 8.6, 1.0, 11.4),
        7.0,
        &[Item::fixed(16.0), Item::flex()],
        Align::Stretch,
        Justify::Start,
    );
    let inner_left = (10.4_f32 + 11.4).round();
    let inner_right = (10.4_f32 + 101.3 - 8.6).round();
    assert_eq!(rects[0].x, inner_left);
    for rect in &rects {
        assert_eq!(rect.x, rect.x.round(), "x must be a whole pixel");
        assert_eq!(rect.y, rect.y.round(), "y must be a whole pixel");
        assert_eq!(rect.width, rect.width.round());
        assert_eq!(rect.height, rect.height.round());
        assert!(rect.x >= inner_left, "left edge escaped the padding box");
        assert!(rect.right() <= inner_right, "right edge escaped the box");
    }
    assert_eq!(rects[1].right(), inner_right);
}

#[test]
fn overflow_shrinks_fixed_items_instead_of_leaving_the_box() {
    let rects = row(
        bounds(100.0, 30.0),
        Edges::default(),
        10.0,
        &[Item::fixed(80.0), Item::fixed(80.0)],
        Align::Stretch,
        Justify::Start,
    );
    assert_eq!(rects[0].width, 45.0);
    assert_eq!(rects[1].x, 55.0);
    assert_eq!(rects[1].right(), 100.0);
}

#[test]
fn justify_end_and_space_between_match_the_designs_footer_rows() {
    let items = [Item::fixed(20.0), Item::fixed(20.0)];
    let end = row(
        bounds(200.0, 20.0),
        Edges::default(),
        0.0,
        &items,
        Align::Center,
        Justify::End,
    );
    assert_eq!(end[0].x, 160.0);
    assert_eq!(end[1].x, 180.0);

    let spread = row(
        bounds(200.0, 20.0),
        Edges::default(),
        0.0,
        &items,
        Align::Center,
        Justify::SpaceBetween,
    );
    assert_eq!(spread[0].x, 0.0);
    assert_eq!(spread[1].x, 180.0);
}

#[test]
fn text_alignment_does_not_depend_on_the_drawing_surface_width() {
    let mut renderer = TextRenderer::new();
    let style = TextStyle::new(12.0, 18.0, "Inter");
    let chip = Rect::new(40.0, 10.0, 160.0, 30.0);
    let centred = text_rect(&mut renderer, "Aurora", style, chip, Align::Center);

    // The same label in the same box laid out after rasterizing into a
    // narrow and a wide surface must not move.
    for surface_width in [40.0, 400.0] {
        let _ = renderer.rasterize_styled("Aurora", style, [255; 4], surface_width);
        let again = text_rect(&mut renderer, "Aurora", style, chip, Align::Center);
        assert_eq!(centred, again);
    }
}

#[test]
fn vertical_centring_uses_the_line_box() {
    let mut renderer = TextRenderer::new();
    let style = TextStyle::new(11.5, 16.68, "Inter");
    let placed = text_rect(
        &mut renderer,
        "Files",
        style,
        Rect::new(0.0, 0.0, 200.0, 34.0),
        Align::Start,
    );
    assert_eq!(placed.y, ((34.0_f32 - 16.68) / 2.0).round());
    assert_eq!(placed.height, 16.68);

    // The ink is centred inside the line box SkParagraph gave us; a 34 px
    // row and a 20 px row both put the line box in the middle.
    let short = text_rect(
        &mut renderer,
        "Files",
        style,
        Rect::new(0.0, 0.0, 200.0, 20.0),
        Align::Start,
    );
    assert_eq!(short.y, ((20.0_f32 - 16.68) / 2.0).round());
}

#[test]
fn a_grid_with_no_columns_is_empty() {
    assert!(grid_columns(bounds(100.0, 100.0), Edges::default(), 8.0, 0).is_empty());
}
