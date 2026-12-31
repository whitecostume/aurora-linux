use super::*;

#[test]
fn the_drawer_is_402_wide_with_a_28_px_orb_and_a_close_button() {
    let layout = drawer_layout(DRAWER_W, 900, 1.0);
    assert_eq!(DRAWER_W, 402);
    assert_eq!(layout.orb.width, 28.0);
    assert_eq!(layout.orb.height, 28.0);
    assert_eq!(layout.orb.x, 16.0, "16 px padding");
    assert_eq!(layout.orb.y, 16.0);
    // The close button hugs the right padding.
    assert_eq!(layout.close.x + layout.close.width, 402.0 - 16.0);
    assert!(layout.title.x > layout.orb.x + layout.orb.width);
    assert_eq!(layout.subtitle.y, layout.title.y + 15.0);
}

#[test]
fn three_equal_tabs_fill_the_width_under_the_header() {
    let layout = drawer_layout(DRAWER_W, 900, 1.0);
    assert_eq!(layout.tabs.len(), 3);
    for tab in &layout.tabs {
        assert_eq!(tab.height, DRAWER_TAB_H as f64);
        assert!(tab.x >= 16.0);
        assert!(tab.x + tab.width <= 402.0 - 16.0);
    }
    // Equal widths within a pixel (integer division).
    let widths: Vec<i32> = layout.tabs.iter().map(|tab| tab.width as i32).collect();
    let spread = widths.iter().max().unwrap() - widths.iter().min().unwrap();
    assert!(
        spread <= 1,
        "tab widths differ by more than a pixel: {widths:?}"
    );
    // The strip starts below the 28 px orb.
    assert!(layout.tabs[0].y > 16.0 + 28.0);
}

#[test]
fn the_pane_fills_the_rest_of_the_output() {
    let layout = drawer_layout(DRAWER_W, 900, 1.0);
    // The pane starts below the tab strip and ends at the bottom padding.
    assert!(layout.pane.y > layout.tabs[0].y + DRAWER_TAB_H as f64);
    assert_eq!(layout.pane.y as i32 + layout.pane.height as i32, 900 - 16);
    assert_eq!(layout.pane.width as i32, 402 - 32);
}

#[test]
fn a_short_output_never_produces_a_negative_pane() {
    // A 320 px tall output is below anything the design targets, but the
    // drawer is full height, so the subtraction must not go negative.
    let layout = drawer_layout(DRAWER_W, 320, 1.0);
    assert!(layout.pane.height >= 0.0);
}

#[test]
fn quick_setting_tiles_form_three_columns_and_two_rows() {
    let layout = drawer_layout(DRAWER_W, 900, 1.0);
    let tiles = drawer_tiles(quick_layout(layout.pane, 900, 1.0, true, 0).body, 6, 1.0);
    assert_eq!(tiles.len(), 6);
    assert_eq!(
        (tiles[0].x, tiles[0].y, tiles[0].width),
        (17.0, 101.0, 119.0)
    );
    // First row: three tiles at the same y, advancing by width + 6.
    assert_eq!(tiles[0].y, tiles[1].y);
    assert_eq!(tiles[1].y, tiles[2].y);
    let step = tiles[1].x - tiles[0].x;
    assert_eq!(step, tiles[0].width + 6.0);
    // Second row starts one tile height lower.
    assert_eq!(tiles[3].y - tiles[0].y, DRAWER_TILE_H as f64 + 6.0);
    // The right edge of the third column stays inside the pane.
    let last = &tiles[2];
    assert!(last.x + last.width <= layout.pane.x + layout.pane.width + 0.5);
}

#[test]
fn the_progress_card_is_the_pane_width_and_134_tall() {
    let layout = drawer_layout(DRAWER_W, 900, 1.0);
    let progress = ai_progress_layout(layout.pane, 260, 1.0);
    // The delivered `ai-progress-dark.png` is 402x134: 370 px of card plus
    // the drawer's 16 px padding on each side.
    assert_eq!(progress.card.width as i32, 370);
    assert_eq!(progress.card.height as i32, AI_PROGRESS_H);
    assert_eq!(AI_PROGRESS_H, 134);
    assert_eq!(progress.card.x, layout.pane.x);
    assert_eq!(progress.card.y, 260.0);
    // The bar spans the card minus nothing: `.ai-bar` fills `.ai-progress`,
    // which is the full 370 px pane in the delivered PNG.
    assert_eq!(progress.bar.x, progress.card.x);
    assert_eq!(progress.bar.width, progress.card.width);
    assert_eq!(progress.bar.height, 3.0);
}

#[test]
fn the_progress_buttons_are_equal_and_inside_the_card() {
    let layout = drawer_layout(DRAWER_W, 900, 1.0);
    let progress = ai_progress_layout(layout.pane, 260, 1.0);
    assert_eq!(progress.cancel.width as i32, 181);
    assert_eq!(progress.background.width as i32, 181);
    assert_eq!(progress.cancel.width, progress.background.width);
    assert_eq!(progress.cancel.height as i32, 26);
    assert_eq!(progress.cancel.height, progress.background.height);
    // 8 px apart, ending at the card's right edge.
    assert_eq!(
        progress.background.x - (progress.cancel.x + progress.cancel.width),
        8.0
    );
    assert_eq!(
        progress.background.x + progress.background.width,
        progress.card.x + progress.card.width
    );
    // Both sit 14 px above the card's bottom edge.
    assert_eq!(
        progress.cancel.y + progress.cancel.height,
        progress.card.y + progress.card.height - 14.0
    );
}

