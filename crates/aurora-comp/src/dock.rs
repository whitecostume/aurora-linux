//! Output-local Dock coordinates shared by edge reveal and window animations.
use super::*;

#[derive(Default)]
pub(super) struct ChromeEdgeState {
    dock: (Option<(u32, i32)>, Option<u32>),
    ribbon: (Option<u32>, Option<u32>),
}

impl App {
    pub(super) fn update_dock_edge(&mut self, location: Point<f64, Logical>) {
        // DockEdge carries the coordinate along the rail, local to this output.
        let (edge, corridor) = self
            .layout
            .output_at(location)
            .map_or((None, None), |index| {
                let area = self.layout.outputs[index].rect();
                let x = location.x - f64::from(area.loc.x);
                let y = location.y - f64::from(area.loc.y);
                use aurora_common::settings::DockPosition::*;
                let (distance, along) = match self.settings.dock.position {
                    Left => (x, y),
                    Right => (f64::from(area.size.w) - x, y),
                    Bottom => (f64::from(area.size.h) - y, x),
                };
                let output = index as u32;
                let inside = |width: f64| {
                    if self.settings.dock.position == Left {
                        distance < width
                    } else {
                        distance <= width
                    }
                };
                (
                    inside(2.0).then_some((output, along as i32)),
                    inside(f64::from(self.settings.dock.reserve())).then_some(output),
                )
            });
        if self.chrome_edges.dock != (edge, corridor) {
            self.chrome_edges.dock = (edge, corridor);
            self.send_shell_event(ShellEvent::DockEdge { edge, corridor });
        }
    }

    pub(super) fn update_ribbon_edge(&mut self, location: Point<f64, Logical>) {
        // Hot zone at the very top edge (4 logical px) to summon the hidden
        // ribbon, plus a 44 logical px corridor (32 px bar + 12 px grace) so
        // moving onto ribbon buttons keeps it revealed like macOS.
        const HOT_EDGE: f64 = 4.0;
        const CORRIDOR_MARGIN: i32 = 12;
        let (edge, corridor) = self
            .layout
            .output_at(location)
            .map_or((None, None), |index| {
                let area = self.layout.outputs[index].rect();
                let y = location.y - f64::from(area.loc.y);
                let output = index as u32;
                let corridor_h = f64::from(METRICS.topbar_h + CORRIDOR_MARGIN);
                (
                    (0.0..HOT_EDGE).contains(&y).then_some(output),
                    (0.0..corridor_h).contains(&y).then_some(output),
                )
            });
        if self.chrome_edges.ribbon != (edge, corridor) {
            self.chrome_edges.ribbon = (edge, corridor);
            self.send_shell_event(ShellEvent::RibbonEdge { edge, corridor });
        }
    }

    pub(super) fn dock_center(&self, id: u64, output_index: usize) -> Option<Point<i32, Logical>> {
        self.shell_stream.as_ref()?;
        let output = self.layout.outputs.get(output_index)?.rect();
        let target = self
            .dock_targets
            .iter()
            .find(|t| t.id == id && t.output as usize == output_index)?;
        if !(0..output.size.w).contains(&target.x) || !(0..output.size.h).contains(&target.y) {
            return None;
        }
        Some(output.loc + Point::from((target.x, target.y)))
    }
}
