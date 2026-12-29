//! Per-surface physical output scale tracking (`wp_fractional_scale_v1` +
//! `wp_viewporter`) for `aurora-shell` layer surfaces (UF48).
//!
//! Every layer surface keeps logical layout coordinates while rasterizing
//! directly at its output's physical pixel dimensions (`1×`, `1.25×`, `1.5×`,
//! `2×`) so text, icons, and 1 px hairlines remain sharp on HiDPI and
//! mixed-scale multi-monitor setups.

use std::{cell::RefCell, collections::HashMap};

use aurora_scene::scale::{SCALE_1X, physical_size};
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, backend::ObjectId, globals::GlobalList,
    protocol::wl_surface::WlSurface,
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

use crate::{Shell, dock};

/// Shared compositor globals for fractional scale and viewporter.
pub(super) struct ShellScaleGlobals {
    fractional_manager: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
}

impl ShellScaleGlobals {
    pub(super) fn bind(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self {
            fractional_manager: globals
                .bind::<WpFractionalScaleManagerV1, _, _>(qh, 1..=1, ())
                .ok(),
            viewporter: globals.bind::<WpViewporter, _, _>(qh, 1..=1, ()).ok(),
        }
    }
}

struct TrackedSurfaceScale {
    surface: WlSurface,
    fractional: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    fractional_120: Option<u32>,
    integer_scale: i32,
    applied_dest: Option<(i32, i32)>,
}

impl TrackedSurfaceScale {
    fn scale_120(&self) -> u32 {
        if self.viewport.is_some()
            && let Some(frac) = self.fractional_120
        {
            return frac;
        }
        (self.integer_scale.max(1) as u32) * SCALE_1X
    }

    fn set_preferred_scale(&mut self, scale_120: u32) -> bool {
        let clamped = scale_120.clamp(60, 480);
        let old = self.scale_120();
        self.fractional_120 = Some(clamped);
        self.scale_120() != old
    }

    fn set_integer_scale(&mut self, factor: i32) -> bool {
        let old = self.scale_120();
        self.integer_scale = factor.clamp(1, 4);
        self.scale_120() != old
    }

    fn configure(&mut self, logical_w: i32, logical_h: i32) -> (i32, i32, u32) {
        let lw = logical_w.max(1);
        let lh = logical_h.max(1);
        let scale_120 = self.scale_120();
        if let Some(viewport) = &self.viewport {
            // Keep buffer_scale at 1 whenever wp_viewport sets the logical
            // destination size so buffers are never double-scaled.
            self.surface.set_buffer_scale(1);
            if self.applied_dest != Some((lw, lh)) {
                viewport.set_destination(lw, lh);
                self.applied_dest = Some((lw, lh));
            }
            let (pw, ph) = physical_size(lw, lh, scale_120);
            (pw, ph, scale_120)
        } else {
            let int_scale = self.integer_scale.max(1);
            self.surface.set_buffer_scale(int_scale);
            (lw * int_scale, lh * int_scale, int_scale as u32 * SCALE_1X)
        }
    }
}

impl Drop for TrackedSurfaceScale {
    fn drop(&mut self) {
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
        if let Some(f) = self.fractional.take() {
            f.destroy();
        }
    }
}

thread_local! {
    static SURFACE_SCALES: RefCell<HashMap<ObjectId, TrackedSurfaceScale>> =
        RefCell::new(HashMap::new());
}

/// Attach `wp_fractional_scale_v1` and `wp_viewport` to a newly created layer
/// surface (must be called after `create_layer_surface` so the compositor
/// already knows which output owns the surface).
pub(super) fn attach(
    globals: &ShellScaleGlobals,
    surface: &WlSurface,
    initial_integer_scale: i32,
    qh: &QueueHandle<Shell>,
) {
    let id = surface.id();
    let fractional = globals
        .fractional_manager
        .as_ref()
        .map(|m| m.get_fractional_scale(surface, qh, id.clone()));
    let viewport = globals
        .viewporter
        .as_ref()
        .map(|v| v.get_viewport(surface, qh, ()));
    SURFACE_SCALES.with(|map| {
        let mut map = map.borrow_mut();
        map.retain(|_, entry| entry.surface.is_alive());
        map.insert(
            id,
            TrackedSurfaceScale {
                surface: surface.clone(),
                fractional,
                viewport,
                fractional_120: None,
                integer_scale: initial_integer_scale.clamp(1, 4),
                applied_dest: None,
            },
        );
    });
}

