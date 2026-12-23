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
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ResolvedFill {
    Solid([u8; 4]),
    LinearGradient {
        angle_deg: f32,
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
        }
    }
}

/// Rounded-rect border stroke inset into the node bounds (matching CSS border).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: [u8; 4],
    pub width: f32,
}

impl Stroke {
    pub const fn new(color: [u8; 4], width: f32) -> Self {
        Self { color, width }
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
        }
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
    pub image: Option<Image>,
    pub opacity: f32,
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
            image: None,
            opacity: 1.0,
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
        Snapshot(self.record(theme, (0, 0), self.bounds))
    }

    fn record(&self, theme: &Theme, origin: (i32, i32), clip: Rect) -> Branch {
        let bounds = self.bounds.translated(origin.0, origin.1);
        let visible = bounds.intersect(clip)?;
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
            color,
            fill,
            radius: self.radius.max(0.0),
            stroke: self.stroke,
            image: self.image.clone(),
            opacity: self.opacity.clamp(0.0, 1.0),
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
                .map(|child| child.record(theme, (bounds.left, bounds.top), visible))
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
    color: Option<[u8; 4]>,
    #[serde(skip)]
    fill: Option<ResolvedFill>,
    #[serde(skip)]
    radius: f32,
    #[serde(skip)]
    stroke: Option<Stroke>,
    #[serde(skip)]
    image: Option<Image>,
    #[serde(skip)]
    opacity: f32,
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

    fn hit_info(&self, x: i32, y: i32) -> Option<HitInfo> {
        if !self.visible.contains(x, y) {
            return None;
        }
        self.children
            .iter()
            .rev()
            .flatten()
            .find_map(|i| i.hit_info(x, y))
            .or_else(|| {
                self.interactive.then(|| HitInfo {
                    id: self.id,
                    name: self.name.clone(),
                    cursor: self.cursor,
                    bounds: self.bounds,
                    visible: self.visible,
                    semantics: self.semantics.clone(),
                    state: self.state.clone(),
                })
            })
    }

    fn cursor_at(&self, x: i32, y: i32) -> Option<CursorHint> {
        if !self.visible.contains(x, y) {
            return None;
        }
        if let Some(c) = self
            .children
            .iter()
            .rev()
            .flatten()
            .find_map(|i| i.cursor_at(x, y))
        {
            return Some(c);
        }
        if self.cursor != CursorHint::Default {
            return Some(self.cursor);
        }
        self.interactive.then_some(CursorHint::Pointer)
    }

    fn is_painted(&self) -> bool {
        let base = self.fill.is_some() || self.stroke.is_some() || self.image.is_some();
        #[cfg(feature = "skia")]
        let base = base || self.label.is_some();
        base
    }

    fn is_opaque_rect(&self) -> bool {
        self.opacity >= 1.0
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
        self.0.as_ref()?.hit_info(x, y)
    }

    pub fn cursor_at(&self, x: i32, y: i32) -> CursorHint {
        self.0
            .as_ref()
            .and_then(|root| root.cursor_at(x, y))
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
            damage.push((idx, item.visible));
        }
        return;
    };
    if Arc::ptr_eq(a, b) {
        collect_opaque(a, order, occluders);
        return;
    }
    let subtree_changed = a.opacity != b.opacity
        || (a.clip_children != b.clip_children
            || (a.clip_children && (a.radius != b.radius || a.bounds != b.bounds)));
    if subtree_changed {
        damage.push((idx, a.visible));
        damage.push((idx, b.visible));
        return;
    }
    let geometry_changed = a.bounds != b.bounds || a.visible != b.visible;
    let changed = a.fill != b.fill
        || a.radius != b.radius
        || a.stroke != b.stroke
        || a.image != b.image
        || ((a.fill.is_some() || a.stroke.is_some() || a.image.is_some()) && geometry_changed);
    #[cfg(feature = "skia")]
    let changed = changed || a.label != b.label || (a.label.is_some() && geometry_changed);
    if changed {
        for item in [a, b] {
            if item.is_painted() {
                damage.push((idx, item.visible));
            }
        }
    } else if a.is_opaque_rect() && b.is_opaque_rect() && a.visible == b.visible {
        occluders.push((idx, a.visible));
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
        let mut node = &mut self.root;
        let mut branch = Some(&mut self.snapshot.0);
        let mut parent = None;
        for &index in path {
            node = node.children.get_mut(index).ok_or("invalid scene path")?;
            branch = branch.and_then(|slot| {
                let p = Arc::make_mut(slot.as_mut()?);
                parent = Some(((p.bounds.left, p.bounds.top), p.visible));
                p.children.get_mut(index)
            });
        }
        f(node);
        if let Some(branch) = branch {
            let (origin, clip) = parent.unwrap_or(((0, 0), node.bounds));
            *branch = node.record(&self.theme, origin, clip);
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
}
