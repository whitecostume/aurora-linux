//! Frame-rate independent physical motion primitives (Aurora Motion v2).
//!
//! The compositor, shell and first-party apps share these types so every window
//! transition, panel flyout, gesture rebound and widget micro-interaction feels
//! part of one coherent physical world. Everything is plain math: zero heap
//! allocation, no clock, no Wayland dependency.

mod color;
mod primitives;

use std::f32::consts::TAU;

pub use color::{ColorSpring, Oklab, lerp_oklab};
pub use primitives::{Decay, RectSample, RubberBand, Shake, Spring2D, SpringRect, Stagger};

/// Position/velocity below these thresholds are treated as settled.
pub const SETTLE_POSITION_EPSILON: f32 = 0.01;
pub const SETTLE_VELOCITY_EPSILON: f32 = 0.1;

/// Standard non-spring opacity/colour fade durations (Motion Spec v2 §2.3).
pub const FADE_FAST_SECS: f32 = 0.120;
pub const FADE_SECS: f32 = 0.200;
/// Uniform gentle cross-fade duration when `reduce_motion` is enabled.
pub const REDUCE_MOTION_FADE_SECS: f32 = 0.120;

/// Parameters for an analytic damped spring.
///
/// Prefer [`Self::from_duration_bounce`] and the five semantic presets
/// (`TACTILE`, `SNAPPY`, `SMOOTH`, `FLUID`, `BOUNCY`) over raw stiffness and
/// damping literals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringConfig {
    /// Spring constant in N/m-like units. Higher = snappier.
    pub stiffness: f32,
    /// Damping coefficient. Critical damping is `2 * sqrt(stiffness * mass)`.
    pub damping: f32,
    /// Mass of the animated value.
    pub mass: f32,
}

impl SpringConfig {
    /// Crisp micro-interaction with subtle bounce: `(0.22 s, 0.12)`.
    /// Buttons, switches, slider thumbs, Dock hover/press feedback.
    pub const TACTILE: Self = Self::from_duration_bounce(0.22, 0.12);

    /// Fast, critically damped transition with zero overshoot: `(0.28 s, 0.0)`.
    /// Popovers, menus, sliding selection capsules, snap preview, window maximize/snap.
    pub const SNAPPY: Self = Self::from_duration_bounce(0.28, 0.0);

    /// Composed, critically damped transition: `(0.36 s, 0.0)`.
    /// Window open/close geometry, minimize/restore path, drawer slide, fullscreen, dialogs.
    pub const SMOOTH: Self = Self::from_duration_bounce(0.36, 0.0);

    /// Broad, gently buoyant desktop transition: `(0.46 s, 0.05)`.
    /// Workspace switching, window overview / App Exposé, lock-screen unlock.
    pub const FLUID: Self = Self::from_duration_bounce(0.46, 0.05);

    /// Expressive, lively pop: `(0.38 s, 0.22)`.
    /// Notification toasts, Dock app-launch bounce, trash drop highlight.
    pub const BOUNCY: Self = Self::from_duration_bounce(0.38, 0.22);

    /// Compatibility alias for v1 callers; prefer [`Self::FLUID`] in new code.
    pub const GENTLE: Self = Self::FLUID;

    /// Construct a spring from perceptual `duration` (seconds, `>= 0.01`) and
    /// `bounce` (`-0.99..=0.99`), following Apple WWDC *Animate with Springs*:
    /// - `bounce == 0.0` produces exact critical damping (`zeta == 1.0`).
    /// - `bounce > 0.0` produces underdamped springiness (`zeta = 1 - bounce`).
    /// - `bounce < 0.0` produces overdamped settling (`zeta = 1 / (1 + bounce)`).
    pub const fn from_duration_bounce(duration: f32, bounce: f32) -> Self {
        let d = if duration < 0.01 { 0.01 } else { duration };
        let b = if bounce < -0.99 {
            -0.99
        } else if bounce > 0.99 {
            0.99
        } else {
            bounce
        };
        let omega = TAU / d;
        let stiffness = omega * omega;
        let zeta = if b >= 0.0 { 1.0 - b } else { 1.0 / (1.0 + b) };
        let damping = 2.0 * zeta * omega;
        Self {
            stiffness,
            damping,
            mass: 1.0,
        }
    }

