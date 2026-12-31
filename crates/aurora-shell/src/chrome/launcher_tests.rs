use super::*;

#[test]
fn the_content_column_is_1040_and_starts_86_px_down() {
    let layout = launch_layout(1440, 900, 5, 4, 12);
    assert_eq!(layout.search.width, 580.0, "the design's search width");
    assert_eq!(layout.search.height, 54.0);
    // Centred: (1440 - 1040) / 2 = 200; `.launch-head` adds `padding: 0 4px`.
    assert_eq!(layout.orb.x, 204.0);
    assert_eq!(layout.orb.y, 86.0);
    assert_eq!(layout.title.x, 249.0, "34 px orb + 11 px gap");
    // The Esc hint is at the right edge of the column.
    assert_eq!(layout.esc.x + layout.esc.width, 200.0 + 1040.0 - 4.0);
}

#[test]
fn a_wider_chip_label_pushes_the_next_chip_right() {
    // The design's 46 px chip fits two Chinese characters; English labels
    // are measured and may be wider. The minimum still applies to short
    // labels, and the row keeps the 6 px gap.
    let widths = [46, 62, 46, 46, 46];
    let layout = launch_layout_paged_widths(1440, 900, &widths, 4, 12, 12, 1.0);
    assert_eq!(layout.chips[1].width, 62.0);
    assert_eq!(layout.chips[2].x - layout.chips[1].x, 68.0);
    assert_eq!(layout.chips[0].width, LAUNCH_CHIP_W as f64);
}

#[test]
fn six_columns_of_tiles_fit_the_column() {
    let layout = launch_layout(1440, 900, 5, 4, 12);
    assert_eq!(layout.tiles.len(), 12, "the design draws 12 tiles");
    // First row: six tiles, all inside the column.
    for tile in layout.tiles.iter().take(6) {
        assert!(tile.x >= 200.0);
        assert!(tile.x + tile.width <= 200.0 + 1040.0);
    }
    // Second row starts below the first with the 6 px CSS gap.
    assert_eq!(
        layout.tiles[6].y - layout.tiles[0].y,
        (LAUNCH_TILE_H + 6) as f64
    );
    // Columns advance by the tile width plus the 6 px gap.
    let step = layout.tiles[1].x - layout.tiles[0].x;
    assert_eq!(step, layout.tiles[0].width + 6.0);
}

#[test]
fn a_smaller_output_shrinks_the_column_instead_of_clipping_it() {
    // 1024x600 is below the design's reference size.
    let layout = launch_layout(1024, 600, 5, 4, 12);
    assert!(layout.orb.x >= 0.0, "the column must not run off the left");
    assert!(layout.esc.x + layout.esc.width <= 1024.0);
    assert!(layout.tiles.iter().all(|t| t.y + t.height <= 600.0));
    // The search shrinks to the column, never wider than it.
    assert!(layout.search.width <= 1024.0 - 80.0);
}

#[test]
fn the_ai_card_occupies_the_grid_area_rather_than_overlapping_it() {
    let layout = launch_layout(1440, 900, 5, 0, 0);
    assert_eq!(layout.tiles.len(), 0);
    // The section is a 16 px line box followed by a 9 px gap.
    assert_eq!(layout.ai.y, layout.apps_label.y + 25.0);
    assert_eq!(layout.ai.width, 1040.0, "the card is full width");
}

#[test]
fn without_recent_items_the_grid_moves_up() {
    let with = launch_layout(1440, 900, 5, 4, 12);
    let without = launch_layout(1440, 900, 5, 0, 12);
    assert!(
        without.tiles[0].y < with.tiles[0].y,
        "an empty recent section must not leave a hole"
    );
    assert!(without.recent.is_empty());
}

#[test]
fn the_rows_leave_room_for_pagination() {
    // At every size the last tile plus the dots must fit.
    for (w, h) in [(1280, 800), (1440, 900), (1920, 1080), (3840, 2160)] {
        let layout = launch_layout(w, h, 5, 4, 12);
        let last = layout.tiles.last().unwrap();
        assert!(
            last.y + last.height + 40.0 <= h as f64,
            "{w}x{h}: the grid clips pagination"
        );
    }
}

#[test]
fn launcher_centres_two_rows_of_icon_and_name_tiles() {
    let layout = launch_layout(1440, 900, 5, 4, 12);
    assert_eq!(layout.tiles.len(), 12);
    assert!(layout.tiles.iter().all(|tile| tile.height == 100.0));
    assert!(layout.dots.is_empty(), "one page needs no page dots");
}

#[test]
fn page_dots_sit_under_the_grid() {
    // 4 rows x 6 columns = 24 tiles per page; 48 results need two pages.
    let layout = launch_layout_paged(1440, 900, 5, 0, 24, 48);
    assert_eq!(layout.dots.len(), 2, "two pages get two dots");
    let grid_bottom = layout.tiles.last().unwrap().y + LAUNCH_TILE_H as f64;
    assert!(layout.dots[0].y >= grid_bottom);
    assert!(layout.dots[0].y + 6.0 <= 900.0);
}