/// Update the integer scale fallback from `wl_surface::scale_factor_changed`.
pub(super) fn set_integer_scale(surface: &WlSurface, factor: i32) -> bool {
    let id = surface.id();
    SURFACE_SCALES.with(|map| {
        map.borrow_mut()
            .get_mut(&id)
            .is_some_and(|entry| entry.set_integer_scale(factor))
    })
}

/// Update the fractional scale from `wp_fractional_scale_v1::preferred_scale`.
pub(super) fn set_preferred_scale(id: &ObjectId, scale_120: u32) -> bool {
    SURFACE_SCALES.with(|map| {
        map.borrow_mut()
            .get_mut(id)
            .is_some_and(|entry| entry.set_preferred_scale(scale_120))
    })
}

/// Configure `wp_viewport` / `set_buffer_scale` for `(logical_w, logical_h)`
/// and return `(physical_w, physical_h, scale_120)`.
pub(super) fn configure(surface: &WlSurface, logical_w: i32, logical_h: i32) -> (i32, i32, u32) {
    let id = surface.id();
    SURFACE_SCALES.with(|map| {
        let mut map = map.borrow_mut();
        if let Some(entry) = map.get_mut(&id) {
            entry.configure(logical_w, logical_h)
        } else {
            (logical_w.max(1), logical_h.max(1), SCALE_1X)
        }
    })
}

/// Scale a logical pixel rectangle into enclosing physical pixels.
pub(super) fn scale_rect(
    rect: aurora_text::layout::Rect,
    scale_120: u32,
    phys_w: i32,
    phys_h: i32,
) -> aurora_text::layout::Rect {
    let s = scale_120.max(1) as f32 / 120.0;
    let x = (rect.x * s).floor().clamp(0.0, phys_w as f32);
    let y = (rect.y * s).floor().clamp(0.0, phys_h as f32);
    let right = ((rect.x + rect.width) * s).ceil().clamp(x, phys_w as f32);
    let bottom = ((rect.y + rect.height) * s).ceil().clamp(y, phys_h as f32);
    aurora_text::layout::Rect::new(x, y, (right - x).max(1.0), (bottom - y).max(1.0))
}

impl Dispatch<WpFractionalScaleV1, ObjectId> for Shell {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface_id: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && set_preferred_scale(surface_id, scale)
        {
            dock::mark_needs_commit_id(surface_id);
            if let Some(launcher) = &mut state.launcher
                && &launcher.surface.wl_surface().id() == surface_id
            {
                launcher.scene_cache = None;
            }
            for output in state.fullscreen_outputs.values_mut() {
                if let Some(chip) = &mut output.chip
                    && &chip.surface.wl_surface().id() == surface_id
                {
                    chip.dirty = true;
                }
            }
            state.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_rect_covers_fractional_bounds_within_buffer() {
        let r = scale_rect(
            aurora_text::layout::Rect::new(10.0, 4.0, 20.0, 12.0),
            150,
            100,
            50,
        );
        assert_eq!(r.x, 12.0);
        assert_eq!(r.y, 5.0);
        assert_eq!(r.width, 26.0);
        assert_eq!(r.height, 15.0);
        // Clamps cleanly to physical bounds at 2x.
        let clamped = scale_rect(
            aurora_text::layout::Rect::new(40.0, 20.0, 30.0, 20.0),
            240,
            100,
            50,
        );
        assert_eq!(clamped.x, 80.0);
        assert_eq!(clamped.width, 20.0);
        assert_eq!(clamped.y, 40.0);
        assert_eq!(clamped.height, 10.0);
    }
}
