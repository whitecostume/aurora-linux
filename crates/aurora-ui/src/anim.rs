//! Declarative keyed animation state table (`Animator`).
//!
//! Eliminates manual `Spring` / `Instant` / `dt` / `request_frame` boilerplate
//! across first-party apps and `aurora-shell`. Call [`Animator::begin_frame`]
//! before building a scene (handled automatically by `AppRunner`) and
//! [`Animator::end_frame`] afterwards, then sample animated values by key:
//!
//! ```ignore
//! let indicator_x = ctx.animate_spring("tabs.indicator", target_x, SpringConfig::SNAPPY);
//! if let Some(p) = ctx.animate_presence("toast.save", self.show_toast, SpringConfig::SNAPPY) {
//!     // smoothly animates both enter (0 -> 1) and exit (1 -> 0) before unmounting
//! }
//! ```

use std::{collections::HashMap, time::Instant};

pub use aurora_motion::{CubicBezier, SpringConfig};
use aurora_motion::{Spring, Timeline};

/// Cap single-frame `dt` so waking from an idle window never causes an abrupt jump.
const MAX_FRAME_DT: f32 = 0.05;
/// Presence exit threshold below which the exiting element unmounts cleanly.
const PRESENCE_EXIT_EPSILON: f32 = 0.005;

#[derive(Debug)]
enum Track {
    Spring {
        spring: Spring,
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
    },
}

impl Track {
    fn is_settled(&self) -> bool {
        match self {
            Self::Spring { spring } | Self::Presence { spring, .. } => spring.is_settled(),
            Self::Ease { timeline, .. } => timeline.is_done(),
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

    /// Returns `true` while any active spring, ease, or presence transition has
    /// not yet settled and needs another VSync frame.
    pub fn animating(&self) -> bool {
        !self.reduced && self.entries.values().any(|e| !e.track.is_settled())
    }

    /// Animate a scalar toward `target` using an analytic damped spring.
    ///
    /// On the first frame a key is seen, the spring snaps immediately to
    /// `target` so navigating to a new view never plays a spurious transition.
    pub fn spring(&mut self, key: impl AsRef<str>, target: f32, config: SpringConfig) -> f32 {
        self.spring_impl(key.as_ref(), target, target, config)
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
            if let Track::Spring { spring } = &mut entry.track {
                spring.set_config(config);
                if reduced {
                    spring.snap_to(target);
                } else if (spring.target() - target).abs() > f32::EPSILON {
                    spring.set_target(target);
                    if dt > 0.0 {
                        spring.step(dt);
                    }
                } else if dt > 0.0 {
                    spring.step(dt);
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
                track: Track::Spring { spring },
                generation: frame_gen,
            },
        );
        pos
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
        let key = key.as_ref();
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
            } = &mut entry.track
            {
                spring.set_config(config);
                let target = if visible { 1.0 } else { 0.0 };
                if *prev_visible != visible {
                    *prev_visible = visible;
                    spring.set_target(target);
                }
                if dt > 0.0 {
                    spring.step(dt);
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
        if dt > 0.0 {
            spring.step(dt);
        }
        let pos = spring.position().clamp(0.0, 1.0);
        self.entries.insert(
            key.to_owned(),
            Entry {
                track: Track::Presence {
                    spring,
                    visible: true,
                },
                generation: frame_gen,
            },
        );
        Some(pos)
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
        // Hidden initially -> never mounted.
        anim.begin_frame_with_dt(0.0, false);
        assert_eq!(anim.presence("toast", false, SpringConfig::SNAPPY), None);
        anim.end_frame();

        // Appear -> enters from 0 toward 1.
        anim.begin_frame_with_dt(0.016, false);
        let enter = anim.presence("toast", true, SpringConfig::SNAPPY);
        anim.end_frame();
        assert!(enter.is_some_and(|p| p > 0.0 && p < 1.0), "enter={enter:?}");
        assert!(anim.animating());

        // Settle at 1.0.
        for _ in 0..80 {
            anim.begin_frame_with_dt(0.016, false);
            let _ = anim.presence("toast", true, SpringConfig::SNAPPY);
            anim.end_frame();
        }
        assert!(!anim.animating());

        // Flip to hidden -> stays mounted while animating down to 0.
        anim.begin_frame_with_dt(0.016, false);
        let exiting = anim.presence("toast", false, SpringConfig::SNAPPY);
        anim.end_frame();
        assert!(
            exiting.is_some_and(|p| p > 0.0 && p < 1.0),
            "exiting={exiting:?}"
        );
        assert!(anim.animating());

        // Converge -> unmounts cleanly.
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

        // Next frame does not sample "ephemeral" -> pruned and idle.
        anim.begin_frame_with_dt(0.016, false);
        anim.end_frame();
        assert!(!anim.animating());
        assert!(anim.entries.is_empty());
    }
}
