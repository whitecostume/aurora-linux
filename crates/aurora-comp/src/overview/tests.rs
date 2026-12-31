use super::*;

fn reference() -> Layout {
    // The design's 1440×900.
    layout(1440, 900)
}

#[test]
fn there_are_four_columns_at_the_designs_geometry() {
    let layout = reference();
    assert_eq!(layout.columns.len(), 4);
    for column in &layout.columns {
        assert_eq!(column.rect.height, COLUMN_HEIGHT, "the design's 560 px");
        // 1440 − 100 left − 24 right − 3 gaps = 1316; four columns = 320.
        assert_eq!(column.rect.width, 320);
    }
    for pair in layout.columns.windows(2) {
        let gap = pair[1].rect.x - (pair[0].rect.x + pair[0].rect.width);
        assert_eq!(gap, GAP, "columns are 12 px apart");
    }
    // The box is deliberately not centred: the design's left padding is
    // 100 px to clear the Dock and the right is 24, so the columns sit
    // right of centre on purpose.
    let first = &layout.columns[0];
    let last = &layout.columns[3];
    assert_eq!(first.rect.x, PAD_LEFT);
    assert_eq!(1440 - (last.rect.x + last.rect.width), PAD_RIGHT);
}

#[test]
fn the_header_rule_sits_below_the_number_and_above_the_first_miniature() {
    let layout = reference();
    let column = &layout.columns[0];
    assert!(column.header.y > column.rect.y + COLUMN_PAD - 1);
    assert!(column.header.height >= 20, "a 9.5 px line and a rule");
    assert!(
        column.content_top > column.header.y + column.header.height,
        "the first miniature starts below the header rule"
    );
}

#[test]
fn two_miniatures_fit_at_the_design_height_and_a_third_shrinks_them() {
    let layout = reference();
    let column = &layout.columns[0];
    let two = slots(column, 2);
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].mini.height, MINI_H, "two keep the 189 px height");
    let inner_bottom = column.rect.y + column.rect.height - COLUMN_PAD;
    assert!(
        two[1].label.y + two[1].label.height <= inner_bottom + LABEL_OVERLAP,
        "the second label stays inside the column"
    );

    let three = slots(column, 3);
    assert_eq!(three.len(), 3);
    assert!(
        three[0].mini.height < MINI_H,
        "a third miniature must shrink to fit"
    );
    assert!(
        three[2].label.y + three[2].label.height <= inner_bottom + LABEL_OVERLAP,
        "and the third still stays inside the column"
    );
    // Shrinking must not collapse the thumbnail to nothing.
    assert!(three[0].mini.height >= MINI_MIN_H);
}

#[test]
fn a_crowded_workspace_keeps_every_slot_usable() {
    let layout = reference();
    let column = &layout.columns[0];
    let slots = slots(column, 6);
    assert_eq!(slots.len(), 6);
    for slot in &slots {
        assert!(slot.mini.height >= MINI_MIN_H, "slots never collapse");
        assert!(slot.mini.width > 0);
        // Every slot is painted and therefore hit-testable.
        assert_eq!(
            slot_at(
                &layout,
                &[6, 0, 0, 0],
                slot.mini.x as f64 + 5.0,
                slot.mini.y as f64 + 5.0
            ),
            Some((0, slots.iter().position(|s| s.mini == slot.mini).unwrap()))
        );
    }
}

#[test]
fn an_empty_column_offers_a_drop_target_that_reaches_the_bottom() {
    let layout = reference();
    for column in &layout.columns {
        let empty = column.empty.expect("an empty column has a drop slot");
        assert!(empty.y >= column.content_top);
        assert_eq!(
            empty.y + empty.height,
            column.rect.y + column.rect.height - COLUMN_PAD,
            "the dashed slot fills the column"
        );
    }
}

