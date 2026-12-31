use super::*;

#[test]
fn geometry_reverses_continuously_and_reduced_motion_snaps() {
    let start = Rectangle::new((230, 160).into(), (640, 480).into());
    let end = Rectangle::new((88, 32).into(), (1352, 868).into());
    let mut motion = FrameMotion::new(start);
    motion.retarget(end, SpringConfig::SNAPPY, false);
    motion.step(1. / 60.);
    let middle = motion.rect();
    assert!(
        middle.loc.x < start.loc.x
            && middle.loc.y < start.loc.y
            && middle.size.w > start.size.w
            && middle.size.h > start.size.h
    );
    assert_ne!(middle, end);
    motion.retarget(start, SpringConfig::SNAPPY, false);
    assert_eq!(motion.rect(), middle);
    for _ in 0..180 {
        motion.step(1. / 60.);
    }
    assert!(motion.settled() && motion.targets(start));
    assert_eq!(motion.rect(), start);
    motion.retarget(end, SpringConfig::FLUID, true);
    assert_eq!(motion.rect(), end);
    assert!(motion.settled());
}

#[test]
fn window_lifecycle_decouples_smooth_scale_and_critical_opacity() {
    let mut lc = WindowLifecycle::opening(true, false);
    assert!(!lc.settled());
    assert_eq!(lc.alpha(), 0.0);
    assert_eq!(lc.chrome(), 1.0);
    let mut max_opacity = 0.0f32;
    for _ in 0..6 {
        lc.step(1. / 60., false);
        max_opacity = max_opacity.max(lc.opacity.position());
    }
    assert!(lc.alpha() > 0.2 && lc.alpha() < 1.0);
    assert!(max_opacity <= 1.0 + 1e-4, "opacity must never overshoot");

    // Enter fullscreen then reverse mid-flight: chrome preserves continuity.
    lc.set_chrome(false, false);
    for _ in 0..4 {
        lc.step(1. / 60., false);
    }
    let mid = lc.chrome();
    assert!(mid > 0.05 && mid < 0.95);
    lc.set_chrome(true, false);
    assert_eq!(lc.chrome(), mid);
    for _ in 0..180 {
        lc.step(1. / 60., false);
        assert!(lc.opacity.position() <= 1.0 + 1e-4);
    }
    assert!(lc.settled() && lc.alpha() == 1.0 && lc.chrome() == 1.0);
    // Reduced motion settles immediately.
    let reduced = WindowLifecycle::opening(true, true);
    assert!(reduced.settled() && reduced.alpha() == 1.0 && reduced.slide.position() == 0.0);
}

#[test]
fn dock_frame_tracks_icon_center_with_smooth_scale() {
    let base = Rectangle::new((210, 122).into(), (800, 520).into());
    let icon = Point::from((45, 220));
    let start_cx = base.loc.x as f32 + base.size.w as f32 * 0.5;
    let start_cy = base.loc.y as f32 + base.size.h as f32 * 0.5;
    for step in 1..10 {
        let p = step as f32 / 10.0;
        let r = dock_frame(base, Some(icon), p);
        let cx = r.loc.x as f32 + r.size.w as f32 * 0.5;
        let cy = r.loc.y as f32 + r.size.h as f32 * 0.5;
        assert!((cx - (start_cx * (1.0 - p) + icon.x as f32 * p)).abs() <= 1.0);
        assert!((cy - (start_cy * (1.0 - p) + icon.y as f32 * p)).abs() <= 1.0);
    }
}

#[test]
fn closing_transform_shrinks_about_center() {
    let base = Rectangle::new((200, 140).into(), (800, 520).into());
    let full = closing_visual_rect(base, 1.0);
    assert_eq!(full, base);
    let mid = closing_visual_rect(base, 0.4);
    assert!(mid.size.w < base.size.w && mid.size.h < base.size.h);
    assert!(mid.loc.x > base.loc.x && mid.loc.y > base.loc.y);
}
