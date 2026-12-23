//! Output scale negotiation (`wp_fractional_scale_v1` + `wp_viewporter`) and
//! exact logical-to-physical pixel rounding for retained scene snapshots.

use crate::{Rect, merge};

/// Standard Wayland fractional scale denominator (`120 == 1.0×`).
pub const SCALE_1X: u32 = 120;

/// Round a logical pixel dimension to buffer pixels at `scale_120` using the
/// Wayland `wp_fractional_scale_v1` half-up convention (`(logical * s + 60) / 120`).
pub fn physical_px(logical: i32, scale_120: u32) -> i32 {
    if logical <= 0 || scale_120 == 0 {
        return 0;
    }
    ((i64::from(logical) * i64::from(scale_120) + 60) / 120).max(1) as i32
}

/// Convert logical surface dimensions to physical buffer dimensions.
pub fn physical_size(logical_w: i32, logical_h: i32, scale_120: u32) -> (i32, i32) {
    (
        physical_px(logical_w.max(1), scale_120.max(1)),
        physical_px(logical_h.max(1), scale_120.max(1)),
    )
}

pub fn scale_factor(scale_120: u32) -> f32 {
    scale_120.max(1) as f32 / 120.0
}

/// Expand logical damage rectangles to enclosing physical pixel rectangles,
/// clipped to `(width, height)` and merged.
pub fn physical_damage(logical: &[Rect], width: i32, height: i32, scale_120: u32) -> Vec<Rect> {
    let full = Rect::new(0, 0, width.max(0), height.max(0));
    let scale = scale_factor(scale_120);
    let mut regions = Vec::new();
    for &r in logical {
        let down = |v: i32| (v as f32 * scale).floor() as i32;
        let up = |v: i32| (v as f32 * scale).ceil() as i32;
        let phys = Rect::new(down(r.left), down(r.top), up(r.right), up(r.bottom));
        if let Some(clipped) = phys.intersect(full) {
            merge(&mut regions, clipped);
        }
    }
    regions
}

