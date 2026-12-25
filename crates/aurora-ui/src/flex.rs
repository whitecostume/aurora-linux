//! Declarative Flexbox and CSS Grid layout engine backed by `taffy`, compiling
//! directly into retained [`aurora_scene::Node`] trees with automatic Skia text
//! measurement and named layout-rect extraction.

use std::collections::HashMap;

use aurora_scene::{
    CursorHint, Fill, Image as SceneImage, Label as SceneLabel, Node as SceneNode, NodeState,
    NodeTransform, Rect as SceneRect, Semantics, Stroke,
};
use aurora_text::{TextRenderer, TextStyle};
use taffy::prelude::{
    AlignContent, AlignItems, AlignSelf, AvailableSpace, Dimension, Display, FlexDirection,
    FlexWrap, JustifyContent, LengthPercentage, LengthPercentageAuto, NodeId, Position,
    Rect as TaffyRect, Size, Style, TaffyTree, TrackSizingFunction, auto, fr, length, percent,
};

use crate::scene::IdGen;

pub use taffy::prelude::{
    AlignContent as LayoutAlignContent, AlignItems as LayoutAlignItems,
    AlignSelf as LayoutAlignSelf, Display as LayoutDisplay, FlexDirection as LayoutDirection,
    FlexWrap as LayoutWrap, JustifyContent as LayoutJustify, Position as LayoutPosition,
    Style as LayoutStyle,
};

/// Custom leaf subtree generator invoked after `taffy` computes the element's
/// exact logical rectangle relative to its parent.
type CustomBuilder = Box<dyn FnOnce(&mut IdGen, SceneRect, Option<&TextRenderer>) -> SceneNode>;

/// Declarative UI element participating in `taffy` Flexbox/Grid layout and
/// compiling into an [`aurora_scene::Node`].
pub struct Element {
    pub style: Style,
    independent_width: bool,
    pub fill: Option<Fill>,
    pub radius: f32,
    pub stroke: Option<Stroke>,
    pub image: Option<SceneImage>,
    pub label: Option<SceneLabel>,
    pub opacity: f32,
    pub transform: Option<NodeTransform>,
    pub clip_children: bool,
    pub interactive: bool,
    pub cursor: CursorHint,
    pub name: Option<String>,
    pub semantics: Option<Semantics>,
    pub state: NodeState,
    /// Optional content offset applied to children (used by `scroll_area`).
    pub scroll_y: i32,
    pub scroll_x: i32,
    custom: Option<CustomBuilder>,
    pub children: Vec<Element>,
}

impl Default for Element {
    fn default() -> Self {
        Self {
            style: Style::default(),
            independent_width: false,
            fill: None,
            radius: 0.0,
            stroke: None,
            image: None,
            label: None,
            opacity: 1.0,
            transform: None,
            clip_children: false,
            interactive: false,
            cursor: CursorHint::Default,
            name: None,
            semantics: None,
            state: NodeState::default(),
            scroll_y: 0,
            scroll_x: 0,
            custom: None,
            children: Vec::new(),
        }
    }
}

impl Element {
    /// Generic flex container (row direction by default).
    pub fn box_() -> Self {
        Self::default()
    }

    /// Horizontal Flexbox container (`flex-direction: row`).
    pub fn row() -> Self {
        Self {
            style: Style {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                ..Style::default()
            },
            ..Self::default()
        }
    }

    /// Vertical Flexbox container (`flex-direction: column`).
    pub fn column() -> Self {
        Self {
            style: Style {
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                ..Style::default()
            },
            ..Self::default()
        }
    }

    /// CSS Grid container with equal fractional columns and/or rows.
    pub fn grid_fr(columns: usize, rows: usize) -> Self {
        let grid_template_columns = (0..columns)
            .map(|_| fr::<_, TrackSizingFunction>(1.0).into())
            .collect();
        let grid_template_rows = (0..rows)
            .map(|_| fr::<_, TrackSizingFunction>(1.0).into())
            .collect();
        Self {
            style: Style {
                display: Display::Grid,
                grid_template_columns,
                grid_template_rows,
                ..Style::default()
            },
            ..Self::default()
        }
    }

