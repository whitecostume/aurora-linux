use super::*;

fn assert_close(actual: f32, expected: f32, epsilon: f32) {
    assert!(
        (actual - expected).abs() <= epsilon,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn duration_bounce_presets_match_motion_spec_v2() {
    let cases = [
        (SpringConfig::TACTILE, 0.22, 0.12),
        (SpringConfig::SNAPPY, 0.28, 0.0),
        (SpringConfig::SMOOTH, 0.36, 0.0),
        (SpringConfig::FLUID, 0.46, 0.05),
        (SpringConfig::BOUNCY, 0.38, 0.22),
    ];
    for (cfg, duration, bounce) in cases {
        assert_close(cfg.duration(), duration, 1e-4);
        assert_close(cfg.bounce(), bounce, 1e-4);
        assert_close(cfg.mass, 1.0, 1e-6);
    }
    // Negative bounce produces overdamped springs and roundtrips cleanly.
    let flat = SpringConfig::from_duration_bounce(0.35, -0.25);
    assert!(flat.damping_ratio() > 1.3);
    assert_close(flat.duration(), 0.35, 1e-4);
    assert_close(flat.bounce(), -0.25, 1e-4);
}

#[test]
fn snappy_and_smooth_never_overshoot() {
    for config in [
        SpringConfig::SNAPPY,
        SpringConfig::SMOOTH,
        SpringConfig::BOUNCY.critically_damped(),
    ] {
        let mut spring = Spring::new(config, 0.0);
        spring.set_target(100.0);
        let mut max_position: f32 = 0.0;
        for _ in 0..480 {
            max_position = max_position.max(spring.step(1.0 / 240.0));
        }
        assert!(
            max_position <= 100.0 + 1e-3,
            "config {config:?} overshot to {max_position}"
        );
        assert!(spring.is_settled());
    }
}

#[test]
fn bouncy_and_tactile_produce_controlled_overshoot() {
    for config in [SpringConfig::TACTILE, SpringConfig::BOUNCY] {
        let mut spring = Spring::new(config, 0.0);
        spring.set_target(100.0);
        let mut max_position: f32 = 0.0;
        for _ in 0..480 {
            max_position = max_position.max(spring.step(1.0 / 240.0));
        }
        assert!(max_position > 100.05, "expected overshoot for {config:?}");
        assert!(max_position < 110.0, "excessive overshoot {max_position}");
        assert!(spring.is_settled());
    }
}

#[test]
fn spring_is_frame_rate_independent_across_60_120_144_240_hz() {
    for config in [
        SpringConfig::TACTILE,
        SpringConfig::SNAPPY,
        SpringConfig::SMOOTH,
        SpringConfig::FLUID,
        SpringConfig::BOUNCY,
        SpringConfig::from_duration_bounce(0.32, -0.30),
    ] {
        // Exact 0.25 s window divided evenly at 60, 120, 144 and 240 Hz.
        let sample_at = |hz: u32| {
            let steps = hz / 4;
            let dt = 0.25 / steps as f32;
            let mut s = Spring::new(config, 0.0);
            s.set_target(100.0);
            for _ in 0..steps {
                s.step(dt);
            }
            (s.position(), s.velocity())
        };
        let (p60, v60) = sample_at(60);
        for hz in [120, 144, 240] {
            let (p, v) = sample_at(hz);
            assert_close(p, p60, 0.05);
            assert_close(v, v60, 0.25);
        }
    }
}

#[test]
fn extreme_long_frame_dt_stays_numerically_stable() {
    for config in [
        SpringConfig::TACTILE,
        SpringConfig::SNAPPY,
        SpringConfig::SMOOTH,
        SpringConfig::FLUID,
        SpringConfig::BOUNCY,
        SpringConfig::from_duration_bounce(0.30, -0.40),
    ] {
        for dt in [1.0, 5.0, 10.0, 3600.0, 1e6] {
            let mut s = Spring::new(config, 0.0);
            s.set_velocity(5000.0);
            s.set_target(100.0);
            let p = s.step(dt);
            assert!(p.is_finite());
            assert!(s.velocity().is_finite());
            if dt >= 5.0 {
                assert_close(p, 100.0, 0.01);
                assert!(s.is_settled());
            } else {
                assert!((p - 100.0).abs() < 1.0, "unexpected drift at dt={dt}: {p}");
            }
        }
    }
}

#[test]
fn interrupted_retarget_preserves_position_and_velocity_continuity() {
    let mut spring = Spring::new(SpringConfig::FLUID, 0.0);
    spring.set_target(100.0);
    for _ in 0..14 {
        spring.step(1.0 / 120.0);
    }
    let pos_before = spring.position();
    let vel_before = spring.velocity();
    assert!(vel_before > 50.0);

    spring.set_target(0.0);
    assert_close(spring.position(), pos_before, 1e-6);
    assert_close(spring.velocity(), vel_before, 1e-6);

    // Immediately after reversal, inertia carries it slightly further before curving back.
    let p_next = spring.step(1.0 / 240.0);
    assert!(
        p_next > pos_before,
        "reversal must curve smoothly through current velocity"
    );
    for _ in 0..480 {
        spring.step(1.0 / 120.0);
    }
    assert!(spring.is_settled());
    assert_close(spring.position(), 0.0, 0.01);
}

#[test]
fn velocity_handoff_carries_momentum() {
    let mut still = Spring::new(SpringConfig::FLUID, 0.0);
    still.set_target(1.0);
    let mut flung = Spring::new(SpringConfig::FLUID, 0.0);
    flung.set_velocity(4.0);
    flung.set_target(1.0);

    for _ in 0..12 {
        still.step(1.0 / 120.0);
        flung.step(1.0 / 120.0);
    }
    assert!(
        flung.position() > still.position() + 0.05,
        "a handed-off velocity must not restart from rest"
    );

    for _ in 0..600 {
        flung.step(1.0 / 120.0);
    }
    assert!(flung.is_settled());
    assert_close(flung.position(), 1.0, 0.01);
}

#[test]
fn spring_2d_and_spring_rect_morph_and_settle_together() {
    let mut p = Spring2D::new(SpringConfig::TACTILE, 0.0, 10.0);
    p.set_velocity(120.0, -40.0);
    p.set_target(80.0, 50.0);
    assert!(!p.is_settled());
    for _ in 0..240 {
        p.step(1.0 / 120.0);
    }
    assert!(p.is_settled());
    assert_close(p.position().0, 80.0, 0.01);
    assert_close(p.position().1, 50.0, 0.01);

    let start = RectSample::new(10.0, 20.0, 200.0, 120.0, 10.0);
    let end = RectSample::new(400.0, 32.0, 680.0, 868.0, 0.0);
    let mut rect = SpringRect::new(SpringConfig::SNAPPY, start);
    rect.set_target(end);
    let mid = rect.step(0.08);
    assert!(mid.x > start.x && mid.x < end.x);
    assert!(mid.width > start.width && mid.width < end.width);
    assert!(mid.radius < start.radius && mid.radius > end.radius);
    for _ in 0..240 {
        rect.step(1.0 / 120.0);
    }
    assert!(rect.is_settled());
    assert_eq!(rect.value(), end);
}

#[test]
fn oklab_roundtrip_and_color_spring_accuracy() {
    let palette = [
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [61, 219, 160, 255],
        [74, 134, 255, 255],
        [242, 169, 59, 255],
        [236, 96, 136, 255],
        [14, 22, 26, 210],
        [232, 241, 238, 128],
    ];
    for c in palette {
        let back = Oklab::from_srgba(c).to_srgba();
        for i in 0..4 {
            assert!(
                (back[i] as i16 - c[i] as i16).abs() <= 1,
                "roundtrip drift for {c:?}: got {back:?}"
            );
        }
    }

    // ColorSpring must never overshoot even when configured with BOUNCY.
    let mut cs = ColorSpring::new(SpringConfig::BOUNCY, [61, 219, 160, 255]);
    assert!(cs.config().damping_ratio() >= 1.0 - 1e-4);
    cs.set_target([236, 96, 136, 255]);
    for _ in 0..360 {
        cs.step(1.0 / 120.0);
    }
    assert!(cs.is_settled());
    assert_eq!(cs.color(), [236, 96, 136, 255]);

    // Transparent-to-accent fade must keep accent hue (no dark midpoint).
    let mid = lerp_oklab([0, 0, 0, 0], [61, 219, 160, 255], 0.5);
    assert!((mid[0] as i16 - 61).abs() <= 1);
    assert!((mid[1] as i16 - 219).abs() <= 1);
    assert!((mid[2] as i16 - 160).abs() <= 1);
    assert!((mid[3] as i16 - 128).abs() <= 1);
}

#[test]
fn decay_converges_to_projected_landing_point_across_refresh_rates() {
    let projected = Decay::project_from(120.0, 1800.0, Decay::NORMAL);
    for hz in [60u32, 120, 144, 240] {
        let mut decay = Decay::new(120.0, 1800.0);
        assert_close(decay.project(), projected, 1e-4);
        let dt = 1.0 / hz as f32;
        for _ in 0..(hz * 10) {
            decay.step(dt);
            if decay.is_settled() {
                break;
            }
        }
        assert!(decay.is_settled(), "decay failed to settle at {hz} Hz");
        assert_close(decay.position(), projected, 0.25);
    }
}

#[test]
fn rubber_band_is_monotonic_bounded_and_invertible() {
    let dim = 400.0;
    let mut prev = 0.0;
    for step in 1..=20 {
        let raw = step as f32 * 50.0;
        let banded = RubberBand::apply(raw, dim);
        assert!(banded > prev && banded < raw && banded < dim);
        let inv = RubberBand::invert(banded, dim, RubberBand::DEFAULT_COEFFICIENT);
        assert_close(inv, raw, 0.1);
        prev = banded;
    }
    // Symmetric for negative offsets and identity inside [min, max].
    assert_close(
        RubberBand::apply(-120.0, dim),
        -RubberBand::apply(120.0, dim),
        1e-5,
    );
    assert_close(RubberBand::clamp(50.0, 0.0, 100.0, dim), 50.0, 1e-6);
    assert!(RubberBand::clamp(-100.0, 0.0, 100.0, dim) > -100.0);
    assert!(RubberBand::clamp(200.0, 0.0, 100.0, dim) < 200.0);
}

#[test]
fn stagger_caps_total_delay_and_shake_decays_to_zero() {
    let stagger = Stagger::DEFAULT;
    assert_close(stagger.delay_for(0), 0.0, 1e-6);
    assert_close(stagger.delay_for(2), 0.036, 1e-6);
    assert_close(stagger.delay_for(20), 0.100, 1e-6);
    assert_close(stagger.effective_elapsed(0.05, 10), 0.0, 1e-6);
    assert_close(stagger.effective_elapsed(0.15, 10), 0.05, 1e-6);

    let mut shake = Shake::password_error();
    assert!(shake.is_settled());
    shake.trigger();
    assert!(!shake.is_settled());
    let mut saw_pos = false;
    let mut saw_neg = false;
    for _ in 0..80 {
        let x = shake.step(1.0 / 120.0, false);
        saw_pos |= x > 1.0;
        saw_neg |= x < -1.0;
    }
    assert!(saw_pos && saw_neg);
    assert!(shake.is_settled());
    assert_close(shake.offset(), 0.0, 1e-6);

    // reduce_motion suppresses shake immediately.
    shake.trigger();
    assert_close(shake.step(0.016, true), 0.0, 1e-6);
    assert!(shake.is_settled());
}

#[test]
fn non_finite_velocity_and_zero_dt_are_safe() {
    let mut spring = Spring::new(SpringConfig::SNAPPY, 12.0);
    spring.set_velocity(f32::NAN);
    spring.set_velocity(f32::INFINITY);
    assert_close(spring.velocity(), 0.0, 0.0);
    spring.set_target(42.0);
    assert_close(spring.step(0.0), 12.0, 0.0);
    assert_close(spring.velocity(), 0.0, 0.0);
}

#[test]
fn bezier_endpoints_and_monotonicity() {
    for curve in [
        CubicBezier::EASE_OUT,
        CubicBezier::EASE_STANDARD,
        CubicBezier::EASE_IN_OUT,
    ] {
        assert_close(curve.ease(0.0), 0.0, 1e-6);
        assert_close(curve.ease(1.0), 1.0, 1e-6);

        let mut previous = -1.0;
        for i in 0..=200 {
            let value = curve.ease(i as f32 / 200.0);
            assert!(value >= previous - 1e-4, "curve is not monotonic");
            previous = value;
        }
    }
}

#[test]
fn linear_bezier_and_timeline_and_hover_fade() {
    let curve = CubicBezier::LINEAR;
    for i in 0..=20 {
        let x = i as f32 / 20.0;
        assert_close(curve.ease(x), x, 2e-3);
    }

    let mut timeline = Timeline::new(0.2);
    assert_close(timeline.advance(0.1), 0.5, 1e-6);
    assert_close(timeline.advance(0.2), 1.0, 1e-6);
    assert!(timeline.is_done());
    timeline.reset();
    assert_close(timeline.progress(), 0.0, 0.0);

    let mut fade = HoverFade::default();
    fade.retarget(true);
    fade.step(0.02, false);
    let before = fade.value();
    assert!(before > 0. && before < 1.);
    fade.retarget(false);
    assert_eq!(fade.value(), before);
    fade.step(0.01, false);
    assert!(fade.value() < before);
    fade.step(0., true);
    assert_eq!(fade.value(), 0.);
    assert!(fade.is_settled());
}

#[test]
fn studio_scale_and_translation_share_one_sample() {
    assert_eq!(Transform2D::launcher(0.0).scale, 0.995);
    assert_eq!(Transform2D::launcher(0.5).y, 5.0);
    assert_eq!(Transform2D::window(0.0, false).scale, 0.94);
    assert_eq!(Transform2D::window(0.0, true).scale, 0.96);
    for transform in [Transform2D::launcher(1.01), Transform2D::window(1.0, false)] {
        assert_eq!(transform.offset(1440, 900), (0.0, 0.0));
        assert_eq!(transform.scale, 1.0);
    }
}
