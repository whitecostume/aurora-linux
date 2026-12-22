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
mod tests {
    use super::*;
    use crate::WEIGHT_LABEL;

    fn bounds(width: f32, height: f32) -> Rect {
        Rect::new(0.0, 0.0, width, height)
    }

    #[test]
    fn fixed_items_keep_their_size_and_gap() {
        let items = [Item::fixed(16.0), Item::fixed(40.0)];
        let rects = row(
            bounds(300.0, 60.0),
            Edges::new(0.0, 8.0, 0.0, 11.0),
            7.0,
            &items,
            Align::Center,
            Justify::Start,
        );
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].x, 11.0);
        assert_eq!(rects[0].width, 16.0);
        assert_eq!(rects[0].y, (60.0 - 16.0) / 2.0);
        assert_eq!(rects[1].x, 11.0 + 16.0 + 7.0);
        assert_eq!(rects[1].width, 40.0);
        // The second item is 40 px tall and centred, not stretched.
        assert_eq!(rects[1].height, 40.0);
        assert_eq!(rects[1].y, (60.0 - 40.0) / 2.0);
    }

    #[test]
    fn flex_items_share_the_remaining_width_equally() {
        let items = [
            Item::fixed(100.0),
            Item::flex(),
            Item::flex(),
            Item::fixed(50.0),
        ];
        // 400 - 150 - 3*10 = 220, so each flex item gets 110.
        let rects = row(
            bounds(400.0, 40.0),
            Edges::default(),
            10.0,
            &items,
            Align::Stretch,
            Justify::Start,
        );
        assert_eq!(rects[0].width, 100.0);
        assert_eq!(rects[1].width, 110.0);
        assert_eq!(rects[2].width, 110.0);
        assert_eq!(rects[3].width, 50.0);
        assert_eq!(rects[1].x, 110.0);
        assert_eq!(rects[2].x, 230.0);
        assert_eq!(rects[3].x, 350.0);
        assert_eq!(rects[3].right(), 400.0);
    }

    #[test]
    fn a_trailing_spacer_is_the_margin_left_auto_equivalent() {
        // The delivery's titlebar: icon, title, then the controls pushed to
        // the right edge by `margin-left:auto`.
        let items = [Item::fixed(16.0), Item::fixed(100.0), Item::spacer()];
        let rects = row(
            bounds(700.0, 34.0),
            Edges::new(0.0, 8.0, 0.0, 11.0),
            7.0,
            &items,
            Align::Center,
            Justify::Start,
        );
        assert_eq!(rects[0].x, 11.0);
        assert_eq!(rects[1].x, 34.0);
        // 700 - 11 - 8 - 16 - 100 - 2*7 = 551; the spacer ends at the right
        // padding edge.
        assert_eq!(rects[2].width, 551.0);
        assert_eq!(rects[2].right(), 692.0);
    }

    #[test]
    fn a_chip_centres_its_label_by_measure_not_by_the_bitmap_width() {
        let mut renderer = TextRenderer::new();
        let style = TextStyle::new(11.5, 16.68, "Inter").weight(WEIGHT_LABEL);
        let label = "OK";
        let measured = renderer.measure_styled(label, style);

        let chip = Rect::new(100.0, 20.0, 60.0, 28.0);
        let placed = text_rect(&mut renderer, label, style, chip, Align::Center);
        assert!(
            (placed.center_x() - chip.center_x()).abs() <= 0.5,
            "label centre {} is not the chip centre {}",
            placed.center_x(),
            chip.center_x()
        );
        assert_eq!(placed.width, measured);
        assert_eq!(placed.height, style.line_height);

        // A chip only as wide as its label still centres: there is no fixed
        // left padding to fight with, and the 1 px rounding is symmetric.
        let tight = Rect::new(100.0, 20.0, measured.ceil(), 28.0);
        let tight_placed = text_rect(&mut renderer, label, style, tight, Align::Center);
        assert!(
            (tight_placed.center_x() - tight.center_x()).abs() <= 0.5,
            "tight chip centre {} is not {}",
            tight_placed.center_x(),
            tight.center_x()
        );
        assert!(tight_placed.x >= tight.x);

        // The rasterized bitmap is as wide as its drawing surface. Aligning
        // by that width would shift the label by half the chip; this is the
        // regression the helper exists to prevent.
        let bitmap = renderer.rasterize_styled(label, style, [255; 4], chip.width);
        assert_eq!(bitmap.width as f32, chip.width);
        assert_ne!(bitmap.width as f32, measured);
    }

    #[test]
    fn a_right_aligned_label_ends_on_the_bounds_edge() {
        let mut renderer = TextRenderer::new();
        let style = TextStyle::new(11.0, 16.0, "Inter");
        let placed = text_rect(
            &mut renderer,
            "5 items",
            style,
            Rect::new(250.0, 10.0, 100.0, 24.0),
            Align::End,
        );
        assert!(
            (placed.right() - 350.0).abs() <= 0.5,
            "right edge {} should sit on 350",
            placed.right()
        );
        assert_eq!(placed.y, 10.0 + (24.0 - 16.0) / 2.0);
    }

    #[test]
    fn a_footer_item_is_pinned_to_the_bottom_of_a_column() {
        let items = [Item::flex(), Item::fixed(20.0)];
        let rects = column(
            Rect::new(0.0, 0.0, 300.0, 500.0),
            Edges::all(14.0),
            0.0,
            &items,
            Align::Stretch,
            Justify::Start,
        );
        assert_eq!(rects[0].y, 14.0);
        assert_eq!(rects[0].height, 500.0 - 14.0 * 2.0 - 20.0);
        assert_eq!(rects[1].bottom(), 500.0 - 14.0);
        // A stretch item fills the inner width, not the outer border box.
        assert_eq!(rects[1].x, 14.0);
        assert_eq!(rects[1].width, 272.0);
    }

    #[test]
    fn a_three_column_grid_distributes_the_rounded_remainder() {
        let rects = grid_columns(Rect::new(10.0, 20.0, 101.0, 80.0), Edges::default(), 8.0, 3);
        assert_eq!(rects.len(), 3);
        // Width 101, gaps 16, usable 85: 28.33 px per column. The 1 px
        // remainder must land inside one column, not after the last one.
        assert_eq!(rects.iter().map(|r| r.width).sum::<f32>(), 85.0);
        assert_eq!(rects[0].x, 10.0);
        assert_eq!(rects[2].right(), 111.0);
        assert!(rects.iter().any(|r| r.width == 29.0));
        for pair in rects.windows(2) {
            assert_eq!(pair[0].right() + 8.0, pair[1].x);
        }

        // A width that does not divide evenly leaves a ±1 px remainder; the
        // columns must still be contiguous and end on the inner edge.
        let rects = grid_columns(Rect::new(0.0, 0.0, 100.0, 80.0), Edges::default(), 8.0, 3);
        assert_eq!(rects.iter().map(|r| r.width).sum::<f32>() + 16.0, 100.0);
        for pair in rects.windows(2) {
            assert_eq!(pair[0].right() + 8.0, pair[1].x);
        }
        assert_eq!(rects[2].right(), 100.0);
    }

    #[test]
    fn fractional_bounds_round_without_overflowing() {
        let rects = row(
            Rect::new(10.4, 5.7, 101.3, 33.2),
            Edges::new(1.2, 8.6, 1.0, 11.4),
            7.0,
            &[Item::fixed(16.0), Item::flex()],
            Align::Stretch,
            Justify::Start,
        );
        let inner_left = (10.4_f32 + 11.4).round();
        let inner_right = (10.4_f32 + 101.3 - 8.6).round();
        assert_eq!(rects[0].x, inner_left);
        for rect in &rects {
            assert_eq!(rect.x, rect.x.round(), "x must be a whole pixel");
            assert_eq!(rect.y, rect.y.round(), "y must be a whole pixel");
            assert_eq!(rect.width, rect.width.round());
            assert_eq!(rect.height, rect.height.round());
            assert!(rect.x >= inner_left, "left edge escaped the padding box");
            assert!(rect.right() <= inner_right, "right edge escaped the box");
        }
        assert_eq!(rects[1].right(), inner_right);
    }

    #[test]
    fn overflow_shrinks_fixed_items_instead_of_leaving_the_box() {
        let rects = row(
            bounds(100.0, 30.0),
            Edges::default(),
            10.0,
            &[Item::fixed(80.0), Item::fixed(80.0)],
            Align::Stretch,
            Justify::Start,
        );
        assert_eq!(rects[0].width, 45.0);
        assert_eq!(rects[1].x, 55.0);
        assert_eq!(rects[1].right(), 100.0);
    }

    #[test]
    fn justify_end_and_space_between_match_the_designs_footer_rows() {
        let items = [Item::fixed(20.0), Item::fixed(20.0)];
        let end = row(
            bounds(200.0, 20.0),
            Edges::default(),
            0.0,
            &items,
            Align::Center,
            Justify::End,
        );
        assert_eq!(end[0].x, 160.0);
        assert_eq!(end[1].x, 180.0);

        let spread = row(
            bounds(200.0, 20.0),
            Edges::default(),
            0.0,
            &items,
            Align::Center,
            Justify::SpaceBetween,
        );
        assert_eq!(spread[0].x, 0.0);
        assert_eq!(spread[1].x, 180.0);
    }

    #[test]
    fn text_alignment_does_not_depend_on_the_drawing_surface_width() {
        let mut renderer = TextRenderer::new();
        let style = TextStyle::new(12.0, 18.0, "Inter");
        let chip = Rect::new(40.0, 10.0, 160.0, 30.0);
        let centred = text_rect(&mut renderer, "Aurora", style, chip, Align::Center);

        // The same label in the same box laid out after rasterizing into a
        // narrow and a wide surface must not move.
        for surface_width in [40.0, 400.0] {
            let _ = renderer.rasterize_styled("Aurora", style, [255; 4], surface_width);
            let again = text_rect(&mut renderer, "Aurora", style, chip, Align::Center);
            assert_eq!(centred, again);
        }
    }

    #[test]
    fn vertical_centring_uses_the_line_box() {
        let mut renderer = TextRenderer::new();
        let style = TextStyle::new(11.5, 16.68, "Inter");
        let placed = text_rect(
            &mut renderer,
            "Files",
            style,
            Rect::new(0.0, 0.0, 200.0, 34.0),
            Align::Start,
        );
        assert_eq!(placed.y, ((34.0_f32 - 16.68) / 2.0).round());
        assert_eq!(placed.height, 16.68);

        // The ink is centred inside the line box SkParagraph gave us; a 34 px
        // row and a 20 px row both put the line box in the middle.
        let short = text_rect(
            &mut renderer,
            "Files",
            style,
            Rect::new(0.0, 0.0, 200.0, 20.0),
            Align::Start,
        );
        assert_eq!(short.y, ((20.0_f32 - 16.68) / 2.0).round());
    }

    #[test]
    fn a_grid_with_no_columns_is_empty() {
        assert!(grid_columns(bounds(100.0, 100.0), Edges::default(), 8.0, 0).is_empty());
    }
}
