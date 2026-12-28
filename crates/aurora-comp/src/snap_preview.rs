//! Continuous `SpringRect` snap preview state for window drag snapping (UF33).
//!
//! Moving the pointer across snap zones morphs one persistent preview rectangle
//! `(x, y, width, height, radius)` via `SpringConfig::SNAPPY` instead of tearing
//! down and flashing a new box on every edge transition.

use aurora_motion::{RectSample, Spring, SpringConfig, SpringRect};
use smithay::utils::{Logical, Point, Rectangle, Size};

const PREVIEW_RADIUS: f32 = 10.0;
const VISIBLE_EPSILON: f32 = 0.005;

pub(crate) struct SnapPreview {
    rect: SpringRect,
    opacity: Spring,
    visible: bool,
    target_rect: Option<Rectangle<i32, Logical>>,
}

impl Default for SnapPreview {
    fn default() -> Self {
        Self {
            rect: SpringRect::new(SpringConfig::SNAPPY, RectSample::default()),
            opacity: Spring::new(SpringConfig::SNAPPY, 0.0),
            visible: false,
            target_rect: None,
        }
    }
}

impl SnapPreview {
    /// Update the active snap zone rectangle while dragging a window.
    pub(crate) fn set_target(
        &mut self,
        zone: Option<Rectangle<i32, Logical>>,
        reduce_motion: bool,
    ) {
        self.target_rect = zone;
        match zone {
            Some(r) => {
                let target = RectSample::new(
                    r.loc.x as f32,
                    r.loc.y as f32,
                    r.size.w as f32,
                    r.size.h as f32,
                    PREVIEW_RADIUS,
                );
                let emerging = !self.visible && self.opacity.position() <= 0.02;
                if reduce_motion {
                    self.rect.snap_to(target);
                    self.opacity.snap_to(1.0);
                } else {
                    if emerging {
                        // Seed subtly inset about the target centre so the first
                        // appearance blooms into place rather than flying from (0, 0).
                        let inset_x = (target.width * 0.03).min(24.0);
                        let inset_y = (target.height * 0.03).min(24.0);
                        self.rect.snap_to(RectSample::new(
                            target.x + inset_x,
                            target.y + inset_y,
                            (target.width - 2.0 * inset_x).max(1.0),
                            (target.height - 2.0 * inset_y).max(1.0),
                            PREVIEW_RADIUS,
                        ));
                    }
                    self.rect.set_target(target);
                    self.opacity.set_target(1.0);
                }
                self.visible = true;
            }
            None => {
                self.visible = false;
                if reduce_motion {
                    self.opacity.snap_to(0.0);
                } else {
                    self.opacity.set_target(0.0);
                }
            }
        }
    }

    /// Immediately clear the preview (used when a drag commits or cancels).
    pub(crate) fn clear(&mut self) {
        self.visible = false;
        self.target_rect = None;
        self.opacity.snap_to(0.0);
        let cur = self.rect.target();
        self.rect.snap_to(cur);
    }

    pub(crate) fn step(&mut self, dt: f32, reduce_motion: bool) {
        if reduce_motion {
            let target = self.rect.target();
            self.rect.snap_to(target);
            self.opacity.snap_to(if self.visible { 1.0 } else { 0.0 });
            return;
        }
        if !self.rect.is_settled() {
            self.rect.step(dt);
        }
        if !self.opacity.is_settled() {
            self.opacity.step(dt);
        }
    }

    pub(crate) fn is_animating(&self) -> bool {
        !self.opacity.is_settled() || (self.is_visible() && !self.rect.is_settled())
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.visible || self.opacity.position() > VISIBLE_EPSILON
    }

    /// Current animated `(rect, alpha)` if the preview should be painted.
    pub(crate) fn current(&self) -> Option<(Rectangle<i32, Logical>, f32)> {
        let alpha = self.opacity.position().clamp(0.0, 1.0);
        if alpha <= VISIBLE_EPSILON {
            return None;
        }
        let sample = self.rect.value();
        let w = sample.width.round() as i32;
        let h = sample.height.round() as i32;
        if w <= 0 || h <= 0 {
            return None;
        }
        Some((
            Rectangle::new(
                Point::from((sample.x.round() as i32, sample.y.round() as i32)),
                Size::from((w, h)),
            ),
            alpha,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morphs_continuously_between_snap_zones_and_fades_out_cleanly() {
        let mut preview = SnapPreview::default();
        assert!(preview.current().is_none());

        let left = Rectangle::new((88, 32).into(), (676, 868).into());
        let right = Rectangle::new((764, 32).into(), (676, 868).into());
        let max = Rectangle::new((88, 32).into(), (1352, 868).into());

        // Entering from hidden seeds near target and fades in.
        preview.set_target(Some(left), false);
        for _ in 0..60 {
            preview.step(1.0 / 120.0, false);
        }
        let (r_left, a_left) = preview.current().expect("visible left preview");
        assert!(a_left > 0.95);
        assert!((r_left.loc.x - left.loc.x).abs() <= 2);

        // Switching to right half morphs smoothly across intermediate positions.
        preview.set_target(Some(right), false);
        preview.step(0.05, false);
        let (mid, a_mid) = preview.current().expect("mid-morph preview");
        assert!(a_mid > 0.95, "morph must keep opacity steady");
        assert!(mid.loc.x > left.loc.x && mid.loc.x < right.loc.x);

        // Retargeting mid-flight to maximize stays continuous and settles.
        preview.set_target(Some(max), false);
        for _ in 0..240 {
            preview.step(1.0 / 120.0, false);
        }
        assert!(!preview.is_animating());
        let (r_max, a_max) = preview.current().expect("settled max preview");
        assert_eq!(r_max, max);
        assert!((a_max - 1.0).abs() < 1e-3);

        // Leaving snap zones fades out to None.
        preview.set_target(None, false);
        for _ in 0..240 {
            preview.step(1.0 / 120.0, false);
        }
        assert!(preview.current().is_none());
        assert!(!preview.is_animating());
    }

    #[test]
    fn reduce_motion_snaps_immediately() {
        let mut preview = SnapPreview::default();
        let left = Rectangle::new((88, 32).into(), (676, 868).into());
        preview.set_target(Some(left), true);
        assert!(!preview.is_animating());
        assert_eq!(preview.current(), Some((left, 1.0)));
        preview.set_target(None, true);
        assert!(!preview.is_animating());
        assert!(preview.current().is_none());
    }
}
