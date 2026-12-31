use super::*;

#[test]
fn scale_rect_covers_fractional_bounds_within_buffer() {
    let r = scale_rect(
        aurora_text::layout::Rect::new(10.0, 4.0, 20.0, 12.0),
        150,
        100,
        50,
    );
    assert_eq!(r.x, 12.0);
    assert_eq!(r.y, 5.0);
    assert_eq!(r.width, 26.0);
    assert_eq!(r.height, 15.0);
    // Clamps cleanly to physical bounds at 2x.
    let clamped = scale_rect(
        aurora_text::layout::Rect::new(40.0, 20.0, 30.0, 20.0),
        240,
        100,
        50,
    );
    assert_eq!(clamped.x, 80.0);
    assert_eq!(clamped.width, 20.0);
    assert_eq!(clamped.y, 40.0);
    assert_eq!(clamped.height, 10.0);
}
