//! Wayland `wp_cursor_shape_v1` client helper shared by Shell and all
//! first-party apps so hover hit-tests drive pointer/I-beam/resize cursors
//! cleanly (UF4).

use aurora_scene::CursorHint;
use wayland_client::{Dispatch, QueueHandle, globals::GlobalList, protocol::wl_pointer::WlPointer};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};

/// Maps scene-tree [`CursorHint`] values onto Wayland `wp_cursor_shape_v1`
/// requests, deduplicating unchanged shapes and resetting cleanly on leave.
#[derive(Default)]
pub struct CursorShapeClient {
    manager: Option<WpCursorShapeManagerV1>,
    device: Option<WpCursorShapeDeviceV1>,
    enter_serial: Option<u32>,
    current: CursorHint,
}

impl CursorShapeClient {
    pub fn bind<D>(globals: &GlobalList, qh: &QueueHandle<D>) -> Self
    where
        D: Dispatch<WpCursorShapeManagerV1, ()> + 'static,
    {
        Self {
            manager: globals
                .bind::<WpCursorShapeManagerV1, _, _>(qh, 1..=1, ())
                .ok(),
            device: None,
            enter_serial: None,
            current: CursorHint::Default,
        }
    }

    pub fn attach_pointer<D>(&mut self, pointer: &WlPointer, qh: &QueueHandle<D>)
    where
        D: Dispatch<WpCursorShapeDeviceV1, ()> + 'static,
    {
        self.detach_pointer();
        if let Some(manager) = &self.manager {
            self.device = Some(manager.get_pointer(pointer, qh, ()));
        }
        self.enter_serial = None;
        self.current = CursorHint::Default;
    }

    pub fn detach_pointer(&mut self) {
        if let Some(device) = self.device.take() {
            device.destroy();
        }
        self.enter_serial = None;
        self.current = CursorHint::Default;
    }

    /// Record the pointer enter serial and immediately apply `initial_hint`.
    pub fn on_enter(&mut self, serial: u32, initial_hint: CursorHint) {
        self.enter_serial = Some(serial);
        // Always push the initial shape after entering a surface so a previous
        // surface's cursor cannot linger.
        self.current = initial_hint;
        if let Some(device) = &self.device {
            device.set_shape(serial, to_protocol_shape(initial_hint));
        }
    }

    /// Update the active cursor shape if it differs from the last sent shape.
    pub fn set(&mut self, hint: CursorHint) {
        if hint == self.current {
            return;
        }
        self.current = hint;
        if let (Some(device), Some(serial)) = (&self.device, self.enter_serial) {
            device.set_shape(serial, to_protocol_shape(hint));
        }
    }

    /// Convenience helper for SCTK `PointerHandler::pointer_frame`: updates the
    /// cursor shape on `Enter` / `Motion` and resets cleanly on `Leave`.
    pub fn sync_pointer(
        &mut self,
        kind: &smithay_client_toolkit::seat::pointer::PointerEventKind,
        hint: CursorHint,
    ) {
        use smithay_client_toolkit::seat::pointer::PointerEventKind;
        match kind {
            PointerEventKind::Enter { serial } => self.on_enter(*serial, hint),
            PointerEventKind::Motion { .. } => self.set(hint),
            PointerEventKind::Leave { .. } => self.on_leave(),
            _ => {}
        }
    }

    /// Clear active enter serial when the pointer leaves the surface.
    pub fn on_leave(&mut self) {
        self.enter_serial = None;
        self.current = CursorHint::Default;
    }

    pub fn current(&self) -> CursorHint {
        self.current
    }
}

impl Drop for CursorShapeClient {
    fn drop(&mut self) {
        self.detach_pointer();
    }
}

pub fn to_protocol_shape(hint: CursorHint) -> Shape {
    match hint {
        CursorHint::Default => Shape::Default,
        CursorHint::Pointer => Shape::Pointer,
        CursorHint::Text => Shape::Text,
        CursorHint::EwResize => Shape::EwResize,
        CursorHint::NsResize => Shape::NsResize,
        CursorHint::NwseResize => Shape::NwseResize,
        CursorHint::NeswResize => Shape::NeswResize,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_cursor_hint_to_the_matching_wayland_shape() {
        assert_eq!(to_protocol_shape(CursorHint::Default), Shape::Default);
        assert_eq!(to_protocol_shape(CursorHint::Pointer), Shape::Pointer);
        assert_eq!(to_protocol_shape(CursorHint::Text), Shape::Text);
        assert_eq!(to_protocol_shape(CursorHint::EwResize), Shape::EwResize);
        assert_eq!(to_protocol_shape(CursorHint::NsResize), Shape::NsResize);
        assert_eq!(to_protocol_shape(CursorHint::NwseResize), Shape::NwseResize);
        assert_eq!(to_protocol_shape(CursorHint::NeswResize), Shape::NeswResize);
    }

    #[test]
    fn client_tracks_hint_transitions_and_resets_on_leave() {
        let mut client = CursorShapeClient::default();
        assert_eq!(client.current(), CursorHint::Default);
        client.on_enter(42, CursorHint::Pointer);
        assert_eq!(client.current(), CursorHint::Pointer);
        client.set(CursorHint::Text);
        assert_eq!(client.current(), CursorHint::Text);
        client.on_leave();
        assert_eq!(client.current(), CursorHint::Default);
    }
}
