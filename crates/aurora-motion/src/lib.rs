//! Frame-rate independent motion primitives.
//!
//! The compositor and the shell share these types so that a window transition,
//! a panel flyout and a permission dialog all feel like they belong to the same
//! system. Everything is plain math: no allocation, no clock, no Wayland.

/// Position/velocity below these thresholds are treated as settled.
pub const SETTLE_POSITION_EPSILON: f32 = 0.01;
pub const SETTLE_VELOCITY_EPSILON: f32 = 0.1;

/// Parameters for a damped spring.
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
    /// Default UI transition: quick, slightly underdamped.
    pub const SNAPPY: Self = Self {
        stiffness: 420.0,
        damping: 30.0,
        mass: 1.0,
    };

    /// Softer transition for large surfaces (workspace, overview).
    pub const GENTLE: Self = Self {
        stiffness: 220.0,
        damping: 26.0,
        mass: 1.0,
    };

    pub fn new(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self {
            stiffness: stiffness.max(0.0),
            damping: damping.max(0.0),
            mass: if mass > 0.0 { mass } else { 1.0 },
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
        self.target = target;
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
        self.position = value;
        self.target = value;
        self.velocity = 0.0;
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
/// Derive position and scale from the same spring sample as opacity.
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

/// Reversible Studio FADE_FAST transition for colours and opacity.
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
    pub const DURATION: f32 = 0.120;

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
    /// Decelerating curve used for enter transitions.
    pub const EASE_OUT: Self = Self::new(0.16, 1.0, 0.3, 1.0);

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
    fn spring_converges_to_target() {
        let mut spring = Spring::new(SpringConfig::SNAPPY, 0.0);
        spring.set_target(100.0);

        for _ in 0..600 {
            spring.step(1.0 / 120.0);
        }

        assert!(spring.is_settled());
        assert_close(spring.position(), 100.0, 0.01);
    }

    #[test]
    fn critically_damped_spring_does_not_overshoot() {
        let config = SpringConfig::new(300.0, 2.0 * (300.0f32).sqrt(), 1.0);
        let mut spring = Spring::new(config, 0.0);
        spring.set_target(100.0);

        let mut max_position: f32 = 0.0;
        for _ in 0..300 {
            max_position = max_position.max(spring.step(1.0 / 240.0));
        }

        assert!(
            max_position <= 100.0 + 1e-3,
            "critical damping overshot to {max_position}"
        );
    }

    #[test]
    fn retarget_keeps_velocity() {
        let mut spring = Spring::new(SpringConfig::SNAPPY, 0.0);
        spring.set_target(100.0);
        for _ in 0..10 {
            spring.step(1.0 / 120.0);
        }
        let velocity = spring.velocity();
        assert!(velocity > 0.0);

        spring.set_target(0.0);
        assert_close(spring.velocity(), velocity, 1e-6);
    }

    #[test]
    fn spring_is_frame_rate_independent() {
        let mut a = Spring::new(SpringConfig::SNAPPY, 0.0);
        let mut b = Spring::new(SpringConfig::SNAPPY, 0.0);
        a.set_target(100.0);
        b.set_target(100.0);

        for _ in 0..60 {
            a.step(1.0 / 120.0);
        }
        b.step(1.0 / 2.0);

        // Both have advanced 0.5s; the analytic solution should agree closely.
        assert_close(a.position(), b.position(), 0.5);
    }

    #[test]
    fn velocity_handoff_carries_momentum() {
        let mut still = Spring::new(SpringConfig::GENTLE, 0.0);
        still.set_target(1.0);
        let mut flung = Spring::new(SpringConfig::GENTLE, 0.0);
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
    fn non_finite_velocity_is_ignored() {
        let mut spring = Spring::new(SpringConfig::SNAPPY, 0.0);
        spring.set_velocity(f32::NAN);
        spring.set_velocity(f32::INFINITY);
        assert_close(spring.velocity(), 0.0, 0.0);
    }

    #[test]
    fn zero_dt_is_a_noop() {
        let mut spring = Spring::new(SpringConfig::SNAPPY, 12.0);
        spring.set_target(42.0);
        assert_close(spring.step(0.0), 12.0, 0.0);
        assert_close(spring.velocity(), 0.0, 0.0);
    }

    #[test]
    fn bezier_endpoints_and_monotonicity() {
        let curve = CubicBezier::EASE_OUT;
        assert_close(curve.ease(0.0), 0.0, 1e-6);
        assert_close(curve.ease(1.0), 1.0, 1e-6);

        let mut previous = -1.0;
        for i in 0..=200 {
            let value = curve.ease(i as f32 / 200.0);
            assert!(value >= previous - 1e-4, "curve is not monotonic");
            previous = value;
        }
    }

    #[test]
    fn linear_bezier_is_linear() {
        let curve = CubicBezier::LINEAR;
        for i in 0..=20 {
            let x = i as f32 / 20.0;
            assert_close(curve.ease(x), x, 2e-3);
        }
    }

    #[test]
    fn timeline_progress() {
        let mut timeline = Timeline::new(0.2);
        assert_close(timeline.advance(0.1), 0.5, 1e-6);
        assert_close(timeline.advance(0.2), 1.0, 1e-6);
        assert!(timeline.is_done());
        timeline.reset();
        assert_close(timeline.progress(), 0.0, 0.0);
    }

    #[test]
    fn hover_reversal_is_continuous_and_can_snap_mid_fade() {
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
