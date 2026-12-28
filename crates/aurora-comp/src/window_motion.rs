//! Window physical motion primitives shared by Wayland (`XdgWindow`) and
//! XWayland (`X11Window`) toplevels (UF33 / Motion Spec v2).
//!
//! Geometry scale/slide (`SpringConfig::SMOOTH`) and opacity (critically damped
//! `SpringConfig::SNAPPY`, zero overshoot) are decoupled so windows never flash
//! or overshoot on open/close, while shadows track `alpha()` and `visual_rect()`
//! in lockstep.

use super::*;

/// Shared open/close geometry scale, opacity, vertical entrance slide and
/// fullscreen chrome fade springs used by X11 windows.
pub(super) struct WindowLifecycle {
    pub scale: Spring,
    pub opacity: Spring,
    pub slide: Spring,
    /// 1.0 decorated, 0.0 undecorated. Drives the frame inset and titlebar
    /// opacity so entering/exiting fullscreen morphs smoothly and reverses
    /// cleanly mid-flight.
    pub chrome: Spring,
}

impl WindowLifecycle {
    /// Start an open animation from transparent + 12 px below, or snap
    /// immediately to the settled state when `reduced` is true.
    pub fn opening(decorated: bool, reduced: bool) -> Self {
        let chrome_val = if decorated { 1.0 } else { 0.0 };
        let mut scale = Spring::new(SpringConfig::SMOOTH, if reduced { 1.0 } else { 0.0 });
        let mut opacity = Spring::new(
            SpringConfig::SNAPPY.critically_damped(),
            if reduced { 1.0 } else { 0.0 },
        );
        let mut slide = Spring::new(SpringConfig::SMOOTH, if reduced { 0.0 } else { 12.0 });
        if !reduced {
            scale.set_target(1.0);
            opacity.set_target(1.0);
            slide.set_target(0.0);
        }
        Self {
            scale,
            opacity,
            slide,
            chrome: Spring::new(SpringConfig::SMOOTH, chrome_val),
        }
    }

    pub fn set_chrome(&mut self, decorated: bool, reduced: bool) {
        let target = if decorated { 1.0 } else { 0.0 };
        if reduced {
            self.chrome.snap_to(target);
        } else {
            self.chrome.set_config(SpringConfig::SMOOTH);
            self.chrome.set_target(target);
        }
    }

    pub fn snap(&mut self) {
        self.scale.snap_to(self.scale.target());
        self.opacity.snap_to(self.opacity.target());
        self.slide.snap_to(self.slide.target());
        self.chrome.snap_to(self.chrome.target());
    }

    pub fn step(&mut self, dt: f32, reduced: bool) {
        if reduced {
            self.snap();
        } else {
            self.scale.step(dt);
            self.opacity.step(dt);
            self.slide.step(dt);
            self.chrome.step(dt);
        }
    }

    pub fn settled(&self) -> bool {
        self.scale.is_settled()
            && self.opacity.is_settled()
            && self.slide.is_settled()
            && self.chrome.is_settled()
    }

    pub fn alpha(&self) -> f32 {
        self.opacity.position().clamp(0.0, 1.0)
    }

    pub fn chrome(&self) -> f32 {
        self.chrome.position().clamp(0.0, 1.0)
    }

    pub fn appearance(&self, closing: bool) -> aurora_motion::Transform2D {
        aurora_motion::Transform2D::window(self.scale.position(), closing)
    }
}

/// Offscreen fade-out snapshot retained briefly after an X11 or self-closing
/// Wayland client destroys its surface, reusing the cached window texture so
/// both protocols share the same `SMOOTH` scale + critically-damped opacity
/// closing curve without holding dead surfaces.
pub(super) struct ClosingWindow {
    pub id: u64,
    pub output: usize,
    pub workspace: u32,
    pub rect: Rectangle<i32, Logical>,
    pub radius: f32,
    pub scale: Spring,
    pub opacity: Spring,
    pub texture: GlesTexture,
}

