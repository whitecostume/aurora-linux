use super::*;

#[test]
fn morphs_continuously_between_snap_zones_and_fades_out_cleanly() {
    let mut preview = SnapPreview::default();
    assert!(preview.current().is_none());

    let left = Rectangle::new((88, 32).into(), (676, 868).into());
    let right = Rectangle::new((764, 32).into(), (676, 868).into());
    let max = Rectangle::new((88, 32).into(), (1352, 868).into());

    // Entering from hidden seeds near target and fades in.
    preview.set_target(Some(left), false);
    for _ in 0..60 {
        preview.step(1.0 / 120.0, false);
    }
    let (r_left, a_left) = preview.current().expect("visible left preview");
    assert!(a_left > 0.95);
    assert!((r_left.loc.x - left.loc.x).abs() <= 2);

    // Switching to right half morphs smoothly across intermediate positions.
    preview.set_target(Some(right), false);
    preview.step(0.05, false);
    let (mid, a_mid) = preview.current().expect("mid-morph preview");
    assert!(a_mid > 0.95, "morph must keep opacity steady");
    assert!(mid.loc.x > left.loc.x && mid.loc.x < right.loc.x);

    // Retargeting mid-flight to maximize stays continuous and settles.
    preview.set_target(Some(max), false);
    for _ in 0..240 {
        preview.step(1.0 / 120.0, false);
    }
    assert!(!preview.is_animating());
    let (r_max, a_max) = preview.current().expect("settled max preview");
    assert_eq!(r_max, max);
    assert!((a_max - 1.0).abs() < 1e-3);

    // Leaving snap zones fades out to None.
    preview.set_target(None, false);
    for _ in 0..240 {
        preview.step(1.0 / 120.0, false);
    }
    assert!(preview.current().is_none());
    assert!(!preview.is_animating());
}

#[test]
fn reduce_motion_snaps_immediately() {
    let mut preview = SnapPreview::default();
    let left = Rectangle::new((88, 32).into(), (676, 868).into());
    preview.set_target(Some(left), true);
    assert!(!preview.is_animating());
    assert_eq!(preview.current(), Some((left, 1.0)));
    preview.set_target(None, true);
    assert!(!preview.is_animating());
    assert!(preview.current().is_none());
}