    pub fn new(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self {
            stiffness: stiffness.max(0.0),
            damping: damping.max(0.0),
            mass: if mass > 0.0 { mass } else { 1.0 },
        }
    }

    /// Return a copy whose damping ratio is at least `1.0` (zero overshoot).
    /// Used for opacity, blur and colour channels so they never flash or clip.
    pub fn critically_damped(self) -> Self {
        let critical = 2.0 * (self.stiffness * self.mass).sqrt();
        if self.damping >= critical {
            self
        } else {
            Self {
                damping: critical,
                ..self
            }
        }
    }

    pub fn damping_ratio(&self) -> f32 {
        let denom = 2.0 * (self.stiffness * self.mass).sqrt();
        if denom > 0.0 {
            self.damping / denom
        } else {
            1.0
        }
    }

    pub fn natural_frequency(&self) -> f32 {
        (self.stiffness / self.mass).sqrt()
    }

    /// Perceptual duration `T = 2*pi / omega_0` in seconds.
    pub fn duration(&self) -> f32 {
        let w0 = self.natural_frequency();
        if w0 > f32::EPSILON { TAU / w0 } else { 0.0 }
    }

    /// Inverse of [`Self::from_duration_bounce`]'s `bounce` parameter.
    pub fn bounce(&self) -> f32 {
        let zeta = self.damping_ratio();
        if zeta <= 1.0 {
            1.0 - zeta
        } else {
            1.0 / zeta - 1.0
        }
    }
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self::SNAPPY
    }
}

/// A scalar spring with an analytic solution.
///
/// The analytic form is used instead of Euler integration so that the result
/// does not depend on the display refresh rate and cannot explode on a long
/// frame. `set_target` intentionally keeps the current velocity, which is what
/// makes interrupted window animations feel continuous.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    config: SpringConfig,
    position: f32,
    target: f32,
    velocity: f32,
}

impl Spring {
    pub fn new(config: SpringConfig, initial: f32) -> Self {
        Self {
            config,
            position: initial,
            target: initial,
            velocity: 0.0,
        }
    }

    pub fn config(&self) -> SpringConfig {
        self.config
    }

    pub fn set_config(&mut self, config: SpringConfig) {
        self.config = config;
    }