impl ClosingWindow {
    pub fn new(
        id: u64,
        output: usize,
        workspace: u32,
        rect: Rectangle<i32, Logical>,
        radius: f32,
        start_alpha: f32,
        texture: GlesTexture,
    ) -> Self {
        let start = start_alpha.clamp(0.0, 1.0);
        let mut scale = Spring::new(SpringConfig::SMOOTH, start);
        let mut opacity = Spring::new(SpringConfig::SNAPPY.critically_damped(), start);
        scale.set_target(0.0);
        opacity.set_target(0.0);
        Self {
            id,
            output,
            workspace,
            rect,
            radius,
            scale,
            opacity,
            texture,
        }
    }

    pub fn step(&mut self, dt: f32, reduced: bool) {
        if reduced {
            self.scale.snap_to(0.0);
            self.opacity.snap_to(0.0);
        } else {
            self.scale.step(dt);
            self.opacity.step(dt);
        }
    }

    pub fn settled(&self) -> bool {
        (self.scale.is_settled() && self.opacity.is_settled()) || self.alpha() <= 0.005
    }

    pub fn alpha(&self) -> f32 {
        self.opacity.position().clamp(0.0, 1.0)
    }

    pub fn visual_rect(&self) -> Rectangle<i32, Logical> {
        closing_visual_rect(self.rect, self.scale.position())
    }
}

pub(super) fn closing_visual_rect(
    rect: Rectangle<i32, Logical>,
    scale_progress: f32,
) -> Rectangle<i32, Logical> {
    let transform = aurora_motion::Transform2D::window(scale_progress, true);
    let (dx, dy) = transform.offset(rect.size.w, rect.size.h);
    let size = Size::from((
        (rect.size.w as f32 * transform.scale).round().max(1.0) as i32,
        (rect.size.h as f32 * transform.scale).round().max(1.0) as i32,
    ));
    Rectangle::new(
        Point::from((
            rect.loc.x + dx.round() as i32,
            rect.loc.y + dy.round() as i32,
        )),
        size,
    )
}

/// Minimize/restore presentation transform shared by XWayland and xdg toplevels.
/// Uses `SpringConfig::SMOOTH` for zero-overshoot travel directly along the
/// Dock icon centre path with a smooth scale-down curve. Never sends a
/// configure or overwrites the window's restore rectangle.
pub(super) struct DockMotion {
    just_started: bool,
    pub progress: Spring,
    pub center: Option<Point<i32, Logical>>,
}

impl Default for DockMotion {
    fn default() -> Self {
        Self {
            just_started: false,
            progress: Spring::new(SpringConfig::SMOOTH, 0.0),
            center: None,
        }
    }
}

impl DockMotion {
    pub fn retarget(&mut self, minimize: bool, center: Option<Point<i32, Logical>>, reduced: bool) {
        // A new transition picks up a moved icon. Reversing in flight
        // preserves the endpoint and velocity even after a Dock reorder.
        if self.progress.is_settled() {
            self.center = center;
        }
        self.just_started = !reduced;
        let target = f32::from(minimize);
        if reduced {
            self.progress.snap_to(target);
        } else {
            self.progress.set_config(SpringConfig::SMOOTH);
            self.progress.set_target(target);
        }
    }

    pub fn step(&mut self, dt: f32, reduced: bool) {
        // A slow render or idle wait *before* the click is not elapsed
        // animation time. Bound only the first sample after retargeting.
        if reduced {
            self.progress.snap_to(self.progress.target());
        } else if !self.progress.is_settled() {
            self.progress.step(if self.just_started {
                dt.min(1. / 60.)
            } else {
                dt
            });
        }
        self.just_started = false;
    }

    pub fn alpha(&self) -> f32 {
        let p = self.progress.position().clamp(0.0, 1.0);
        // Keep the shrinking window legible through the glide and dissolve cleanly
        // into the Dock icon at the end of the path.
        (1.0 - p * p).clamp(0.0, 1.0)
    }

