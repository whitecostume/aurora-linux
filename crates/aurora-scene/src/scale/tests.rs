use super::*;

#[test]
fn fractional_sizes_match_wayland_rounding_across_standard_scales() {
    assert_eq!(physical_size(480, 320, 120), (480, 320));
    assert_eq!(physical_size(480, 320, 150), (600, 400));
    assert_eq!(physical_size(480, 320, 180), (720, 480));
    assert_eq!(physical_size(480, 320, 240), (960, 640));
    // Odd logical sizes round half-up consistently.
    assert_eq!(physical_px(33, 150), 41); // 33 * 1.25 = 41.25 -> 41
    assert_eq!(physical_px(35, 150), 44); // 35 * 1.25 = 43.75 -> 44
    assert_eq!(physical_px(33, 180), 50); // 33 * 1.50 = 49.50 -> 50
}

#[test]
fn physical_damage_covers_fractional_boundaries_without_overflow() {
    let dmg = physical_damage(&[Rect::new(1, 1, 5, 5)], 10, 10, 150);
    // 1*1.25=1.25 -> floor 1; 5*1.25=6.25 -> ceil 7
    assert_eq!(dmg, [Rect::new(1, 1, 7, 7)]);
    let clipped = physical_damage(&[Rect::new(-5, -5, 100, 100)], 20, 15, 240);
    assert_eq!(clipped, [Rect::new(0, 0, 20, 15)]);
}
