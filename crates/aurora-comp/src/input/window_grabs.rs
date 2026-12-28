//! Compositor-owned pointer grabs for moving and resizing windows.

use smithay::{
    input::pointer::MotionEvent,
    utils::{Logical, Point},
};

use super::Grab;
use crate::{App, FRAME_TOP, ManagedWindow};

impl App {
    /// End any client implicit pointer grab and send `wl_pointer.leave` when
    /// the compositor takes ownership of a move or resize grab. Without this,
    /// `ImplicitGrab` keeps delivering synthetic `(0, 0)` motion events to the
    /// client (such as `xwayland-satellite`), breaking CSD / Electron drags.
    pub(crate) fn release_pointer_for_compositor_grab(&mut self, time: u32) {
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.unset_grab(self, serial, time);
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location: Point::from((0.0, 0.0)),
                serial,
                time,
            },
        );
        pointer.frame(self);
        self.pointer_focus_pending = false;
        self.pointer_entered_ids.clear();
    }

    pub(crate) fn start_xdg_move(
        &mut self,
        index: usize,
        location: Point<f64, Logical>,
        time: u32,
    ) {
        if self.windows[index].xdg().fullscreen
            || !self.window_on_active_workspace(self.windows[index].xdg())
        {
            return;
        }
        let index = self.focus_window_at(index);
        let window = self.windows[index].xdg();
        let surface = window.surface().clone();
        let offset = Point::from((
            location.x as i32 - window.position.x,
            location.y as i32 - window.position.y,
        ));
        self.drag_velocity = Point::from((0.0, 0.0));
        self.drag_last = Some((location, time));
        self.grab = Some(Grab::Move { surface, offset });
        self.release_pointer_for_compositor_grab(time);
    }

    pub(super) fn update_move_grab(&mut self, location: Point<f64, Logical>, time: u32) -> bool {
        let Some(Grab::Move {
            surface,
            mut offset,
        }) = self.grab.clone()
        else {
            return false;
        };
        if let Some(index) = self.windows.iter().position(|w| w.surface() == &surface) {
            // A titlebar press can still be the first half of a double-click.
            // Restore only on motion and keep the same horizontal grab point.
            if let ManagedWindow::Xdg(window) = &self.windows[index]
                && window.maximized
            {
                if self.drag_last.is_some_and(|(start, _)| start == location) {
                    return true;
                }
                let ratio =
                    (f64::from(offset.x) / f64::from(window.frame_size().w.max(1))).clamp(0.1, 0.9);
                self.toggle_maximize(index);
                let width = self.windows[index].xdg().frame_size().w;
                offset = Point::from(((ratio * f64::from(width)).round() as i32, FRAME_TOP / 2));
                self.grab = Some(Grab::Move { surface, offset });
                self.last_title_click = None;
            }
            self.track_drag_velocity(location, time);
            let frame = match &self.windows[index] {
                ManagedWindow::Xdg(w) => w.frame_size(),
                ManagedWindow::X11(w) => self.x11_frame_rect(w).size,
            };
            let desktop = self.output_size();
            let x = (location.x as i32 - offset.x).clamp(0, (desktop.w - frame.w).max(0));
            let y = (location.y as i32 - offset.y).clamp(0, (desktop.h - frame.h).max(0));
            let output = self.layout.output_for_position(Point::from((x, y)));
            let top = self.work_area_for_output(output).loc.y;
            let position = Point::from((x, y.max(top)));
            if self.windows[index].move_frame(position, top) {
                self.note_scene_change();
            }
        }
        let zone_rect = self.snap_zone_at(location).map(|zone| {
            let output = self
                .layout
                .output_at(location)
                .map(|index| self.layout.outputs[index].rect())
                .unwrap_or_else(|| self.layout.primary().rect());
            zone.rect(output)
        });
        self.snap_preview
            .set_target(zone_rect, self.settings.reduce_motion);

        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location: Point::from((0.0, 0.0)),
                serial,
                time,
            },
        );
        pointer.frame(self);
        true
    }

    pub(crate) fn start_x11_move(
        &mut self,
        index: usize,
        location: Point<f64, Logical>,
        time: u32,
    ) {
        let window = self.windows[index].x11();
        if window.x11.is_fullscreen() || !self.window_on_active_workspace(window) {
            return;
        }
        let index = self.raise_x11_window(index, false);
        if self.windows[index].maximized {
            let old_pos = self.windows[index].position;
            let old_w = self.x11_frame_rect(self.windows[index].x11()).size.w.max(1);
            let ratio = ((location.x - f64::from(old_pos.x)) / f64::from(old_w)).clamp(0.1, 0.9);
            self.set_x11_maximized(index, false);
            let new_w = self.x11_frame_rect(self.windows[index].x11()).size.w.max(1);
            let top = self.work_area_for_output(self.windows[index].output).loc.y;
            let new_pos = Point::from((
                (location.x - ratio * f64::from(new_w)).round() as i32,
                (location.y as i32 - (FRAME_TOP / 2)).max(top),
            ));
            self.windows[index].move_frame(new_pos, top);
        }
        let window = self.windows[index].x11();
        let surface = window.surface.clone();
        let offset = Point::from((
            location.x as i32 - window.position.x,
            location.y as i32 - window.position.y,
        ));
        self.drag_velocity = Point::from((0.0, 0.0));
        self.drag_last = Some((location, time));
        self.grab = Some(Grab::Move { surface, offset });
        self.release_pointer_for_compositor_grab(time);
    }

    /// A compositor gesture takes priority over a pointer grab. Persist the
    /// dragged window first so ending the drag this way is the same as
    /// releasing the button, then let the gesture take over.
    pub(crate) fn interrupt_pointer_grab(&mut self) {
        let dragged = self.grab.as_ref().map(|grab| match grab {
            Grab::Move { surface, .. } | Grab::Resize { surface, .. } => surface.clone(),
        });
        if let Some(surface) = dragged
            && let Some(index) = self.index_of(&surface)
        {
            if matches!(self.grab, Some(Grab::Resize { .. })) {
                self.finish_resize(index);
            } else {
                self.persist_window(index);
            }
        }
        self.grab = None;
        self.snap_preview.clear();
    }
}
