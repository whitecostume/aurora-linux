//! Declarative keyed animation state table (`Animator` v2).
//!
//! Eliminates manual `Spring` / `Instant` / `dt` / `request_frame` boilerplate
//! across first-party apps and `aurora-shell`. Call [`Animator::begin_frame`]
//! before building a scene (handled automatically by `AppRunner`) and
//! [`Animator::end_frame`] afterwards, then sample animated values by key:
//!
//! ```ignore
//! let capsule = ctx.animate_rect("tabs.capsule", target_rect, SpringConfig::SNAPPY);
//! let bg = ctx.animate_color("sw.bg", target_bg, SpringConfig::SNAPPY);
//! if let Some(p) = ctx.animate_presence("toast.save", self.show_toast, SpringConfig::BOUNCY) {
//!     // smoothly animates both enter (0 -> 1) and exit (1 -> 0) before unmounting
//! }
//! ```
//!
//! Once every sampled track settles, [`Animator::animating`] immediately
//! returns `false` so `AppRunner` stops requesting VSync callbacks (zero idle
//! wakeups).

use std::{collections::HashMap, time::Instant};

pub use aurora_motion::{
    ColorSpring, CubicBezier, Decay, FADE_FAST_SECS, FADE_SECS, REDUCE_MOTION_FADE_SECS,
    RectSample, RubberBand, Shake, Spring2D, SpringConfig, SpringRect, Stagger,
};
use aurora_motion::{Spring, Timeline};

/// Cap single-frame `dt` so waking from an idle window never causes an abrupt jump.
const MAX_FRAME_DT: f32 = 0.05;
/// Presence exit threshold below which the exiting element unmounts cleanly.
const PRESENCE_EXIT_EPSILON: f32 = 0.005;

/// Input parameters for [`Animator::scroll_physics`].
#[derive(Clone, Copy, Debug)]
pub struct ScrollPhysicsInput {
    /// Desired scroll offset (in logical px) from wheel steps or drag tracking.
    pub target: f32,
    /// Minimum content scroll offset (typically `0.0`).
    pub min: f32,
    /// Maximum content scroll offset (`(content_height - viewport_height).max(0.0)`).
    pub max: f32,
    /// Viewport dimension along the scroll axis (used for rubber-band scaling).
    pub viewport: f32,
    /// True while a finger or scrollbar drag directly owns the scroll position.
    pub dragging: bool,
    /// Optional release/flick velocity (logical px/s) to launch inertial decay.
    pub impulse_velocity: Option<f32>,
}

/// Output sample produced by [`Animator::scroll_physics`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollPhysicsSample {
    /// Visual scroll offset (may extend beyond `[min, max]` with rubber-band resistance).
    pub offset: f32,
    /// Signed overscroll distance outside `[min, max]` (`0.0` when inside bounds).
    pub overscroll: f32,
    /// Current instantaneous scroll velocity in logical px/s.
    pub velocity: f32,
}

#[derive(Debug)]
enum ScrollMode {
    Settled,
    Spring(Spring),
    Decay(Decay),
}

#[derive(Debug)]
struct ScrollTrack {
    offset: f32,
    velocity: f32,
    last_target: f32,
    mode: ScrollMode,
}

impl ScrollTrack {
    fn new(initial: f32) -> Self {
        Self {
            offset: initial,
            velocity: 0.0,
            last_target: initial,
            mode: ScrollMode::Settled,
        }
    }

    fn is_settled(&self) -> bool {
        matches!(self.mode, ScrollMode::Settled)
    }

