//! Shared logical layout, hit testing and Studio pointer feedback.
//! Each surface owns one Feedback. Register controls in hit-test order at
//! presentation time. Input is always in logical (untransformed) coordinates.
//! Actions, focus, drag grabs and keyboard navigation remain with the client.

use std::time::{Duration, Instant};

use aurora_common::theme::Theme;
use aurora_motion::{HoverFade, Spring, SpringConfig};
use aurora_text::{InputRect, RasterSurface, TextColor};
use smithay_client_toolkit::seat::pointer::PointerEventKind;

pub use aurora_scene::{CursorHint, NodeTransform};
pub use aurora_text::InputRect as PixelRect;
pub use aurora_text::layout::{self, Rect};

pub mod anim;
pub mod app;
pub mod cursor;
pub mod flex;
pub mod ime;
pub mod scene;
pub mod widgets;

/// Preserve the source alpha of glass and accent tokens during a fade.
pub fn fade_color(color: TextColor, opacity: f32) -> TextColor {
    let [r, g, b, a] = color.as_rgba();
    TextColor::rgba(r, g, b, (a as f32 * opacity.clamp(0., 1.)).round() as u8)
}

/// A trailing action row (.actions) with measured button widths. Drawing,
/// keyboard focus and pointer feedback use the same pixel-rounded boxes.
/// On narrow surfaces the flex solver shrinks both buttons before clipping.
pub fn action_row<const N: usize>(bounds: PixelRect, widths: [i32; N], gap: i32) -> [PixelRect; N] {
    let items = widths.map(|width| layout::Item::fixed(width as f32));
    let cells = layout::row(
        Region::from(bounds).rect(),
        layout::Edges::default(),
        gap as f32,
        &items,
        layout::Align::Stretch,
        layout::Justify::End,
    );
    std::array::from_fn(|i| {
        let cell = cells[i];
        PixelRect::new(
            cell.x as i32,
            cell.y as i32,
            cell.width as i32,
            cell.height as i32,
        )
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Region {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::from_floats(x.into(), y.into(), width.into(), height.into())
    }

    pub fn from_floats(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    pub fn intersects(&self, other: Self) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }

    pub fn clamp(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            x.clamp(self.x, self.x + self.width),
            y.clamp(self.y, self.y + self.height),
        )
    }

    pub fn clipped(self, clip: Self) -> Self {
        let x = self.x.max(clip.x);
        let y = self.y.max(clip.y);
        Self::from_floats(
            x,
            y,
            ((self.x + self.width).min(clip.x + clip.width) - x).max(0.),
            ((self.y + self.height).min(clip.y + clip.height) - y).max(0.),
        )
    }

    pub fn rect(self) -> Rect {
        Rect::new(
            self.x as f32,
            self.y as f32,
            self.width as f32,
            self.height as f32,
        )
    }

    /// Keep the specialised hover paint of a selected row, primary button
    /// or menu item, while still sharing the press spring.
    pub fn custom(self) -> Control {
        Control {
            bounds: self,
            hover: Hover::Custom,
        }
    }

    /// The widget paints its own background before drawing icons and text.
    pub fn background(self) -> Control {
        Control {
            bounds: self,
            hover: Hover::Background,
        }
    }

    pub fn dock_icon(self) -> Control {
        Control {
            bounds: self,
            hover: Hover::Dock,
        }
    }

    pub fn rounded(self, radius: f32) -> Control {
        Control {
            bounds: self,
            hover: Hover::Tint(radius),
        }
    }
}

impl From<Rect> for Region {
    fn from(r: Rect) -> Self {
        Self::from_floats(r.x.into(), r.y.into(), r.width.into(), r.height.into())
    }
}

impl From<InputRect> for Region {
    fn from(r: InputRect) -> Self {
        Self::new(r.x, r.y, r.width, r.height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
    bounds: Region,
    hover: Hover,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hover {
    Custom,
    Tint(f32),
    Background,
    Dock,
}

// Motion Spec v2 §4.3: tactile button press scales to 0.97 -> 1.0 via TACTILE.
// The 120 ms ease-out is reserved for colour.
const PRESS_SCALE: f32 = 0.97;
const FRAME: Duration = Duration::from_millis(16);

#[derive(Debug)]
struct Transition {
    control: Control,
    fade: HoverFade,
    down: Spring,
    lift: Spring,
}

impl Transition {
    fn new(control: Control) -> Self {
        Self {
            control,
            fade: HoverFade::default(),
            down: Spring::new(SpringConfig::TACTILE, 0.),
            lift: Spring::new(SpringConfig::TACTILE, 0.),
        }
    }
}

/// A sampled frame of control feedback shared by CPU and Skia painters.
pub struct ControlEffect {
    pub bounds: Region,
    pub tint: Option<(f32, TextColor)>,
    pub scale: f32,
}

#[derive(Debug, Default)]
pub struct Feedback {
    controls: Vec<Control>,
    active: Vec<Transition>,
    pointer: Option<(f64, f64)>,
    hover: Option<Control>,
    pressed: Option<Control>,
    last: Option<Instant>,
    dirty: bool,
    reduced: bool,
    sampled: bool,
}

impl Feedback {
    /// Include a component's own spring in this surface's frame request.
    pub fn request_frame(&mut self) {
        self.dirty = true;
    }

    pub fn timeout(&self, idle: Duration) -> Duration {
        if self.animating() {
            idle.min(FRAME)
        } else {
            idle
        }
    }

    pub fn animating(&self) -> bool {
        self.dirty
            || self
                .active
                .iter()
                .any(|t| !t.fade.is_settled() || !t.down.is_settled() || !t.lift.is_settled())
    }

    /// Pointer shape for the currently hovered control (UF4).
    pub fn cursor_hint(&self) -> CursorHint {
        if self.hit().is_some() {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        }
    }

    fn hit(&self) -> Option<Control> {
        let (x, y) = self.pointer?;
        self.controls
            .iter()
            .copied()
            .find(|c| c.bounds.contains(x, y))
    }

    pub fn pointer(&mut self, event: &PointerEventKind, point: (f64, f64)) {
        match event {
            PointerEventKind::Leave { .. } => {
                self.pointer = None;
                self.pressed = None;
            }
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                self.pointer = Some(point)
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                self.pointer = Some(point);
                self.pressed = self.hit();
                if let Some(c) = self.pressed {
                    self.retarget();
                    // Wayland can batch press and release before one draw.
                    // Seed a short tap so a fast click still has a return stroke.
                    if !self.reduced
                        && let Some(t) = self.active.iter_mut().find(|t| t.control == c)
                    {
                        t.down
                            .set_velocity(2. * SpringConfig::TACTILE.natural_frequency());
                    }
                    self.dirty = true;
                }
            }
            PointerEventKind::Release { button: 0x110, .. } => {
                self.pointer = Some(point);
                self.pressed = None;
            }
            _ => return,
        }
        self.retarget();
    }

    fn retarget(&mut self) {
        let hover = self.hit();
        if self.hover != hover {
            if let Some(c) = hover
                && !self.active.iter().any(|t| t.control == c)
            {
                self.active.push(Transition::new(c));
            }
            self.hover = hover;
            self.dirty = true;
        }
        for t in &mut self.active {
            let over = hover == Some(t.control);
            let animate = over && !self.reduced;
            let down = f32::from(animate && self.pressed == hover);
            if down != t.down.target() {
                self.dirty = true;
                t.down.set_target(down);
            }
            if t.control.hover != Hover::Custom {
                t.fade.retarget(over);
            }
            t.lift
                .set_target(f32::from(animate && t.control.hover == Hover::Dock));
        }
        if self.dirty && self.last.is_none() {
            self.last = Some(Instant::now());
        }
    }

    pub fn paint_background(
        &self,
        canvas: &mut RasterSurface,
        region: Region,
        radius: f32,
        color: TextColor,
    ) {
        let opacity = self.opacity(region);
        if opacity > 0. {
            let rect = region.rect();
            canvas.fill_rounded_rect(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                radius,
                fade_color(color, opacity),
            );
        }
    }

    /// Use an externally applied state (for example a keyboard selection)
    /// only when the pointer has no active transition for this control.
    pub fn hover_amount(&self, region: Region, selected: bool) -> f32 {
        self.active
            .iter()
            .find(|t| t.control.bounds == region)
            .map_or(f32::from(selected), |t| t.fade.value())
    }

    pub fn opacity(&self, region: Region) -> f32 {
        self.hover_amount(region, false)
    }

    /// Lift for the Dock icon only. The cell itself never moves.
    pub fn lift(&self, region: Region) -> f32 {
        self.active
            .iter()
            .find(|t| t.control.bounds == region)
            .map_or(0., |t| t.lift.position().clamp(0., 1.))
    }

    /// Sample before painting controls that draw their own hover layer.
    pub fn sample(&mut self, reduce_motion: bool) {
        self.sampled = true;
        let now = Instant::now();
        let dt = self
            .last
            .map_or(0., |last| now.duration_since(last).as_secs_f32());
        self.advance(dt, reduce_motion);
        self.last = self.animating().then_some(now);
    }

    pub fn paint(
        &mut self,
        canvas: &mut RasterSurface,
        theme: &Theme,
        controls: impl IntoIterator<Item = Control>,
    ) {
        for effect in self.effects(theme, controls) {
            let r = effect.bounds.rect();
            if let Some((radius, tint)) = effect.tint {
                canvas.fill_rounded_rect(r.x, r.y, r.width, r.height, radius, tint);
            }
            if effect.scale < 1.0 {
                canvas.shrink_region(r, effect.scale);
            }
        }
    }

    /// Emit GPU [`aurora_scene::Node`] hover tints and tactile press transforms
    /// for pure scene-tree painters.
    pub fn paint_nodes(
        &mut self,
        ids: &mut scene::IdGen,
        theme: &Theme,
        controls: impl IntoIterator<Item = Control>,
    ) -> Vec<scene::SceneNode> {
        let mut out = Vec::new();
        for effect in self.effects(theme, controls) {
            if let Some((radius, tint)) = effect.tint {
                let r = effect.bounds.rect();
                let mut node = scene::SceneNode::new(
                    ids.next_id(),
                    scene::SceneRect::xywh(
                        r.x.round() as i32,
                        r.y.round() as i32,
                        r.width.round() as i32,
                        r.height.round() as i32,
                    ),
                );
                node.fill = Some(scene::Fill::Solid(tint.as_rgba()));
                node.radius = radius;
                if effect.scale < 0.9995 {
                    node.transform = Some(NodeTransform::scale(effect.scale));
                }
                out.push(node);
            }
        }
        out
    }

    pub fn effects(
        &mut self,
        theme: &Theme,
        controls: impl IntoIterator<Item = Control>,
    ) -> impl Iterator<Item = ControlEffect> {
        self.controls.clear();
        self.controls.extend(
            controls
                .into_iter()
                .filter(|c| c.bounds.width > 0. && c.bounds.height > 0.),
        );
        self.active.retain(|t| self.controls.contains(&t.control));
        if self.pressed.is_some_and(|c| !self.controls.contains(&c)) {
            self.pressed = None;
        }
        self.retarget();
        // A custom background was sampled before drawing. Advancing it
        // again here could retire a transition before its last frame.
        if !self.sampled {
            self.sample(theme.reduce_motion);
        }
        self.sampled = false;

        self.active.iter().map(move |t| {
            let tint = match t.control.hover {
                Hover::Tint(radius) if t.fade.value() > 0. => {
                    let [r, g, b, _] = theme.text;
                    Some((
                        radius,
                        TextColor::rgba(r, g, b, (255. * 0.08 * t.fade.value()).round() as u8),
                    ))
                }
                _ => None,
            };
            ControlEffect {
                bounds: t.control.bounds,
                tint,
                scale: 1. - (1. - PRESS_SCALE) * t.down.position().clamp(0., 1.),
            }
        })
    }

    fn advance(&mut self, dt: f32, reduced: bool) {
        let resume = self.reduced && !reduced;
        self.reduced = reduced;
        if resume {
            // The pointer can stay over a held control while the preference
            // changes. Restore its spring targets without another input event.
            self.retarget();
        }
        self.dirty = false;
        for t in &mut self.active {
            t.fade.step(dt, reduced);
            if reduced {
                t.down.snap_to(0.);
                t.lift.snap_to(0.);
            } else {
                t.down.step(dt);
                t.lift.step(dt);
            }
        }
        self.active.retain(|t| {
            Some(t.control) == self.hover
                || t.fade.value() > 0.
                || !t.down.is_settled()
                || !t.lift.is_settled()
        });
    }
}

/// Position of a switch thumb, keyed by the action, independent of scroll
/// offsets and text reflow. A newly visible control starts at its actual
/// state, so navigating between pages never plays a toggle.
pub struct Switches<K> {
    visible: Vec<(K, Spring)>,
    previous: Vec<(K, Spring)>,
    last: Option<Instant>,
    dt: f32,
    reduced: bool,
}

impl<K: PartialEq> Default for Switches<K> {
    fn default() -> Self {
        Self {
            visible: Vec::new(),
            previous: Vec::new(),
            last: None,
            dt: 0.,
            reduced: false,
        }
    }
}

impl<K: PartialEq> Switches<K> {
    pub fn begin_frame(&mut self, reduced: bool) {
        self.previous.clear();
        std::mem::swap(&mut self.previous, &mut self.visible);
        self.reduced = reduced;
        let now = Instant::now();
        self.dt = self
            .last
            .replace(now)
            .map_or(0., |last| now.duration_since(last).as_secs_f32());
    }

    pub fn position(&mut self, key: K, on: bool) -> f32 {
        let target = f32::from(on);
        let mut spring = self
            .previous
            .iter()
            .position(|(k, _)| *k == key)
            .map(|i| self.previous.swap_remove(i).1)
            .unwrap_or_else(|| Spring::new(SpringConfig::SNAPPY, target));
        if self.reduced {
            spring.snap_to(target);
        } else if spring.target() != target {
            // The previous frame may have been idle for hours.
            spring.set_target(target);
        } else {
            spring.step(self.dt);
        }
        self.visible.push((key, spring));
        spring.position().clamp(0., 1.)
    }

    pub fn animating(&self) -> bool {
        self.visible.iter().any(|(_, s)| !s.is_settled())
    }
}

/// Studio .sw::after. The track and thumb remain independently sized at
/// increased text scales. The same bounds serve the standard and large UI.
pub fn switch_thumb(track: Region, diameter: i32, inset: i32, progress: f32) -> Region {
    let diameter = f64::from(diameter);
    let inset = f64::from(inset);
    let travel = (track.width - diameter - 2. * inset).max(0.);
    Region::from_floats(
        track.x + inset + travel * f64::from(progress.clamp(0., 1.)),
        track.y + ((track.height - diameter) * 0.5).floor(),
        diameter,
        diameter,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::Settings;

    fn button(down: bool) -> PointerEventKind {
        if down {
            PointerEventKind::Press {
                time: 0,
                button: 0x110,
                serial: 1,
            }
        } else {
            PointerEventKind::Release {
                time: 1,
                button: 0x110,
                serial: 2,
            }
        }
    }

    fn surface() -> Feedback {
        let mut result = Feedback::default();
        result.paint(
            &mut RasterSurface::new_transparent(160, 80),
            &Theme::from(&Settings::default()),
            [Region::new(10, 10, 100, 32).rounded(8.)],
        );
        result
    }

    #[test]
    fn a_batched_tap_returns_to_rest_and_stops_scheduling_frames() {
        let mut ui = surface();
        ui.pointer(&button(true), (11., 12.));
        ui.pointer(&button(false), (11., 12.));
        let idle = Duration::from_millis(100);
        assert_eq!(ui.timeout(idle), FRAME);
        ui.advance(0.04, false);
        assert!(ui.active[0].down.position() > 0.5);
        ui.advance(1., false);
        assert_eq!(ui.active[0].down.position(), 0.);
        assert_eq!(ui.timeout(idle), idle);
    }

    #[test]
    fn press_uses_original_edges_and_is_cancelled_on_leave_or_removal() {
        let mut ui = surface();
        ui.pointer(&button(true), (10., 10.));
        ui.advance(1., false);
        assert_eq!(ui.active[0].down.position(), 1.);
        ui.pointer(&PointerEventKind::Motion { time: 2 }, (110., 10.));
        ui.advance(1., false);
        assert!(ui.active.is_empty());
        ui.pointer(&PointerEventKind::Motion { time: 3 }, (10., 10.));
        assert_eq!(ui.active[0].down.target(), 1.);
        ui.pointer(&PointerEventKind::Leave { serial: 4 }, (0., 0.));
        assert_eq!(ui.pressed, None);
        ui.pointer(&button(true), (11., 12.));
        ui.paint(
            &mut RasterSurface::new_transparent(160, 80),
            &Theme::from(&Settings::default()),
            [],
        );
        assert!(ui.active.is_empty() && ui.pressed.is_none() && !ui.animating());
    }

    #[test]
    fn reduced_motion_during_press_keeps_hover_and_clears_lift() {
        let mut ui = Feedback::default();
        let region = Region::new(0, 0, 44, 44);
        ui.controls.push(region.dock_icon());
        ui.pointer(&button(true), (4., 7.));
        ui.advance(0.04, false);
        assert!(ui.lift(region) > 0.);
        ui.advance(0., true);
        assert_eq!(ui.lift(region), 0.);
        assert_eq!(ui.opacity(region), 1.);
        assert_eq!(ui.active[0].down.position(), 0.);
        assert!(!ui.animating());
    }

    #[test]
    fn sampled_reduced_motion_paint_stays_idle_under_a_held_pointer() {
        let region = Region::new(0, 0, 44, 44);
        let control = region.dock_icon();
        let mut ui = Feedback::default();
        let mut canvas = RasterSurface::new_transparent(60, 60);
        let theme = Theme::from(&Settings {
            reduce_motion: true,
            ..Settings::default()
        });
        ui.paint(&mut canvas, &theme, [control]);
        ui.pointer(&button(true), (4., 7.));

        ui.sample(true);
        ui.paint(&mut canvas, &theme, [control]);
        assert_eq!(ui.opacity(region), 1.);
        assert_eq!(ui.lift(region), 0.);
        assert!(!ui.animating());

        ui.advance(0.04, false);
        assert!(ui.lift(region) > 0.);
        assert!(ui.active[0].down.position() > 0.);
    }

    #[test]
    fn clipping_and_overlap_follow_the_frontmost_enabled_control() {
        let mut ui = Feedback::default();
        let viewport = Region::new(0, 4, 40, 18);
        let first = Region::new(3, 0, 10, 10).clipped(viewport).custom();
        assert_eq!(first.bounds, Region::new(3, 4, 10, 6));
        ui.controls.extend([first, viewport.rounded(5.)]);
        ui.pointer(&button(true), (3., 4.));
        assert_eq!(ui.pressed, Some(first));
    }

    #[test]
    fn switch_geometry_and_reversal_survive_reflow() {
        let track = Region::new(100, 20, 28, 16);
        assert_eq!(switch_thumb(track, 12, 2, 0.), Region::new(102, 22, 12, 12));
        assert_eq!(switch_thumb(track, 12, 2, 1.), Region::new(114, 22, 12, 12));
        let mut switches = Switches::default();
        switches.begin_frame(false);
        assert_eq!(switches.position(1, false), 0.);
        switches.begin_frame(false);
        assert_eq!(switches.position(1, true), 0.);
        switches.begin_frame(false);
        switches.dt = 0.05;
        let halfway = switches.position(1, true);
        assert!(halfway > 0. && halfway < 1.);
        switches.begin_frame(false);
        assert_eq!(switches.position(1, false), halfway);
        switches.begin_frame(true);
        assert_eq!(switches.position(1, false), 0.);
        assert!(!switches.animating());
    }

    #[test]
    fn shrink_stays_inside_the_control_and_preserves_the_centre() {
        let mut canvas = RasterSurface::new_transparent(120, 60);
        canvas.fill_rect(10, 10, 100, 38, TextColor::rgb(20, 25, 35));
        canvas.fill_rect(11, 11, 98, 36, TextColor::rgb(210, 210, 210));
        canvas.shrink_region(Region::new(10, 10, 100, 38).rect(), PRESS_SCALE);
        let pixels = canvas.into_pixels();
        let red = |x: usize| pixels[(29 * 120 + x) * 4];
        assert_eq!(red(9), 0);
        assert!(red(11) < 40);
        assert_eq!(red(60), 210);
        assert_eq!(red(110), 0);
    }

    #[test]
    fn action_row_retains_the_delivered_gap_and_fits_long_labels() {
        let bounds = PixelRect::new(24, 350, 512, 32);
        let [cancel, install] = action_row(bounds, [128, 128], 8);
        assert_eq!(cancel, PixelRect::new(272, 350, 128, 32));
        assert_eq!(install, PixelRect::new(408, 350, 128, 32));
        let [cancel, install] = action_row(bounds, [300, 490], 8);
        assert_eq!(cancel.x, 24);
        assert_eq!(install.x - cancel.x - cancel.width, 8);
        assert_eq!(install.x + install.width, 536);
        assert_eq!(install.height, 32);
    }
}
