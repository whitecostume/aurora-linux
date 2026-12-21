//! Output model.
//!
//! A session can drive several displays. Each one is an `Output` global plus a
//! rectangle in the desktop coordinate space: windows and layers are placed in
//! desktop coordinates, so an arrangement like
//!
//! ```text
//! +----------------+----------------+
//! |  eDP-1 1920    |  HDMI-A-1 2560 |
//! +----------------+----------------+
//! ```
//!
//! is just two rectangles whose union is the compositable area. The backends
//! differ in how they consume that area:
//!
//! - headless and winit render the whole desktop into one image, which is also
//!   what the screenshot tests compare;
//! - DRM renders the desktop once and presents the region of each connector.
//!
//! Scale is stored per output. It is the factor between logical and physical
//! pixels: a 3840x2160 mode at scale 2 is a 1920x1080 logical rectangle. The
//! exact value is advertised through `wp_fractional_scale_v1`; protocols that
//! only know integer scales receive the ceiling.

use smithay::output::{Mode, Output, Scale as OutputScale};
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::{Logical, Point, Rectangle, Size, Transform};

/// One display, as seen by the compositor and by clients.
pub(crate) struct OutputState {
    pub output: Output,
    /// The `wl_output` global. Removing the output removes this, which is how
    /// an unplugged monitor disappears for clients without restarting. This
    /// is `None` until the output is published, and in layout-only tests.
    pub global: Option<GlobalId>,
    /// Connector name, kept for logs and the future display-settings UI.
    #[allow(dead_code)]
    pub name: String,
    /// Top-left corner in desktop coordinates.
    pub position: Point<i32, Logical>,
    /// Size the connector scans out, in physical pixels. This is the mode.
    pub mode_size: Size<i32, smithay::utils::Physical>,
    /// True when the mode is chosen by the compositor (headless, winit) rather
    /// than reported by a connector. A synthetic mode can be changed to keep
    /// the logical size constant when the scale changes; a real one cannot.
    pub synthetic_mode: bool,
    /// Size applications can use: `mode_size / scale`.
    pub logical_size: Size<i32, Logical>,
    /// Logical-to-physical factor, 1.0 by default.
    pub scale: f64,
    pub refresh_mhz: i32,
    pub transform: Transform,
    pub workspace: u32,
    pub(super) workspace_transition: Option<super::WorkspaceTransition>,
}

impl OutputState {
    pub fn new(
        output: Output,
        global: Option<GlobalId>,
        mode_size: Size<i32, smithay::utils::Physical>,
        scale: f64,
        refresh_mhz: i32,
    ) -> Self {
        let name = output.name();
        let scale = scale.clamp(0.5, 4.0);
        Self {
            position: Point::from((0, 0)),
            mode_size,
            synthetic_mode: true,
            workspace: 0,
            workspace_transition: None,
            logical_size: logical_from_mode(mode_size, scale),
            scale,
            refresh_mhz,
            transform: Transform::Normal,
            output,
            global,
            name,
        }
    }

    /// Layout-only construction for tests: a real session always has a global.
    #[cfg(test)]
    fn without_global(
        output: Output,
        mode_size: Size<i32, smithay::utils::Physical>,
        scale: f64,
        refresh_mhz: i32,
    ) -> Self {
        let name = output.name();
        let scale = scale.clamp(0.5, 4.0);
        Self {
            position: Point::from((0, 0)),
            mode_size,
            synthetic_mode: true,
            workspace: 0,
            workspace_transition: None,
            logical_size: logical_from_mode(mode_size, scale),
            scale,
            refresh_mhz,
            transform: Transform::Normal,
            output,
            global: None,
            name,
        }
    }

    /// Change the scale.
    ///
    /// A real connector keeps its mode, so the logical size shrinks or grows.
    /// A synthetic mode is resized so the logical desktop stays the same: a
    /// headless scene asking for 1.5x wants a denser framebuffer, not a
    /// smaller desktop.
    pub fn set_scale(&mut self, scale: f64) {
        let scale = scale.clamp(0.5, 4.0);
        if self.synthetic_mode {
            let logical = self.logical_size;
            self.scale = scale;
            self.mode_size = logical.to_physical_precise_round(scale);
            self.logical_size = logical_from_mode(self.mode_size, scale);
        } else {
            self.scale = scale;
            self.logical_size = logical_from_mode(self.mode_size, self.scale);
        }
    }