    fn update(&mut self, input: ScrollPhysicsInput, dt: f32, reduced: bool) -> ScrollPhysicsSample {
        let (lo, hi) = if input.min <= input.max {
            (input.min, input.max)
        } else {
            (input.max, input.min)
        };
        let viewport = input.viewport.max(1.0);
        let clamped_target = input.target.clamp(lo, hi);

        if reduced {
            self.offset = clamped_target;
            self.velocity = 0.0;
            self.last_target = clamped_target;
            self.mode = ScrollMode::Settled;
            return ScrollPhysicsSample {
                offset: self.offset,
                overscroll: 0.0,
                velocity: 0.0,
            };
        }

        if input.dragging {
            let next = RubberBand::clamp(input.target, lo, hi, viewport);
            self.velocity = if dt > 1e-4 {
                (next - self.offset) / dt
            } else {
                0.0
            };
            self.offset = next;
            self.last_target = input.target;
            // Stay settled while dragging (pointer motion drives frames).
            self.mode = ScrollMode::Settled;
        } else if let Some(v) = input.impulse_velocity.filter(|v| v.is_finite()) {
            self.last_target = clamped_target;
            if self.offset < lo || self.offset > hi {
                let mut spring = Spring::new(SpringConfig::SMOOTH, self.offset);
                spring.set_velocity(v);
                spring.set_target(self.offset.clamp(lo, hi));
                self.mode = ScrollMode::Spring(spring);
            } else {
                self.mode = ScrollMode::Decay(Decay::new(self.offset, v));
            }
            self.step_mode(lo, hi, viewport, dt);
        } else {
            if (input.target - self.last_target).abs() > 1e-3 {
                self.last_target = input.target;
                let mut spring = match self.mode {
                    ScrollMode::Spring(existing) => existing,
                    _ => {
                        let mut s = Spring::new(SpringConfig::SMOOTH, self.offset);
                        s.set_velocity(self.velocity);
                        s
                    }
                };
                spring.set_config(SpringConfig::SMOOTH);
                spring.set_target(clamped_target);
                self.mode = ScrollMode::Spring(spring);
            } else if matches!(self.mode, ScrollMode::Settled)
                && (self.offset < lo - 1e-3 || self.offset > hi + 1e-3)
            {
                let mut spring = Spring::new(SpringConfig::SMOOTH, self.offset);
                spring.set_velocity(self.velocity);
                spring.set_target(self.offset.clamp(lo, hi));
                self.mode = ScrollMode::Spring(spring);
            }
            self.step_mode(lo, hi, viewport, dt);
        }

        let overscroll = if self.offset < lo {
            self.offset - lo
        } else if self.offset > hi {
            self.offset - hi
        } else {
            0.0
        };
        ScrollPhysicsSample {
            offset: self.offset,
            overscroll,
            velocity: self.velocity,
        }
    }

    fn step_mode(&mut self, lo: f32, hi: f32, viewport: f32, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        match &mut self.mode {
            ScrollMode::Settled => {}
            ScrollMode::Spring(spring) => {
                self.offset = spring.step(dt);
                self.velocity = spring.velocity();
                if spring.is_settled() {
                    self.offset = spring.target();
                    self.velocity = 0.0;
                    self.mode = ScrollMode::Settled;
                }
            }
            ScrollMode::Decay(decay) => {
                let raw = decay.step(dt);
                let vel = decay.velocity();
                if raw < lo || raw > hi {
                    // Hit boundary with momentum: compress via RubberBand and
                    // hand off to a critically-damped SMOOTH rebound spring.
                    let banded = RubberBand::clamp(raw, lo, hi, viewport);
                    let mut spring = Spring::new(SpringConfig::SMOOTH, banded);
                    spring.set_velocity(vel * 0.35);
                    spring.set_target(raw.clamp(lo, hi));
                    self.offset = banded;
                    self.velocity = spring.velocity();
                    self.mode = ScrollMode::Spring(spring);
                } else {
                    self.offset = raw;
                    self.velocity = vel;
                    if decay.is_settled() {
                        self.velocity = 0.0;
                        self.mode = ScrollMode::Settled;
                    }
                }
            }
        }
    }
}

#[derive(Debug)]
enum Track {
    Spring {
        spring: Spring,
        pending_velocity: f32,
    },
    Vec2 {
        spring: Spring2D,
        pending_velocity: (f32, f32),
    },
    Rect {
        spring: SpringRect,
    },
    Color {
        spring: ColorSpring,
    },
    Ease {
        from: f32,
        to: f32,
        current: f32,
        curve: CubicBezier,
        timeline: Timeline,
    },
    Presence {
        spring: Spring,
        visible: bool,
        delay_remaining: f32,
    },
    Scroll(ScrollTrack),
    Shake(Shake),
}

impl Track {
    fn is_settled(&self) -> bool {
        match self {
            Self::Spring { spring, .. } => spring.is_settled(),
            Self::Vec2 { spring, .. } => spring.is_settled(),
            Self::Rect { spring } => spring.is_settled(),
            Self::Color { spring } => spring.is_settled(),
            Self::Ease { timeline, .. } => timeline.is_done(),
            Self::Presence {
                spring,
                delay_remaining,
                ..
            } => *delay_remaining <= 0.0 && spring.is_settled(),
            Self::Scroll(scroll) => scroll.is_settled(),
            Self::Shake(shake) => shake.is_settled(),
        }
    }
}