#[test]
fn slot_hit_testing_uses_the_label_too() {
    let layout = reference();
    let column = &layout.columns[0];
    let slot = slots(column, 1)[0];
    // A click on the picture and one on the title line both select it.
    assert_eq!(
        slot_at(
            &layout,
            &[1, 0, 0, 0],
            slot.mini.x as f64 + 10.0,
            slot.mini.y as f64 + 10.0
        ),
        Some((0, 0))
    );
    assert_eq!(
        slot_at(
            &layout,
            &[1, 0, 0, 0],
            slot.label.x as f64 + 10.0,
            slot.label.y as f64 + 8.0
        ),
        Some((0, 0))
    );
    // The gap between columns belongs to no column.
    let between = (column.rect.x + column.rect.width) as f64 + 4.0;
    assert_eq!(
        column_at(&layout, between, column.rect.y as f64 + 40.0),
        None
    );
}

#[test]
fn a_small_output_shrinks_the_columns_instead_of_clipping_them() {
    // 1280×800 is the headless test size and a common laptop panel.
    let layout = layout(1280, 800);
    let last = &layout.columns[3];
    assert!(
        last.rect.x + last.rect.width <= 1280,
        "the fourth column must stay on screen"
    );
    assert!(
        layout.columns[0].rect.width < 320,
        "a narrower output gives narrower columns"
    );
    // And the whole thing fits vertically.
    assert!(layout.footer.y + layout.footer.height <= 800);
}

#[test]
fn a_short_output_does_not_produce_negative_or_overflowing_rectangles() {
    // A 640×400 secondary output is below anything the design targets, but
    // `layout` must not generate negative sizes or place the footer
    // off-screen.
    let layout = layout(640, 400);
    for column in &layout.columns {
        assert!(column.rect.width > 0);
        assert!(column.rect.height > 0);
        assert!(column.rect.x + column.rect.width <= 640);
        assert!(column.rect.y + column.rect.height <= 400);
    }
    assert!(layout.footer.y + layout.footer.height <= 400);
}

#[test]
fn a_thumbnail_is_scaled_to_fit_without_cropping_or_enlarging() {
    // A 720×470 window into a 298×189 miniature is height-limited:
    // 298/720 = 0.414 but 189/470 = 0.402, so the height wins.
    let scale = fit_scale(298, 189, (720, 470));
    assert!((scale - 189.0 / 470.0).abs() < 0.001);
    // A wide window is width-limited instead.
    let wide = fit_scale(298, 189, (2000, 400));
    assert!((wide - 298.0 / 2000.0).abs() < 0.001);
    // A tiny window is not blown up past 1:1.
    assert_eq!(fit_scale(298, 189, (100, 60)), 1.0);
    // A zero-size client cannot divide by zero.
    assert!(fit_scale(298, 189, (0, 0)) > 0.0);
}

#[test]
fn dynamic_layouts_cover_one_through_nine_workspaces() {
    for count in MIN_COLUMNS..=MAX_COLUMNS {
        let l = layout_for(1440, 900, count);
        assert_eq!(l.columns.len(), count);
        if count <= 4 {
            assert_eq!(l.rows, 1);
            assert_eq!(l.cols, count);
        } else {
            assert_eq!(l.rows, 2);
            assert_eq!(l.cols, count.div_ceil(2));
        }
        for col in &l.columns {
            assert!(col.rect.width > 0 && col.rect.height > 0);
            assert!(col.rect.x >= PAD_LEFT && col.rect.x + col.rect.width <= 1440 - PAD_RIGHT);
            assert!(col.delete_button.x >= col.rename_button.x + col.rename_button.width);
            assert!(col.header.contains(
                f64::from(col.delete_button.x + 2),
                f64::from(col.delete_button.y + 2)
            ));
        }
        // Compact 800×600 never overflows or produces negative bounds.
        let compact = layout_for(800, 600, count);
        assert_eq!(compact.columns.len(), count);
        for col in &compact.columns {
            assert!(col.rect.width > 0 && col.rect.height > 0);
            assert!(col.rect.x + col.rect.width <= 800);
            assert!(col.rect.y + col.rect.height <= 600);
        }
    }
    // Sparse 1..=2 columns are capped at 420 px and centered.
    let one = layout_for(1440, 900, 1);
    assert_eq!(one.columns[0].rect.width, MAX_SPARSE_COL_W);
}