    pub fn frame(&self, frame: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        dock_frame(frame, self.center, self.progress.position())
    }
}

/// Shrink the window smoothly to 20% scale along the path from the window's
/// centre to the Dock icon's centre. Keeping the centre on the exact line
/// `(1-p) * window_center + p * icon_center` while easing the scale curve gives
/// a silky glide and deterministic Dock-pin alignment.
pub(super) fn dock_frame(
    frame: Rectangle<i32, Logical>,
    icon: Option<Point<i32, Logical>>,
    progress: f32,
) -> Rectangle<i32, Logical> {
    let p = progress.clamp(0.0, 1.0);
    if p == 0.0 {
        return frame;
    }
    let scale = 1.0 - 0.8 * p;
    let w = (frame.size.w as f32 * scale).round().max(1.0) as i32;
    let h = (frame.size.h as f32 * scale).round().max(1.0) as i32;
    let start_cx = frame.loc.x as f32 + frame.size.w as f32 * 0.5;
    let start_cy = frame.loc.y as f32 + frame.size.h as f32 * 0.5;
    let (end_cx, end_cy) = if let Some(icon) = icon {
        (icon.x as f32, icon.y as f32)
    } else {
        (
            frame.loc.x as f32 - 120.0 + frame.size.w as f32 * 0.1,
            frame.loc.y as f32 + frame.size.h as f32 * 0.5,
        )
    };
    let cx = start_cx * (1.0 - p) + end_cx * p;
    let cy = start_cy * (1.0 - p) + end_cy * p;
    Rectangle::new(
        Point::from((
            (cx - w as f32 * 0.5).round() as i32,
            (cy - h as f32 * 0.5).round() as i32,
        )),
        Size::from((w, h)),
    )
}

/// Both protocols animate the four edges with the same spring preset.
/// A reversal changes targets in place, preserving the current velocity.
pub(super) struct FrameMotion {
    pub pos_x: Spring,
    pub pos_y: Spring,
    pub size_w: Spring,
    pub size_h: Spring,
}

