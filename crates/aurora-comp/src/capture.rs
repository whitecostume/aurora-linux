//! Multi-output, fractional-scale-exact screencopy geometry helpers (UF46).
//!
//! Translates `zwlr_screencopy_manager_v1` `capture_output` and
//! `capture_output_region` requests (output-local logical coordinates) into
//! exact physical source rectangles inside the compositor's shared scene
//! texture, preventing black borders or neighbour-monitor bleed on mixed-scale
//! multi-monitor layouts.

use smithay::{
    output::Output,
    reexports::wayland_server::protocol::wl_output::WlOutput,
    utils::{Buffer as BufferCoord, Point, Rectangle, Size},
};

use crate::App;

/// Build a `WindowInfo` snapshot entry including output-local logical frame
/// bounds for UF46 window-snap capture.
pub(super) fn window_info(
    state: &App,
    w: &crate::window::ManagedWindow,
    active_id: Option<u64>,
    mru_rank: Option<usize>,
) -> aurora_common::ipc::WindowInfo {
    let frame = w.frame_rect();
    let out_pos = state
        .layout
        .outputs
        .get(w.output)
        .map_or(Point::from((0, 0)), |o| o.position);
    aurora_common::ipc::WindowInfo {
        id: w.id,
        title: w.title.clone(),
        app_id: w.app_id.clone(),
        workspace: w.workspace,
        output: w.output as u32,
        active: Some(w.id) == active_id,
        minimized: w.minimized(),
        mru_rank,
        x: frame.loc.x - out_pos.x,
        y: frame.loc.y - out_pos.y,
        width: frame.size.w,
        height: frame.size.h,
    }
}

/// Resolve a Wayland `wl_output` resource to its index in `state.layout.outputs`.
pub(super) fn output_index_for_resource(state: &App, output: &WlOutput) -> usize {
    Output::from_resource(output)
        .and_then(|found| {
            state
                .layout
                .outputs
                .iter()
                .position(|entry| entry.output == found)
        })
        .unwrap_or(state.layout.primary)
}

/// Pure geometric mapping from an output's physical source rectangle and
/// logical capture region into exact clamped buffer coordinates.
pub(super) fn map_capture_region(
    output_source: Rectangle<i32, smithay::utils::Physical>,
    full_scene: Size<i32, BufferCoord>,
    scene_scale: f64,
    logical_region: Option<(i32, i32, i32, i32)>,
) -> Option<Rectangle<i32, BufferCoord>> {
    let out_left = output_source.loc.x.clamp(0, full_scene.w);
    let out_top = output_source.loc.y.clamp(0, full_scene.h);
    let out_right = output_source
        .loc
        .x
        .saturating_add(output_source.size.w)
        .clamp(out_left, full_scene.w);
    let out_bottom = output_source
        .loc
        .y
        .saturating_add(output_source.size.h)
        .clamp(out_top, full_scene.h);
    if out_right <= out_left || out_bottom <= out_top {
        return None;
    }

    let (left, top, right, bottom) = match logical_region {
        None => (out_left, out_top, out_right, out_bottom),
        Some((x, y, width, height)) => {
            if width <= 0 || height <= 0 {
                return None;
            }
            let scale = scene_scale.max(0.5);
            let px_x = (f64::from(x) * scale).round() as i32;
            let px_y = (f64::from(y) * scale).round() as i32;
            let px_r = (f64::from(x.saturating_add(width)) * scale).round() as i32;
            let px_b = (f64::from(y.saturating_add(height)) * scale).round() as i32;
            let l = out_left.saturating_add(px_x).clamp(out_left, out_right);
            let t = out_top.saturating_add(px_y).clamp(out_top, out_bottom);
            let r = out_left.saturating_add(px_r).clamp(l, out_right);
            let b = out_top.saturating_add(px_b).clamp(t, out_bottom);
            (l, t, r, b)
        }
    };

    (right > left && bottom > top).then(|| {
        Rectangle::new(
            Point::from((left, top)),
            Size::from((right - left, bottom - top)),
        )
    })
}

