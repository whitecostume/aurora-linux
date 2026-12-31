use super::*;

fn pane() -> Region {
    // The 402 px drawer's pane: 16 px padding, so 370 px wide.
    Region::new(16, 200, 370, 600)
}

#[test]
fn the_two_sliders_are_one_row_apart() {
    let first = slider_track(pane(), 0, 1.0);
    let second = slider_track(pane(), 1, 1.0);
    assert_eq!(second.y - first.y, SLIDER_ROW_H as f64);
    assert_eq!(first.x, second.x);
    assert_eq!(first.width, second.width);
}

#[test]
fn the_track_leaves_an_icon_and_a_readout() {
    let track = slider_track(pane(), 0, 1.0);
    // The design's `.slider` is padding 3 + 13 px icon + 8 px gap.
    assert_eq!(track.x, pane().x + SLIDER_ICON_W as f64);
    assert_eq!(SLIDER_ICON_W, 24, "3 + 13 + 8");
    // The right edge stops 8 + 26 + 3 px before the pane's for the value.
    assert_eq!(
        track.x + track.width,
        pane().x + pane().width
            - SLIDER_VALUE_GAP as f64
            - SLIDER_VALUE_W as f64
            - SLIDER_RIGHT_PAD as f64
    );
    // The track is centred in its row.
    let row_centre = slider_block_top(pane(), 1.0) as f64 + SLIDER_ROW_H as f64 / 2.0;
    assert!((track.y + track.height / 2.0 - row_centre).abs() < 0.001);
}

#[test]
fn the_sliders_start_below_the_tiles_not_at_the_pane_top() {
    // The pane's first content is the six quick-setting tiles; a slider
    // anchored to the pane's own top would be painted over them.
    let top = slider_block_top(pane(), 1.0);
    let tiles_bottom = pane().y as i32 + 2 * DRAWER_TILE_H + 6;
    assert!(
        top >= tiles_bottom,
        "the slider block ({top}) overlaps the tiles, which end at {tiles_bottom}"
    );
    assert_eq!(slider_track(pane(), 0, 1.0).y as i32, top + 15);
    let quick = quick_layout(drawer_layout(DRAWER_W, 900, 1.0).pane, 900, 1.0, true, 0).body;
    assert_eq!(slider_track(quick, 0, 1.0).y, 254.0);
    assert_eq!(slider_track(quick, 1, 1.0).y, 288.0);
}

#[test]
fn the_hit_target_is_taller_than_the_four_pixel_track() {
    let track = slider_track(pane(), 0, 1.0);
    let hit = slider_hit(track);
    assert!(
        hit.height >= f64::from(SLIDER_THUMB),
        "a 4 px track alone is not grabbable: {}",
        hit.height
    );
    // It still starts inside the row rather than overlapping the row above.
    let row_top = pane().y + 0.0;
    assert!(hit.y >= row_top);
    // And it reaches past both ends of the track by half a thumb, so the
    // 0 % and 100 % positions are reachable.
    assert!(hit.x < track.x);
    assert!(hit.x + hit.width > track.x + track.width);
}

#[test]
fn the_percentage_maps_the_track_ends_to_zero_and_one_hundred() {
    let track = slider_track(pane(), 0, 1.0);
    assert_eq!(slider_percent(track, track.x), 0);
    assert_eq!(slider_percent(track, track.x + track.width), 100);
    assert_eq!(slider_percent(track, track.x + track.width / 2.0), 50);
    // A drag that leaves the drawer pins at the ends instead of going out
    // of range.
    assert_eq!(slider_percent(track, track.x - 500.0), 0);
    assert_eq!(slider_percent(track, track.x + track.width + 500.0), 100);
}

#[test]
fn a_click_on_the_thumb_paints_the_same_value_back() {
    // The round trip that matters: reading the thumb's position and
    // dragging to that exact x must not shift the level by a point. A
    // half-pixel error here is visible as jitter on every press.
    let track = slider_track(pane(), 0, 1.0);
    for percent in [0, 1, 17, 50, 65, 99, 100] {
        let x = slider_thumb_x(track, percent);
        assert_eq!(
            slider_percent(track, x),
            percent,
            "percent {percent} did not round-trip"
        );
    }
}

#[test]
fn a_zero_width_track_cannot_divide_by_zero() {
    let track = Region::new(0, 0, 0, SLIDER_TRACK_H);
    assert_eq!(slider_percent(track, 10.0), 0);
    assert_eq!(slider_thumb_x(track, 50), 0.0);
}
