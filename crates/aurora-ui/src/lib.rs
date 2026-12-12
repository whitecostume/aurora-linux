//! Shared logical layout, hit testing and Studio pointer feedback.
//! Each surface owns one Feedback. Register controls in hit-test order at
//! presentation time. Input is always in logical (untransformed) coordinates.
//! Actions, focus, drag grabs and keyboard navigation remain with the client.

use std::time::{Duration, Instant};

use aurora_common::theme::Theme;
use aurora_motion::{HoverFade, Spring, SpringConfig};
use aurora_text::{Canvas, InputRect, TextColor};
use smithay_client_toolkit::seat::pointer::PointerEventKind;

pub use aurora_text::layout::{self, Rect};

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
            (self.x + self.width).min(clip.x + clip.width) - x,
            (self.y + self.height).min(clip.y + clip.height) - y,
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
            radius: None,
            lift: false,
        }
    }

    pub fn dock_icon(self) -> Control {
        Control {
            lift: true,
            ..self.custom()
        }
    }

    pub fn rounded(self, radius: f32) -> Control {
        Control {
            bounds: self,
            radius: Some(radius),
            lift: false,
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
    radius: Option<f32>,
    lift: bool,
}

// design-spec §8.1–3. Motion uses the analytic spring even on slow frames.
// The 120 ms ease-out is reserved for colour.
const PRESS_SCALE: f32 = 0.98;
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
            down: Spring::new(SpringConfig::SNAPPY, 0.),
            lift: Spring::new(SpringConfig::SNAPPY, 0.),
        }
    }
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
                            .set_velocity(2. * SpringConfig::SNAPPY.natural_frequency());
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
            let down = f32::from(over && self.pressed == hover);
            if down != t.down.target() {
                self.dirty = true;
                t.down.set_target(down);
            }
            if t.control.radius.is_some() || t.control.lift {
                t.fade.retarget(over);
            }
            t.lift.set_target(f32::from(over && t.control.lift));
        }
        if self.dirty && self.last.is_none() {
            self.last = Some(Instant::now());
        }
    }

    pub fn opacity(&self, region: Region) -> f32 {
        self.active
            .iter()
            .find(|t| t.control.bounds == region)
            .map_or(0., |t| t.fade.value())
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
        let now = Instant::now();
        let dt = self
            .last
            .map_or(0., |last| now.duration_since(last).as_secs_f32());
        self.advance(dt, reduce_motion);
        self.last = self.animating().then_some(now);
    }

    pub fn paint(
        &mut self,
        canvas: &mut Canvas,
        theme: &Theme,
        controls: impl IntoIterator<Item = Control>,
    ) {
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
        self.sample(theme.reduce_motion);

        for t in &self.active {
            let r = t.control.bounds.rect();
            if let Some(radius) = t.control.radius
                && t.fade.value() > 0.
            {
                let [r1, g, b, _] = theme.text;
                canvas.fill_rounded_rect(
                    r.x,
                    r.y,
                    r.width,
                    r.height,
                    radius,
                    TextColor::rgba(r1, g, b, (255. * 0.08 * t.fade.value()).round() as u8),
                );
            }
            let amount = t.down.position().clamp(0., 1.);
            if amount > 0. {
                canvas.shrink_region(r, 1. - (1. - PRESS_SCALE) * amount);
            }
        }
    }

    fn advance(&mut self, dt: f32, reduced: bool) {
        self.dirty = false;
        self.reduced = reduced;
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