    /// CSS Grid container with explicit column and row track definitions.
    pub fn grid(columns: Vec<TrackSizingFunction>, rows: Vec<TrackSizingFunction>) -> Self {
        Self {
            style: Style {
                display: Display::Grid,
                grid_template_columns: columns.into_iter().map(Into::into).collect(),
                grid_template_rows: rows.into_iter().map(Into::into).collect(),
                ..Style::default()
            },
            ..Self::default()
        }
    }

    /// For separated controls (pills with a gap), snap the measured size
    /// independently. Contiguous cells must keep Taffy's shared edge rounding.
    pub fn independent_width(mut self) -> Self {
        self.independent_width = true;
        self
    }

    pub fn grid_columns(weights: &[f32]) -> Self {
        Self::grid(weights.iter().copied().map(fr).collect(), vec![])
    }

    pub fn max_height_fraction(mut self, fraction: f32) -> Self {
        self.style.max_size.height = percent(fraction);
        self
    }

    pub fn width_fraction(mut self, fraction: f32) -> Self {
        self.style.size.width = percent(fraction);
        self
    }

    /// Flexible spacer that grows to absorb leftover space along the main axis.
    pub fn spacer() -> Self {
        Self::box_().flex_grow(1.0)
    }

    /// Automatically measured text element using SkParagraph (`aurora-text`).
    pub fn text(text: impl Into<String>, style: TextStyle) -> Self {
        Self {
            label: Some(SceneLabel::new(text, style)),
            ..Self::default()
        }
    }

    /// Text element built from a pre-configured [`SceneLabel`].
    pub fn label(label: SceneLabel) -> Self {
        Self {
            label: Some(label),
            ..Self::default()
        }
    }

    /// Image element (`Rgba` or tinted `AlphaMask`).
    pub fn image(image: SceneImage) -> Self {
        Self {
            image: Some(image),
            ..Self::default()
        }
    }

    /// Leaf element whose final [`SceneNode`] subtree is generated from its
    /// `taffy`-computed logical rectangle.
    pub fn custom<F>(builder: F) -> Self
    where
        F: FnOnce(&mut IdGen, SceneRect, Option<&TextRenderer>) -> SceneNode + 'static,
    {
        Self {
            custom: Some(Box::new(builder)),
            ..Self::default()
        }
    }

    // ---- Sizing ------------------------------------------------------------

    pub fn w(mut self, px: f32) -> Self {
        self.style.size.width = length(px);
        self
    }

    pub fn h(mut self, px: f32) -> Self {
        self.style.size.height = length(px);
        self
    }

    pub fn size(mut self, w: f32, h: f32) -> Self {
        self.style.size = Size {
            width: length(w),
            height: length(h),
        };
        self
    }

    pub fn w_full(mut self) -> Self {
        self.style.size.width = percent(1.0);
        self
    }

    pub fn h_full(mut self) -> Self {
        self.style.size.height = percent(1.0);
        self
    }

    pub fn w_auto(mut self) -> Self {
        self.style.size.width = auto();
        self
    }

    pub fn h_auto(mut self) -> Self {
        self.style.size.height = auto();
        self
    }

    pub fn min_w(mut self, px: f32) -> Self {
        self.style.min_size.width = length(px);
        self
    }

    pub fn max_w(mut self, px: f32) -> Self {
        self.style.max_size.width = length(px);
        self
    }

    pub fn min_h(mut self, px: f32) -> Self {
        self.style.min_size.height = length(px);
        self
    }

    pub fn max_h(mut self, px: f32) -> Self {
        self.style.max_size.height = length(px);
        self
    }

    // ---- Flex / Grid / Alignment ------------------------------------------

    pub fn flex_grow(mut self, grow: f32) -> Self {
        self.style.flex_grow = grow;
        self
    }

    pub fn flex_shrink(mut self, shrink: f32) -> Self {
        self.style.flex_shrink = shrink;
        self
    }

    pub fn flex_1(mut self) -> Self {
        self.style.flex_grow = 1.0;
        self.style.flex_shrink = 1.0;
        self.style.flex_basis = Dimension::length(0.0);
        self
    }

    pub fn wrap(mut self) -> Self {
        self.style.flex_wrap = FlexWrap::Wrap;
        self
    }

    pub fn gap(mut self, px: f32) -> Self {
        self.style.gap = Size {
            width: length(px),
            height: length(px),
        };
        self
    }

    pub fn gap_xy(mut self, x: f32, y: f32) -> Self {
        self.style.gap = Size {
            width: length(x),
            height: length(y),
        };
        self
    }

