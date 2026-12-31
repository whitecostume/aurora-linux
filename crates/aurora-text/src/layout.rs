//! The small CSS layout subset the Studio delivery actually uses.
//!
//! The design checkout lays every surface out with flexbox: fixed and
//! `flex:1` children, a 4 px gap, `align-items:center`, a trailing
//! `margin-left:auto`, and a three/four-column grid. The apps used to encode
//! those numbers as hand-computed `y` coordinates, which is exactly how the
//! calendar and quick-settings layouts drifted from the mockup. This module
//! keeps the geometry arithmetic in one tested place instead of implementing
//! a general flexbox: only the subset present in `prototype.html`,
//! `settings.html` and `states.html` is covered.
//!
//! Units are logical design pixels. Every returned edge is rounded to an
//! integer so a 1 px border stays one pixel and a fractional container width
//! cannot make the last child poke out.

use crate::{TextColor, TextRenderer, TextStyle};

/// The environment variable that enables [`LayoutDump`].
///
/// Scene tests run headless and cannot inspect a Rust value after the fact, so
/// a surface that opts in prints its named rectangles and the shell test greps
/// them. Unset (or `0`) is silent: a normal session pays only an env lookup.
pub const DUMP_ENV: &str = "AURORA_LAYOUT_DUMP";

/// A border-box rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.width * 0.5
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.height * 0.5
    }

    /// Shrink by `edges`. This is the CSS content box: padding is inside the
    /// caller's border-box rectangle, so the children never extend past it.
    pub fn inset(&self, edges: Edges) -> Self {
        Self {
            x: self.x + edges.left,
            y: self.y + edges.top,
            width: (self.width - edges.left - edges.right).max(0.0),
            height: (self.height - edges.top - edges.bottom).max(0.0),
        }
    }
}

/// CSS shorthand order: top, right, bottom, left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    pub const fn all(value: f32) -> Self {
        Self::new(value, value, value, value)
    }

    pub const fn xy(horizontal: f32, vertical: f32) -> Self {
        Self::new(vertical, horizontal, vertical, horizontal)
    }
}

/// Cross-axis alignment (`align-items`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

/// Main-axis distribution (`justify-content`) when no child grows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
}

/// One flex child.
///
/// `size` is the main-axis size (width in a row, height in a column). `None`
/// means "no size of its own": it is zero in the main axis and full in the
/// cross axis, the same as an auto-sized flex item with no content. The
/// delivery only needs that for growing items and full-width rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub size: Option<f32>,
    pub grow: f32,
}

impl Item {
    pub const fn fixed(size: f32) -> Self {
        Self {
            size: Some(size),
            grow: 0.0,
        }
    }

    /// `flex:1`: no basis, consumes an equal share of what is left.
    pub const fn flex() -> Self {
        Self {
            size: None,
            grow: 1.0,
        }
    }

    /// A trailing spacer. In a row this is the delivery's `margin-left:auto`
    /// when it is the only growing child: every fixed item sits at the start
    /// and the spacer absorbs the remaining width.
    pub const fn spacer() -> Self {
        Self {
            size: None,
            grow: 1.0,
        }
    }

    /// No size and no growth: a zero-width item. Useful for a divider that is
    /// drawn by the caller at the gap boundary.
    pub const fn empty() -> Self {
        Self {
            size: Some(0.0),
            grow: 0.0,
        }
    }

    pub const fn grow(mut self, grow: f32) -> Self {
        self.grow = grow.max(0.0);
        self
    }
}

/// Lay children out left to right inside `bounds` (border-box).
///
/// Implements the design's subset: padding, gap, fixed sizes, `flex:1`
/// growth, proportional shrink on overflow, a trailing auto-margin spacer,
/// cross-axis start/centre/end/stretch and pixel-rounded edges.
pub fn row(
    bounds: Rect,
    padding: Edges,
    gap: f32,
    items: &[Item],
    align: Align,
    justify: Justify,
) -> Vec<Rect> {
    layout_axis(bounds, padding, gap, items, true, align, justify)
}

/// The vertical counterpart of [`row`].
pub fn column(
    bounds: Rect,
    padding: Edges,
    gap: f32,
    items: &[Item],
    align: Align,
    justify: Justify,
) -> Vec<Rect> {
    layout_axis(bounds, padding, gap, items, false, align, justify)
}

