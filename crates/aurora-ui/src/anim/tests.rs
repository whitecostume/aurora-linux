use super::*;

#[test]
fn spring_snaps_on_first_frame_and_converges_on_retarget() {
    let mut anim = Animator::new();
    anim.begin_frame_with_dt(0.0, false);
    assert_eq!(anim.spring("tab.x", 100.0, SpringConfig::SNAPPY), 100.0);
    anim.end_frame();
    assert!(!anim.animating());

    anim.begin_frame_with_dt(0.016, false);
    let v1 = anim.spring("tab.x", 200.0, SpringConfig::SNAPPY);
    anim.end_frame();
    assert!(v1 > 100.0 && v1 < 200.0, "v1={v1}");
    assert!(anim.animating());

    let mut last = v1;
    for _ in 0..120 {
        anim.begin_frame_with_dt(0.016, false);
        last = anim.spring("tab.x", 200.0, SpringConfig::SNAPPY);
        anim.end_frame();
    }
    assert!((last - 200.0).abs() < 0.05, "last={last}");
    assert!(!anim.animating());
}

#[test]
fn velocity_injection_accelerates_spring_and_settles_to_idle() {
    let mut a = Animator::new();
    let mut b = Animator::new();
    a.begin_frame_with_dt(0.0, false);
    b.begin_frame_with_dt(0.0, false);
    a.spring("x", 0.0, SpringConfig::FLUID);
    b.spring("x", 0.0, SpringConfig::FLUID);
    a.end_frame();
    b.end_frame();

    a.begin_frame_with_dt(0.016, false);
    b.begin_frame_with_dt(0.016, false);
    let va = a.spring("x", 100.0, SpringConfig::FLUID);
    let vb = b.spring_with_velocity("x", 100.0, 900.0, SpringConfig::FLUID);
    a.end_frame();
    b.end_frame();
    assert!(vb > va + 8.0, "va={va} vb={vb}");

    for _ in 0..180 {
        b.begin_frame_with_dt(0.016, false);
        b.spring("x", 100.0, SpringConfig::FLUID);
        b.end_frame();
    }
    assert!(!b.animating());
}

#[test]
fn rect_vec2_and_color_animate_and_stop_redrawing_when_idle() {
    let mut anim = Animator::new();
    let r0 = RectSample::new(0.0, 0.0, 100.0, 32.0, 8.0);
    let r1 = RectSample::new(120.0, 0.0, 140.0, 32.0, 10.0);
    anim.begin_frame_with_dt(0.0, false);
    assert_eq!(anim.rect("cap", r0, SpringConfig::SNAPPY), r0);
    assert_eq!(
        anim.vec2("pos", (0.0, 0.0), SpringConfig::TACTILE),
        (0.0, 0.0)
    );
    assert_eq!(
        anim.color("bg", [61, 219, 160, 255], SpringConfig::SNAPPY),
        [61, 219, 160, 255]
    );
    anim.end_frame();
    assert!(
        !anim.animating(),
        "initial snap must not request extra frames"
    );

    anim.begin_frame_with_dt(0.04, false);
    let rm = anim.rect("cap", r1, SpringConfig::SNAPPY);
    let vm = anim.vec2("pos", (40.0, 20.0), SpringConfig::TACTILE);
    let cm = anim.color("bg", [236, 96, 136, 255], SpringConfig::SNAPPY);
    anim.end_frame();
    assert!(rm.x > 0.0 && rm.x < 120.0);
    assert!(vm.0 > 0.0 && vm.1 > 0.0);
    assert_ne!(cm, [61, 219, 160, 255]);
    assert_ne!(cm, [236, 96, 136, 255]);
    assert!(anim.animating());

    for _ in 0..180 {
        anim.begin_frame_with_dt(0.016, false);
        anim.rect("cap", r1, SpringConfig::SNAPPY);
        anim.vec2("pos", (40.0, 20.0), SpringConfig::TACTILE);
        anim.color("bg", [236, 96, 136, 255], SpringConfig::SNAPPY);
        anim.end_frame();
    }
    assert!(!anim.animating(), "must stop redrawing once settled");
}

