//! Interactive resize constraints, pointer grabs and xdg configure lifetimes.

use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ResizeEdges {
    pub(super) left: bool,
    pub(super) right: bool,
    pub(super) top: bool,
    pub(super) bottom: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct InteractiveResize {
    first: Serial,
    pub(super) last: Size<i32, Logical>,
    pub(super) finish: Option<Serial>,
    edges: ResizeEdges,
    start: Rectangle<i32, Logical>,
}

impl InteractiveResize {
    // The render cache remains keyed to the actual committed buffer. Only
    // its destination follows the pointer while the client catches up.
    pub(super) fn preview(self, chrome: f32) -> Rectangle<i32, Logical> {
        let mut r = self.edges.anchored(self.start, self.last);
        r.size = frame_size_for(self.last, chrome);
        r
    }
}

impl ResizeEdges {
    pub(super) fn any(self) -> bool {
        self.left || self.right || self.top || self.bottom
    }

    pub(super) fn at(frame: Rectangle<i32, Logical>, point: Point<i32, Logical>) -> Self {
        let left = point.x - frame.loc.x;
        let right = frame.size.w - 1 - left;
        let top = point.y - frame.loc.y;
        let bottom = frame.size.h - 1 - top;
        const EDGE: i32 = 6;
        // Extend each corner along both edges so the rounded tip needn't be
        // targeted precisely. The window's content still owns the interior.
        const CORNER: i32 = 18;
        let horizontal = left.min(right) < EDGE;
        let vertical = top.min(bottom) < EDGE;
        Self {
            left: left < EDGE || vertical && left < CORNER,
            right: right < EDGE || vertical && right < CORNER,
            top: top < EDGE || horizontal && top < CORNER,
            bottom: bottom < EDGE || horizontal && bottom < CORNER,
        }
    }

    pub(super) fn drag(
        self,
        start: Rectangle<i32, Logical>,
        dx: i32,
        dy: i32,
        min: Size<i32, Logical>,
        max: Size<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let width = start.size.w + (i32::from(self.right) - i32::from(self.left)) * dx;
        let height = start.size.h + (i32::from(self.bottom) - i32::from(self.top)) * dy;
        // A zero limit is unspecified independently on each axis.
        let constrain = |value: i32, min: i32, max: i32| {
            let min = min.max(1);
            value.clamp(min, if max > 0 { max.max(min) } else { i32::MAX })
        };
        self.anchored(
            start,
            (
                constrain(width, min.w, max.w),
                constrain(height, min.h, max.h),
            )
                .into(),
        )
    }

    fn anchored(
        self,
        start: Rectangle<i32, Logical>,
        size: Size<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let (width, height) = (size.w, size.h);
        Rectangle::new(
            Point::from((
                start.loc.x + i32::from(self.left) * (start.size.w - width),
                start.loc.y + i32::from(self.top) * (start.size.h - height),
            )),
            Size::from((width, height)),
        )
    }
}

impl App {
    pub(super) fn begin_resize(
        &mut self,
        index: usize,
        edges: ResizeEdges,
        start_pointer: Point<f64, Logical>,
    ) {
        let window = self.windows[index].xdg_mut();
        let start = Rectangle::new(window.position, window.content_size);
        window.maximized = false;
        window.snapped = false;
        window.geometry_configure = None;
        window.toplevel.with_pending_state(|state| {
            state.states.unset(xdg_toplevel::State::Maximized);
            state.states.set(xdg_toplevel::State::Resizing);
            state.size = Some(start.size);
        });
        window.interactive_resize = Some(InteractiveResize {
            first: window.toplevel.send_configure(),
            last: start.size,
            finish: None,
            edges,
            start,
        });
        self.grab = Some(Grab::Resize {
            surface: window.surface().clone(),
            edges,
            start_pointer,
            start_position: start.loc,
            start_content: start.size,
        });
        self.snap_preview.clear();
    }

    pub(super) fn finish_resize(&mut self, index: usize) {
        let window = self.windows[index].xdg_mut();
        if let Some(resize) = &mut window.interactive_resize
            && resize.finish.is_none()
        {
            window.toplevel.with_pending_state(|state| {
                state.states.unset(xdg_toplevel::State::Resizing);
            });
            resize.finish = Some(window.toplevel.send_configure());
        }
    }
}

impl XdgWindow {
    // A new move supersedes a resize even when a client never commits the
    // release serial. A late buffer must not move it back to the old anchor.
    pub(super) fn clear_finished_resize(&mut self) {
        if self.interactive_resize.is_some_and(|r| r.finish.is_some()) {
            self.interactive_resize = None;
        }
    }

    // Snap, fullscreen and output changes supersede a pending pointer resize.
    pub(super) fn configure_geometry(&mut self) {
        if self.interactive_resize.take().is_some() {
            self.toplevel.with_pending_state(|state| {
                state.states.unset(xdg_toplevel::State::Resizing);
            });
        }
        self.geometry_configure = Some(self.toplevel.send_configure());
    }

    // Accept intermediate acknowledged buffers even when a newer request
    // is outstanding. Anchor against the size the client actually drew.
    pub(super) fn awaiting_geometry(&self, configure: Option<Serial>) -> bool {
        self.geometry_configure.is_some()
            || self
                .interactive_resize
                .is_some_and(|r| !configure.is_some_and(|ack| ack.is_no_older_than(&r.first)))
    }

    pub(super) fn commit_resize(
        &mut self,
        size: Size<i32, Logical>,
        configure: Option<Serial>,
    ) -> bool {
        let Some(resize) = self.interactive_resize else {
            return false;
        };
        self.position = resize.edges.anchored(resize.start, size).loc;
        self.snap_geometry();
        if resize
            .finish
            .is_some_and(|serial| configure.is_some_and(|ack| ack.is_no_older_than(&serial)))
        {
            self.interactive_resize = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_limits_are_independent_and_keep_the_opposite_corner_fixed() {
        let start = Rectangle::new((80, 90).into(), (800, 520).into());
        let edges = ResizeEdges {
            top: true,
            left: true,
            ..Default::default()
        };
        let min = (410, 0).into();
        let max = (0, 630).into();
        let small = edges.drag(start, 780, 540, min, max);
        assert_eq!(small, Rectangle::new((470, 609).into(), (410, 1).into()));
        let large = edges.drag(start, -100, -200, min, max);
        assert_eq!(large, Rectangle::new((-20, -20).into(), (900, 630).into()));
        assert_eq!(
            edges.anchored(start, (750, 500).into()).loc,
            (130, 110).into()
        );
    }
}
