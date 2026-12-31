//! Guard Smithay 0.7's `wl_pointer` focus against late `wl_seat.get_pointer`.
//!
//! Smithay replays `wl_keyboard.enter` inside `KeyboardHandle::new_kbd`, but
//! `WlPointerHandle::new_pointer` only appends the new `wl_pointer` to
//! `known_pointers` without sending `wl_pointer.enter`. If a surface becomes
//! the pointer focus before its client binds `wl_pointer` (or after replacing
//! its `wl_pointer`), later `motion` and `button` events arrive without a
//! preceding `enter` and SCTK drops all of them until focus leaves the surface
//! and re-enters.

use super::*;

type PointerFocusTarget = (WlSurface, Point<f64, Logical>);

#[allow(clippy::too_many_arguments)]
fn deliver_pointer_focus<D>(
    data: &mut D,
    pointer: &PointerHandle<D>,
    focus: Option<PointerFocusTarget>,
    location: Point<f64, Logical>,
    time: u32,
    next_serial: &mut impl FnMut() -> Serial,
    pointer_focus_pending: &mut bool,
    pointer_entered_ids: &mut Vec<wayland_server::backend::ObjectId>,
) -> (Option<PointerFocusTarget>, bool)
where
    D: SeatHandler<PointerFocus = WlSurface> + 'static,
{
    let prev_surface = pointer.current_focus();
    let grabbed = pointer.is_grabbed();

    let (focus, client_ids, deferred) = match focus {
        Some((surface, origin)) if !grabbed => {
            let ids: Vec<wayland_server::backend::ObjectId> = surface
                .client()
                .map(|client| {
                    pointer
                        .client_pointers(&client)
                        .map(|ptr| ptr.id())
                        .collect()
                })
                .unwrap_or_default();
            if ids.is_empty() {
                (None, ids, true)
            } else {
                (Some((surface, origin)), ids, false)
            }
        }
        other => (other, Vec::new(), false),
    };
    if !grabbed {
        *pointer_focus_pending = deferred;
    }

    let reenter = !grabbed
        && focus.as_ref().is_some_and(|(surface, _)| {
            prev_surface.as_ref() == Some(surface)
                && !client_ids.iter().any(|id| pointer_entered_ids.contains(id))
        });

    let focus_changed = prev_surface.as_ref() != focus.as_ref().map(|(s, _)| s) || reenter;
    if reenter {
        let leave_serial = next_serial();
        pointer.motion(
            data,
            None,
            &MotionEvent {
                location,
                serial: leave_serial,
                time,
            },
        );
    }
    let serial = next_serial();
    pointer.motion(
        data,
        focus.clone(),
        &MotionEvent {
            location,
            serial,
            time,
        },
    );
    pointer.frame(data);

    if !grabbed {
        if focus.is_none() {
            pointer_entered_ids.clear();
        } else if focus_changed || pointer_entered_ids.is_empty() {
            *pointer_entered_ids = client_ids;
        }
    }
    (focus, focus_changed)
}

impl App {
    pub(crate) fn deliver_pointer_motion(
        &mut self,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        location: Point<f64, Logical>,
        time: u32,
        reset_cursor_on_change: bool,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let pointer = self.pointer.clone();
        let mut serial = self.serial;
        let mut next_serial = || {
            serial = serial.wrapping_add(1);
            Serial::from(serial)
        };
        let mut pending = self.pointer_focus_pending;
        let mut entered = std::mem::take(&mut self.pointer_entered_ids);
        let (focus, focus_changed) = deliver_pointer_focus(
            self,
            &pointer,
            focus,
            location,
            time,
            &mut next_serial,
            &mut pending,
            &mut entered,
        );
        self.serial = serial;
        self.pointer_focus_pending = pending;
        self.pointer_entered_ids = entered;
        if reset_cursor_on_change && focus_changed {
            self.timing
                .set_cursor(smithay::input::pointer::CursorImageStatus::Named(
                    smithay::input::pointer::CursorIcon::Default,
                ));
        }
        focus
    }

    /// Re-evaluate pointer focus after client requests if an earlier motion
    /// landed on a surface whose client had not bound `wl_pointer` yet.
    pub(crate) fn sync_deferred_pointer_focus(&mut self) {
        if !self.pointer_focus_pending {
            return;
        }
        if self.locked {
            self.update_locked_focus(self.now_ms());
        } else if self.grab.is_none()
            && !self.dnd_active
            && !self.overview
            && self.switcher.is_none()
        {
            self.update_pointer_focus(self.pointer_location, self.now_ms());
        }
    }
}

#[cfg(test)]
mod tests;