    pub fn position(&self) -> f32 {
        self.position
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn velocity(&self) -> f32 {
        self.velocity
    }

    /// Retarget without resetting velocity (interruptible transitions).
    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Seed the current velocity, inheriting the momentum of the gesture that
    /// interrupted or started this transition. The analytic solver keeps it
    /// across a retarget, so a flick can settle without a visible seam.
    pub fn set_velocity(&mut self, velocity: f32) {
        if velocity.is_finite() {
            self.velocity = velocity;
        }
    }

    /// Jump to a value and clear velocity (used on initial layout).
    pub fn snap_to(&mut self, value: f32) {
        if value.is_finite() {
            self.position = value;
            self.target = value;
            self.velocity = 0.0;
        }
    }

    pub fn is_settled(&self) -> bool {
        (self.target - self.position).abs() <= SETTLE_POSITION_EPSILON
            && self.velocity.abs() <= SETTLE_VELOCITY_EPSILON
    }

    /// Advance by `dt` seconds and return the new position.
    pub fn step(&mut self, dt: f32) -> f32 {
        if !dt.is_finite() || dt <= 0.0 {
            return self.position;
        }

        // The analytic solution is stable for any dt: a huge dt (suspend /
        // resume) decays to the target instead of flinging the value.
        let x0 = self.position - self.target;
        let v0 = self.velocity;
        let w0 = self.config.natural_frequency();

        if w0 <= f32::EPSILON {
            self.position = self.target;
            self.velocity = 0.0;
            return self.position;
        }

        let zeta = self.config.damping_ratio();
        let (x, v) = if zeta < 1.0 - 1e-4 {
            // Underdamped.
            let a = zeta * w0;
            let wd = w0 * (1.0 - zeta * zeta).sqrt();
            let e = (-a * dt).exp();
            let cos = (wd * dt).cos();
            let sin = (wd * dt).sin();
            let b = (v0 + a * x0) / wd;
            let x = e * (x0 * cos + b * sin);
            let v = e * (v0 * cos - ((a * v0 + w0 * w0 * x0) / wd) * sin);
            (x, v)
        } else if zeta > 1.0 + 1e-4 {
            // Overdamped.
            let a = zeta * w0;
            let root = (a * a - w0 * w0).sqrt();
            let r1 = -a + root;
            let r2 = -a - root;
            let c1 = (v0 - r2 * x0) / (r1 - r2);
            let c2 = x0 - c1;
            let e1 = (r1 * dt).exp();
            let e2 = (r2 * dt).exp();
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        } else {
            // Critically damped.
            let a = w0;
            let e = (-a * dt).exp();
            let x = (x0 + (v0 + a * x0) * dt) * e;
            let v = (v0 - a * (v0 + a * x0) * dt) * e;
            (x, v)
        };

        self.position = self.target + x;
        self.velocity = v;

        if !self.position.is_finite() || !self.velocity.is_finite() || self.is_settled() {
            self.position = self.target;
            self.velocity = 0.0;
        }

        self.position
    }
}

/// Studio §8.2 transforms about the centre of the presented surface.
/// Derive position and scale from the geometry spring sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform2D {
    pub scale: f32,
    pub y: f32,
}

impl Transform2D {
    pub fn launcher(appearance: f32) -> Self {
        let hidden = 1.0 - appearance.clamp(0.0, 1.0);
        Self {
            scale: 1.0 - 0.005 * hidden,
            y: 10.0 * hidden,
        }
    }

    pub fn window(appearance: f32, closing: bool) -> Self {
        let hidden = 1.0 - appearance.clamp(0.0, 1.0);
        Self {
            scale: 1.0 - if closing { 0.04 } else { 0.06 } * hidden,
            y: 0.0,
        }
    }

    pub fn offset(self, width: i32, height: i32) -> (f32, f32) {
        let inset = (1.0 - self.scale) * 0.5;
        (width as f32 * inset, height as f32 * inset + self.y)
    }
}

/// Reversible Studio `FADE_FAST` transition for colours and opacity.
/// Reversals start at the current sample, including on a slow frame.
#[derive(Clone, Copy, Debug)]
pub struct HoverFade {
    from: f32,
    target: f32,
    elapsed: f32,
}

impl Default for HoverFade {
    fn default() -> Self {
        Self {
            from: 0.0,
            target: 0.0,
            elapsed: Self::DURATION,
        }
    }
}

impl HoverFade {
    pub const DURATION: f32 = FADE_FAST_SECS;

    pub fn retarget(&mut self, hovered: bool) {
        let target = f32::from(hovered);
        if target != self.target {
            self.from = self.value();
            self.target = target;
            self.elapsed = 0.0;
        }
    }

    pub fn step(&mut self, dt: f32, reduce_motion: bool) {
        self.elapsed = if reduce_motion {
            Self::DURATION
        } else {
            (self.elapsed + dt.max(0.0)).min(Self::DURATION)
        };
    }

    pub fn is_settled(self) -> bool {
        self.elapsed >= Self::DURATION
    }

    pub fn value(self) -> f32 {
        if self.is_settled() {
            self.target
        } else {
            self.from
                + (self.target - self.from)
                    * CubicBezier::EASE_OUT.ease(self.elapsed / Self::DURATION)
        }
    }
}

