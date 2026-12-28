//! Composite physical motion primitives: `Spring2D`, `SpringRect`, `Decay`,
//! `RubberBand`, `Stagger` and `Shake`.

use std::f32::consts::TAU;

use crate::{SETTLE_VELOCITY_EPSILON, Spring, SpringConfig};

/// Two-axis analytic spring for 2D positions or non-uniform scale factors.
#[derive(Clone, Copy, Debug)]
pub struct Spring2D {
    pub x: Spring,
    pub y: Spring,
}

impl Spring2D {
    pub fn new(config: SpringConfig, x: f32, y: f32) -> Self {
        Self {
            x: Spring::new(config, x),
            y: Spring::new(config, y),
        }
    }

    pub fn config(&self) -> SpringConfig {
        self.x.config()
    }

    pub fn set_config(&mut self, config: SpringConfig) {
        self.x.set_config(config);
        self.y.set_config(config);
    }

    pub fn position(&self) -> (f32, f32) {
        (self.x.position(), self.y.position())
    }

    pub fn target(&self) -> (f32, f32) {
        (self.x.target(), self.y.target())
    }

    pub fn velocity(&self) -> (f32, f32) {
        (self.x.velocity(), self.y.velocity())
    }

    pub fn set_target(&mut self, x: f32, y: f32) {
        self.x.set_target(x);
        self.y.set_target(y);
    }

    pub fn set_velocity(&mut self, vx: f32, vy: f32) {
        self.x.set_velocity(vx);
        self.y.set_velocity(vy);
    }

    pub fn snap_to(&mut self, x: f32, y: f32) {
        self.x.snap_to(x);
        self.y.snap_to(y);
    }

    pub fn is_settled(&self) -> bool {
        self.x.is_settled() && self.y.is_settled()
    }

    pub fn step(&mut self, dt: f32) -> (f32, f32) {
        (self.x.step(dt), self.y.step(dt))
    }
}

/// Snapshot of a rounded rectangle driven by [`SpringRect`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectSample {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

impl RectSample {
    pub const fn new(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
            radius,
        }
    }
}

/// Five-channel analytic spring (`x, y, width, height, radius`) for matched
/// geometry transitions: sliding selection capsules, snap preview morphing, and
/// window geometry/corner-radius choreography.
#[derive(Clone, Copy, Debug)]
pub struct SpringRect {
    pub x: Spring,
    pub y: Spring,
    pub width: Spring,
    pub height: Spring,
    pub radius: Spring,
}

impl SpringRect {
    pub fn new(config: SpringConfig, initial: RectSample) -> Self {
        Self {
            x: Spring::new(config, initial.x),
            y: Spring::new(config, initial.y),
            width: Spring::new(config, initial.width),
            height: Spring::new(config, initial.height),
            radius: Spring::new(config, initial.radius),
        }
    }

    pub fn config(&self) -> SpringConfig {
        self.x.config()
    }

    pub fn set_config(&mut self, config: SpringConfig) {
        self.x.set_config(config);
        self.y.set_config(config);
        self.width.set_config(config);
        self.height.set_config(config);
        self.radius.set_config(config);
    }

    pub fn value(&self) -> RectSample {
        RectSample {
            x: self.x.position(),
            y: self.y.position(),
            width: self.width.position().max(0.0),
            height: self.height.position().max(0.0),
            radius: self.radius.position().max(0.0),
        }
    }

    pub fn target(&self) -> RectSample {
        RectSample {
            x: self.x.target(),
            y: self.y.target(),
            width: self.width.target(),
            height: self.height.target(),
            radius: self.radius.target(),
        }
    }

    pub fn velocity(&self) -> RectSample {
        RectSample {
            x: self.x.velocity(),
            y: self.y.velocity(),
            width: self.width.velocity(),
            height: self.height.velocity(),
            radius: self.radius.velocity(),
        }
    }

    pub fn set_target(&mut self, target: RectSample) {
        self.x.set_target(target.x);
        self.y.set_target(target.y);
        self.width.set_target(target.width.max(0.0));
        self.height.set_target(target.height.max(0.0));
        self.radius.set_target(target.radius.max(0.0));
    }

    pub fn set_velocity(&mut self, velocity: RectSample) {
        self.x.set_velocity(velocity.x);
        self.y.set_velocity(velocity.y);
        self.width.set_velocity(velocity.width);
        self.height.set_velocity(velocity.height);
        self.radius.set_velocity(velocity.radius);
    }

    pub fn snap_to(&mut self, rect: RectSample) {
        self.x.snap_to(rect.x);
        self.y.snap_to(rect.y);
        self.width.snap_to(rect.width.max(0.0));
        self.height.snap_to(rect.height.max(0.0));
        self.radius.snap_to(rect.radius.max(0.0));
    }