#[test]
fn scroll_physics_handles_momentum_rubber_band_and_rebound_to_idle() {
    let mut anim = Animator::new();
    // Drag past top boundary -> rubber-band compresses overscroll.
    anim.begin_frame_with_dt(0.016, false);
    let dragged = anim.scroll_physics(
        "list",
        ScrollPhysicsInput {
            target: -200.0,
            min: 0.0,
            max: 500.0,
            viewport: 400.0,
            dragging: true,
            impulse_velocity: None,
        },
    );
    anim.end_frame();
    assert!(dragged.offset < 0.0 && dragged.offset > -200.0);
    assert!(dragged.overscroll < 0.0);

    // Release -> springs smoothly back to 0.0 and settles to idle.
    for _ in 0..180 {
        anim.begin_frame_with_dt(0.016, false);
        anim.scroll_physics(
            "list",
            ScrollPhysicsInput {
                target: 0.0,
                min: 0.0,
                max: 500.0,
                viewport: 400.0,
                dragging: false,
                impulse_velocity: None,
            },
        );
        anim.end_frame();
    }
    assert!(!anim.animating());
}

#[test]
fn stagger_presence_delays_later_items_and_caps_total_delay() {
    let mut anim = Animator::new();
    let stagger = Stagger::new(0.020, 0.100);
    anim.begin_frame_with_dt(0.016, false);
    let p0 = anim
        .stagger_presence("grid.0", 0, true, stagger, SpringConfig::SNAPPY)
        .unwrap();
    let p4 = anim
        .stagger_presence("grid.4", 4, true, stagger, SpringConfig::SNAPPY)
        .unwrap();
    anim.end_frame();
    assert!(p0 > 0.0, "first item starts immediately");
    assert_eq!(p4, 0.0, "later item waits for its stagger delay");

    for _ in 0..140 {
        anim.begin_frame_with_dt(0.016, false);
        anim.stagger_presence("grid.0", 0, true, stagger, SpringConfig::SNAPPY);
        anim.stagger_presence("grid.4", 4, true, stagger, SpringConfig::SNAPPY);
        anim.end_frame();
    }
    assert!(!anim.animating());
}

#[test]
fn ease_retargets_smoothly_and_honors_reduce_motion() {
    let mut anim = Animator::new();
    anim.begin_frame_with_dt(0.0, false);
    assert_eq!(
        anim.ease_from("fade", 0.0, 1.0, 0.2, CubicBezier::EASE_OUT),
        0.0
    );
    anim.end_frame();
    assert!(anim.animating());

    anim.begin_frame_with_dt(0.1, false);
    let mid = anim.ease("fade", 1.0, 0.2, CubicBezier::EASE_OUT);
    anim.end_frame();
    assert!(mid > 0.5 && mid < 1.0, "mid={mid}");

    // Switching reduce_motion snaps immediately and stops animating.
    anim.begin_frame_with_dt(0.016, true);
    assert_eq!(anim.ease("fade", 1.0, 0.2, CubicBezier::EASE_OUT), 1.0);
    anim.end_frame();
    assert!(!anim.animating());
}

#[test]
fn presence_animates_enter_and_keeps_element_alive_during_exit() {
    let mut anim = Animator::new();
    anim.begin_frame_with_dt(0.0, false);
    assert_eq!(anim.presence("toast", false, SpringConfig::SNAPPY), None);
    anim.end_frame();

    anim.begin_frame_with_dt(0.016, false);
    let enter = anim.presence("toast", true, SpringConfig::SNAPPY);
    anim.end_frame();
    assert!(enter.is_some_and(|p| p > 0.0 && p < 1.0), "enter={enter:?}");
    assert!(anim.animating());

    for _ in 0..80 {
        anim.begin_frame_with_dt(0.016, false);
        let _ = anim.presence("toast", true, SpringConfig::SNAPPY);
        anim.end_frame();
    }
    assert!(!anim.animating());

    anim.begin_frame_with_dt(0.016, false);
    let exiting = anim.presence("toast", false, SpringConfig::SNAPPY);
    anim.end_frame();
    assert!(
        exiting.is_some_and(|p| p > 0.0 && p < 1.0),
        "exiting={exiting:?}"
    );
    assert!(anim.animating());

    let mut final_val = exiting;
    for _ in 0..120 {
        anim.begin_frame_with_dt(0.016, false);
        final_val = anim.presence("toast", false, SpringConfig::SNAPPY);
        anim.end_frame();
        if final_val.is_none() {
            break;
        }
    }
    assert_eq!(final_val, None);
    assert!(!anim.animating());
}

#[test]
fn untouched_entries_are_pruned_at_end_of_frame() {
    let mut anim = Animator::new();
    anim.begin_frame_with_dt(0.0, false);
    let _ = anim.spring_from("ephemeral", 0.0, 100.0, SpringConfig::SNAPPY);
    anim.end_frame();
    assert!(anim.animating());

    anim.begin_frame_with_dt(0.016, false);
    anim.end_frame();
    assert!(!anim.animating());
    assert!(anim.entries.is_empty());
}