/// Split `bounds` into `columns` equal-width grid tracks.
///
/// This is the delivery's `grid-template-columns:repeat(n,1fr)`: the gap is
/// subtracted first and the remaining width divided equally. Each boundary is
/// rounded once and the next column starts on the previous rounded edge, so a
/// 3-column grid whose 1fr width is 28.33 px distributes the remainder instead
/// of leaving a 1 px gap or an overflow at the right edge.
pub fn grid_columns(bounds: Rect, padding: Edges, gap: f32, columns: usize) -> Vec<Rect> {
    if columns == 0 {
        return Vec::new();
    }
    let inner = bounds.inset(padding);
    let gap = gap.max(0.0);
    let usable = (inner.width - gap * (columns.saturating_sub(1)) as f32).max(0.0);
    let column_width = usable / columns as f32;
    let inner_left = inner.x.round();
    let inner_right = (inner.x + inner.width).round();
    // Round only the column starts. The width of a non-last column is the
    // distance to the next start minus the integer gap; the last column ends
    // exactly on the inner edge. Rounding starts and ends independently would
    // make the gaps 7 or 9 px and leave the last column a pixel out.
    let gap = gap.round();
    let starts: Vec<f32> = (0..columns)
        .map(|index| {
            (inner.x + (column_width + gap) * index as f32)
                .round()
                .clamp(inner_left, inner_right)
        })
        .collect();
    (0..columns)
        .map(|index| {
            let start = starts[index];
            let end = if index + 1 == columns {
                inner_right
            } else {
                (starts[index + 1] - gap).max(start)
            };
            Rect::new(
                start,
                inner.y.round(),
                (end - start).max(0.0),
                inner.height.round(),
            )
        })
        .collect()
}

fn layout_axis(
    bounds: Rect,
    padding: Edges,
    gap: f32,
    items: &[Item],
    horizontal: bool,
    align: Align,
    justify: Justify,
) -> Vec<Rect> {
    if items.is_empty() {
        return Vec::new();
    }
    let inner = bounds.inset(padding);
    let (main_start, main_len, cross_start, cross_len) = if horizontal {
        (inner.x, inner.width, inner.y, inner.height)
    } else {
        (inner.y, inner.height, inner.x, inner.width)
    };
    let gap = gap.max(0.0);
    let gap_total = gap * items.len().saturating_sub(1) as f32;
    let available = (main_len - gap_total).max(0.0);

    // Fixed items keep their size until they no longer fit; then they shrink
    // proportionally (CSS `flex-shrink:1`), which is how a 320 px window stays
    // inside its frame instead of drawing the last child off-screen.
    let bases: Vec<f32> = items.iter().map(|item| item.size.unwrap_or(0.0)).collect();
    let base_total: f32 = bases.iter().sum();
    let shrink = if base_total > available && base_total > 0.0 {
        available / base_total
    } else {
        1.0
    };
    let mut sizes: Vec<f32> = bases.iter().map(|base| base * shrink).collect();
    let remaining = (available - base_total * shrink).max(0.0);
    let grow_total: f32 = items.iter().map(|item| item.grow.max(0.0)).sum();
    if grow_total > 0.0 && remaining > 0.0 {
        for (size, item) in sizes.iter_mut().zip(items) {
            *size += remaining * item.grow.max(0.0) / grow_total;
        }
    }

    // With no grow child, justify-content spends the leftover space. With a
    // grow child the space is already allocated, so justify has nothing left
    // to do (its free space is zero).
    let leftover = if grow_total > 0.0 {
        0.0
    } else {
        (available - sizes.iter().sum::<f32>()).max(0.0)
    };
    let (offset, extra_gap) = match justify {
        Justify::Start => (0.0, 0.0),
        Justify::Center => (leftover * 0.5, 0.0),
        Justify::End => (leftover, 0.0),
        Justify::SpaceBetween => (
            0.0,
            if items.len() > 1 {
                leftover / (items.len() - 1) as f32
            } else {
                0.0
            },
        ),
    };

    let main_limit = (main_start + main_len).round();
    let mut cursor = main_start + offset;
    let mut rects = Vec::with_capacity(items.len());
    for (item, size) in items.iter().zip(sizes) {
        let start = cursor.round().max(main_start.round());
        let end = (cursor + size).round().min(main_limit);
        let main_size = (end - start).max(0.0);

        let item_cross = if align == Align::Stretch {
            cross_len
        } else {
            item.size.unwrap_or(cross_len).min(cross_len)
        };
        let cross_pos = match align {
            Align::Start | Align::Stretch => cross_start,
            Align::Center => cross_start + (cross_len - item_cross) * 0.5,
            Align::End => cross_start + cross_len - item_cross,
        };
        let cross_pos = cross_pos.round().clamp(
            cross_start.round(),
            (cross_start + cross_len - item_cross)
                .max(cross_start)
                .round(),
        );
        // Clamp the rounded cross size to the rounded inner edge so a
        // fractional container cannot make the last child poke out by a
        // pixel after both ends were rounded.
        let cross_rounded = item_cross
            .round()
            .min((cross_start + cross_len).round() - cross_pos)
            .max(0.0);

        rects.push(if horizontal {
            Rect::new(start, cross_pos, main_size, cross_rounded)
        } else {
            Rect::new(cross_pos, start, cross_rounded, main_size)
        });
        cursor += size + gap + extra_gap;
    }
    rects
}

