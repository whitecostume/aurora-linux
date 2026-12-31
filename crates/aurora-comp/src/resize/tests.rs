use super::*;

#[test]
fn resize_limits_are_independent_and_keep_the_opposite_corner_fixed() {
    let start = Rectangle::new((80, 90).into(), (800, 520).into());
    let edges = ResizeEdges {
        top: true,
        left: true,
        ..Default::default()
    };
    let min = (410, 0).into();
    let max = (0, 630).into();
    let small = edges.drag(start, 780, 540, min, max);
    assert_eq!(small, Rectangle::new((470, 609).into(), (410, 1).into()));
    let large = edges.drag(start, -100, -200, min, max);
    assert_eq!(large, Rectangle::new((-20, -20).into(), (900, 630).into()));
    assert_eq!(
        edges.anchored(start, (750, 500).into()).loc,
        (130, 110).into()
    );
}