    /// Change the mode size (a resolution switch). The scale is unchanged.
    pub fn set_mode_size(&mut self, mode_size: Size<i32, smithay::utils::Physical>) {
        self.mode_size = mode_size;
        self.logical_size = logical_from_mode(self.mode_size, self.scale);
    }

    /// The desktop-space rectangle this output covers.
    pub fn rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.position, self.logical_size)
    }

    /// The mode currently driven on the connector.
    pub fn mode(&self) -> Mode {
        Mode {
            size: self.mode_size,
            refresh: self.refresh_mhz,
        }
    }

    /// Publish the output's state to clients. Called after any change to the
    /// rectangle, mode or scale.
    pub fn apply(&self) {
        self.output.change_current_state(
            Some(self.mode()),
            Some(self.transform),
            Some(OutputScale::Fractional(self.scale)),
            Some(self.position),
        );
        self.output.set_preferred(self.mode());
    }

    pub fn contains(&self, point: Point<f64, Logical>) -> bool {
        let rect = self.rect();
        point.x >= rect.loc.x as f64
            && point.y >= rect.loc.y as f64
            && point.x < (rect.loc.x + rect.size.w) as f64
            && point.y < (rect.loc.y + rect.size.h) as f64
    }
}

/// The whole desktop: every output plus the bounding box they cover.
pub(crate) struct OutputLayout {
    pub outputs: Vec<OutputState>,
    /// Index of the output that owns the shell panel and new windows.
    pub primary: usize,
    /// Bounding box of every output, in desktop coordinates. The origin is
    /// always (0, 0): outputs positioned at negative coordinates are moved so
    /// the desktop starts at the origin.
    pub desktop_size: Size<i32, Logical>,
}

impl OutputLayout {
    pub fn new(primary: OutputState) -> Self {
        let mut layout = Self {
            outputs: vec![primary],
            primary: 0,
            desktop_size: Size::from((0, 0)),
        };
        layout.relayout();
        layout
    }

    /// Add an output. Without an explicit position it is placed to the right of
    /// the current desktop, which is what an unconfigured second monitor gets.
    pub fn push(&mut self, mut state: OutputState, position: Option<Point<i32, Logical>>) -> usize {
        state.position = position.unwrap_or_else(|| {
            Point::from((
                self.desktop_size.w,
                self.outputs
                    .iter()
                    .map(|output| output.position.y)
                    .min()
                    .unwrap_or(0),
            ))
        });
        state.apply();
        self.outputs.push(state);
        self.relayout();
        self.outputs.len() - 1
    }

    /// Recompute the bounding box and normalise positions so the desktop
    /// origin is (0, 0). Returns true when anything moved.
    pub fn relayout(&mut self) -> bool {
        let min_x = self
            .outputs
            .iter()
            .map(|output| output.position.x)
            .min()
            .unwrap_or(0);
        let min_y = self
            .outputs
            .iter()
            .map(|output| output.position.y)
            .min()
            .unwrap_or(0);
        let moved = min_x != 0 || min_y != 0;
        if moved {
            for output in &mut self.outputs {
                output.position =
                    Point::from((output.position.x - min_x, output.position.y - min_y));
                output.apply();
            }
        }
        let width = self
            .outputs
            .iter()
            .map(|output| output.position.x + output.logical_size.w)
            .max()
            .unwrap_or(0);
        let height = self
            .outputs
            .iter()
            .map(|output| output.position.y + output.logical_size.h)
            .max()
            .unwrap_or(0);
        self.desktop_size = Size::from((width.max(1), height.max(1)));
        moved
    }

    pub fn primary(&self) -> &OutputState {
        &self.outputs[self.primary]
    }

    /// The output under a desktop-space point, if any.
    pub fn output_at(&self, point: Point<f64, Logical>) -> Option<usize> {
        self.outputs
            .iter()
            .position(|output| output.contains(point))
    }