/// The line box of `text`, horizontally aligned inside `bounds`.
///
/// The width comes from [`TextRenderer::measure_styled`], never from a
/// rasterized bitmap: [`TextRenderer::rasterize_styled`] returns a bitmap
/// exactly `max_width` wide (it is a drawing surface), so centring by
/// `TextBitmap::width` moves a chip's label by half the chip. The height is
/// the style's line box, which is what `align-items:center` in the delivery
/// centres.
pub fn text_rect(
    renderer: &mut TextRenderer,
    text: &str,
    style: TextStyle,
    bounds: Rect,
    align: Align,
) -> Rect {
    let width = renderer.measure_styled(text, style);
    let height = style.line_height;
    let mut x = match align {
        Align::Start | Align::Stretch => bounds.x,
        Align::Center => bounds.x + (bounds.width - width) * 0.5,
        Align::End => bounds.right() - width,
    };
    // A label wider than its box is pinned to the left edge instead of
    // hanging outside it; the caller is expected to ellipsize/wrap it.
    if width > bounds.width {
        x = bounds.x;
    }
    let max_x = (bounds.right() - width).max(bounds.x);
    Rect::new(
        x.round().clamp(bounds.x.round(), max_x.round()),
        (bounds.y + (bounds.height - height) * 0.5).round(),
        width,
        height,
    )
}

/// Draw one line of styled text aligned inside `bounds`.
///
/// Vertical alignment is the line box, not the glyph ink: a caller does not
/// need to know that Inter's cap height is shorter than its ascender. Returns
/// the rect the text was placed in so callers can reuse the geometry (for a
/// hit target or a dump) without measuring twice.
#[allow(clippy::too_many_arguments)]
pub fn draw_styled_aligned(
    renderer: &mut TextRenderer,
    canvas: &mut crate::RasterSurface,
    text: &str,
    style: TextStyle,
    color: TextColor,
    bounds: Rect,
    align: Align,
) -> Rect {
    let rect = text_rect(renderer, text, style, bounds, align);
    renderer.draw_styled(
        canvas,
        text,
        rect.x as i32,
        rect.y as i32,
        bounds.width.max(rect.width),
        style,
        color,
    );
    rect
}

/// Named-rectangle dump for scene tests.
///
/// Enabled only when `AURORA_LAYOUT_DUMP` is set to something other than
/// `0`, so a release session prints nothing. The format is deliberately
/// greppable and stable:
///
/// ```text
/// layout name=titlebar x=88 y=0 w=1352 h=35
/// ```
#[derive(Clone, Copy, Debug)]
pub struct LayoutDump {
    enabled: bool,
}

impl LayoutDump {
    /// Read the environment once for this surface.
    pub fn from_env() -> Self {
        let enabled =
            std::env::var_os(DUMP_ENV).is_some_and(|value| !value.is_empty() && value != "0");
        Self { enabled }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Print one rectangle if dumping is enabled.
    pub fn rect(&self, name: &str, rect: Rect) {
        if self.enabled {
            print_rect(name, rect);
        }
    }
}

/// Print one named rectangle when `AURORA_LAYOUT_DUMP` is enabled.
///
/// The `LayoutDump` form is for a surface that dumps several rects and wants
/// to read the variable once; this is the one-rect convenience.
pub fn dump_rect(name: &str, rect: Rect) {
    if std::env::var_os(DUMP_ENV).is_some_and(|value| !value.is_empty() && value != "0") {
        print_rect(name, rect);
    }
}

fn print_rect(name: &str, rect: Rect) {
    println!(
        "layout name={} x={} y={} w={} h={}",
        name,
        rect.x.round() as i32,
        rect.y.round() as i32,
        rect.width.round() as i32,
        rect.height.round() as i32
    );
}

#[cfg(test)]
mod tests;