#[test]
fn chips_do_not_overlap_and_share_a_height() {
    let layout = launch_layout(1440, 900, 5, 4, 12);
    assert_eq!(layout.chips.len(), 5);
    for chip in &layout.chips {
        assert_eq!(chip.height, LAUNCH_CHIP_H as f64);
    }
    for pair in layout.chips.windows(2) {
        assert_eq!(pair[1].x - (pair[0].x + pair[0].width), 6.0);
    }
}

#[test]
fn keyboard_movement_is_by_column_without_wrapping() {
    // 12 tiles, 6 columns. Index 0 is top-left, 11 is bottom-right.
    assert_eq!(grid_neighbour(0, 12, 6, 1, 0), 1, "right");
    assert_eq!(grid_neighbour(1, 12, 6, -1, 0), 0, "left");
    assert_eq!(grid_neighbour(0, 12, 6, 0, 1), 6, "down one row");
    assert_eq!(grid_neighbour(6, 12, 6, 0, -1), 0, "up one row");
    // At the edges it stays put rather than wrapping.
    assert_eq!(grid_neighbour(0, 12, 6, -1, 0), 0, "left edge");
    assert_eq!(grid_neighbour(5, 12, 6, 1, 0), 5, "right edge of the row");
    assert_eq!(grid_neighbour(11, 12, 6, 0, 1), 11, "bottom edge");
    // `down` from a partial last row lands on the nearest existing tile
    // rather than jumping past the end.
    assert_eq!(grid_neighbour(6, 8, 6, 0, 1), 6, "no ninth tile to move to");
    assert_eq!(grid_neighbour(7, 8, 6, 0, 1), 7);
    assert_eq!(grid_neighbour(0, 0, 6, 1, 0), 0, "empty grid");
}

#[test]
fn search_rows_start_where_the_grid_section_does() {
    let grid = launch_layout(1440, 900, 5, 4, 12);
    let search = search_layout(&grid, 900, &[2, 1, 2], 1.0, 0);
    assert_eq!(search[0].header.x + 4.0, grid.recent_label.x);
    assert_eq!(search[0].header.y, grid.recent_label.y);
    assert_eq!(search[0].header.width, 1040.0);
}

#[test]
fn search_keeps_group_headings_and_whole_rows_above_the_footer() {
    for (width, height) in [(1440, 900), (1024, 600), (800, 600)] {
        let grid = launch_layout(width, height, 5, 0, 0);
        let sections = search_layout(&grid, height, &[4, 0, 4, 5], 1.0, 0);
        let mut bottom = grid.recent_label.y;
        for section in sections {
            assert_ne!(section.group, 1);
            assert!(section.header.y >= bottom);
            assert_eq!(section.header.height, 24.0);
            bottom = section.header.y + section.header.height;
            for (_, row) in section.rows {
                assert_eq!(row.y, bottom);
                assert_eq!(row.height, 44.0);
                assert_eq!(row.width, section.header.width);
                assert!(row.y + row.height <= f64::from(height - 44));
                bottom = row.y + row.height + 2.0;
            }
        }
    }
}

#[test]
fn large_text_reflows_the_grid_and_search_rows() {
    let grid = launch_layout_paged_widths(1440, 900, &[62; 5], 4, 12, 12, 1.5);
    assert_eq!(grid.search, Region::new(200, 142, 580, 81));
    assert_eq!(grid.chips[0].height, 42.0);
    assert_eq!(grid.recent[0].height, 84.0);
    assert_eq!(grid.tiles[0].height, 108.0);
    assert_eq!(grid.tiles[6].y - grid.tiles[0].y, 114.0);
    assert_eq!(grid.tiles.len(), 12);

    let compact = launch_layout_paged_widths(800, 600, &[62; 5], 4, 12, 12, 1.5);
    assert_eq!(compact.search, Region::new(40, 80, 580, 81));
    assert_eq!(compact.page_size, 4);
    assert_eq!(grid_neighbour(0, 12, 4, 0, 1), 4);
    let groups = search_layout(&compact, 600, &[4, 4, 5], 1.5, 10);
    assert_eq!(groups[0].group, 2);
    assert_eq!(groups[0].header.height, 36.0);
    assert_eq!(groups[0].rows[0].0, 2);
    assert_eq!(groups[0].rows[0].1.height, 66.0);
    assert_eq!(groups[0].rows.len(), 3);
    let last = groups[0].rows.last().unwrap().1;
    assert!(last.y + last.height <= 534.0);
    assert!(search_layout(&compact, 600, &[], 1.5, 0).is_empty());
}