    pub fn p(mut self, px: f32) -> Self {
        self.style.padding = TaffyRect::length(px);
        self
    }

    pub fn px(mut self, px: f32) -> Self {
        self.style.padding.left = length(px);
        self.style.padding.right = length(px);
        self
    }

    pub fn py(mut self, px: f32) -> Self {
        self.style.padding.top = length(px);
        self.style.padding.bottom = length(px);
        self
    }

    pub fn padding(mut self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        self.style.padding = TaffyRect {
            top: LengthPercentage::length(top),
            right: LengthPercentage::length(right),
            bottom: LengthPercentage::length(bottom),
            left: LengthPercentage::length(left),
        };
        self
    }

    pub fn m(mut self, px: f32) -> Self {
        self.style.margin = TaffyRect::length(px);
        self
    }

    pub fn margin(mut self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        self.style.margin = TaffyRect {
            top: LengthPercentageAuto::length(top),
            right: LengthPercentageAuto::length(right),
            bottom: LengthPercentageAuto::length(bottom),
            left: LengthPercentageAuto::length(left),
        };
        self
    }

    pub fn align_items(mut self, align: AlignItems) -> Self {
        self.style.align_items = align;
        self
    }

    pub fn align_content(mut self, align: AlignContent) -> Self {
        self.style.align_content = align;
        self
    }

    pub fn justify_content(mut self, justify: JustifyContent) -> Self {
        self.style.justify_content = justify;
        self
    }

    pub fn align_self(mut self, align: AlignSelf) -> Self {
        self.style.align_self = Some(align);
        self
    }

    /// Anchor absolutely positioned descendants to this box instead of the root.
    pub fn relative(mut self) -> Self {
        self.style.position = Position::Relative;
        self
    }

    pub fn absolute(mut self) -> Self {
        self.style.position = Position::Absolute;
        self
    }

    pub fn inset(
        mut self,
        top: Option<f32>,
        right: Option<f32>,
        bottom: Option<f32>,
        left: Option<f32>,
    ) -> Self {
        self.style.inset = TaffyRect {
            top: top.map_or_else(auto, length),
            right: right.map_or_else(auto, length),
            bottom: bottom.map_or_else(auto, length),
            left: left.map_or_else(auto, length),
        };
        self
    }

    pub fn inset_all(self, px: f32) -> Self {
        self.inset(Some(px), Some(px), Some(px), Some(px))
    }

    // ---- Visuals & Interaction --------------------------------------------

    pub fn fill(mut self, fill: Fill) -> Self {
        self.fill = Some(fill);
        self
    }