    pub fn is_settled(&self) -> bool {
        self.x.is_settled()
            && self.y.is_settled()
            && self.width.is_settled()
            && self.height.is_settled()
            && self.radius.is_settled()
    }

    pub fn step(&mut self, dt: f32) -> RectSample {
        self.x.step(dt);
        self.y.step(dt);
        self.width.step(dt);
        self.height.step(dt);
        self.radius.step(dt);
        self.value()
    }
}

/// Frame-rate independent exponential inertial decay for scroll momentum and
/// gesture velocity projection (`UIScrollView`-style `deceleration_rate`).
#[derive(Clone, Copy, Debug)]
pub struct Decay {
    position: f32,
    velocity: f32,
    /// Per-millisecond velocity retention factor in `(0.0, 1.0)`.
    deceleration_rate: f32,
}

impl Decay {
    /// Standard scroll momentum retention (matches Apple `UIScrollView.DecelerationRate.normal`).
    pub const NORMAL: f32 = 0.998;
    /// Shorter flick retention for paged/workspace gestures (`UIScrollView.DecelerationRate.fast`).
    pub const FAST: f32 = 0.990;

    pub fn new(position: f32, velocity: f32) -> Self {
        Self::with_rate(position, velocity, Self::NORMAL)
    }

    pub fn with_rate(position: f32, velocity: f32, deceleration_rate: f32) -> Self {
        Self {
            position: if position.is_finite() { position } else { 0.0 },
            velocity: if velocity.is_finite() { velocity } else { 0.0 },
            deceleration_rate: deceleration_rate.clamp(0.5, 0.9999),
        }
    }

    pub fn position(&self) -> f32 {
        self.position
    }

    pub fn velocity(&self) -> f32 {
        self.velocity
    }

    pub fn deceleration_rate(&self) -> f32 {
        self.deceleration_rate
    }

    pub fn set_position(&mut self, position: f32) {
        if position.is_finite() {
            self.position = position;
        }
    }

    pub fn set_velocity(&mut self, velocity: f32) {
        if velocity.is_finite() {
            self.velocity = velocity;
        }
    }

    pub fn stop(&mut self) {
        self.velocity = 0.0;
    }

    pub fn is_settled(&self) -> bool {
        self.velocity.abs() <= SETTLE_VELOCITY_EPSILON
    }

    /// Natural resting coordinate reached as `t -> infinity`.
    pub fn project(&self) -> f32 {
        Self::project_from(self.position, self.velocity, self.deceleration_rate)
    }

    /// Pure projection helper for gesture release decisions without creating a
    /// `Decay` instance.
    pub fn project_from(position: f32, velocity: f32, deceleration_rate: f32) -> f32 {
        if !position.is_finite() {
            return 0.0;
        }
        if !velocity.is_finite() || velocity.abs() <= f32::EPSILON {
            return position;
        }
        let r = deceleration_rate.clamp(0.5, 0.9999);
        // Continuous integral of v0 * r^(1000 * t) dt from 0 to infinity.
        let k = 1000.0 * r.ln();
        position - velocity / k
    }

    /// Advance by `dt` seconds using the exact continuous exponential integral.
    pub fn step(&mut self, dt: f32) -> f32 {
        if !dt.is_finite() || dt <= 0.0 || self.is_settled() {
            return self.position;
        }
        let k = 1000.0 * self.deceleration_rate.ln();
        let factor = (k * dt).exp();
        self.position += (self.velocity / k) * (factor - 1.0);
        self.velocity *= factor;
        if !self.position.is_finite() || !self.velocity.is_finite() || self.is_settled() {
            self.velocity = 0.0;
        }
        self.position
    }
}

/// Non-linear boundary resistance (`c = 0.55` per Apple Fluid Interfaces).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RubberBand {
    pub coefficient: f32,
}

impl RubberBand {
    pub const DEFAULT_COEFFICIENT: f32 = 0.55;
    pub const DEFAULT: Self = Self {
        coefficient: Self::DEFAULT_COEFFICIENT,
    };

    pub const fn new(coefficient: f32) -> Self {
        Self {
            coefficient: if coefficient > 0.0 {
                coefficient
            } else {
                Self::DEFAULT_COEFFICIENT
            },
        }
    }

    /// Compress an overscroll `offset` relative to the container `dimension`.
    pub fn apply(offset: f32, dimension: f32) -> f32 {
        Self::apply_with(offset, dimension, Self::DEFAULT_COEFFICIENT)
    }

    pub fn apply_with(offset: f32, dimension: f32, coefficient: f32) -> f32 {
        if !offset.is_finite() || !dimension.is_finite() || dimension <= 0.0 || coefficient <= 0.0 {
            return 0.0;
        }
        let d = offset.abs();
        let banded = (d * coefficient * dimension) / (dimension + coefficient * d);
        offset.signum() * banded
    }