/// A cubic Bezier easing curve, using the same parameterisation as CSS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubicBezier {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

impl CubicBezier {
    /// Decelerating curve used for enter transitions (`FADE_FAST`).
    pub const EASE_OUT: Self = Self::new(0.16, 1.0, 0.3, 1.0);

    /// Standard CSS `ease` curve used for pure opacity cross-fades (`FADE`).
    pub const EASE_STANDARD: Self = Self::new(0.25, 0.1, 0.25, 1.0);

    /// Symmetric curve used for reversible transitions.
    pub const EASE_IN_OUT: Self = Self::new(0.65, 0.0, 0.35, 1.0);

    /// CSS `linear`.
    pub const LINEAR: Self = Self::new(0.0, 0.0, 1.0, 1.0);

    /// x control points are clamped to `0..=1` so the curve stays a function
    /// of x; y is intentionally unbounded so overshoot curves remain possible.
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self {
            x1: if x1 < 0.0 {
                0.0
            } else if x1 > 1.0 {
                1.0
            } else {
                x1
            },
            y1,
            x2: if x2 < 0.0 {
                0.0
            } else if x2 > 1.0 {
                1.0
            } else {
                x2
            },
            y2,
        }
    }

    pub fn ease(&self, x: f32) -> f32 {
        if !x.is_finite() || x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }

        let t = self.solve_t_for_x(x);
        self.sample_y(t)
    }

    fn sample_x(&self, t: f32) -> f32 {
        let mt = 1.0 - t;
        3.0 * mt * mt * t * self.x1 + 3.0 * mt * t * t * self.x2 + t * t * t
    }

    fn sample_y(&self, t: f32) -> f32 {
        let mt = 1.0 - t;
        3.0 * mt * mt * t * self.y1 + 3.0 * mt * t * t * self.y2 + t * t * t
    }

    fn sample_dx(&self, t: f32) -> f32 {
        let mt = 1.0 - t;
        3.0 * mt * mt * self.x1 + 6.0 * mt * t * (self.x2 - self.x1) + 3.0 * t * t * (1.0 - self.x2)
    }

    fn solve_t_for_x(&self, x: f32) -> f32 {
        // Newton-Raphson first; fall back to bisection when the derivative is
        // small (near-vertical curve segments).
        let mut t = x;
        for _ in 0..8 {
            let dx = self.sample_dx(t);
            if dx.abs() < 1e-6 {
                break;
            }
            let error = self.sample_x(t) - x;
            if error.abs() < 1e-6 {
                return t.clamp(0.0, 1.0);
            }
            t = (t - error / dx).clamp(0.0, 1.0);
        }

        let mut lo = 0.0;
        let mut hi = 1.0;
        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            if self.sample_x(mid) < x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) * 0.5
    }
}

impl Default for CubicBezier {
    fn default() -> Self {
        Self::EASE_OUT
    }
}

/// A simple normalized timer, useful for non-spring transitions.
#[derive(Clone, Copy, Debug)]
pub struct Timeline {
    duration: f32,
    elapsed: f32,
}

impl Timeline {
    pub fn new(duration: f32) -> Self {
        Self {
            duration: duration.max(0.0),
            elapsed: 0.0,
        }
    }

    pub fn duration(&self) -> f32 {
        self.duration
    }

    /// Returns the normalized progress in `0..=1`.
    pub fn advance(&mut self, dt: f32) -> f32 {
        if dt.is_finite() && dt > 0.0 {
            self.elapsed = (self.elapsed + dt).min(self.duration);
        }
        self.progress()
    }

    pub fn progress(&self) -> f32 {
        if self.duration <= f32::EPSILON {
            1.0
        } else {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        }
    }

    pub fn is_done(&self) -> bool {
        self.progress() >= 1.0
    }

    pub fn reset(&mut self) {
        self.elapsed = 0.0;
    }
}

#[cfg(test)]
mod tests {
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
}
