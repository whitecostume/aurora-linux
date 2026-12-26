//! Retained client geometry and immutable render snapshots.
//! Coordinates are logical pixels until the backend chooses a buffer scale.

use aurora_common::theme::Theme;
use serde::Serialize;
use std::sync::Arc;

#[cfg(feature = "present")]
pub mod egl;
#[cfg(feature = "skia")]
pub mod raster;
pub mod scale;
#[cfg(feature = "skia")]
pub mod shm;
#[cfg(feature = "skia")]
pub mod worker;

/// Half-open bounds. Empty or inverted boxes clip the whole subtree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn xywh(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x.saturating_add(width),
            bottom: y.saturating_add(height),
        }
    }

    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    fn translated(self, x: i32, y: i32) -> Self {
        Self::new(
            self.left.saturating_add(x),
            self.top.saturating_add(y),
            self.right.saturating_add(x),
            self.bottom.saturating_add(y),
        )
    }

    fn intersect(self, other: Self) -> Option<Self> {
        let r = Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (r.left < r.right && r.top < r.bottom).then_some(r)
    }

    fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Colour stop along a CSS linear gradient (`0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub offset: f32,
    pub color: [u8; 4],
}

impl GradientStop {
    pub const fn new(offset: f32, color: [u8; 4]) -> Self {
        Self { offset, color }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Surface,
    Accent,
    AccentSoft,
    Solid([u8; 4]),
    /// CSS linear gradient measured clockwise in degrees from vertical.
    LinearGradient {
        angle_deg: f32,
        stops: Vec<GradientStop>,
    },
    /// Elliptical/circular radial gradient in normalized box coordinates.
    RadialGradient {
        center: (f32, f32),
        radii: (f32, f32),
        stops: Vec<GradientStop>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ResolvedFill {
    Solid([u8; 4]),
    LinearGradient {
        angle_deg: f32,
        stops: Vec<GradientStop>,
    },
    RadialGradient {
        center: (f32, f32),
        radii: (f32, f32),
        stops: Vec<GradientStop>,
    },
}

impl Fill {
    fn resolve(&self, theme: &Theme) -> ResolvedFill {
        match self {
            Self::Surface => ResolvedFill::Solid(theme.surface),
            Self::Accent => ResolvedFill::Solid(theme.accent),
            Self::AccentSoft => ResolvedFill::Solid(theme.accent_soft),
            Self::Solid(rgba) => ResolvedFill::Solid(*rgba),
            Self::LinearGradient { angle_deg, stops } => ResolvedFill::LinearGradient {
                angle_deg: *angle_deg,
                stops: stops.clone(),
            },
            Self::RadialGradient {
                center,
                radii,
                stops,
            } => ResolvedFill::RadialGradient {
                center: *center,
                radii: *radii,
                stops: stops.clone(),
            },
        }
    }
}

/// Open or closed vector stroke path in node-local logical coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorPath {
    pub points: Vec<(f32, f32)>,
    pub closed: bool,
    pub width: f32,
    pub color: [u8; 4],
}

/// Rounded-rect border stroke inset into the node bounds (matching CSS border).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: [u8; 4],
    pub width: f32,
    pub dashed: bool,
}

impl Stroke {
    pub const fn new(color: [u8; 4], width: f32) -> Self {
        Self {
            color,
            width,
            dashed: false,
        }
    }
}

/// Raster image or symbolic alpha mask attached to a scene node.
#[derive(Clone, Debug)]
pub enum Image {
    /// Straight-alpha RGBA8888 bitmap (e.g. PNG app icons).
    Rgba {
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
    },
    /// 8-bit alpha mask tinted with straight RGBA `tint` (symbolic icons).
    AlphaMask {
        width: u32,
        height: u32,
        alpha: Arc<[u8]>,
        tint: [u8; 4],
    },
}

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Rgba {
                    width: w1,
                    height: h1,
                    pixels: p1,
                },
                Self::Rgba {
                    width: w2,
                    height: h2,
                    pixels: p2,
                },
            ) => w1 == w2 && h1 == h2 && (Arc::ptr_eq(p1, p2) || p1.as_ref() == p2.as_ref()),
            (
                Self::AlphaMask {
                    width: w1,
                    height: h1,
                    alpha: a1,
                    tint: t1,
                },
                Self::AlphaMask {
                    width: w2,
                    height: h2,
                    alpha: a2,
                    tint: t2,
                },
            ) => {
                w1 == w2
                    && h1 == h2
                    && t1 == t2
                    && (Arc::ptr_eq(a1, a2) || a1.as_ref() == a2.as_ref())
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Pointer shape hint associated with a scene node (UF4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CursorHint {
    #[default]
    Default,
    Pointer,
    Text,
    EwResize,
    NsResize,
    NwseResize,
    NeswResize,
}

impl CursorHint {
    fn is_default(&self) -> bool {
        matches!(self, Self::Default)
    }
}

/// Optional interactive/accessibility state carried by a scene node (2.1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NodeState {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub selected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub focused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl NodeState {
    pub fn is_default(&self) -> bool {
        !self.selected
            && self.checked.is_none()
            && self.expanded.is_none()
            && !self.focused
            && self.value.is_none()
    }
}

/// Result of hit-testing a snapshot at logical coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitInfo {
    pub id: u64,
    pub name: Option<String>,
    pub cursor: CursorHint,
    pub bounds: Rect,
    pub visible: Rect,
    pub semantics: Option<Semantics>,
    pub state: NodeState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Semantics {
    pub role: String,
    pub label: String,
    pub disabled: bool,
}

impl Semantics {
    pub fn new(role: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            label: label.into(),
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[cfg(feature = "skia")]
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub style: aurora_text::TextStyle,
    /// Explicit straight RGBA color; `None` resolves to `Theme::text`.
    pub color: Option<[u8; 4]>,
    pub align: TextAlign,
    pub max_lines: Option<usize>,
    pub vertical_center: bool,
    /// Layout computed an intrinsic line width before snapping logical edges.
    pub intrinsic_line: bool,
}

#[cfg(feature = "skia")]
impl Label {
    pub fn new(text: impl Into<String>, style: aurora_text::TextStyle) -> Self {
        Self {
            text: text.into(),
            style,
            color: None,
            align: TextAlign::Left,
            max_lines: None,
            vertical_center: false,
            intrinsic_line: false,
        }
    }

    /// Two snapped edges can lose up to one logical pixel of inline advance.
    /// Allow shaping to keep the last glyph, retaining the original paint clip.
    pub fn paragraph_width(&self, width: f32) -> f32 {
        width.max(1.) + if self.intrinsic_line { 1. } else { 0. }
    }

    pub fn color(mut self, rgba: [u8; 4]) -> Self {
        self.color = Some(rgba);
        self
    }

    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    pub fn single_line(mut self) -> Self {
        self.max_lines = Some(1);
        self
    }

    pub fn max_lines(mut self, lines: usize) -> Self {
        self.max_lines = Some(lines.max(1));
        self
    }

    pub fn vertical_center(mut self) -> Self {
        self.vertical_center = true;
        self
    }
}

/// Subpixel 2D affine transform applied around a node's normalized pivot point.
///
/// Matches CSS `transform: translate(...) rotate(...) scale(...)` with
/// `transform-origin: (origin_x, origin_y)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct NodeTransform {
    /// Horizontal subpixel offset in logical pixels.
    pub translate_x: f32,
    /// Vertical subpixel offset in logical pixels.
    pub translate_y: f32,
    /// Horizontal scale factor (`1.0` = identity).
    pub scale_x: f32,
    /// Vertical scale factor (`1.0` = identity).
    pub scale_y: f32,
    /// Clockwise rotation in degrees around the pivot.
    pub rotation_deg: f32,
    /// Normalized pivot X inside the node's bounds (`0.5` = center).
    pub origin_x: f32,
    /// Normalized pivot Y inside the node's bounds (`0.5` = center).
    pub origin_y: f32,
}

impl Default for NodeTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl NodeTransform {
    pub const IDENTITY: Self = Self {
        translate_x: 0.0,
        translate_y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        rotation_deg: 0.0,
        origin_x: 0.5,
        origin_y: 0.5,
    };

    pub const fn translate(dx: f32, dy: f32) -> Self {
        Self {
            translate_x: dx,
            translate_y: dy,
            ..Self::IDENTITY
        }
    }

    pub const fn scale(s: f32) -> Self {
        Self {
            scale_x: s,
            scale_y: s,
            ..Self::IDENTITY
        }
    }

    pub const fn scale_xy(sx: f32, sy: f32) -> Self {
        Self {
            scale_x: sx,
            scale_y: sy,
            ..Self::IDENTITY
        }
    }

    pub const fn rotate(deg: f32) -> Self {
        Self {
            rotation_deg: deg,
            ..Self::IDENTITY
        }
    }

    pub const fn with_translate(mut self, dx: f32, dy: f32) -> Self {
        self.translate_x = dx;
        self.translate_y = dy;
        self
    }

    pub const fn with_scale(mut self, s: f32) -> Self {
        self.scale_x = s;
        self.scale_y = s;
        self
    }

    pub const fn with_scale_xy(mut self, sx: f32, sy: f32) -> Self {
        self.scale_x = sx;
        self.scale_y = sy;
        self
    }

    pub const fn with_rotation(mut self, deg: f32) -> Self {
        self.rotation_deg = deg;
        self
    }

    pub const fn with_origin(mut self, ox: f32, oy: f32) -> Self {
        self.origin_x = ox;
        self.origin_y = oy;
        self
    }

    pub fn is_identity(self) -> bool {
        self.translate_x == 0.0
            && self.translate_y == 0.0
            && self.scale_x == 1.0
            && self.scale_y == 1.0
            && self.rotation_deg == 0.0
    }

    /// Pivot point in logical coordinates for `bounds`.
    pub fn pivot_in(self, bounds: Rect) -> (f32, f32) {
        (
            bounds.left as f32 + bounds.width() as f32 * self.origin_x,
            bounds.top as f32 + bounds.height() as f32 * self.origin_y,
        )
    }

    fn to_affine(self, bounds: Rect) -> Affine2D {
        let (px, py) = self.pivot_in(bounds);
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let sx = self.scale_x;
        let sy = self.scale_y;
        // M = T(px + tx, py + ty) * R(deg) * S(sx, sy) * T(-px, -py)
        let a = cos * sx;
        let b = -sin * sy;
        let c = sin * sx;
        let d = cos * sy;
        let tx = px + self.translate_x - (a * px + b * py);
        let ty = py + self.translate_y - (c * px + d * py);
        Affine2D { a, b, c, d, tx, ty }
    }

    /// Map a point in parent space back into this node's untransformed local
    /// space for accurate hit testing during animations.
    pub fn inverse_point(self, bounds: Rect, x: f32, y: f32) -> Option<(f32, f32)> {
        self.to_affine(bounds).inverse_point(x, y)
    }

    /// Conservative integer bounding box of `bounds` after applying `self`
    /// (outset by 1 px for anti-aliasing).
    pub fn transformed_aabb(self, bounds: Rect) -> Rect {
        self.to_affine(bounds).transform_rect_aabb(bounds)
    }
}

/// 2×3 affine matrix `[a b tx; c d ty]` used internally for nested transform
/// damage bounds and inverse hit testing.
#[derive(Clone, Copy, Debug)]
struct Affine2D {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    tx: f32,
    ty: f32,
}

impl Affine2D {
    fn concat(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.b * rhs.c,
            b: self.a * rhs.b + self.b * rhs.d,
            c: self.c * rhs.a + self.d * rhs.c,
            d: self.c * rhs.b + self.d * rhs.d,
            tx: self.a * rhs.tx + self.b * rhs.ty + self.tx,
            ty: self.c * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    fn map_point(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.b * y + self.tx,
            self.c * x + self.d * y + self.ty,
        )
    }

    fn inverse_point(self, x: f32, y: f32) -> Option<(f32, f32)> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-6 {
            return None;
        }
        let inv = 1.0 / det;
        let dx = x - self.tx;
        let dy = y - self.ty;
        Some((
            (self.d * dx - self.b * dy) * inv,
            (-self.c * dx + self.a * dy) * inv,
        ))
    }

    fn transform_rect_aabb(self, rect: Rect) -> Rect {
        let corners = [
            self.map_point(rect.left as f32, rect.top as f32),
            self.map_point(rect.right as f32, rect.top as f32),
            self.map_point(rect.left as f32, rect.bottom as f32),
            self.map_point(rect.right as f32, rect.bottom as f32),
        ];
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for (x, y) in corners {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        // Outset by 1 logical pixel to cover anti-aliased edges during subpixel motion.
        Rect::new(
            (min_x.floor() as i32).saturating_sub(1),
            (min_y.floor() as i32).saturating_sub(1),
            (max_x.ceil() as i32).saturating_add(1),
            (max_y.ceil() as i32).saturating_add(1),
        )
    }
}

pub struct Node {
    #[cfg(feature = "skia")]
    pub label: Option<Label>,
    pub id: u64,
    /// Optional stable semantic target name exported into layout JSON (A3 & visual comparison).
    pub name: Option<String>,
    /// Relative to the parent's original origin, even when partially clipped.
    pub bounds: Rect,
    pub fill: Option<Fill>,
    pub radius: f32,
    pub stroke: Option<Stroke>,
    pub path: Option<VectorPath>,
    pub image: Option<Image>,
    pub opacity: f32,
    /// Optional subpixel 2D transform applied to this node and its subtree.
    pub transform: Option<NodeTransform>,
    pub clip_children: bool,
    pub interactive: bool,
    pub cursor: CursorHint,
    pub semantics: Option<Semantics>,
    pub state: NodeState,
    pub children: Vec<Node>,
}

impl Node {
    pub fn new(id: u64, bounds: Rect) -> Self {
        Self {
            id,
            name: None,
            #[cfg(feature = "skia")]
            label: None,
            bounds,
            fill: None,
            radius: 0.0,
            stroke: None,
            path: None,
            image: None,
            opacity: 1.0,
            transform: None,
            clip_children: false,
            interactive: false,
            cursor: CursorHint::Default,
            semantics: None,
            state: NodeState::default(),
            children: Vec::new(),
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn with_transform(mut self, transform: NodeTransform) -> Self {
        self.transform = (!transform.is_identity()).then_some(transform);
        self
    }

    pub fn with_cursor(mut self, cursor: CursorHint) -> Self {
        self.cursor = cursor;
        self
    }

    pub fn with_state(mut self, state: NodeState) -> Self {
        self.state = state;
        self
    }

    pub fn with_semantics(mut self, semantics: Semantics) -> Self {
        self.semantics = Some(semantics);
        self
    }

    pub fn with_interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    pub fn snapshot(&self, theme: &Theme) -> Snapshot {
        Snapshot(self.record(theme, (0, 0), self.bounds, self.bounds, None))
    }

    fn record(
        &self,
        theme: &Theme,
        origin: (i32, i32),
        clip: Rect,
        root_bounds: Rect,
        parent_affine: Option<Affine2D>,
    ) -> Branch {
        let bounds = self.bounds.translated(origin.0, origin.1);
        let transform = self.transform.filter(|t| !t.is_identity());
        let world_affine = match (parent_affine, transform) {
            (Some(p), Some(t)) => Some(p.concat(t.to_affine(bounds))),
            (Some(p), None) => Some(p),
            (None, Some(t)) => Some(t.to_affine(bounds)),
            (None, None) => None,
        };
        let (visible, damage_rect) = if let Some(affine) = world_affine {
            let local_visible = if transform.is_some() || self.clip_children {
                bounds
            } else {
                bounds.intersect(clip).unwrap_or(bounds)
            };
            let screen = affine.transform_rect_aabb(local_visible);
            let damage = screen.intersect(root_bounds)?;
            (local_visible, damage)
        } else {
            let visible = bounds.intersect(clip)?;
            (visible, visible)
        };
        let fill = self.fill.as_ref().map(|fill| fill.resolve(theme));
        let color = match &fill {
            Some(ResolvedFill::Solid(rgba)) => Some(*rgba),
            _ => None,
        };
        let disabled = self.semantics.as_ref().is_some_and(|s| s.disabled);
        let interactive = self.interactive && !disabled;
        let cursor = if disabled {
            CursorHint::Default
        } else if self.cursor != CursorHint::Default {
            self.cursor
        } else if interactive {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        };
        Some(Arc::new(Item {
            id: self.id,
            name: self.name.clone(),
            bounds,
            visible,
            damage_rect,
            color,
            fill,
            radius: self.radius.max(0.0),
            stroke: self.stroke,
            path: self.path.clone(),
            image: self.image.clone(),
            opacity: self.opacity.clamp(0.0, 1.0),
            transform,
            clip_children: self.clip_children,
            interactive,
            cursor,
            semantics: self.semantics.clone(),
            state: self.state.clone(),
            #[cfg(feature = "skia")]
            label: self.label.clone().map(|l| {
                let c = l.color.unwrap_or(theme.text);
                (l, c)
            }),
            children: self
                .children
                .iter()
                .map(|child| {
                    child.record(
                        theme,
                        (bounds.left, bounds.top),
                        visible,
                        root_bounds,
                        world_affine,
                    )
                })
                .collect(),
        }))
    }
}

// Keep empty slots for fully clipped children so edit paths remain stable.
type Branch = Option<Arc<Item>>;

#[derive(Clone, Serialize)]
struct Item {
    id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    bounds: Rect,
    visible: Rect,
    #[serde(skip)]
    damage_rect: Rect,
    color: Option<[u8; 4]>,
    #[serde(skip)]
    fill: Option<ResolvedFill>,
    #[serde(skip)]
    radius: f32,
    #[serde(skip)]
    stroke: Option<Stroke>,
    #[serde(skip)]
    path: Option<VectorPath>,
    #[serde(skip)]
    image: Option<Image>,
    #[serde(skip)]
    opacity: f32,
    #[serde(skip)]
    transform: Option<NodeTransform>,
    #[serde(skip)]
    clip_children: bool,
    interactive: bool,
    #[serde(skip_serializing_if = "CursorHint::is_default")]
    cursor: CursorHint,
    semantics: Option<Semantics>,
    #[serde(skip_serializing_if = "NodeState::is_default")]
    state: NodeState,
    #[cfg(feature = "skia")]
    #[serde(skip)]
    label: Option<(Label, [u8; 4])>,
    #[serde(skip)]
    children: Vec<Branch>,
}

impl Item {
    fn visit<'a>(&'a self, f: &mut impl FnMut(&'a Self)) {
        f(self);
        for child in self.children.iter().flatten() {
            child.visit(f);
        }
    }

    fn hit_info_f(&self, x: f32, y: f32) -> Option<HitInfo> {
        let (lx, ly) = if let Some(t) = self.transform {
            t.inverse_point(self.bounds, x, y)?
        } else {
            (x, y)
        };
        if !self.visible.contains(lx.floor() as i32, ly.floor() as i32) {
            return None;
        }
        self.children
            .iter()
            .rev()
            .flatten()
            .find_map(|i| i.hit_info_f(lx, ly))
            .or_else(|| {
                self.interactive.then(|| HitInfo {
                    id: self.id,
                    name: self.name.clone(),
                    cursor: self.cursor,
                    bounds: self.bounds,
                    visible: self.damage_rect,
                    semantics: self.semantics.clone(),
                    state: self.state.clone(),
                })
            })
    }

    fn cursor_at_f(&self, x: f32, y: f32) -> Option<CursorHint> {
        let (lx, ly) = if let Some(t) = self.transform {
            t.inverse_point(self.bounds, x, y)?
        } else {
            (x, y)
        };
        if !self.visible.contains(lx.floor() as i32, ly.floor() as i32) {
            return None;
        }
        if let Some(c) = self
            .children
            .iter()
            .rev()
            .flatten()
            .find_map(|i| i.cursor_at_f(lx, ly))
        {
            return Some(c);
        }
        if self.cursor != CursorHint::Default {
            return Some(self.cursor);
        }
        self.interactive.then_some(CursorHint::Pointer)
    }

    fn is_painted(&self) -> bool {
        let base = self.fill.is_some()
            || self.stroke.is_some()
            || self.path.is_some()
            || self.image.is_some();
        #[cfg(feature = "skia")]
        let base = base || self.label.is_some();
        base
    }

    fn is_opaque_rect(&self) -> bool {
        self.opacity >= 1.0
            && self.transform.is_none()
            && self.radius <= 0.0
            && matches!(self.fill, Some(ResolvedFill::Solid([_, _, _, 255])))
    }
}

#[derive(Clone)]
pub struct Snapshot(Branch);

impl Snapshot {
    pub fn layout_json(&self) -> serde_json::Result<String> {
        let mut items = Vec::new();
        if let Some(root) = &self.0 {
            root.visit(&mut |i| items.push(i));
        }
        serde_json::to_string(&items)
    }

    pub fn bounds(&self) -> Option<Rect> {
        self.0.as_ref().map(|root| root.bounds)
    }

    pub fn find_by_name(&self, name: &str) -> Option<Rect> {
        let mut found = None;
        if let Some(root) = &self.0 {
            root.visit(&mut |item| {
                if found.is_none() && item.name.as_deref() == Some(name) {
                    found = Some(item.visible);
                }
            });
        }
        found
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        self.hit_info(x, y).map(|info| info.id)
    }

    pub fn hit_info(&self, x: i32, y: i32) -> Option<HitInfo> {
        self.0.as_ref()?.hit_info_f(x as f32, y as f32)
    }

    pub fn cursor_at(&self, x: i32, y: i32) -> CursorHint {
        self.0
            .as_ref()
            .and_then(|root| root.cursor_at_f(x as f32, y as f32))
            .unwrap_or(CursorHint::Default)
    }

    pub fn is_same(&self, previous: &Self) -> bool {
        self.damage_since(previous).is_empty()
    }

    /// Compute merged logical damage rectangles from `previous` to `self`,
    /// culling regions completely covered by unchanged opaque frontmost nodes.
    pub fn damage_since(&self, previous: &Self) -> Vec<Rect> {
        let mut raw_damage = Vec::new();
        let mut opaque_occluders = Vec::new();
        let mut order = 0usize;
        compare(
            &self.0,
            &previous.0,
            &mut order,
            &mut raw_damage,
            &mut opaque_occluders,
        );
        let mut merged = Vec::new();
        for (idx, rect) in raw_damage {
            let mut pieces = vec![rect];
            for &(occ_idx, occ_rect) in &opaque_occluders {
                if occ_idx <= idx {
                    continue;
                }
                let mut next = Vec::with_capacity(pieces.len());
                for piece in pieces {
                    subtract_rect(piece, occ_rect, &mut next);
                }
                pieces = next;
                if pieces.is_empty() {
                    break;
                }
            }
            for piece in pieces {
                merge(&mut merged, piece);
            }
        }
        merged
    }
}

fn compare(
    a: &Branch,
    b: &Branch,
    order: &mut usize,
    damage: &mut Vec<(usize, Rect)>,
    occluders: &mut Vec<(usize, Rect)>,
) {
    let idx = *order;
    *order += 1;
    let (Some(a), Some(b)) = (a, b) else {
        if let Some(item) = a.as_ref().or(b.as_ref()) {
            damage.push((idx, item.damage_rect));
        }
        return;
    };
    if Arc::ptr_eq(a, b) {
        collect_opaque(a, order, occluders);
        return;
    }
    let subtree_changed = a.opacity != b.opacity
        || a.transform != b.transform
        || (a.clip_children != b.clip_children
            || (a.clip_children && (a.radius != b.radius || a.bounds != b.bounds)));
    if subtree_changed {
        damage.push((idx, a.damage_rect));
        damage.push((idx, b.damage_rect));
        return;
    }
    let geometry_changed =
        a.bounds != b.bounds || a.visible != b.visible || a.damage_rect != b.damage_rect;
    let changed = a.fill != b.fill
        || a.radius != b.radius
        || a.stroke != b.stroke
        || a.path != b.path
        || a.image != b.image
        || ((a.fill.is_some() || a.stroke.is_some() || a.path.is_some() || a.image.is_some())
            && geometry_changed);
    #[cfg(feature = "skia")]
    let changed = changed || a.label != b.label || (a.label.is_some() && geometry_changed);
    if changed {
        for item in [a, b] {
            if item.is_painted() {
                damage.push((idx, item.damage_rect));
            }
        }
    } else if a.is_opaque_rect() && b.is_opaque_rect() && a.damage_rect == b.damage_rect {
        occluders.push((idx, a.damage_rect));
    }
    for i in 0..a.children.len().max(b.children.len()) {
        compare(
            a.children.get(i).unwrap_or(&None),
            b.children.get(i).unwrap_or(&None),
            order,
            damage,
            occluders,
        );
    }
}

fn collect_opaque(item: &Item, order: &mut usize, occluders: &mut Vec<(usize, Rect)>) {
    let idx = *order;
    *order += 1;
    if item.is_opaque_rect() {
        occluders.push((idx, item.visible));
    }
    for child in item.children.iter().flatten() {
        collect_opaque(child, order, occluders);
    }
}

fn subtract_rect(rect: Rect, occluder: Rect, out: &mut Vec<Rect>) {
    let Some(cut) = rect.intersect(occluder) else {
        out.push(rect);
        return;
    };
    if cut == rect {
        return;
    }
    // Top strip
    if rect.top < cut.top {
        out.push(Rect::new(rect.left, rect.top, rect.right, cut.top));
    }
    // Bottom strip
    if cut.bottom < rect.bottom {
        out.push(Rect::new(rect.left, cut.bottom, rect.right, rect.bottom));
    }
    // Left strip
    if rect.left < cut.left {
        out.push(Rect::new(rect.left, cut.top, cut.left, cut.bottom));
    }
    // Right strip
    if cut.right < rect.right {
        out.push(Rect::new(cut.right, cut.top, rect.right, cut.bottom));
    }
}

/// UI-thread owner. Snapshots can outlive any edit, including buffers still
/// attached to the compositor. Only the edited subtree is re-recorded.
pub struct Scene {
    root: Node,
    theme: Theme,
    snapshot: Snapshot,
}

impl Scene {
    pub fn new(root: Node, theme: Theme) -> Self {
        let snapshot = root.snapshot(&theme);
        Self {
            root,
            theme,
            snapshot,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.clone()
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if theme != self.theme {
            self.theme = theme;
            self.snapshot = self.root.snapshot(&theme);
        }
    }

    /// Child indices relative to the root. An empty path replaces the root.
    pub fn edit(&mut self, path: &[usize], f: impl FnOnce(&mut Node)) -> Result<(), &'static str> {
        let root_bounds = self.root.bounds;
        let mut node = &mut self.root;
        let mut branch = Some(&mut self.snapshot.0);
        let mut parent = None;
        let mut parent_affine: Option<Affine2D> = None;
        for &index in path {
            node = node.children.get_mut(index).ok_or("invalid scene path")?;
            branch = branch.and_then(|slot| {
                let p = Arc::make_mut(slot.as_mut()?);
                if let Some(t) = p.transform {
                    let local = t.to_affine(p.bounds);
                    parent_affine = Some(match parent_affine {
                        Some(prev) => prev.concat(local),
                        None => local,
                    });
                }
                parent = Some(((p.bounds.left, p.bounds.top), p.visible));
                p.children.get_mut(index)
            });
        }
        f(node);
        let root_bounds = if path.is_empty() {
            node.bounds
        } else {
            root_bounds
        };
        if let Some(branch) = branch {
            let (origin, clip) = parent.unwrap_or(((0, 0), node.bounds));
            *branch = node.record(&self.theme, origin, clip, root_bounds, parent_affine);
        }
        Ok(())
    }
}

// Restart after expanding a box: its union may now intersect an earlier box.
fn merge(regions: &mut Vec<Rect>, mut rect: Rect) {
    while let Some(i) = regions.iter().position(|r| r.intersect(rect).is_some()) {
        let other = regions.swap_remove(i);
        rect = Rect::new(
            rect.left.min(other.left),
            rect.top.min(other.top),
            rect.right.max(other.right),
            rect.bottom.max(other.bottom),
        );
    }
    regions.push(rect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::Settings;

    #[test]
    fn clipped_parent_preserves_child_origin_and_frontmost_hit() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(1, Rect::new(10, 20, 100, 100));
        root.interactive = true;
        let mut parent = Node::new(2, Rect::new(-10, 0, 30, 30));
        let mut child = Node::new(3, Rect::new(5, 5, 20, 50));
        child.interactive = true;
        parent.children.push(child);
        root.children.push(parent);
        let snapshot = root.snapshot(&theme);
        let layout: serde_json::Value =
            serde_json::from_str(&snapshot.layout_json().unwrap()).unwrap();
        assert_eq!(layout[2]["bounds"]["left"], 5);
        assert_eq!(layout[2]["visible"]["left"], 10);
        assert_eq!(snapshot.hit_test(9, 25), None);
        assert_eq!(snapshot.hit_test(10, 25), Some(3));
        assert_eq!(snapshot.hit_test(20, 25), Some(1));
        assert_eq!(snapshot.hit_test(10, 50), Some(1));
        root.children[0].children[0].semantics = Some(Semantics {
            role: "button".into(),
            label: "Test".into(),
            disabled: true,
        });
        let disabled = root.snapshot(&theme);
        assert_eq!(disabled.hit_test(10, 25), Some(1));
        assert!(disabled.damage_since(&snapshot).is_empty());
    }

    #[test]
    fn edit_shares_clean_siblings_and_preserves_old_buffers() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::new(10, 10, 100, 100));
        root.children.push(Node::new(1, Rect::new(0, 0, 19, 19)));
        root.children.push(Node::new(2, Rect::new(20, 20, 40, 40)));
        let mut scene = Scene::new(root, theme);
        let old = scene.snapshot();
        scene.edit(&[1], |n| n.fill = Some(Fill::Accent)).unwrap();
        let new = scene.snapshot();
        assert!(Arc::ptr_eq(
            old.0.as_ref().unwrap().children[0].as_ref().unwrap(),
            new.0.as_ref().unwrap().children[0].as_ref().unwrap()
        ));
        assert_eq!(new.damage_since(&old), [Rect::new(30, 30, 50, 50)]);
        assert!(scene.edit(&[9], |_| panic!()).is_err());
        scene
            .edit(&[1], |n| n.bounds = Rect::new(120, 120, 150, 150))
            .unwrap();
        assert_eq!(
            scene.snapshot().damage_since(&new),
            [Rect::new(30, 30, 50, 50)]
        );
    }

    #[test]
    fn moved_and_removed_nodes_damage_both_extents() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(1, Rect::new(0, 0, 10, 10));
        root.fill = Some(Fill::Surface);
        let a = root.snapshot(&theme);
        root.bounds = Rect::new(5, 5, 15, 15);
        let b = root.snapshot(&theme);
        assert_eq!(b.damage_since(&a), [Rect::new(0, 0, 15, 15)]);
        root.bounds = Rect::new(20, 5, 30, 15);
        assert_eq!(root.snapshot(&theme).damage_since(&b).len(), 2);
        root.fill = None;
        assert_eq!(
            root.snapshot(&theme).damage_since(&b),
            [Rect::new(5, 5, 15, 15)]
        );
    }

    #[test]
    fn gradient_stroke_image_and_opacity_edits_emit_exact_damage() {
        let theme = Theme::from(&Settings::default());
        let icon: Arc<[u8]> = Arc::from(vec![255u8; 16]);
        let mut root = Node::new(0, Rect::xywh(0, 0, 200, 200));
        let mut card = Node::new(1, Rect::xywh(10, 20, 80, 40));
        card.radius = 12.0;
        card.fill = Some(Fill::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 255]),
                GradientStop::new(1.0, [0x8B, 0x5C, 0xF6, 255]),
            ],
        });
        card.stroke = Some(Stroke::new([255, 255, 255, 32], 1.0));
        card.image = Some(Image::AlphaMask {
            width: 4,
            height: 4,
            alpha: Arc::clone(&icon),
            tint: [255, 255, 255, 255],
        });
        root.children.push(card);
        let mut scene = Scene::new(root, theme);
        let s0 = scene.snapshot();
        // Sharing the exact same Arc mask produces zero damage.
        scene
            .edit(&[0], |n| {
                n.image = Some(Image::AlphaMask {
                    width: 4,
                    height: 4,
                    alpha: Arc::clone(&icon),
                    tint: [255, 255, 255, 255],
                });
            })
            .unwrap();
        assert!(scene.snapshot().damage_since(&s0).is_empty());

        // Changing stroke color damages only the card.
        scene
            .edit(&[0], |n| {
                n.stroke = Some(Stroke::new([34, 197, 138, 255], 2.0))
            })
            .unwrap();
        let s1 = scene.snapshot();
        assert_eq!(s1.damage_since(&s0), [Rect::xywh(10, 20, 80, 40)]);

        // Changing opacity damages the subtree bounds.
        scene.edit(&[0], |n| n.opacity = 0.5).unwrap();
        assert_eq!(
            scene.snapshot().damage_since(&s1),
            [Rect::xywh(10, 20, 80, 40)]
        );
    }

    #[test]
    fn occluded_damage_is_culled_by_unchanged_opaque_frontmost_nodes() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 200, 200));
        root.fill = Some(Fill::Surface);
        let mut back = Node::new(1, Rect::xywh(20, 20, 60, 60));
        back.fill = Some(Fill::Solid([10, 20, 30, 255]));
        let mut cover = Node::new(2, Rect::xywh(10, 10, 100, 100));
        cover.fill = Some(Fill::Solid([40, 50, 60, 255]));
        root.children = vec![back, cover];
        let mut scene = Scene::new(root, theme);
        let s0 = scene.snapshot();

        // Editing the completely covered back node produces zero visible damage.
        scene
            .edit(&[0], |n| n.fill = Some(Fill::Solid([200, 10, 10, 255])))
            .unwrap();
        let s1 = scene.snapshot();
        assert!(s1.damage_since(&s0).is_empty());

        // Extending the back node outside the cover damages only the exposed strip.
        scene
            .edit(&[0], |n| n.bounds = Rect::xywh(20, 20, 120, 60))
            .unwrap();
        let s2 = scene.snapshot();
        assert_eq!(s2.damage_since(&s1), [Rect::new(110, 20, 140, 80)]);
    }

    #[test]
    fn hit_info_exports_name_cursor_and_state_and_disables_pointer_when_disabled() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 200, 100));
        let btn = Node::new(1, Rect::xywh(10, 10, 80, 30))
            .with_name("action.open")
            .with_interactive(true)
            .with_semantics(Semantics::new("button", "Open"))
            .with_state(NodeState {
                focused: true,
                ..NodeState::default()
            });
        let input = Node::new(2, Rect::xywh(100, 10, 80, 30))
            .with_name("input.path")
            .with_interactive(true)
            .with_cursor(CursorHint::Text);
        let disabled_btn = Node::new(3, Rect::xywh(10, 50, 80, 30))
            .with_interactive(true)
            .with_cursor(CursorHint::Pointer)
            .with_semantics(Semantics::new("button", "Disabled").disabled(true));
        root.children = vec![btn, input, disabled_btn];
        let snap = root.snapshot(&theme);

        let info = snap.hit_info(20, 20).unwrap();
        assert_eq!(info.id, 1);
        assert_eq!(info.name.as_deref(), Some("action.open"));
        assert_eq!(info.cursor, CursorHint::Pointer);
        assert!(info.state.focused);
        assert_eq!(snap.cursor_at(110, 20), CursorHint::Text);
        assert_eq!(snap.cursor_at(20, 60), CursorHint::Default);
        assert_eq!(
            snap.find_by_name("input.path"),
            Some(Rect::xywh(100, 10, 80, 30))
        );
        let json: serde_json::Value = serde_json::from_str(&snap.layout_json().unwrap()).unwrap();
        assert_eq!(json[1]["name"], "action.open");
        assert_eq!(json[1]["cursor"], "pointer");
        assert_eq!(json[1]["state"]["focused"], true);
    }

    #[test]
    fn transformed_nodes_emit_screen_space_damage_and_inverse_hit_test() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 200, 100));
        let mut btn = Node::new(1, Rect::xywh(10, 10, 40, 20))
            .with_name("slide.btn")
            .with_interactive(true)
            .with_transform(NodeTransform::translate(50.0, 20.0));
        btn.fill = Some(Fill::Solid([255, 0, 0, 255]));
        root.children = vec![btn];
        let snap1 = root.snapshot(&theme);

        // Button visually sits at (60..100, 30..50); old position (15, 15) must miss.
        assert_eq!(snap1.hit_test(15, 15), None);
        assert_eq!(snap1.hit_test(75, 40), Some(1));

        // Moving transform from +50 to +80 must damage both old and new screen AABBs.
        root.children[0].transform = Some(NodeTransform::translate(80.0, 20.0));
        let snap2 = root.snapshot(&theme);
        let damage = snap2.damage_since(&snap1);
        assert!(!damage.is_empty());
        assert!(damage.iter().any(|r| r.contains(75, 40)));
        assert!(damage.iter().any(|r| r.contains(105, 40)));
        assert_eq!(snap2.hit_test(75, 40), None);
        assert_eq!(snap2.hit_test(105, 40), Some(1));

        // Scaled around center (30, 20): 2x scale covers (10-20..50+20) = (-10..70),
        // so (55, 20) hits when scaled 2x but misses at 1x.
        root.children[0].transform = Some(NodeTransform::scale(2.0));
        let snap3 = root.snapshot(&theme);
        assert_eq!(snap3.hit_test(55, 20), Some(1));
    }
}