impl FrameMotion {
    pub fn new(r: Rectangle<i32, Logical>) -> Self {
        let spring = |x| Spring::new(SpringConfig::SNAPPY, x as f32);
        Self {
            pos_x: spring(r.loc.x),
            pos_y: spring(r.loc.y),
            size_w: spring(r.size.w),
            size_h: spring(r.size.h),
        }
    }
    fn axes(&mut self) -> [&mut Spring; 4] {
        [
            &mut self.pos_x,
            &mut self.pos_y,
            &mut self.size_w,
            &mut self.size_h,
        ]
    }
    pub fn retarget(&mut self, r: Rectangle<i32, Logical>, config: SpringConfig, snap: bool) {
        for (axis, value) in self
            .axes()
            .into_iter()
            .zip([r.loc.x, r.loc.y, r.size.w, r.size.h])
        {
            if snap {
                axis.snap_to(value as f32);
            } else {
                axis.set_config(config);
                axis.set_target(value as f32);
            }
        }
    }
    pub fn step(&mut self, dt: f32) {
        for axis in self.axes() {
            axis.step(dt);
        }
    }
    pub fn settled(&self) -> bool {
        [&self.pos_x, &self.pos_y, &self.size_w, &self.size_h]
            .iter()
            .all(|s| s.is_settled())
    }
    pub fn targets(&self, r: Rectangle<i32, Logical>) -> bool {
        self.pos_x.target() == r.loc.x as f32
            && self.pos_y.target() == r.loc.y as f32
            && self.size_w.target() == r.size.w as f32
            && self.size_h.target() == r.size.h as f32
    }
    pub fn rect(&self) -> Rectangle<i32, Logical> {
        let px = |s: &Spring| s.position().round() as i32;
        Rectangle::new(
            (px(&self.pos_x), px(&self.pos_y)).into(),
            (px(&self.size_w).max(1), px(&self.size_h).max(1)).into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_reverses_continuously_and_reduced_motion_snaps() {
        let start = Rectangle::new((230, 160).into(), (640, 480).into());
        let end = Rectangle::new((88, 32).into(), (1352, 868).into());
        let mut motion = FrameMotion::new(start);
        motion.retarget(end, SpringConfig::SNAPPY, false);
        motion.step(1. / 60.);
        let middle = motion.rect();
        assert!(
            middle.loc.x < start.loc.x
                && middle.loc.y < start.loc.y
                && middle.size.w > start.size.w
                && middle.size.h > start.size.h
        );
        assert_ne!(middle, end);
        motion.retarget(start, SpringConfig::SNAPPY, false);
        assert_eq!(motion.rect(), middle);
        for _ in 0..180 {
            motion.step(1. / 60.);
        }
        assert!(motion.settled() && motion.targets(start));
        assert_eq!(motion.rect(), start);
        motion.retarget(end, SpringConfig::FLUID, true);
        assert_eq!(motion.rect(), end);
        assert!(motion.settled());
    }

    #[test]
    fn window_lifecycle_decouples_smooth_scale_and_critical_opacity() {
        let mut lc = WindowLifecycle::opening(true, false);
        assert!(!lc.settled());
        assert_eq!(lc.alpha(), 0.0);
        assert_eq!(lc.chrome(), 1.0);
        let mut max_opacity = 0.0f32;
        for _ in 0..6 {
            lc.step(1. / 60., false);
            max_opacity = max_opacity.max(lc.opacity.position());
        }
        assert!(lc.alpha() > 0.2 && lc.alpha() < 1.0);
        assert!(max_opacity <= 1.0 + 1e-4, "opacity must never overshoot");

        // Enter fullscreen then reverse mid-flight: chrome preserves continuity.
        lc.set_chrome(false, false);
        for _ in 0..4 {
            lc.step(1. / 60., false);
        }
        let mid = lc.chrome();
        assert!(mid > 0.05 && mid < 0.95);
        lc.set_chrome(true, false);
        assert_eq!(lc.chrome(), mid);
        for _ in 0..180 {
            lc.step(1. / 60., false);
            assert!(lc.opacity.position() <= 1.0 + 1e-4);
        }
        assert!(lc.settled() && lc.alpha() == 1.0 && lc.chrome() == 1.0);
        // Reduced motion settles immediately.
        let reduced = WindowLifecycle::opening(true, true);
        assert!(reduced.settled() && reduced.alpha() == 1.0 && reduced.slide.position() == 0.0);
    }

    #[test]
    fn dock_frame_tracks_icon_center_with_smooth_scale() {
        let base = Rectangle::new((210, 122).into(), (800, 520).into());
        let icon = Point::from((45, 220));
        let start_cx = base.loc.x as f32 + base.size.w as f32 * 0.5;
        let start_cy = base.loc.y as f32 + base.size.h as f32 * 0.5;
        for step in 1..10 {
            let p = step as f32 / 10.0;
            let r = dock_frame(base, Some(icon), p);
            let cx = r.loc.x as f32 + r.size.w as f32 * 0.5;
            let cy = r.loc.y as f32 + r.size.h as f32 * 0.5;
            assert!((cx - (start_cx * (1.0 - p) + icon.x as f32 * p)).abs() <= 1.0);
            assert!((cy - (start_cy * (1.0 - p) + icon.y as f32 * p)).abs() <= 1.0);
        }
    }

    #[test]
    fn closing_transform_shrinks_about_center() {
        let base = Rectangle::new((200, 140).into(), (800, 520).into());
        let full = closing_visual_rect(base, 1.0);
        assert_eq!(full, base);
        let mid = closing_visual_rect(base, 0.4);
        assert!(mid.size.w < base.size.w && mid.size.h < base.size.h);
        assert!(mid.loc.x > base.loc.x && mid.loc.y > base.loc.y);
    }
}
