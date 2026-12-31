use super::*;

#[test]
fn an_idle_desktop_asks_for_no_frame() {
    let demand = FrameDemand::default();
    assert!(!demand.wants_frame());
    // No caret: the loop sleeps for the idle cap, not a refresh interval.
    assert_eq!(
        next_wakeup(&demand, false, Duration::from_secs(1)),
        Duration::from_secs(1)
    );
}

#[test]
fn every_reason_alone_is_enough_to_draw() {
    let reasons = [
        FrameDemand {
            animating: true,
            ..Default::default()
        },
        FrameDemand {
            client_committed: true,
            ..Default::default()
        },
        FrameDemand {
            input: true,
            ..Default::default()
        },
        FrameDemand {
            scene_dirty: true,
            ..Default::default()
        },
        FrameDemand {
            session_changed: true,
            ..Default::default()
        },
        FrameDemand {
            caret_due: true,
            ..Default::default()
        },
    ];
    for (index, demand) in reasons.iter().enumerate() {
        assert!(
            demand.wants_frame(),
            "reason {index} did not ask for a frame"
        );
        assert_eq!(
            next_wakeup(demand, false, Duration::from_secs(1)),
            Duration::ZERO,
            "reason {index} must draw immediately"
        );
    }
}

#[test]
fn one_shot_reasons_are_cleared_but_animation_and_caret_are_not() {
    let mut demand = FrameDemand {
        animating: true,
        client_committed: true,
        input: true,
        scene_dirty: true,
        session_changed: true,
        caret_due: true,
    };
    demand.clear_oneshots();
    assert!(!demand.client_committed);
    assert!(!demand.input);
    assert!(!demand.scene_dirty);
    assert!(!demand.session_changed);
    // These come from live state and are re-evaluated each tick.
    assert!(demand.animating);
    assert!(demand.caret_due);
    assert!(demand.wants_frame());
}

#[test]
fn an_idle_desktop_with_a_caret_wakes_only_for_the_blink() {
    let demand = FrameDemand::default();
    assert_eq!(
        next_wakeup(&demand, true, Duration::from_secs(60)),
        CARET_BLINK_INTERVAL,
        "a visible caret sets the deadline"
    );
}

#[test]
fn the_caret_blinks_on_its_own_timeline() {
    let start = Instant::now();
    let mut blink = CaretBlink::new(start);
    assert!(blink.visible);
    assert!(!blink.is_due(start));
    assert!(!blink.tick(start + CARET_BLINK_INTERVAL / 2));

    // Due: the phase flips and the deadline moves.
    let due = start + CARET_BLINK_INTERVAL;
    assert!(blink.is_due(due));
    assert!(blink.tick(due));
    assert!(!blink.visible);
    assert!(
        !blink.tick(due + Duration::from_millis(10)),
        "not due again yet"
    );

    // Typing resets to visible and restarts the clock.
    blink.reset(due + Duration::from_millis(100));
    assert!(blink.visible);
    assert!(!blink.is_due(due + Duration::from_millis(200)));
}

#[test]
fn a_long_idle_still_wakes_for_the_cap() {
    // The cap is what stops a missed event from freezing the screen.
    let demand = FrameDemand::default();
    let cap = Duration::from_secs(2);
    assert_eq!(next_wakeup(&demand, false, cap), cap);
}
