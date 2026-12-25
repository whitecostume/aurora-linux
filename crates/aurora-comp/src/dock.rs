//! Output-local Dock coordinates shared by edge reveal and window animations.
use super::*;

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
        if self.dock_pointer != (edge, corridor) {
            self.dock_pointer = (edge, corridor);
            self.send_shell_event(ShellEvent::DockEdge { edge, corridor });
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