#[cfg(feature = "wayland")]
mod wayland {
    use super::*;
    use wayland_client::{
        Dispatch, QueueHandle, globals::GlobalList, protocol::wl_surface::WlSurface,
    };
    use wayland_protocols::wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
            wp_fractional_scale_v1::WpFractionalScaleV1,
        },
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    };

    /// Global bindings for fractional scaling and viewporter. Both are optional
    /// so clients degrade cleanly on compositors without them.
    pub struct ScaleGlobals {
        fractional_manager: Option<WpFractionalScaleManagerV1>,
        viewporter: Option<WpViewporter>,
    }

    impl ScaleGlobals {
        pub fn bind<D>(globals: &GlobalList, qh: &QueueHandle<D>) -> Self
        where
            D: Dispatch<WpFractionalScaleManagerV1, ()> + Dispatch<WpViewporter, ()> + 'static,
        {
            Self {
                fractional_manager: globals
                    .bind::<WpFractionalScaleManagerV1, _, _>(qh, 1..=1, ())
                    .ok(),
                viewporter: globals.bind::<WpViewporter, _, _>(qh, 1..=1, ()).ok(),
            }
        }

        pub fn attach<D>(&self, surface: &WlSurface, qh: &QueueHandle<D>) -> SurfaceScale
        where
            D: Dispatch<WpFractionalScaleV1, ()> + Dispatch<WpViewport, ()> + 'static,
        {
            let fractional = self
                .fractional_manager
                .as_ref()
                .map(|m| m.get_fractional_scale(surface, qh, ()));
            let viewport = self
                .viewporter
                .as_ref()
                .map(|v| v.get_viewport(surface, qh, ()));
            SurfaceScale {
                fractional,
                viewport,
                fractional_120: None,
                integer_scale: 1,
                applied_dest: None,
            }
        }
    }

    /// Per-surface scale state. Guarantees that viewporter and `set_buffer_scale`
    /// never double-scale the same buffer across 1×, 1.25×, 1.5×, 2× outputs.
    pub struct SurfaceScale {
        fractional: Option<WpFractionalScaleV1>,
        viewport: Option<WpViewport>,
        fractional_120: Option<u32>,
        integer_scale: i32,
        applied_dest: Option<(i32, i32)>,
    }

    impl Default for SurfaceScale {
        fn default() -> Self {
            Self {
                fractional: None,
                viewport: None,
                fractional_120: None,
                integer_scale: 1,
                applied_dest: None,
            }
        }
    }

    impl SurfaceScale {
        /// Update from `wp_fractional_scale_v1::Event::PreferredScale`.
        /// Returns `true` when the effective scale changed.
        pub fn set_preferred_scale(&mut self, scale_120: u32) -> bool {
            let clamped = scale_120.clamp(60, 480);
            let old = self.scale_120();
            self.fractional_120 = Some(clamped);
            self.scale_120() != old
        }

        /// Update from `wl_surface` integer scale fallback.
        /// Returns `true` when the effective scale changed.
        pub fn set_integer_scale(&mut self, factor: i32) -> bool {
            let old = self.scale_120();
            self.integer_scale = factor.clamp(1, 4);
            self.scale_120() != old
        }

        /// Effective scale in 1/120th units. When `wp_viewporter` is unavailable
        /// we snap to the integer scale so `set_buffer_scale` stays exact.
        pub fn scale_120(&self) -> u32 {
            if self.viewport.is_some()
                && let Some(frac) = self.fractional_120
            {
                return frac;
            }
            (self.integer_scale.max(1) as u32) * SCALE_1X
        }

        pub fn factor(&self) -> f32 {
            scale_factor(self.scale_120())
        }

        /// Configure `wp_viewport` (or `set_buffer_scale` fallback) for
        /// `(logical_w, logical_h)` and return `(phys_w, phys_h, scale_120)`.
        pub fn configure_surface(
            &mut self,
            surface: &WlSurface,
            logical_w: i32,
            logical_h: i32,
        ) -> (i32, i32, u32) {
            let lw = logical_w.max(1);
            let lh = logical_h.max(1);
            let scale_120 = self.scale_120();
            if let Some(viewport) = &self.viewport {
                // Keep buffer_scale at 1 whenever viewporter defines the logical
                // destination size so fractional and HiDPI buffers never double-scale.
                surface.set_buffer_scale(1);
                if self.applied_dest != Some((lw, lh)) {
                    viewport.set_destination(lw, lh);
                    self.applied_dest = Some((lw, lh));
                }
                let (pw, ph) = physical_size(lw, lh, scale_120);
                (pw, ph, scale_120)
            } else {
                let int_scale = self.integer_scale.max(1);
                surface.set_buffer_scale(int_scale);
                (lw * int_scale, lh * int_scale, int_scale as u32 * SCALE_1X)
            }
        }
    }

    impl Drop for SurfaceScale {
        fn drop(&mut self) {
            if let Some(v) = self.viewport.take() {
                v.destroy();
            }
            if let Some(f) = self.fractional.take() {
                f.destroy();
            }
        }
    }
}

#[cfg(feature = "wayland")]
pub use wayland::{ScaleGlobals, SurfaceScale};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_sizes_match_wayland_rounding_across_standard_scales() {
        assert_eq!(physical_size(480, 320, 120), (480, 320));
        assert_eq!(physical_size(480, 320, 150), (600, 400));
        assert_eq!(physical_size(480, 320, 180), (720, 480));
        assert_eq!(physical_size(480, 320, 240), (960, 640));
        // Odd logical sizes round half-up consistently.
        assert_eq!(physical_px(33, 150), 41); // 33 * 1.25 = 41.25 -> 41
        assert_eq!(physical_px(35, 150), 44); // 35 * 1.25 = 43.75 -> 44
        assert_eq!(physical_px(33, 180), 50); // 33 * 1.50 = 49.50 -> 50
    }

    #[test]
    fn physical_damage_covers_fractional_boundaries_without_overflow() {
        let dmg = physical_damage(&[Rect::new(1, 1, 5, 5)], 10, 10, 150);
        // 1*1.25=1.25 -> floor 1; 5*1.25=6.25 -> ceil 7
        assert_eq!(dmg, [Rect::new(1, 1, 7, 7)]);
        let clipped = physical_damage(&[Rect::new(-5, -5, 100, 100)], 20, 15, 240);
        assert_eq!(clipped, [Rect::new(0, 0, 20, 15)]);
    }
}