/// Compute the exact scene-texture buffer rectangle for a screencopy request
/// targeting `output` (whole output when `logical_region` is `None`, or an
/// output-local logical rectangle when `Some((x, y, w, h))`).
pub(super) fn screencopy_region(
    state: &App,
    output: &WlOutput,
    logical_region: Option<(i32, i32, i32, i32)>,
) -> Option<Rectangle<i32, BufferCoord>> {
    let index = output_index_for_resource(state, output);
    let scene_scale = if state.scene_scale > 0.0 {
        state.scene_scale
    } else {
        state.layout.max_scale()
    };
    let output_source = state.layout.output_source(index, scene_scale);
    let phys = state.output_size().to_physical_precise_round(scene_scale);
    let full_scene = Size::from((phys.w, phys.h));
    map_capture_region(output_source, full_scene, scene_scale, logical_region)
}

// Resolve the authenticated proxy's appd parent against kernel credentials.
// Neither the Wayland app_id nor a client-supplied window title proves identity.
fn launched_by(mut pid: i32, appd: u32) -> bool {
    if appd <= 1 {
        return false;
    }
    for _ in 0..32 {
        if pid <= 1 {
            break;
        }
        if pid as u32 == appd {
            return true;
        }
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            break;
        };
        let Some(parent) = status.lines().find_map(|s| s.strip_prefix("PPid:")) else {
            break;
        };
        let Ok(next) = parent.trim().parse() else {
            break;
        };
        pid = next;
    }
    false
}

impl App {
    pub(super) fn prepare_selection(&mut self, appd: u32) {
        use smithay::reexports::wayland_server::Resource;
        self.capture_owner = self.active_window().and_then(|w| {
            let client = w.surface().client()?;
            let pid = client.get_data::<crate::ClientState>()?.pid?;
            launched_by(pid, appd).then(|| (w.surface().clone(), std::time::Instant::now()))
        });
    }

    pub(super) fn consume_selection(&mut self, index: usize, surface: &crate::WlSurface) -> bool {
        use smithay::reexports::wayland_server::Resource;
        let Some((owner, at)) = &self.capture_owner else {
            return false;
        };
        if self.locked || at.elapsed() >= std::time::Duration::from_secs(2) || !owner.is_alive() {
            self.capture_owner = None;
            return false;
        }
        if owner == surface || owner.client() != surface.client() || owner.client().is_none() {
            return false;
        }
        // Only the next window from the original client may use the hint.
        self.capture_owner = None;
        let window = self.windows[index].xdg();
        !window.ssd && window.title.is_empty() && window.permission_scope.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_output_scales_capture_region_exactly() {
        // 1440x900 logical at 1.5x -> 2160x1350 physical.
        let src = Rectangle::new(Point::from((0, 0)), Size::from((2160, 1350)));
        let full = Size::from((2160, 1350));
        assert_eq!(
            map_capture_region(src, full, 1.5, None),
            Some(Rectangle::new(
                Point::from((0, 0)),
                Size::from((2160, 1350))
            ))
        );
        // Logical 680x420 at (380, 180) -> physical 1020x630 at (570, 270).
        assert_eq!(
            map_capture_region(src, full, 1.5, Some((380, 180, 680, 420))),
            Some(Rectangle::new(
                Point::from((570, 270)),
                Size::from((1020, 630))
            ))
        );
    }

    #[test]
    fn secondary_output_never_bleeds_into_primary_or_out_of_bounds() {
        // Mixed-scale dual outputs at shared scene_scale = 2.0:
        // Output 0: 1440x900 logical -> (0, 0) 2880x1800
        // Output 1: 1280x800 logical at x=1440 -> (2880, 0) 2560x1600
        let full = Size::from((5440, 1800));
        let out1 = Rectangle::new(Point::from((2880, 0)), Size::from((2560, 1600)));
        assert_eq!(
            map_capture_region(out1, full, 2.0, None),
            Some(Rectangle::new(
                Point::from((2880, 0)),
                Size::from((2560, 1600))
            ))
        );
        // Negative logical offset clamps strictly to Output 1's left edge (2880).
        assert_eq!(
            map_capture_region(out1, full, 2.0, Some((-50, 100, 200, 300))),
            Some(Rectangle::new(
                Point::from((2880, 200)),
                Size::from((300, 600))
            ))
        );
        // Oversized height clamps strictly to Output 1's bottom edge (1600), not 1800.
        assert_eq!(
            map_capture_region(out1, full, 2.0, Some((100, 700, 400, 500))),
            Some(Rectangle::new(
                Point::from((3080, 1400)),
                Size::from((800, 200))
            ))
        );
    }
}