    pub fn bg(mut self, rgba: [u8; 4]) -> Self {
        self.fill = Some(Fill::Solid(rgba));
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn border(mut self, color: [u8; 4], width: f32) -> Self {
        self.stroke = Some(Stroke::new(color, width));
        self
    }

    pub fn dashed_border(mut self, color: [u8; 4], width: f32) -> Self {
        self.stroke = Some(Stroke {
            color,
            width,
            dashed: true,
        });
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    pub fn transform(mut self, transform: NodeTransform) -> Self {
        self.transform = (!transform.is_identity()).then_some(transform);
        self
    }

    pub fn translate(self, dx: f32, dy: f32) -> Self {
        let t = self
            .transform
            .unwrap_or(NodeTransform::IDENTITY)
            .with_translate(dx, dy);
        self.transform(t)
    }

    pub fn scale(self, s: f32) -> Self {
        let t = self
            .transform
            .unwrap_or(NodeTransform::IDENTITY)
            .with_scale(s);
        self.transform(t)
    }

    pub fn rotate(self, deg: f32) -> Self {
        let t = self
            .transform
            .unwrap_or(NodeTransform::IDENTITY)
            .with_rotation(deg);
        self.transform(t)
    }

    pub fn clip(mut self) -> Self {
        self.clip_children = true;
        self
    }

    pub fn scroll_offset(mut self, x: i32, y: i32) -> Self {
        self.scroll_x = x;
        self.scroll_y = y;
        self
    }

    pub fn interactive(mut self) -> Self {
        self.interactive = true;
        self
    }

    pub fn cursor(mut self, hint: CursorHint) -> Self {
        self.cursor = hint;
        self
    }

    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn semantics(mut self, semantics: Semantics) -> Self {
        self.semantics = Some(semantics);
        self
    }

    pub fn state(mut self, state: NodeState) -> Self {
        self.state = state;
        self
    }

    pub fn text_color(mut self, rgba: [u8; 4]) -> Self {
        if let Some(label) = &mut self.label {
            label.color = Some(rgba);
        }
        self
    }

    pub fn single_line(mut self) -> Self {
        if let Some(label) = &mut self.label {
            label.max_lines = Some(1);
        }
        self
    }

    pub fn max_lines(mut self, lines: usize) -> Self {
        if let Some(label) = &mut self.label {
            label.max_lines = Some(lines.max(1));
        }
        self
    }

    pub fn vertical_center(mut self) -> Self {
        if let Some(label) = &mut self.label {
            label.vertical_center = true;
        }
        self
    }

    // ---- Tree composition --------------------------------------------------

    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    pub fn maybe_child(mut self, child: Option<Element>) -> Self {
        if let Some(c) = child {
            self.children.push(c);
        }
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Element>) -> Self {
        self.children.extend(children);
        self
    }
}

/// Result of compiling an [`Element`] tree through `taffy` into an
/// [`aurora_scene::Node`] tree.
pub struct LayoutOutput {
    pub root: SceneNode,
    /// Global surface-local logical rectangles for every named element.
    pub rects: HashMap<String, SceneRect>,
    /// Aligned trailing edges before independently snapping control widths.
    /// Use these for overlays so two separate roundings never shift an anchor.
    pub trailing_edges: HashMap<String, i32>,
    /// Computed intrinsic content height of the root (useful for scroll areas).
    pub content_size: (i32, i32),
}

impl LayoutOutput {
    pub fn rect(&self, name: &str) -> Option<SceneRect> {
        self.rects.get(name).copied()
    }
}

struct MeasureContext {
    label: Option<SceneLabel>,
}

fn measure_label(
    label: &SceneLabel,
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    fonts: Option<&TextRenderer>,
    scale: f32,
) -> Size<f32> {
    let max_width = known.width.unwrap_or_else(|| match available.width {
        AvailableSpace::Definite(w) => w.max(1.0),
        AvailableSpace::MinContent => 1.0,
        AvailableSpace::MaxContent => f32::INFINITY,
    });
    let (w, h) = if let Some(fonts) = fonts {
        if label.text.is_empty() {
            (0.0, label.style.line_height)
        } else if label.max_lines == Some(1) {
            let intrinsic = fonts.measure_styled_at_scale(&label.text, label.style, scale);
            let width = if max_width.is_finite() {
                intrinsic.min(max_width)
            } else {
                intrinsic
            };
            (width, label.style.line_height)
        } else {
            let layout_w = if max_width.is_finite() {
                max_width.max(1.0)
            } else {
                f32::INFINITY
            };
            let para = fonts.layout_at_scale(
                &label.text,
                label.style,
                [0; 4],
                layout_w,
                label.max_lines,
                scale,
            );
            let measured_w = para.longest_line() / scale;
            let width = if max_width.is_finite() {
                measured_w.min(max_width)
            } else {
                measured_w
            };
            let height = (para.height() / scale).max(label.style.line_height);
            (width, height)
        }
    } else {
        // Fallback approximation for headless unit tests without system fonts.
        let approx_w = (label.text.chars().count() as f32 * label.style.font_size * 0.6).ceil();
        let width = if max_width.is_finite() {
            approx_w.min(max_width)
        } else {
            approx_w
        };
        let lines = if label.max_lines == Some(1) || !max_width.is_finite() || width <= 0.0 {
            1.0
        } else {
            let raw = (approx_w / width).ceil().max(1.0);
            label.max_lines.map_or(raw, |limit| raw.min(limit as f32))
        };
        (width, (lines * label.style.line_height).ceil())
    };
    Size {
        width: known.width.unwrap_or(w),
        height: known.height.unwrap_or(h),
    }
}

/// Lay out `root` inside `(width, height)` logical pixels using `taffy` and
/// compile directly into an [`aurora_scene::Node`] tree.
pub fn layout_to_scene(
    root: Element,
    width: i32,
    height: i32,
    fonts: Option<&TextRenderer>,
) -> LayoutOutput {
    layout_with_ids(root, width, height, fonts, &mut IdGen::new(1))
}

/// Append a flex subtree without colliding with the surrounding scene's IDs.
pub fn layout_with_ids(
    root: Element,
    width: i32,
    height: i32,
    fonts: Option<&TextRenderer>,
    ids: &mut IdGen,
) -> LayoutOutput {
    layout_at_scale(root, width, height, fonts, ids, 1.)
}

/// Shape at the output resolution and keep fractional advances until Taffy
/// rounds absolute edges. Rounding each glyph run before flex accumulates error.
pub fn layout_at_scale(
    root: Element,
    width: i32,
    height: i32,
    fonts: Option<&TextRenderer>,
    ids: &mut IdGen,
    scale: f32,
) -> LayoutOutput {
    let mut tree: TaffyTree<MeasureContext> = TaffyTree::new();
    let root_id = insert_element(&mut tree, &root);

    let available = Size {
        width: AvailableSpace::Definite(width.max(1) as f32),
        height: AvailableSpace::Definite(height.max(1) as f32),
    };
    tree.compute_layout_with_measure(root_id, available, |inputs, _id, ctx, _style| {
        let size = match ctx.and_then(|c| c.label.as_ref()) {
            Some(label) => measure_label(
                label,
                inputs.known_dimensions,
                inputs.available_space,
                fonts,
                scale.max(0.1),
            ),
            None => Size {
                width: inputs.known_dimensions.width.unwrap_or(0.0),
                height: inputs.known_dimensions.height.unwrap_or(0.0),
            },
        };
        taffy::LayoutOutput::from_outer_size(size)
    })
    .expect("layout tree is constructed in this pass");

    let root_layout = tree.layout(root_id).copied().unwrap_or_default();
    let content_size = (
        root_layout
            .size
            .width
            .max(root_layout.scrollable_overflow_rect.right())
            .ceil() as i32,
        root_layout
            .size
            .height
            .max(root_layout.scrollable_overflow_rect.bottom())
            .ceil() as i32,
    );

    let mut rects = HashMap::new();
    let mut trailing_edges = HashMap::new();
    let scene_root = emit_scene_node(
        &tree,
        root_id,
        root,
        (0, 0),
        (0, 0),
        fonts,
        ids,
        &mut rects,
        &mut trailing_edges,
    );

    LayoutOutput {
        root: scene_root,
        rects,
        trailing_edges,
        content_size,
    }
}

fn insert_element(tree: &mut TaffyTree<MeasureContext>, el: &Element) -> NodeId {
    if el.children.is_empty() {
        if el.label.is_some() {
            let ctx = MeasureContext {
                label: el.label.clone(),
            };
            tree.new_leaf_with_context(el.style.clone(), ctx)
                .expect("taffy leaf allocation")
        } else {
            tree.new_leaf(el.style.clone())
                .expect("taffy leaf allocation")
        }
    } else {
        let child_ids: Vec<NodeId> = el
            .children
            .iter()
            .map(|child| insert_element(tree, child))
            .collect();
        tree.new_with_children(el.style.clone(), &child_ids)
            .expect("taffy container allocation")
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_scene_node(
    tree: &TaffyTree<MeasureContext>,
    taffy_id: NodeId,
    el: Element,
    parent_origin: (i32, i32),
    parent_scroll: (i32, i32),
    fonts: Option<&TextRenderer>,
    ids: &mut IdGen,
    rects: &mut HashMap<String, SceneRect>,
    trailing_edges: &mut HashMap<String, i32>,
) -> SceneNode {
    let layout = tree.layout(taffy_id).copied().unwrap_or_default();
    let rel_x = layout.location.x.round() as i32 - parent_scroll.0;
    let rel_y = layout.location.y.round() as i32 - parent_scroll.1;
    let width = if el.independent_width {
        tree.unrounded_layout(taffy_id).size.width
    } else {
        layout.size.width
    };
    let w = width.round().max(0.0) as i32;
    let h = layout.size.height.round().max(0.0) as i32;
    let bounds = SceneRect::xywh(rel_x, rel_y, w, h);
    let global = SceneRect::xywh(parent_origin.0 + rel_x, parent_origin.1 + rel_y, w, h);

    if let Some(name) = &el.name {
        if el.independent_width {
            trailing_edges.insert(name.clone(), global.left + layout.size.width.round() as i32);
        }
        rects.insert(name.clone(), global);
    }

    if let Some(custom) = el.custom {
        let mut node = custom(ids, bounds, fonts);
        if node.name.is_none() {
            node.name = el.name;
        }
        return node;
    }

    let mut node = SceneNode::new(ids.next_id(), bounds);
    node.fill = el.fill;
    node.radius = el.radius;
    node.stroke = el.stroke;
    node.image = el.image;
    node.label = el.label;
    if let Some(label) = node.label.as_mut()
        && label.max_lines == Some(1)
        && tree.unrounded_layout(taffy_id).size.width > w as f32
    {
        label.intrinsic_line = true;
    }
    node.opacity = el.opacity;
    node.transform = el.transform;
    node.clip_children = el.clip_children;
    node.interactive = el.interactive;
    node.cursor = el.cursor;
    node.name = el.name;
    node.semantics = el.semantics;
    node.state = el.state;

    if !el.children.is_empty() {
        let taffy_children = tree.children(taffy_id).unwrap_or_default();
        let next_origin = (global.left, global.top);
        let next_scroll = (el.scroll_x, el.scroll_y);
        node.children = taffy_children
            .into_iter()
            .zip(el.children)
            .map(|(cid, child)| {
                emit_scene_node(
                    tree,
                    cid,
                    child,
                    next_origin,
                    next_scroll,
                    fonts,
                    ids,
                    rects,
                    trailing_edges,
                )
            })
            .collect();
    }

    node
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::{settings::Settings, theme::Theme};

    #[test]
    fn row_and_column_flexbox_computes_exact_rects_and_names() {
        let root = Element::column()
            .size(400.0, 200.0)
            .p(16.0)
            .gap(8.0)
            .bg([20, 20, 20, 255])
            .child(Element::box_().h(32.0).w_full().name("header"))
            .child(
                Element::row()
                    .w_full()
                    .flex_1()
                    .gap(12.0)
                    .child(Element::box_().w(100.0).h_full().name("sidebar"))
                    .child(Element::box_().flex_1().h_full().name("content")),
            );

        let out = layout_to_scene(root, 400, 200, None);
        assert_eq!(out.rect("header"), Some(SceneRect::xywh(16, 16, 368, 32)));
        // Remaining height = 200 - 32 (padding) - 32 (header) - 8 (gap) = 128
        assert_eq!(out.rect("sidebar"), Some(SceneRect::xywh(16, 56, 100, 128)));
        // Remaining width = 368 - 100 - 12 = 256
        assert_eq!(
            out.rect("content"),
            Some(SceneRect::xywh(128, 56, 256, 128))
        );

        let snap = out.root.snapshot(&Theme::from(&Settings::default()));
        assert!(snap.layout_json().is_ok());
    }

    #[test]
    fn css_grid_distributes_fractional_columns_and_rows() {
        let mut grid = Element::grid_fr(7, 2).size(700.0, 200.0).gap(0.0);
        for i in 0..14 {
            grid = grid.child(Element::box_().name(format!("cell.{i}")));
        }
        let out = layout_to_scene(grid, 700, 200, None);
        assert_eq!(out.rect("cell.0"), Some(SceneRect::xywh(0, 0, 100, 100)));
        assert_eq!(out.rect("cell.6"), Some(SceneRect::xywh(600, 0, 100, 100)));
        assert_eq!(
            out.rect("cell.13"),
            Some(SceneRect::xywh(600, 100, 100, 100))
        );
    }

    #[test]
    fn text_elements_measure_and_participate_in_layout() {
        let style = TextStyle::new(14.0, 20.0, "Inter");
        let root = Element::column()
            .w(240.0)
            .h(120.0)
            .p(12.0)
            .gap(6.0)
            .child(
                Element::text("Hello Aurora", style)
                    .single_line()
                    .name("title"),
            )
            .child(
                Element::text("Second line", style)
                    .single_line()
                    .name("sub"),
            );
        let out = layout_to_scene(root, 240, 120, None);
        let title = out.rect("title").expect("title rect");
        let sub = out.rect("sub").expect("sub rect");
        assert_eq!(title.left, 12);
        assert_eq!(title.top, 12);
        assert_eq!(title.height(), 20);
        assert_eq!(sub.top, title.bottom + 6);
    }
}
