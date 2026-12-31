use super::*;

#[test]
fn every_cursor_shape_has_valid_dimensions_hotspot_and_distinct_pixels() {
    let shapes = [
        CursorShape::Arrow,
        CursorShape::Pointer,
        CursorShape::Text,
        CursorShape::Grab,
        CursorShape::Grabbing,
        CursorShape::Horizontal,
        CursorShape::Vertical,
        CursorShape::NorthWestSouthEast,
        CursorShape::NorthEastSouthWest,
    ];
    assert_eq!(shapes.len(), CursorShape::COUNT);
    let mut rendered = Vec::new();
    for shape in shapes {
        let (w, h) = (CURSOR_SIZE, CURSOR_SIZE);
        let hot = cursor_hotspot(shape);
        assert!(hot.x >= 0 && hot.x < w && hot.y >= 0 && hot.y < h);
        for (scale, size) in [(1., 24), (1.25, 36), (1.5, 36), (2., 48)] {
            let data = cursor_pixels(shape, scale);
            assert_eq!(data.len(), size * size * 4);
            assert!(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 200 && p[0] > 180),
                "{shape:?}"
            );
            assert!(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 150 && p[0] < 90),
                "{shape:?}"
            );
        }
        let px = cursor_pixels(shape, 1.);
        assert!(!rendered.contains(&px));
        rendered.push(px);
    }
    assert_ne!(rendered[0], rendered[1], "Arrow and Pointer must differ");
    assert_ne!(rendered[1], rendered[2], "Pointer and Text must differ");
}