#[test]
fn the_progress_lines_sit_between_the_bar_and_the_buttons() {
    let layout = drawer_layout(DRAWER_W, 900, 1.0);
    let progress = ai_progress_layout(layout.pane, 260, 1.0);
    assert_eq!(progress.completed_icon.y, 322.0);
    assert_eq!(progress.current_icon.y, 336.0);
    // A 14 px line pitch, and the current line clears the completed one.
    assert_eq!(progress.current_icon.y - progress.completed_icon.y, 14.0);
    // Neither line reaches the buttons at 354.
    assert!(progress.current.y + progress.current.height <= progress.cancel.y);
    // The heading and count hang off the tile's right edge (22 + 7 gap).
    assert_eq!(progress.heading.x, progress.orb.x + 29.0);
    assert_eq!(progress.count.x, progress.heading.x);
}

#[test]
fn notification_groups_reflow_and_scroll_between_fixed_chrome() {
    for (scale, top, dnd_h, row_h) in [
        (1.0, 101.0, 42.0, 52.0),
        (1.25, 116.0, 53.0, 75.0),
        (1.5, 130.0, 63.0, 90.0),
    ] {
        let pane = drawer_layout(DRAWER_W, 900, scale).pane;
        let layout = notification_layout(pane, 900, scale, [3, 1], 0);
        assert_eq!(
            (
                layout.dnd.x,
                layout.dnd.y,
                layout.dnd.width,
                layout.dnd.height
            ),
            (17.0, top, 369.0, dnd_h)
        );
        assert_eq!(layout.rows[0].len(), 3);
        assert_eq!(layout.rows[1].len(), 1);
        assert_eq!(layout.rows[0][0].height, row_h);
        assert_eq!(layout.footer.y + layout.footer.height, 886.0);
        assert_eq!(layout.max_scroll, 0);
    }
    let pane = drawer_layout(DRAWER_W, 600, 1.5).pane;
    let end = notification_layout(pane, 600, 1.5, [5, 2], i32::MAX);
    let last = end.rows[1][1];
    assert_eq!(end.scroll, end.max_scroll);
    assert_eq!(last.y + last.height, end.viewport.y + end.viewport.height);
    assert_eq!(end.footer.y, 541.0);
    let empty = notification_layout(pane, 600, 1.5, [0, 0], end.scroll);
    assert_eq!(empty.scroll, 0);
    assert!(empty.empty.is_some());
    assert!(empty.headings[1].is_none());
}

#[test]
fn the_three_tabs_are_the_designs_three() {
    assert_eq!(DrawerTab::CHOICES.len(), 3);
    let labels: Vec<String> = DrawerTab::CHOICES.iter().map(|tab| tab.label()).collect();
    assert_eq!(labels, ["AI", "通知", "快捷设置"]);
}

#[test]
fn app_tray_is_empty_with_zero_items_and_collapses_at_design_caps() {
    let empty = app_tray_layout(1440, 1109, 0, 0);
    assert!(empty.items.is_empty());
    assert!(empty.overflow.is_none());
    assert!(empty.separator.is_none());
    assert_eq!(empty.left_edge, 1109);

    let two = app_tray_layout(1440, 1109, 2, 0);
    assert_eq!(two.items.len(), 2);
    assert!(two.overflow.is_none());
    assert!(two.separator.is_some());
    assert_eq!(two.items[0].width, 25.0);
    assert_eq!(two.items[0].height, 24.0);
    assert!(two.items[0].x < two.items[1].x);
    assert!(two.items[1].x + two.items[1].width < two.separator.unwrap().x);

    let wide_overflow = app_tray_layout(1440, 1109, 6, 14);
    assert_eq!(wide_overflow.items.len(), 4);
    assert!(wide_overflow.overflow.is_some());
    assert!(wide_overflow.left_edge < 1109);

    let narrow_overflow = app_tray_layout(800, 480, 6, 14);
    assert_eq!(narrow_overflow.items.len(), 2);
    assert!(narrow_overflow.overflow.is_some());

    let menu = tray_menu_region(1080, 1440, 900, 3, 1, 1.0);
    assert_eq!(menu.y, 36.0);
    assert_eq!(menu.width, 172.0);
    assert_eq!(menu.x + menu.width, 1080.0);
    assert_eq!(
        menu.height,
        (2 * APP_MENU_INSET + 3 * APP_MENU_ROW_HEIGHT + MENU_SEPARATOR_HEIGHT) as f64
    );
}

#[test]
fn b20_workspace_chip_widths_respect_named_caps_and_compact_collapse() {
    // Unnamed chips match the original 26 px active / 20 px inactive baseline.
    assert_eq!(workspace_chip_width(true, 0, false), CHIP_W);
    assert_eq!(workspace_chip_width(false, 0, false), 20);
    // Named chips grow cleanly up to 96 px (84 px active in compact mode).
    assert_eq!(workspace_chip_width(true, 30, false), 62);
    assert_eq!(workspace_chip_width(true, 200, false), 96);
    assert_eq!(workspace_chip_width(false, 200, false), 96);
    // Compact / 7-9 workspace mode collapses non-active chips to number-only 20 px.
    assert_eq!(workspace_chip_width(false, 40, true), 20);
    assert_eq!(workspace_chip_width(true, 200, true), 84);

    let widths = [62, 54, 20, 20];
    let layout = ribbon_layout_with_chip_widths(1440, &widths, 40, 100, 16);
    assert_eq!(layout.chips.len(), 4);
    assert_eq!(layout.chips[0].width, 62.0);
    assert_eq!(layout.chips[1].width, 54.0);
    assert_eq!(layout.chips[2].width, 20.0);
}