    /// Region of the desktop (physical pixels, at `scene_scale`) that an output
    /// presents. Used by backends that render the desktop once and crop.
    pub fn output_source(
        &self,
        index: usize,
        scene_scale: f64,
    ) -> Rectangle<i32, smithay::utils::Physical> {
        let output = &self.outputs[index];
        Rectangle::new(
            output.position.to_physical_precise_round(scene_scale),
            output.logical_size.to_physical_precise_round(scene_scale),
        )
    }

    /// Index of the output whose rectangle contains `surface`, given the
    /// desktop position of the surface's top-left corner.
    /// Largest per-output scale. The shared scene is rendered at this factor,
    /// so every connector crops a region that is at least as dense as its own
    /// scan-out.
    pub fn max_scale(&self) -> f64 {
        self.outputs
            .iter()
            .map(|output| output.scale)
            .fold(1.0_f64, f64::max)
    }

    /// Fastest refresh rate across all connected outputs in mHz (fallback 60 Hz).
    /// Virtual backends pace their shared frame clock to this rate so mixed
    /// refresh arrangements (for example 60 Hz + 144 Hz) hit the fastest display.
    pub fn max_refresh_mhz(&self) -> i32 {
        self.outputs
            .iter()
            .map(|output| output.refresh_mhz)
            .filter(|&mhz| mhz > 0)
            .max()
            .unwrap_or(60_000)
    }

    /// Rounded fastest refresh rate in Hz (at least 1 Hz).
    pub fn max_refresh_hz(&self) -> u32 {
        ((self.max_refresh_mhz() as u32 + 500) / 1000).max(1)
    }

    /// Index of the output whose rectangle contains `surface`, given the
    /// desktop position of the surface's top-left corner.
    #[allow(dead_code)]
    pub fn output_for_position(&self, position: Point<i32, Logical>) -> usize {
        self.outputs
            .iter()
            .position(|output| output.contains(position.to_f64()))
            .unwrap_or(self.primary)
    }
}

/// `mode_size / scale`, rounded, never zero.
fn logical_from_mode(mode: Size<i32, smithay::utils::Physical>, scale: f64) -> Size<i32, Logical> {
    Size::from((
        ((mode.w as f64 / scale).round() as i32).max(1),
        ((mode.h as f64 / scale).round() as i32).max(1),
    ))
}

/// Size, desktop position, scale and optional refresh rate parsed from one
/// `--output` / `display.attach` entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OutputSpecParts {
    pub size: Size<i32, Logical>,
    pub position: Point<i32, Logical>,
    pub scale: f64,
    pub refresh_mhz: Option<i32>,
}

