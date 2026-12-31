use super::*;

#[test]
fn studio_ease_out_matches_cubic_bezier_midpoints() {
    let mut s = SurfaceAnimState::default();
    s.dy.set_from_if_idle(10.0);
    s.dy.retarget(0.0, Curve::EaseOut, 500, false, true);
    assert!(s.is_moving());
    s.step(0.25, false);
    let expected = 10.0 * (1.0 - STUDIO_EASE_OUT.ease(0.5));
    assert!(
        (s.dy.value - expected).abs() < 1e-3,
        "dy={} expected={expected}",
        s.dy.value
    );
    s.step(0.25, false);
    assert!(!s.is_moving());
    assert!((s.dy.value - 0.0).abs() < 1e-5);
    assert!(s.pending_settled.is_some());
}

#[test]
fn mid_flight_reversal_is_continuous_and_ignores_set_from() {
    let mut s = SurfaceAnimState::default();
    s.opacity.set_from_if_idle(0.0);
    s.opacity
        .retarget(1.0, Curve::SpringSnappy, 0, false, false);
    for _ in 0..8 {
        s.step(1.0 / 120.0, false);
    }
    let mid = s.opacity.value;
    assert!(mid > 0.1 && mid < 0.99, "mid={mid}");

    // set_from while moving must be ignored.
    s.opacity.set_from_if_idle(1.0);
    assert!((s.opacity.value - mid).abs() < 1e-6);

    // Retargeting back to 0 starts smoothly from `mid` without a jump.
    s.opacity
        .retarget(0.0, Curve::SpringSnappy, 0, false, false);
    assert!((s.opacity.value - mid).abs() < 1e-6);
    for _ in 0..240 {
        s.step(1.0 / 120.0, false);
    }
    assert!(!s.is_moving());
    assert!((s.opacity.value - 0.0).abs() < 1e-4);
}

#[test]
fn v2_velocity_corner_radius_and_no_overshoot_opacity_blur() {
    // Velocity injection accelerates a transform spring beyond a rest start.
    let mut rest = SurfaceAnimState::default();
    rest.dx.retarget(100.0, Curve::SpringFluid, 0, false, true);
    let mut flung = SurfaceAnimState::default();
    flung.dx.set_velocity(800.0);
    flung.dx.retarget(100.0, Curve::SpringFluid, 0, false, true);
    rest.step(1.0 / 60.0, false);
    flung.step(1.0 / 60.0, false);
    assert!(flung.dx.value > rest.dx.value + 5.0);

    // Opacity & blur enforce critical damping even when passed SpringBouncy.
    let mut s = SurfaceAnimState::default();
    s.opacity.set_from_if_idle(0.0);
    s.opacity
        .retarget(1.0, Curve::SpringBouncy, 0, false, false);
    s.blur_strength.set_from_if_idle(0.0);
    s.blur_strength
        .retarget(1.0, Curve::SpringBouncy, 0, false, false);
    s.corner_radius_enabled = true;
    s.corner_radius.set_from_if_idle(10.0);
    s.corner_radius
        .retarget(0.0, Curve::SpringSnappy, 0, false, true);

    for _ in 0..300 {
        s.step(1.0 / 120.0, false);
        assert!(s.opacity.value <= 1.0 + 1e-4);
        assert!(s.blur_strength.value <= 1.0 + 1e-4);
    }
    let snap = s.snapshot();
    assert!(!snap.active);
    assert_eq!(snap.corner_radius, Some(0.0));
    assert!((snap.blur_strength - 1.0).abs() < 1e-4);
}

#[test]
fn reduce_motion_snaps_immediately_and_queues_settled() {
    let mut s = SurfaceAnimState::default();
    s.dx.set_from_if_idle(360.0);
    s.dx.retarget(0.0, Curve::EaseOut, 300, true, true);
    assert!(!s.is_moving());
    assert_eq!(s.dx.value, 0.0);
    s.queue_settled();
    assert!(s.pending_settled.is_some());
}

#[test]
fn transform_rect_moves_and_scales_backdrop_around_anchor() {
    let snap = SurfaceAnimSnapshot {
        dx: 20.0,
        dy: -10.0,
        scale_x: 0.5,
        scale_y: 0.5,
        anchor_x: 0.5,
        anchor_y: 0.5,
        opacity: 0.8,
        clip: None,
        corner_radius: Some(12.0),
        blur_strength: 1.0,
        active: true,
    };
    let rect = snap
        .transform_rect(
            Point::from((100, 100)),
            Size::from((200, 100)),
            Rectangle::new((0, 0).into(), (200, 100).into()),
        )
        .expect("transformed rect");
    assert_eq!(rect, Rectangle::new((170, 115).into(), (100, 50).into()));
}
