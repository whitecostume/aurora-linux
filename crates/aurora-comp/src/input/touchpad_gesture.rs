//! Fluid 3- and 4-finger touchpad gestures with 1:1 tracking, rubber-band
//! boundaries, and `Decay::project()` velocity handoff (UF37 / Motion Spec v2).
//!
//! Gesture routing when `settings.pointer.touchpad_gestures` is enabled:
//! - **3-finger horizontal swipe**: 1:1 workspace drag with `RubberBand(c=0.55)`
//!   at first/last workspace boundaries, `Decay::project()` release prediction,
//!   and velocity handoff into `SpringConfig::FLUID`.
//! - **3-finger right-edge inward/outward swipe**: open/close right Smart Centre
//!   drawer via `ShellEvent::ToggleControlCentre`.
//! - **3-finger vertical swipe**:
//!   - Up from desktop / down from overview: 1:1 live `overview_progress` scaling
//!     with mid-flight reversal and `Decay::project()` + `FLUID` velocity handoff.
//!   - Down from desktop: trigger App Exposé (`ShellEvent::ToggleAppExpose`) for
//!     multi-window focused apps, or toggle show-desktop for single-window workspaces.
//! - **4-finger pinch**: real-time scale tracking with `Decay::project()` to
//!   open (pinch-in) or close (spread-out) the Launcher via `ShellEvent::ToggleLauncherOn`.
//! - Fewer fingers (2-finger pinch/hold/swipe) continue forwarding to the focused
//!   client over `pointer-gestures-v1`.

use aurora_motion::{Decay, RubberBand, SpringConfig};

use super::*;

/// Vertical touchpad travel (logical px) corresponding to full 0 -> 1 overview scaling.
pub(super) const OVERVIEW_SWIPE_SPAN: f32 = 160.0;
/// Logical width along the right output edge that routes horizontal 3-finger
/// swipes to the Smart Centre drawer.
pub(super) const RIGHT_EDGE_SWIPE_ZONE: f64 = 48.0;
/// Upward/downward velocity (logical px/s) that commits an overview flick.
const OVERVIEW_FLICK_VELOCITY: f32 = 420.0;
/// Pinch scale threshold (inward <= 0.84, outward >= 1.18) after `Decay::project()`.
const PINCH_OPEN_SCALE: f32 = 0.84;
const PINCH_CLOSE_SCALE: f32 = 1.18;