/// Parse one `--output` entry: `WIDTHxHEIGHT[+X+Y][@SCALE][~HZ]`.
pub(crate) fn parse_output_spec(value: &str) -> Option<OutputSpecParts> {
    let (rest, refresh_mhz) = match value.rsplit_once('~') {
        Some((rest, hz)) => {
            let hz = hz.parse::<u32>().ok()?;
            if !(1..=1000).contains(&hz) {
                return None;
            }
            (rest, Some((hz * 1000) as i32))
        }
        None => (value, None),
    };
    let (rest, scale) = match rest.rsplit_once('@') {
        Some((rest, scale)) => (rest, scale.parse::<f64>().ok()?),
        None => (rest, 1.0),
    };
    let (size_part, position) = match rest.split_once('+') {
        Some((size, offset)) => {
            let (x, y) = offset.split_once('+').unwrap_or((offset, "0"));
            (
                size,
                Point::from((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?)),
            )
        }
        None => (rest, Point::from((0, 0))),
    };
    let (width, height) = size_part.split_once('x')?;
    Some(OutputSpecParts {
        size: Size::from((width.parse::<i32>().ok()?, height.parse::<i32>().ok()?)),
        position,
        scale,
        refresh_mhz,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::output::{PhysicalProperties, Subpixel};

    fn output(name: &str, width: i32, height: i32) -> OutputState {
        let output = Output::new(
            name.to_string(),
            PhysicalProperties {
                size: Size::from((344, 194)),
                subpixel: Subpixel::Unknown,
                make: "Aurora".into(),
                model: "Test".into(),
            },
        );
        // The layout maths never touches the global, and creating one needs a
        // `Display`, so the tests use the constructor without it.
        OutputState::without_global(output, Size::from((width, height)), 1.0, 60_000)
    }

    #[test]
    fn single_output_fills_the_desktop() {
        let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
        assert_eq!(layout.desktop_size, Size::from((1280, 800)));
        assert_eq!(layout.primary().logical_size, Size::from((1280, 800)));
        assert!(!layout.relayout());
    }

    #[test]
    fn a_second_output_is_placed_to_the_right() {
        let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
        let index = layout.push(output("Aurora-1", 1024, 768), None);
        assert_eq!(index, 1);
        assert_eq!(layout.desktop_size, Size::from((2304, 800)));
        assert_eq!(layout.outputs[1].position, Point::from((1280, 0)));
        assert_eq!(layout.outputs[1].rect().size, Size::from((1024, 768)));
    }

    #[test]
    fn explicit_positions_are_kept_and_normalised() {
        let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
        layout.push(output("Aurora-1", 1024, 768), Some(Point::from((-1024, 0))));
        assert_eq!(layout.desktop_size, Size::from((2304, 800)));
        // The whole desktop is shifted so the leftmost output starts at 0.
        assert_eq!(layout.outputs[0].position, Point::from((1024, 0)));
        assert_eq!(layout.outputs[1].position, Point::from((0, 0)));
    }

    #[test]
    fn points_map_to_outputs() {
        let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
        layout.push(output("Aurora-1", 1024, 768), None);
        assert_eq!(layout.output_at(Point::from((100.0, 100.0))), Some(0));
        assert_eq!(layout.output_at(Point::from((1300.0, 100.0))), Some(1));
        assert_eq!(layout.output_at(Point::from((5000.0, 100.0))), None);
    }

    #[test]
    fn output_source_matches_position_and_size() {
        let mut layout = OutputLayout::new(output("Aurora-0", 1280, 800));
        layout.push(output("Aurora-1", 1024, 768), None);
        assert_eq!(
            layout.output_source(1, 1.0),
            Rectangle::new(Point::from((1280, 0)), Size::from((1024, 768)))
        );
        assert_eq!(
            layout.output_source(1, 2.0),
            Rectangle::new(Point::from((2560, 0)), Size::from((2048, 1536)))
        );
    }

    #[test]
    fn output_specs_are_parsed() {
        assert_eq!(
            parse_output_spec("1024x768"),
            Some(OutputSpecParts {
                size: Size::from((1024, 768)),
                position: Point::from((0, 0)),
                scale: 1.0,
                refresh_mhz: None,
            })
        );
        assert_eq!(
            parse_output_spec("1024x768+1280+0"),
            Some(OutputSpecParts {
                size: Size::from((1024, 768)),
                position: Point::from((1280, 0)),
                scale: 1.0,
                refresh_mhz: None,
            })
        );
        assert_eq!(
            parse_output_spec("1920x1080@1.5"),
            Some(OutputSpecParts {
                size: Size::from((1920, 1080)),
                position: Point::from((0, 0)),
                scale: 1.5,
                refresh_mhz: None,
            })
        );
        assert_eq!(
            parse_output_spec("1440x900+1440+128@2~144"),
            Some(OutputSpecParts {
                size: Size::from((1440, 900)),
                position: Point::from((1440, 128)),
                scale: 2.0,
                refresh_mhz: Some(144_000),
            })
        );
        assert_eq!(
            parse_output_spec("1440x900~120"),
            Some(OutputSpecParts {
                size: Size::from((1440, 900)),
                position: Point::from((0, 0)),
                scale: 1.0,
                refresh_mhz: Some(120_000),
            })
        );
        assert!(parse_output_spec("1280").is_none());
        assert!(parse_output_spec("1440x900~0").is_none());
        assert!(parse_output_spec("1440x900~abc").is_none());
    }

    #[test]
    fn mixed_refresh_layout_reports_fastest_virtual_clock() {
        let mut layout = OutputLayout::new(output("Aurora-0", 1440, 900));
        let mut secondary = output("Aurora-1", 1440, 900);
        secondary.refresh_mhz = 144_000;
        layout.push(secondary, None);
        assert_eq!(layout.max_refresh_mhz(), 144_000);
        assert_eq!(layout.max_refresh_hz(), 144);
    }
}
