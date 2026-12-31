use super::*;

#[test]
fn single_output_scales_capture_region_exactly() {
    // 1440x900 logical at 1.5x -> 2160x1350 physical.
    let src = Rectangle::new(Point::from((0, 0)), Size::from((2160, 1350)));
    let full = Size::from((2160, 1350));
    assert_eq!(
        map_capture_region(src, full, 1.5, None),
        Some(Rectangle::new(
            Point::from((0, 0)),
            Size::from((2160, 1350))
        ))
    );
    // Logical 680x420 at (380, 180) -> physical 1020x630 at (570, 270).
    assert_eq!(
        map_capture_region(src, full, 1.5, Some((380, 180, 680, 420))),
        Some(Rectangle::new(
            Point::from((570, 270)),
            Size::from((1020, 630))
        ))
    );
}

#[test]
fn secondary_output_never_bleeds_into_primary_or_out_of_bounds() {
    // Mixed-scale dual outputs at shared scene_scale = 2.0:
    // Output 0: 1440x900 logical -> (0, 0) 2880x1800
    // Output 1: 1280x800 logical at x=1440 -> (2880, 0) 2560x1600
    let full = Size::from((5440, 1800));
    let out1 = Rectangle::new(Point::from((2880, 0)), Size::from((2560, 1600)));
    assert_eq!(
        map_capture_region(out1, full, 2.0, None),
        Some(Rectangle::new(
            Point::from((2880, 0)),
            Size::from((2560, 1600))
        ))
    );
    // Negative logical offset clamps strictly to Output 1's left edge (2880).
    assert_eq!(
        map_capture_region(out1, full, 2.0, Some((-50, 100, 200, 300))),
        Some(Rectangle::new(
            Point::from((2880, 200)),
            Size::from((300, 600))
        ))
    );
    // Oversized height clamps strictly to Output 1's bottom edge (1600), not 1800.
    assert_eq!(
        map_capture_region(out1, full, 2.0, Some((100, 700, 400, 500))),
        Some(Rectangle::new(
            Point::from((3080, 1400)),
            Size::from((800, 200))
        ))
    );
}
