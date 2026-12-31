use super::*;

#[test]
fn rounded_opaque_regions_exclude_corners_and_edges() {
    let regions = rounded_opaque_regions(Size::from((1600, 1040)), 10.0);
    assert_eq!(regions.len(), 2);
    // Every opaque pixel lies strictly outside the 11 px corner squares.
    for rect in &regions {
        assert!(rect.loc.x >= 1 && rect.loc.y >= 1);
        assert!(rect.loc.x + rect.size.w <= 1599);
        assert!(rect.loc.y + rect.size.h <= 1039);
        assert!(!rect.overlaps(Rectangle::new((0, 0).into(), (11, 11).into())));
        assert!(!rect.overlaps(Rectangle::new((1589, 1029).into(), (11, 11).into())));
    }
    // Zero radius covers almost the full rectangle.
    let square = rounded_opaque_regions(Size::from((1600, 1040)), 0.0);
    assert_eq!(
        square,
        vec![Rectangle::new((1, 1).into(), (1598, 1038).into())]
    );
}
