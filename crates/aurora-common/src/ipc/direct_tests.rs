#[test]
fn dock_bands_follow_each_output_origin_and_scale() {
    use crate::settings::{DockPosition::*, DockSettings};
    for (size, n) in [
        (0, 76),
        (90, 82),
        (100, 88),
        (110, 94),
        (120, 100),
        (u16::MAX, 100),
    ] {
        for (position, x, w, h) in [
            (Left, n, 800 - n, 568),
            (Right, 0, 800 - n, 568),
            (Bottom, 0, 800, 568 - n),
        ] {
            let d = DockSettings {
                size,
                position,
                ..Default::default()
            };
            assert_eq!(
                WorkArea::with_dock(1, -800, 50, 800, 600, Some(&d)),
                WorkArea {
                    output: 1,
                    x: x - 800,
                    y: 82,
                    width: w,
                    height: h
                }
            );
        }
    }
}