#[derive(Debug)]
struct Entry {
    track: Track,
    generation: u64,
}

/// Keyed animation state container shared by `AppRunner` and `aurora-shell`.
#[derive(Debug, Default)]
pub struct Animator {
    entries: HashMap<String, Entry>,
    generation: u64,
    last_frame: Option<Instant>,
    dt: f32,
    reduced: bool,
}

impl Animator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a new frame with wall-clock elapsed time.
    ///
    /// Called automatically by `AppRunner` right before `AuroraApp::build`.
    pub fn begin_frame(&mut self, reduce_motion: bool) {
        let now = Instant::now();
        let dt = self
            .last_frame
            .replace(now)
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32())
            .clamp(0.0, MAX_FRAME_DT);
        self.begin_frame_with_dt(dt, reduce_motion);
    }

    /// Deterministic frame step for unit tests or custom clocks.
    pub fn begin_frame_with_dt(&mut self, dt: f32, reduce_motion: bool) {
        self.generation = self.generation.wrapping_add(1);
        self.dt = dt.max(0.0);
        self.reduced = reduce_motion;
    }

    /// Prune entries that were not sampled during the current frame so removed
    /// pages or widgets do not retain stale animation state.
    pub fn end_frame(&mut self) {
        let current_gen = self.generation;
        self.entries
            .retain(|_, entry| entry.generation == current_gen);
        if !self.animating() {
            // Reset wall-clock anchor when completely idle so the next
            // animation starts with dt = 0 instead of a stale elapsed delta.
            self.last_frame = None;
        }
    }

    /// Returns `true` while any active animation track has not yet settled and
    /// needs another VSync frame. Immediately returns `false` once idle.
    pub fn animating(&self) -> bool {
        !self.reduced && self.entries.values().any(|e| !e.track.is_settled())
    }

    /// Inject initial velocity into a scalar spring track (active or queued for
    /// the next [`Self::spring`] sample of `key`).
    pub fn set_velocity(&mut self, key: impl AsRef<str>, velocity: f32) {
        if !velocity.is_finite() {
            return;
        }
        let key = key.as_ref();
        if let Some(entry) = self.entries.get_mut(key)
            && let Track::Spring {
                spring,
                pending_velocity,
            } = &mut entry.track
        {
            spring.set_velocity(velocity);
            *pending_velocity = 0.0;
            return;
        }
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Spring {
                    spring: Spring::new(SpringConfig::SNAPPY, 0.0),
                    pending_velocity: velocity,
                },
                generation: self.generation,
            },
        );
    }

    /// Animate a scalar toward `target` using an analytic damped spring.
    ///
    /// On the first frame a key is seen, the spring snaps immediately to
    /// `target` so navigating to a new view never plays a spurious transition.
    pub fn spring(&mut self, key: impl AsRef<str>, target: f32, config: SpringConfig) -> f32 {
        self.spring_impl(key.as_ref(), target, target, config)
    }

    /// Like [`Self::spring`], seeding `velocity` on the current frame.
    pub fn spring_with_velocity(
        &mut self,
        key: impl AsRef<str>,
        target: f32,
        velocity: f32,
        config: SpringConfig,
    ) -> f32 {
        let key = key.as_ref();
        if !self.reduced && velocity.is_finite() {
            self.set_velocity(key, velocity);
        }
        self.spring_impl(key, target, target, config)
    }

    /// Like [`Self::spring`], but starts at `initial` on the very first frame
    /// the key appears (useful for deliberate enter transitions).
    pub fn spring_from(
        &mut self,
        key: impl AsRef<str>,
        initial: f32,
        target: f32,
        config: SpringConfig,
    ) -> f32 {
        self.spring_impl(key.as_ref(), initial, target, config)
    }

    fn spring_impl(&mut self, key: &str, initial: f32, target: f32, config: SpringConfig) -> f32 {
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Spring {
                spring,
                pending_velocity,
            } = &mut entry.track
            {
                let seeded = std::mem::take(pending_velocity);
                spring.set_config(config);
                if reduced {
                    spring.snap_to(target);
                } else {
                    if seeded.abs() > 1e-5 {
                        spring.set_velocity(seeded);
                    }
                    if (spring.target() - target).abs() > f32::EPSILON {
                        spring.set_target(target);
                    }
                    if dt > 0.0 {
                        spring.step(dt);
                    }
                }
                return spring.position();
            }
        }
        let mut spring = Spring::new(config, if reduced { target } else { initial });
        if !reduced && (initial - target).abs() > f32::EPSILON {
            spring.set_target(target);
        }
        let pos = spring.position();
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Spring {
                    spring,
                    pending_velocity: 0.0,
                },
                generation: frame_gen,
            },
        );
        pos
    }

    /// Inject initial velocity into a [`Self::vec2`] track.
    pub fn set_vec2_velocity(&mut self, key: impl AsRef<str>, vx: f32, vy: f32) {
        if !vx.is_finite() || !vy.is_finite() {
            return;
        }
        let key = key.as_ref();
        if let Some(entry) = self.entries.get_mut(key)
            && let Track::Vec2 {
                spring,
                pending_velocity,
            } = &mut entry.track
        {
            spring.set_velocity(vx, vy);
            *pending_velocity = (0.0, 0.0);
            return;
        }
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Vec2 {
                    spring: Spring2D::new(SpringConfig::SNAPPY, 0.0, 0.0),
                    pending_velocity: (vx, vy),
                },
                generation: self.generation,
            },
        );
    }

    /// Animate a 2D vector `(x, y)` (position or scale) using [`Spring2D`].
    pub fn vec2(
        &mut self,
        key: impl AsRef<str>,
        target: (f32, f32),
        config: SpringConfig,
    ) -> (f32, f32) {
        self.vec2_impl(key.as_ref(), target, target, config)
    }

    /// Like [`Self::vec2`], starting at `initial` on the first frame.
    pub fn vec2_from(
        &mut self,
        key: impl AsRef<str>,
        initial: (f32, f32),
        target: (f32, f32),
        config: SpringConfig,
    ) -> (f32, f32) {
        self.vec2_impl(key.as_ref(), initial, target, config)
    }

    fn vec2_impl(
        &mut self,
        key: &str,
        initial: (f32, f32),
        target: (f32, f32),
        config: SpringConfig,
    ) -> (f32, f32) {
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Vec2 {
                spring,
                pending_velocity,
            } = &mut entry.track
            {
                let (vx, vy) = std::mem::take(pending_velocity);
                spring.set_config(config);
                if reduced {
                    spring.snap_to(target.0, target.1);
                } else {
                    if vx.abs() > 1e-5 || vy.abs() > 1e-5 {
                        spring.set_velocity(vx, vy);
                    }
                    let cur = spring.target();
                    if (cur.0 - target.0).abs() > f32::EPSILON
                        || (cur.1 - target.1).abs() > f32::EPSILON
                    {
                        spring.set_target(target.0, target.1);
                    }
                    if dt > 0.0 {
                        spring.step(dt);
                    }
                }
                return spring.position();
            }
        }
        let start = if reduced { target } else { initial };
        let mut spring = Spring2D::new(config, start.0, start.1);
        if !reduced
            && ((start.0 - target.0).abs() > f32::EPSILON
                || (start.1 - target.1).abs() > f32::EPSILON)
        {
            spring.set_target(target.0, target.1);
        }
        let pos = spring.position();
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Vec2 {
                    spring,
                    pending_velocity: (0.0, 0.0),
                },
                generation: frame_gen,
            },
        );
        pos
    }

    /// Animate a rounded rectangle (`x, y, width, height, radius`) for matched
    /// geometry transitions such as sliding tab/sidebar capsules and popovers.
    pub fn rect(
        &mut self,
        key: impl AsRef<str>,
        target: RectSample,
        config: SpringConfig,
    ) -> RectSample {
        self.rect_impl(key.as_ref(), target, target, config)
    }

    /// Like [`Self::rect`], starting from `initial` on the first frame.
    pub fn rect_from(
        &mut self,
        key: impl AsRef<str>,
        initial: RectSample,
        target: RectSample,
        config: SpringConfig,
    ) -> RectSample {
        self.rect_impl(key.as_ref(), initial, target, config)
    }

    fn rect_impl(
        &mut self,
        key: &str,
        initial: RectSample,
        target: RectSample,
        config: SpringConfig,
    ) -> RectSample {
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Rect { spring } = &mut entry.track {
                spring.set_config(config);
                if reduced {
                    spring.snap_to(target);
                } else {
                    if spring.target() != target {
                        spring.set_target(target);
                    }
                    if dt > 0.0 {
                        spring.step(dt);
                    }
                }
                return spring.value();
            }
        }
        let start = if reduced { target } else { initial };
        let mut spring = SpringRect::new(config, start);
        if !reduced && start != target {
            spring.set_target(target);
        }
        let val = spring.value();
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Rect { spring },
                generation: frame_gen,
            },
        );
        val
    }

    /// Animate an sRGB `[r, g, b, a]` colour in perceptually uniform Oklab
    /// space with enforced critical damping (zero overshoot, zero dark greying).
    pub fn color(
        &mut self,
        key: impl AsRef<str>,
        target: [u8; 4],
        config: SpringConfig,
    ) -> [u8; 4] {
        self.color_impl(key.as_ref(), target, target, config)
    }

    /// Like [`Self::color`], starting from `initial` on the first frame.
    pub fn color_from(
        &mut self,
        key: impl AsRef<str>,
        initial: [u8; 4],
        target: [u8; 4],
        config: SpringConfig,
    ) -> [u8; 4] {
        self.color_impl(key.as_ref(), initial, target, config)
    }

    fn color_impl(
        &mut self,
        key: &str,
        initial: [u8; 4],
        target: [u8; 4],
        config: SpringConfig,
    ) -> [u8; 4] {
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Color { spring } = &mut entry.track {
                spring.set_config(config);
                if reduced {
                    spring.snap_to(target);
                } else {
                    if spring.target() != target {
                        spring.set_target(target);
                    }
                    if dt > 0.0 {
                        spring.step(dt);
                    }
                }
                return spring.color();
            }
        }
        let start = if reduced { target } else { initial };
        let mut spring = ColorSpring::new(config, start);
        if !reduced && start != target {
            spring.set_target(target);
        }
        let val = spring.color();
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Color { spring },
                generation: frame_gen,
            },
        );
        val
    }

    /// Smooth inertial scrolling + rubber-band overscroll (`c = 0.55`) +
    /// critically-damped boundary rebound.
    pub fn scroll_physics(
        &mut self,
        key: impl AsRef<str>,
        input: ScrollPhysicsInput,
    ) -> ScrollPhysicsSample {
        let key = key.as_ref();
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Scroll(scroll) = &mut entry.track {
                return scroll.update(input, dt, reduced);
            }
        }
        let clamped = input
            .target
            .clamp(input.min.min(input.max), input.min.max(input.max));
        let mut scroll = ScrollTrack::new(clamped);
        let sample = scroll.update(input, dt, reduced);
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Scroll(scroll),
                generation: frame_gen,
            },
        );
        sample
    }

    /// Animate a scalar toward `target` over `duration_secs` using `curve`.
    ///
    /// First appearance snaps to `target`; mid-flight retargeting smoothly
    /// starts a fresh curve from the current interpolated value.
    pub fn ease(
        &mut self,
        key: impl AsRef<str>,
        target: f32,
        duration_secs: f32,
        curve: CubicBezier,
    ) -> f32 {
        self.ease_impl(key.as_ref(), target, target, duration_secs, curve)
    }

    /// Like [`Self::ease`], starting from `initial` on the first frame.
    pub fn ease_from(
        &mut self,
        key: impl AsRef<str>,
        initial: f32,
        target: f32,
        duration_secs: f32,
        curve: CubicBezier,
    ) -> f32 {
        self.ease_impl(key.as_ref(), initial, target, duration_secs, curve)
    }

    fn ease_impl(
        &mut self,
        key: &str,
        initial: f32,
        target: f32,
        duration_secs: f32,
        curve: CubicBezier,
    ) -> f32 {
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced || duration_secs <= 0.0;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Ease {
                from,
                to,
                current,
                curve: c,
                timeline,
            } = &mut entry.track
            {
                *c = curve;
                if reduced {
                    *from = target;
                    *to = target;
                    *current = target;
                    *timeline = Timeline::new(0.0);
                    return target;
                }
                if (*to - target).abs() > f32::EPSILON {
                    *from = *current;
                    *to = target;
                    *timeline = Timeline::new(duration_secs);
                }
                let p = if dt > 0.0 {
                    timeline.advance(dt)
                } else {
                    timeline.progress()
                };
                *current = *from + (*to - *from) * c.ease(p);
                if timeline.is_done() {
                    *current = *to;
                }
                return *current;
            }
        }
        let start = if reduced { target } else { initial };
        let mut timeline = Timeline::new(if reduced || (start - target).abs() <= f32::EPSILON {
            0.0
        } else {
            duration_secs
        });
        if reduced || (start - target).abs() <= f32::EPSILON {
            timeline.advance(1.0);
        }
        let value = start;
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Ease {
                    from: start,
                    to: target,
                    current: value,
                    curve,
                    timeline,
                },
                generation: frame_gen,
            },
        );
        value
    }

    /// Enter/exit mount transition in a single call.
    ///
    /// - When `visible` becomes `true`, springs from `0.0 -> 1.0` and returns `Some(progress)`.
    /// - When `visible` flips to `false`, keeps returning `Some(progress)` while springing
    ///   `current -> 0.0`, then unmounts (removes the entry and returns `None`) once settled.
    /// - Under `reduce_motion`, returns `Some(1.0)` when visible and `None` immediately when hidden.
    pub fn presence(
        &mut self,
        key: impl AsRef<str>,
        visible: bool,
        config: SpringConfig,
    ) -> Option<f32> {
        self.presence_impl(key.as_ref(), visible, 0.0, config)
    }

    /// Enter/exit mount transition with hierarchical [`Stagger`] delay on enter
    /// (exits immediately without stagger lag).
    pub fn stagger_presence(
        &mut self,
        key: impl AsRef<str>,
        index: usize,
        visible: bool,
        stagger: Stagger,
        config: SpringConfig,
    ) -> Option<f32> {
        self.presence_impl(key.as_ref(), visible, stagger.delay_for(index), config)
    }

    fn presence_impl(
        &mut self,
        key: &str,
        visible: bool,
        enter_delay: f32,
        config: SpringConfig,
    ) -> Option<f32> {
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced;

        if reduced {
            if !visible {
                self.entries.remove(key);
                return None;
            }
            let spring = Spring::new(config, 1.0);
            self.entries.insert(
                key.to_owned(),
                Entry {
                    track: Track::Presence {
                        spring,
                        visible: true,
                        delay_remaining: 0.0,
                    },
                    generation: frame_gen,
                },
            );
            return Some(1.0);
        }

        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Presence {
                spring,
                visible: prev_visible,
                delay_remaining,
            } = &mut entry.track
            {
                spring.set_config(config);
                let target = if visible { 1.0 } else { 0.0 };
                if *prev_visible != visible {
                    *prev_visible = visible;
                    if !visible {
                        *delay_remaining = 0.0;
                    }
                    spring.set_target(target);
                }
                if dt > 0.0 {
                    if *delay_remaining > 0.0 {
                        let consumed = dt.min(*delay_remaining);
                        *delay_remaining -= consumed;
                        let rem = dt - consumed;
                        if rem > 0.0 {
                            spring.step(rem);
                        }
                    } else {
                        spring.step(dt);
                    }
                }
                let pos = spring.position().clamp(0.0, 1.0);
                if !visible && (spring.is_settled() || pos <= PRESENCE_EXIT_EPSILON) {
                    self.entries.remove(key);
                    return None;
                }
                return Some(pos);
            }
        }

        if !visible {
            return None;
        }
        let mut spring = Spring::new(config, 0.0);
        spring.set_target(1.0);
        let mut delay_remaining = enter_delay.max(0.0);
        if dt > 0.0 {
            let consumed = dt.min(delay_remaining);
            delay_remaining -= consumed;
            let rem = dt - consumed;
            if rem > 0.0 {
                spring.step(rem);
            }
        }
        let pos = spring.position().clamp(0.0, 1.0);
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Presence {
                    spring,
                    visible: true,
                    delay_remaining,
                },
                generation: frame_gen,
            },
        );
        Some(pos)
    }

    /// Trigger a rejection / wrong-password damped horizontal shake on `key`.
    pub fn trigger_shake(&mut self, key: impl AsRef<str>) {
        let key = key.as_ref();
        let mut shake = Shake::password_error();
        if !self.reduced {
            shake.trigger();
        }
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Shake(shake),
                generation: self.generation,
            },
        );
    }

    /// Sample the current horizontal shake offset in logical px (`0.0` when idle).
    pub fn shake(&mut self, key: impl AsRef<str>) -> f32 {
        let key = key.as_ref();
        let frame_gen = self.generation;
        let dt = self.dt;
        let reduced = self.reduced;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.generation = frame_gen;
            if let Track::Shake(shake) = &mut entry.track {
                return shake.step(dt, reduced);
            }
        }
        0.0
    }

    /// Explicitly remove an animation track by key.
    pub fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }

    /// Clear all active animation tracks.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.last_frame = None;
    }
}

#[cfg(test)]
mod tests {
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
}
