//! When does the compositor need to draw a frame?
//!
//! DRM uses output-specific deadlines and fd readiness. The headless and
//! nested loops still sample FrameDemand at their virtual refresh rate.
//!
//! The decision itself: a frame is needed when
//!
//! * an animation is still moving (windows, overview, workspace slide, toast),
//! * a client committed a buffer since the last frame,
//! * an input event arrived (the pointer moved, a key was pressed),
//! * the compositor itself has a dirty region (a window moved, a layer
//!   committed, a title changed),
//! * the session is locked or blanked and the state changed,
//! * a software caret is blinking.
//!
//! When none of those hold, the answer is "no frame, and sleep until the next
//! caret blink or animation deadline" — an idle desktop then costs one wake
//! per blink interval instead of one per refresh.

#![allow(dead_code)]

use std::time::{Duration, Instant};

/// How often a blinking caret needs a repaint. Half a second is the usual
/// caret rate; the compositor only pays for it while a caret is visible.
pub const CARET_BLINK_INTERVAL: Duration = Duration::from_millis(530);

/// Everything the decision depends on, sampled once per tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameDemand {
    /// A spring (window, overview, workspace) has not settled.
    pub animating: bool,
    /// A client committed a buffer since the previous frame.
    pub client_committed: bool,
    /// Input arrived since the previous frame.
    pub input: bool,
    /// The compositor's own scene changed (move, resize, layer, title).
    pub scene_dirty: bool,
    /// The lock or blank state changed, or a lock surface committed.
    pub session_changed: bool,
    /// A caret is visible and its blink phase is due.
    pub caret_due: bool,
}

impl FrameDemand {
    /// Whether any reason to draw exists.
    pub fn wants_frame(&self) -> bool {
        self.animating
            || self.client_committed
            || self.input
            || self.scene_dirty
            || self.session_changed
            || self.caret_due
    }

    /// Drop the one-shot reasons. Animations and blink state stay as they are,
    /// because they are derived from live state, not from a flag.
    pub fn clear_oneshots(&mut self) {
        self.client_committed = false;
        self.input = false;
        self.scene_dirty = false;
        self.session_changed = false;
    }
}

/// How long to wait before asking again.
///
/// `None` means "wait for an event"; the event loop then blocks until a
/// client, the seat or a timer wakes it. Any positive duration means there is
/// a deadline (a blink, an animation frame) and the loop should sleep exactly
/// that long — never a fixed refresh interval.
///
/// The cap exists so a long-idle desktop still wakes occasionally: a stuck
/// client or a missed event must not leave the screen frozen forever.
pub fn next_wakeup(demand: &FrameDemand, caret_visible: bool, idle_cap: Duration) -> Duration {
    if demand.wants_frame() {
        // An animation wants the next refresh; the caller passes its own frame
        // interval, and returning zero means "now".
        return Duration::ZERO;
    }
    if caret_visible {
        return CARET_BLINK_INTERVAL;
    }
    idle_cap
}

/// A caret blink phase that flips on a deadline.
///
/// Kept separate from the compositor's event loop so the timing is testable:
/// the blink must not depend on how often the loop happens to wake, or the
/// caret would flicker at whatever rate the system is busy at.
#[derive(Clone, Copy, Debug)]
pub struct CaretBlink {
    /// Whether the caret is currently drawn.
    pub visible: bool,
    /// When the phase last flipped.
    pub last_toggle: Instant,
}

impl CaretBlink {
    pub fn new(now: Instant) -> Self {
        Self {
            visible: true,
            last_toggle: now,
        }
    }

    /// Whether the blink phase is due at `now`, without changing state. The
    /// compositor uses this to decide whether a frame is needed.
    pub fn is_due(&self, now: Instant) -> bool {
        now.duration_since(self.last_toggle) >= CARET_BLINK_INTERVAL
    }

    /// Advance the phase if due; returns whether it flipped.
    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.is_due(now) {
            return false;
        }
        self.visible = !self.visible;
        self.last_toggle = now;
        true
    }

    /// Restart the phase at visible, as typing does. Unused until the
    /// compositor draws a caret of its own.
    #[allow(dead_code)]
    pub fn reset(&mut self, now: Instant) {
        self.visible = true;
        self.last_toggle = now;
    }
}

#[cfg(test)]
mod tests {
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
}

/// Predict the next repaint from the last flip. A fast virtual page flip
/// must not allow a VM to run the compositor above the mode refresh rate.
#[derive(Default)]
pub(crate) struct FrameClock {
    last_start: Option<Instant>,
    last_flip: Option<Instant>,
    cost: Duration,
}

impl FrameClock {
    pub(crate) fn start(&mut self, at: Instant) {
        self.last_start = Some(at);
        self.last_flip = None;
    }
    pub(crate) fn rendered(&mut self, cost: Duration) {
        // React immediately to a spike and decay slowly on cheaper frames.
        self.cost = cost.max(self.cost.mul_f64(0.9));
    }
    pub(crate) fn flipped(&mut self, at: Instant) {
        self.last_flip = Some(at);
    }
    pub(crate) fn deadline(&self, interval: Duration) -> Option<Instant> {
        let start = self.last_start?;
        let lead = (self.cost + Duration::from_micros(700)).min(interval.mul_f64(0.8));
        let predicted = self.last_flip.map(|flip| flip + (interval - lead));
        Some(
            predicted
                .unwrap_or(start + interval)
                .max(start + interval.mul_f64(0.9)),
        )
    }
}

#[test]
fn deadline_allows_render_time_and_limits_immediate_virtual_flips() {
    let mut clock = FrameClock::default();
    let now = Instant::now();
    let interval = Duration::from_millis(10);
    assert!(clock.deadline(interval).is_none());
    clock.start(now);
    clock.rendered(Duration::from_micros(1300));
    clock.flipped(now);
    assert_eq!(
        clock.deadline(interval),
        Some(now + Duration::from_millis(9))
    );
    clock.flipped(now + interval);
    assert_eq!(
        clock.deadline(interval),
        Some(now + Duration::from_millis(18))
    );
}