    /// Pass values inside `[min, max]` through 1:1 and apply rubber-band
    /// resistance beyond either boundary.
    pub fn clamp(value: f32, min: f32, max: f32, dimension: f32) -> f32 {
        Self::clamp_with(value, min, max, dimension, Self::DEFAULT_COEFFICIENT)
    }

    pub fn clamp_with(value: f32, min: f32, max: f32, dimension: f32, coefficient: f32) -> f32 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        if value < lo {
            lo + Self::apply_with(value - lo, dimension, coefficient)
        } else if value > hi {
            hi + Self::apply_with(value - hi, dimension, coefficient)
        } else {
            value
        }
    }

    /// Inverse of [`Self::apply_with`], useful when catching an overscrolled
    /// surface mid-rebound so the finger stays anchored to the content.
    pub fn invert(banded: f32, dimension: f32, coefficient: f32) -> f32 {
        if !banded.is_finite() || !dimension.is_finite() || dimension <= 0.0 || coefficient <= 0.0 {
            return 0.0;
        }
        let b = banded.abs().min(dimension * 0.999);
        let raw = (b * dimension) / (coefficient * (dimension - b));
        banded.signum() * raw
    }
}

impl Default for RubberBand {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Hierarchical micro-stagger scheduler with capped total delay so large grids
/// feel crisp rather than sluggish (15–20 ms per step, capped at 100 ms).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stagger {
    pub step_secs: f32,
    pub max_delay_secs: f32,
}

impl Stagger {
    pub const DEFAULT_STEP_SECS: f32 = 0.018;
    pub const DEFAULT_MAX_DELAY_SECS: f32 = 0.100;
    pub const DEFAULT: Self = Self {
        step_secs: Self::DEFAULT_STEP_SECS,
        max_delay_secs: Self::DEFAULT_MAX_DELAY_SECS,
    };

    pub const fn new(step_secs: f32, max_delay_secs: f32) -> Self {
        Self {
            step_secs: if step_secs >= 0.0 { step_secs } else { 0.0 },
            max_delay_secs: if max_delay_secs >= 0.0 {
                max_delay_secs
            } else {
                0.0
            },
        }
    }

    /// Delay in seconds before item `index` starts entering.
    pub fn delay_for(&self, index: usize) -> f32 {
        (index as f32 * self.step_secs).min(self.max_delay_secs)
    }

    /// Time elapsed for item `index` given total group `elapsed` seconds.
    pub fn effective_elapsed(&self, elapsed: f32, index: usize) -> f32 {
        (elapsed - self.delay_for(index)).max(0.0)
    }
}

impl Default for Stagger {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Damped sinusoidal horizontal shake for rejection / wrong-password feedback.
#[derive(Clone, Copy, Debug)]
pub struct Shake {
    amplitude: f32,
    oscillations: f32,
    duration: f32,
    elapsed: f32,
}

impl Shake {
    pub const DEFAULT_AMPLITUDE: f32 = 8.0;
    pub const DEFAULT_OSCILLATIONS: f32 = 3.0;
    pub const DEFAULT_DURATION: f32 = 0.36;

    pub fn new(amplitude: f32, oscillations: f32, duration: f32) -> Self {
        let duration = duration.max(0.0);
        Self {
            amplitude: amplitude.max(0.0),
            oscillations: oscillations.max(0.5),
            duration,
            elapsed: duration,
        }
    }

    /// Standard password-rejection shake (8 px, 3 oscillations, 360 ms).
    pub fn password_error() -> Self {
        Self::new(
            Self::DEFAULT_AMPLITUDE,
            Self::DEFAULT_OSCILLATIONS,
            Self::DEFAULT_DURATION,
        )
    }

    /// Start or restart the shake from `t = 0`.
    pub fn trigger(&mut self) {
        self.elapsed = 0.0;
    }

    pub fn is_settled(&self) -> bool {
        self.elapsed >= self.duration || self.duration <= f32::EPSILON
    }

    pub fn offset(&self) -> f32 {
        if self.is_settled() {
            return 0.0;
        }
        let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
        // Smooth exponential decay envelope that reaches exact 0 at t = 1.
        let envelope = (-4.0 * t).exp() * (1.0 - t);
        (t * self.oscillations * TAU).sin() * envelope * self.amplitude
    }

    pub fn step(&mut self, dt: f32, reduce_motion: bool) -> f32 {
        if reduce_motion {
            self.elapsed = self.duration;
            return 0.0;
        }
        if dt.is_finite() && dt > 0.0 {
            self.elapsed = (self.elapsed + dt).min(self.duration);
        }
        self.offset()
    }
}

impl Default for Shake {
    fn default() -> Self {
        Self::password_error()
    }
}