/// A libinput touchpad swipe owned by the compositor (3+ fingers).
pub(crate) struct TouchpadSwipe {
    pub(super) output: usize,
    pub(super) fingers: u32,
    /// Signed displacement from the start of the gesture (in natural gesture coordinates).
    pub(super) dx: f64,
    pub(super) dy: f64,
    pub(super) mode: TouchpadSwipeMode,
    /// True when the pointer started inside the right-edge drawer zone.
    pub(super) started_right_edge: bool,
    /// Live 1:1 overview tracking state once a vertical overview drag begins.
    pub(super) overview: Option<OverviewSwipe>,
    /// Previous vertical displacement and timestamp for instantaneous velocity.
    pub(super) last_dy: f32,
    pub(super) last_time: u32,
    pub(super) velocity_y: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct OverviewSwipe {
    pub(super) started_open: bool,
    pub(super) progress: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TouchpadSwipeMode {
    /// Not enough travel to tell horizontal from vertical.
    Undecided,
    Workspace,
    Overview,
    DrawerEdge,
    DesktopDown,
}

/// Active 4-finger pinch gesture tracked by the compositor for the Launcher.
pub(crate) struct TouchpadPinch {
    pub(super) output: usize,
    pub(super) fingers: u32,
    pub(super) scale: f32,
    pub(super) last_scale: f32,
    pub(super) last_time: u32,
    pub(super) scale_velocity: f32,
}

/// Whether the pointer started inside the right-edge zone of `output`.
pub(super) fn is_right_edge(pointer_x: f64, output_left: f64, output_width: f64) -> bool {
    output_width > 0.0 && pointer_x >= output_left + output_width - RIGHT_EDGE_SWIPE_ZONE
}

/// Predict whether a released workspace swipe commits using `Decay::project()`
/// while preserving existing low-speed drag thresholds and reversal cancellation.
pub(super) fn workspace_commits_with_decay(
    allow: bool,
    progress: f32,
    directed_velocity: f32,
    width: f32,
) -> bool {
    if !allow {
        return false;
    }
    let width = width.max(1.0);
    let current_px = progress.clamp(0.0, 1.0) * width;
    let projected_px = Decay::new(current_px, directed_velocity).project();
    let projected_progress = projected_px / width;
    if directed_velocity <= -WORKSPACE_SWIPE_COMMIT_VELOCITY {
        return false;
    }
    if directed_velocity >= WORKSPACE_SWIPE_COMMIT_VELOCITY {
        return true;
    }
    projected_progress >= 0.5
        || (directed_velocity > -WORKSPACE_SWIPE_COMMIT_VELOCITY
            && progress >= WORKSPACE_SWIPE_COMMIT_PROGRESS
            && projected_progress >= WORKSPACE_SWIPE_COMMIT_PROGRESS * 0.75)
}

/// Map vertical swipe displacement `dy` (negative = fingers up) into 1:1
/// overview progress `[0.0, 1.0]` with rubber-band compression past endpoints.
pub(super) fn overview_progress_for_swipe(started_open: bool, dy: f32, span: f32) -> f32 {
    let span = span.max(1.0);
    let raw = if started_open {
        1.0 - (dy / span)
    } else {
        -dy / span
    };
    if raw < 0.0 {
        -RubberBand::apply(-raw, 0.25)
    } else if raw > 1.0 {
        1.0 + RubberBand::apply(raw - 1.0, 0.25)
    } else {
        raw
    }
    .clamp(0.0, 1.0)
}

/// Predict whether a released 1:1 overview swipe settles open (`true`) or closed (`false`).
pub(super) fn overview_commits_with_decay(
    started_open: bool,
    progress: f32,
    velocity_y: f32,
    span: f32,
) -> bool {
    let span = span.max(1.0);
    // Upward motion is negative `velocity_y` -> positive progress velocity.
    let progress_px = progress.clamp(0.0, 1.0) * span;
    let upward_vel = -velocity_y;
    let projected = Decay::new(progress_px, upward_vel).project() / span;
    if upward_vel >= OVERVIEW_FLICK_VELOCITY {
        return true;
    }
    if upward_vel <= -OVERVIEW_FLICK_VELOCITY {
        return false;
    }
    if started_open {
        projected > 0.55
    } else {
        projected >= 0.40
    }
}

/// Predict whether a 4-finger pinch triggers the Launcher (inward pinch opens,
/// outward spread closes).
pub(super) fn pinch_triggers_launcher(scale: f32, scale_velocity: f32) -> Option<bool> {
    let projected = Decay::new(scale, scale_velocity).project();
    if scale <= PINCH_OPEN_SCALE || projected <= PINCH_OPEN_SCALE {
        Some(true)
    } else if scale >= PINCH_CLOSE_SCALE || projected >= PINCH_CLOSE_SCALE {
        Some(false)
    } else {
        None
    }
}

impl App {
    /// Cancel any in-flight touchpad swipe/pinch state (e.g. on lock or detach).
    pub(crate) fn cancel_touchpad_gestures(&mut self) {
        self.touchpad_swipe = None;
        self.touchpad_pinch = None;
    }

    /// Touchpad pinch: 4+ fingers are owned by the compositor to open/close the
    /// Launcher; 2–3 fingers forward to the focused surface over `pointer-gestures-v1`.
    pub(crate) fn on_touchpad_pinch_begin(&mut self, fingers: u32, time: u32) {
        self.note_waking_input();
        if self.locked {
            return;
        }
        if fingers >= 4 && self.settings.pointer.touchpad_gestures {
            if self.workspace_gesture.is_some()
                || self.touchpad_swipe.is_some()
                || self.touchpad_pinch.is_some()
            {
                return;
            }
            self.interrupt_pointer_grab();
            self.touchpad_pinch = Some(TouchpadPinch {
                output: self.workspace_input_output(),
                fingers,
                scale: 1.0,
                last_scale: 1.0,
                last_time: time,
                scale_velocity: 0.0,
            });
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_begin(
            self,
            &GesturePinchBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    pub(crate) fn on_touchpad_pinch_update(
        &mut self,
        delta: Point<f64, Logical>,
        scale: f64,
        rotation: f64,
        time: u32,
    ) {
        if self.locked {
            return;
        }
        if let Some(pinch) = self.touchpad_pinch.as_mut() {
            let scale = scale as f32;
            let dt = time.saturating_sub(pinch.last_time).max(1) as f32 / 1000.0;
            pinch.scale_velocity = (scale - pinch.last_scale) / dt;
            pinch.last_scale = scale;
            pinch.scale = scale;
            pinch.last_time = time;
            return;
        }
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_update(
            self,
            &GesturePinchUpdateEvent {
                time,
                delta,
                scale,
                rotation,
            },
        );
    }

    pub(crate) fn on_touchpad_pinch_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        if let Some(pinch) = self.touchpad_pinch.take() {
            if !cancelled {
                let vel = if time.saturating_sub(pinch.last_time) <= GESTURE_STALE_MS {
                    pinch.scale_velocity
                } else {
                    0.0
                };
                if let Some(opening) = pinch_triggers_launcher(pinch.scale, vel) {
                    info!(
                        fingers = pinch.fingers,
                        scale = pinch.scale,
                        velocity = vel,
                        opening,
                        output = pinch.output,
                        "touchpad pinch launcher gesture"
                    );
                    self.send_shell_event(ShellEvent::ToggleLauncherOn {
                        output: pinch.output as u32,
                    });
                }
            }
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_end(
            self,
            &GesturePinchEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    /// Touchpad hold: forward to the focused client via `pointer-gestures-v1`.
    pub(crate) fn on_touchpad_hold_begin(&mut self, fingers: u32, time: u32) {
        self.note_waking_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_hold_begin(
            self,
            &GestureHoldBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    pub(crate) fn on_touchpad_hold_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_hold_end(
            self,
            &GestureHoldEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    /// Touchpad swipe: 3+ fingers belong to the compositor when
    /// `settings.pointer.touchpad_gestures` is enabled.
    pub(crate) fn on_touchpad_swipe_begin(&mut self, fingers: u32, time: u32) {
        self.note_waking_input();
        if self.locked {
            return;
        }
        if fingers >= 3 && self.settings.pointer.touchpad_gestures {
            if self.workspace_gesture.is_some()
                || self.touchpad_swipe.is_some()
                || self.touchpad_pinch.is_some()
            {
                return;
            }
            self.interrupt_pointer_grab();
            let output = self.workspace_input_output();
            let out_geo = &self.layout.outputs[output];
            let started_right_edge = is_right_edge(
                self.pointer_location.x,
                f64::from(out_geo.position.x),
                f64::from(out_geo.logical_size.w),
            );
            self.touchpad_swipe = Some(TouchpadSwipe {
                output,
                fingers,
                dx: 0.0,
                dy: 0.0,
                mode: TouchpadSwipeMode::Undecided,
                started_right_edge,
                overview: None,
                last_dy: 0.0,
                last_time: time,
                velocity_y: 0.0,
            });
            return;
        }
        if self.touchpad_swipe.is_some() {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_swipe_begin(
            self,
            &GestureSwipeBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    pub(crate) fn on_touchpad_swipe_update(&mut self, dx: f64, dy: f64, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let natural = self.settings.pointer.natural_gestures;
        let is_overview_open = self.overview;
        let Some(swipe) = self.touchpad_swipe.as_mut() else {
            let pointer = self.pointer.clone();
            pointer.gesture_swipe_update(
                self,
                &GestureSwipeUpdateEvent {
                    time,
                    delta: Point::from((dx, dy)),
                },
            );
            return;
        };
        let signed_dx = if natural { dx } else { -dx };
        let signed_dy = if natural { dy } else { -dy };
        swipe.dx += signed_dx;
        swipe.dy += signed_dy;
        let dt = time.saturating_sub(swipe.last_time).max(1) as f32 / 1000.0;
        let cur_dy = swipe.dy as f32;
        swipe.velocity_y = (cur_dy - swipe.last_dy) / dt;
        swipe.last_dy = cur_dy;
        swipe.last_time = time;

        if swipe.mode == TouchpadSwipeMode::Undecided
            && swipe.dx.abs().max(swipe.dy.abs()) >= TOUCHPAD_SWIPE_THRESHOLD
        {
            swipe.mode = if swipe.dx.abs() >= swipe.dy.abs() {
                if swipe.started_right_edge && !is_overview_open {
                    TouchpadSwipeMode::DrawerEdge
                } else {
                    TouchpadSwipeMode::Workspace
                }
            } else if swipe.dy > 0.0 && !is_overview_open {
                TouchpadSwipeMode::DesktopDown
            } else {
                TouchpadSwipeMode::Overview
            };
        }

        let (mode, mut horizontal, vertical, output) =
            (swipe.mode, swipe.dx, swipe.dy, swipe.output);
        match mode {
            TouchpadSwipeMode::Workspace => {
                let started = self.workspace_gesture.is_none();
                if started {
                    let (from, to, direction, progress, seed, caught) =
                        self.workspace_gesture_seed(output);
                    horizontal += seed as f64;
                    if let Some(swipe) = self.touchpad_swipe.as_mut() {
                        swipe.dx = horizontal;
                    }
                    self.workspace_gesture = Some(WorkspaceGesture {
                        output,
                        from,
                        to,
                        direction,
                        progress,
                        start_x: 0.0,
                        last_delta: horizontal as f32,
                        last_time: time,
                        velocity: 0.0,
                        caught,
                    });
                }
                self.workspace_gesture_motion(horizontal as f32, time);
                if started && let Some(gesture) = self.workspace_gesture.as_ref() {
                    info!(
                        from = gesture.from,
                        to = gesture.to,
                        direction = gesture.direction,
                        progress = gesture.progress,
                        caught = gesture.caught.is_some(),
                        fingers = self
                            .touchpad_swipe
                            .as_ref()
                            .map(|swipe| swipe.fingers)
                            .unwrap_or_default(),
                        "touchpad workspace swipe begins"
                    );
                }
            }
            TouchpadSwipeMode::Overview => {
                // 1:1 live overview progress tracking (Motion Spec v2 §4.1 / UF37).
                let started_open =
                    if let Some(ov) = self.touchpad_swipe.as_ref().and_then(|s| s.overview) {
                        ov.started_open
                    } else {
                        let open = self.overview;
                        if !open {
                            // Enter overview layout immediately so thumbnails & text
                            // render during the 1:1 drag.
                            self.overview = true;
                            self.overview_output = output;
                            self.overview_drag = None;
                            let cards = self.overview_cards();
                            let active_id = self.active_id();
                            self.overview_selected = cards
                                .iter()
                                .position(|card| Some(card.id) == active_id)
                                .unwrap_or(0);
                            self.workspaces.overview_focused_col =
                                self.active_workspace(output) as usize;
                            self.workspaces.overview_renaming = None;
                            self.workspaces.overview_feedback = None;
                            self.rasterize_overview_text();
                        }
                        if let Some(swipe) = self.touchpad_swipe.as_mut() {
                            swipe.overview = Some(OverviewSwipe {
                                started_open: open,
                                progress: if open { 1.0 } else { 0.0 },
                            });
                        }
                        open
                    };
                let progress =
                    overview_progress_for_swipe(started_open, vertical as f32, OVERVIEW_SWIPE_SPAN);
                if let Some(ov) = self
                    .touchpad_swipe
                    .as_mut()
                    .and_then(|s| s.overview.as_mut())
                {
                    ov.progress = progress;
                }
                if !self.settings.reduce_motion {
                    self.overview_progress.snap_to(progress);
                }
            }
            TouchpadSwipeMode::Undecided
            | TouchpadSwipeMode::DrawerEdge
            | TouchpadSwipeMode::DesktopDown => {}
        }
    }

    pub(crate) fn on_touchpad_swipe_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        if let Some(swipe) = self.touchpad_swipe.take() {
            match swipe.mode {
                TouchpadSwipeMode::Workspace => {
                    self.finish_workspace_gesture(!cancelled, (!cancelled).then_some(time))
                }
                TouchpadSwipeMode::Overview => {
                    self.finish_overview_gesture(swipe, cancelled, time);
                }
                TouchpadSwipeMode::DrawerEdge
                    if !cancelled && swipe.dx.abs() >= TOUCHPAD_SWIPE_COMMIT =>
                {
                    info!(
                        dx = swipe.dx,
                        output = swipe.output,
                        "touchpad edge drawer gesture"
                    );
                    self.send_shell_event(ShellEvent::ToggleControlCentre);
                }
                TouchpadSwipeMode::DesktopDown
                    if !cancelled && swipe.dy >= TOUCHPAD_SWIPE_COMMIT =>
                {
                    self.trigger_swipe_down_desktop_or_expose(swipe.output);
                }
                _ => {}
            }
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_swipe_end(
            self,
            &GestureSwipeEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    fn finish_overview_gesture(&mut self, swipe: TouchpadSwipe, cancelled: bool, time: u32) {
        let Some(ov) = swipe.overview else {
            // Short swipe that committed mode without a second update.
            if !cancelled {
                let open = swipe.dy <= -TOUCHPAD_SWIPE_COMMIT && !self.overview;
                let close = swipe.dy >= TOUCHPAD_SWIPE_COMMIT && self.overview;
                if open || close {
                    self.toggle_overview_on(if close {
                        self.overview_output
                    } else {
                        swipe.output
                    });
                }
            }
            return;
        };
        let vel_y = if !cancelled && time.saturating_sub(swipe.last_time) <= GESTURE_STALE_MS {
            swipe.velocity_y
        } else {
            0.0
        };
        let stay_open = if cancelled {
            ov.started_open
        } else {
            overview_commits_with_decay(ov.started_open, ov.progress, vel_y, OVERVIEW_SWIPE_SPAN)
        };
        self.overview = stay_open;
        let target = if stay_open { 1.0 } else { 0.0 };
        if self.settings.reduce_motion {
            self.overview_progress.snap_to(target);
        } else {
            self.overview_progress.set_config(SpringConfig::FLUID);
            self.overview_progress
                .set_velocity(-vel_y / OVERVIEW_SWIPE_SPAN);
            self.overview_progress.set_target(target);
        }
        if stay_open {
            if !ov.started_open {
                let count = self.overview_cards().len();
                info!(windows = count, "opening overview");
            }
        } else {
            self.overview_drag = None;
            self.overview_text = None;
            self.workspaces.overview_renaming = None;
            if ov.started_open {
                info!("closing overview");
            } else {
                info!(progress = ov.progress, "cancelled overview swipe");
            }
        }
    }

    fn trigger_swipe_down_desktop_or_expose(&mut self, output: usize) {
        let workspace = self.active_workspace(output);
        let active_app = self.active_id().and_then(|id| {
            self.windows
                .iter()
                .find(|w| w.id == id && w.output == output && w.workspace == workspace)
                .map(|w| w.app_id.clone())
        });
        if let Some(app_id) = active_app {
            let count = self
                .windows
                .iter()
                .filter(|w| !w.minimized() && w.output == output && w.app_id == app_id)
                .count();
            if count >= 2 {
                info!(
                    app_id,
                    windows = count,
                    output,
                    "touchpad swipe down app expose"
                );
                self.send_shell_event(ShellEvent::ToggleAppExpose {
                    output: output as u32,
                    app_id,
                });
                return;
            }
        }
        // Single-window or empty desktop: toggle show-desktop (minimize active
        // workspace XDG windows, or restore if all were already minimized).
        let unminimized: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| {
                matches!(w, ManagedWindow::Xdg(_))
                    && w.output == output
                    && w.workspace == workspace
                    && !w.minimized()
            })
            .map(|(idx, _)| idx)
            .collect();
        if !unminimized.is_empty() {
            info!(
                count = unminimized.len(),
                output, "touchpad swipe down show desktop"
            );
            for idx in unminimized {
                self.begin_minimize(idx);
            }
        } else {
            let minimized: Vec<usize> = self
                .windows
                .iter()
                .enumerate()
                .filter(|(_, w)| {
                    matches!(w, ManagedWindow::Xdg(_))
                        && w.output == output
                        && w.workspace == workspace
                        && w.minimized()
                })
                .map(|(idx, _)| idx)
                .collect();
            if !minimized.is_empty() {
                info!(
                    count = minimized.len(),
                    output, "touchpad swipe down restore desktop"
                );
                for idx in minimized {
                    self.restore_window(idx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_decay_projection_commits_fast_flick_and_cancels_reversal() {
        let width = 1440.0;
        // Short travel (18%) + brisk forward flick (1200 px/s) projects past 50%.
        assert!(workspace_commits_with_decay(true, 0.18, 1200.0, width));
        // Slow drag past 28% with near-zero velocity commits.
        assert!(workspace_commits_with_decay(true, 0.35, 0.0, width));
        // Last-moment reversal cancels even from 35% progress.
        assert!(!workspace_commits_with_decay(true, 0.35, -600.0, width));
        // Cancelled gesture never commits.
        assert!(!workspace_commits_with_decay(false, 0.9, 1500.0, width));
    }

    #[test]
    fn overview_swipe_tracks_one_to_one_and_reverses_cleanly() {
        let span = OVERVIEW_SWIPE_SPAN;
        assert_eq!(overview_progress_for_swipe(false, 0.0, span), 0.0);
        let half = overview_progress_for_swipe(false, -span * 0.5, span);
        assert!((half - 0.5).abs() < 0.01, "half={half}");
        // Reversing halfway back toward 0 yields smooth 0.25 without snap.
        let back = overview_progress_for_swipe(false, -span * 0.25, span);
        assert!((back - 0.25).abs() < 0.01, "back={back}");
        // Fast upward flick commits from 20% progress.
        assert!(overview_commits_with_decay(false, 0.20, -600.0, span));
        // Pulling back down cancels cleanly.
        assert!(!overview_commits_with_decay(false, 0.45, 500.0, span));
        // From open, downward flick closes.
        assert!(!overview_commits_with_decay(true, 0.80, 600.0, span));
    }

    #[test]
    fn four_finger_pinch_and_right_edge_classification() {
        assert_eq!(pinch_triggers_launcher(0.75, -0.4), Some(true));
        assert_eq!(pinch_triggers_launcher(1.25, 0.4), Some(false));
        assert_eq!(pinch_triggers_launcher(0.95, 0.0), None);
        assert!(is_right_edge(1420.0, 0.0, 1440.0));
        assert!(!is_right_edge(500.0, 0.0, 1440.0));
    }
}
