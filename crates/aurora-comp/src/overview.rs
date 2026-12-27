//! The workspace overview: four columns, one per workspace.
//!
//! Pure geometry, so the column and thumbnail rectangles can be tested without
//! a renderer — the compositor both paints and hit-tests through this module,
//! and the two disagreeing is exactly the bug the tests exist to prevent.
//!
//! The design (`prototype.html`, `.ov`):
//!
//! - a 40/24/28/100 padded box (the 100 px left clears the Dock), centred;
//! - a header line, then four 560 px columns with a 12 px gap;
//! - each column has a 15 px radius, 11 px padding, a header with the number
//!   and a count, then 189 px miniatures with an 18 px label each;
//! - an empty column shows a dashed slot that accepts a dragged window;
//! - a footer line with the keyboard hints.
//!
//! Columns shrink with the output rather than clipping: the overview has to be
//! usable at 1280×800 and on a small secondary output.

/// One workspace column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    /// The column's own rectangle.
    pub rect: Rect,
    /// The inner header strip (number, optional name, status, and actions).
    pub header: Rect,
    /// Rename pencil button (`22 × 22`) inside the header.
    pub rename_button: Rect,
    /// Delete `×` button (`22 × 22`) at the right edge of the header.
    pub delete_button: Rect,
    /// Inline rename input box inside the header (`workspaces-v2.css` `.ov-rename-input`).
    pub rename_input: Rect,
    /// Where the first miniature's top edge goes.
    pub content_top: i32,
    /// The dashed drop target, when the column has room for one.
    pub empty: Option<Rect>,
}

/// A thumbnail slot inside a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    /// Column index, which is also the workspace index.
    pub column: usize,
    /// The miniature's rectangle.
    pub mini: Rect,
    /// The 18 px label strip under it.
    pub label: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    fn translate(&mut self, x: i32, y: i32) {
        self.x += x;
        self.y += y;
    }

    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width: width.max(0),
            height: height.max(0),
        }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && y >= f64::from(self.y)
            && x < f64::from(self.x + self.width)
            && y < f64::from(self.y + self.height)
    }

    /// The same rectangle with `inset` px trimmed from every side.
    pub fn inset(&self, inset: i32) -> Self {
        Rect::new(
            self.x + inset,
            self.y + inset,
            self.width - inset * 2,
            self.height - inset * 2,
        )
    }
}

/// Default four workspaces; dynamic workspace count ranges over `1..=9` (B20).
pub const COLUMNS: usize = 4;
pub const MIN_COLUMNS: usize = 1;
pub const MAX_COLUMNS: usize = 9;
/// Maximum width of a single column when 1 or 2 workspaces are shown (`workspaces-v2.css`).
pub const MAX_SPARSE_COL_W: i32 = 420;
/// Column header action button size (`workspaces-v2.css` `.ov-act`).
pub const ACTION_BTN: i32 = 22;
pub const ACTION_GAP: i32 = 2;
/// Top-right "+ New workspace" button (`workspaces-v2.css` `.ov-add`).
pub const ADD_BTN_W: i32 = 112;
pub const ADD_BTN_H: i32 = 26;
/// Gap between columns, and between miniatures inside one.
pub const GAP: i32 = 12;
/// The design's column height.
pub const COLUMN_HEIGHT: i32 = 560;
/// `prototype.html`: `.ov-col` has a 15 px corner radius; `.ov-mini` has 9 px.
pub const COLUMN_RADIUS: f32 = 15.0;
pub const MINI_RADIUS: f32 = 9.0;

/// Rounded filled card + rounded stroke shader for overview columns (15 px) and
/// window thumbnails (9 px). Uses a 1×1 white dummy texture so Smithay's custom
/// texture shader pipeline handles positioning, scale, and damage clipping.
pub const CARD_SHADER: &str = r#"
#version 100
//_DEFINES_
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform sampler2D tex;
uniform float alpha;
uniform vec2 size;
uniform float radius;
uniform float border_width;
uniform vec4 fill_color;
uniform vec4 border_color;
varying vec2 v_coords;

void main() {
    vec2 p = v_coords * size;
    vec2 half_size = size * 0.5;
    float r = min(radius, min(half_size.x, half_size.y));
    vec2 q = abs(p - half_size) - (half_size - vec2(r));
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
    float outer = clamp(0.5 - d, 0.0, 1.0);
    if (outer <= 0.001) {
        discard;
    }
    vec4 color = fill_color;
    if (border_width > 0.0) {
        float inner = clamp(0.5 - (d + border_width), 0.0, 1.0);
        float ring = clamp(outer - inner, 0.0, 1.0);
        color = fill_color * inner + border_color * ring;
    } else {
        color = fill_color * outer;
    }
    // Keep texture sample referenced so GLES drivers preserve the binding.
    float t = texture2D(tex, vec2(0.5, 0.5)).a;
    gl_FragColor = color * (alpha * t);
}
"#;
/// Inner padding of a column, and the gap between its children.
pub const COLUMN_PAD: i32 = 11;
pub const COLUMN_GAP: i32 = 9;
/// The header strip: index + optional name + status + 22 px actions + 1 px rule (`workspaces-v2.css`).
pub const HEADER_H: i32 = 26;
/// A miniature is the design's 189 px; its label overlaps it by 4 px.
pub const MINI_H: i32 = 189;
pub const LABEL_H: i32 = 18;
pub const LABEL_OVERLAP: i32 = 4;
/// A tiny column cannot shrink below this or the thumbnail stops reading as a
/// window at all.
pub const MINI_MIN_H: i32 = 60;
/// The outer padding: left clears the Dock, the rest is the design's.
pub const PAD_TOP: i32 = 40;
pub const PAD_RIGHT: i32 = 24;
pub const PAD_BOTTOM: i32 = 28;
pub const PAD_LEFT: i32 = 100;
/// The header line above the columns and the hints below them.
pub const TITLE_H: i32 = 26;
pub const FOOT_H: i32 = 26;

/// The whole overview: the title line, add button, dynamic columns (1..=9) and footer.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub title: Rect,
    pub add_button: Rect,
    pub columns: Vec<Column>,
    pub rows: usize,
    pub cols: usize,
    pub footer: Rect,
}

impl Layout {
    pub fn translate(&mut self, x: i32, y: i32) {
        self.title.translate(x, y);
        self.add_button.translate(x, y);
        self.footer.translate(x, y);
        for column in &mut self.columns {
            column.rect.translate(x, y);
            column.header.translate(x, y);
            column.rename_button.translate(x, y);
            column.delete_button.translate(x, y);
            column.rename_input.translate(x, y);
            column.content_top += y;
            if let Some(empty) = column.empty.as_mut() {
                empty.translate(x, y);
            }
        }
    }
}

/// Lay out the overview for `width` × `height` with the default 4 workspaces.
#[allow(dead_code)]
pub fn layout(width: i32, height: i32) -> Layout {
    layout_for(width, height, COLUMNS)
}

/// Lay out the overview for `width` × `height` and `count` workspaces (`1..=9`).
///
/// Matches `aurora-studio/workspaces-v2.css`:
/// - `1..=4`: single row; `1..=2` cap column width at 420 px centered, `3..=4`
///   fill the box evenly (4 columns at 1440×900 = exact 320×560 px).
/// - `5..=9`: two balanced rows (`cols = ceil(count / 2)`), equal row height
///   inside the same 560 px container with no scrolling.
pub fn layout_for(width: i32, height: i32, count: usize) -> Layout {
    let width = width.max(1);
    let height = height.max(1);
    let count = count.clamp(MIN_COLUMNS, MAX_COLUMNS);
    // The padded box; a short output keeps a positive height by clamping.
    let box_x = PAD_LEFT.min(width / 4);
    let box_w = (width - box_x - PAD_RIGHT).max(1);
    let box_top = PAD_TOP.min(height / 8);
    let box_h = (height - box_top - PAD_BOTTOM).max(1);

    // The columns keep the design's 560 px unless the output cannot hold them,
    // in which case they take what the box leaves after the title and footer.
    let total_col_h = COLUMN_HEIGHT.min((box_h - TITLE_H - FOOT_H).max(120));
    let total_h = TITLE_H + total_col_h + FOOT_H;
    let top = box_top + ((box_h - total_h) / 2).max(0);

    let (rows, cols) = if count <= 4 {
        (1, count)
    } else {
        (2, count.div_ceil(2))
    };
    let row_h = if rows == 1 {
        total_col_h
    } else {
        ((total_col_h - GAP) / 2).max(80)
    };
    let raw_col_w = ((box_w - GAP * (cols as i32 - 1)) / cols as i32).max(40);
    let col_w = if rows == 1 && cols <= 2 {
        raw_col_w.min(MAX_SPARSE_COL_W)
    } else {
        raw_col_w
    };
    let grid_w = col_w * cols as i32 + GAP * (cols as i32 - 1);
    let grid_x = if rows == 1 && cols <= 2 {
        box_x + ((box_w - grid_w) / 2).max(0)
    } else {
        box_x
    };

    let columns = (0..count)
        .map(|index| {
            let row = index / cols;
            let col = index % cols;
            let rect = Rect::new(
                grid_x + col as i32 * (col_w + GAP),
                top + TITLE_H + row as i32 * (row_h + GAP),
                col_w,
                row_h,
            );
            let inner = rect.inset(COLUMN_PAD);
            let header = Rect::new(inner.x, inner.y, inner.width, HEADER_H);
            let btn_y = header.y + ((header.height - 4 - ACTION_BTN) / 2).max(0);
            let delete_button = Rect::new(
                header.x + header.width - ACTION_BTN,
                btn_y,
                ACTION_BTN,
                ACTION_BTN,
            );
            let rename_button = Rect::new(
                delete_button.x - ACTION_GAP - ACTION_BTN,
                btn_y,
                ACTION_BTN,
                ACTION_BTN,
            );
            let input_x = header.x + 24;
            let rename_input = Rect::new(
                input_x,
                btn_y,
                (header.x + header.width - input_x).max(24),
                ACTION_BTN,
            );
            let content_top = inner.y + HEADER_H + COLUMN_GAP;
            let content_bottom = inner.y + inner.height;
            // The dashed slot fills whatever the miniatures leave; a column
            // whose miniatures fill it has no slot.
            let empty = Rect::new(
                inner.x,
                content_top,
                inner.width,
                content_bottom - content_top,
            );
            Column {
                rect,
                header,
                rename_button,
                delete_button,
                rename_input,
                content_top,
                empty: (empty.height > 24).then_some(empty),
            }
        })
        .collect();

    let add_w = ADD_BTN_W.min((box_w / 2).max(60));
    let add_button = Rect::new(
        box_x + box_w - add_w,
        top - 2,
        add_w,
        ADD_BTN_H.min(TITLE_H + 4),
    );

    Layout {
        title: Rect::new(box_x + 2, top, (box_w - add_w - 16).max(40), TITLE_H - GAP),
        add_button,
        columns,
        rows,
        cols,
        footer: Rect::new(
            box_x + 2,
            top + TITLE_H + total_col_h + 2,
            box_w - 4,
            FOOT_H - 4,
        ),
    }
}

/// Place `count` minis in a column.
///
/// Up to two fit at the design's 189 px. A workspace with more shrinks them
/// evenly instead of pushing the extras under the footer: a third window that
/// cannot be seen or dragged is worse than a smaller thumbnail.
pub fn slots(column: &Column, count: usize) -> Vec<Slot> {
    if count == 0 {
        return Vec::new();
    }
    let inner_bottom = column.rect.y + column.rect.height - COLUMN_PAD;
    let available = (inner_bottom - column.content_top).max(1);
    let natural = MINI_H + LABEL_H - LABEL_OVERLAP + COLUMN_GAP;
    // The last mini does not need the trailing gap.
    let fits = ((available + COLUMN_GAP) / natural).max(1) as usize;
    let mini_h = if count <= fits {
        MINI_H
    } else {
        // Divide by the count and take the label off each slot.
        let pitch = (available + COLUMN_GAP) / count as i32;
        (pitch - (LABEL_H - LABEL_OVERLAP) - COLUMN_GAP).max(MINI_MIN_H)
    };
    (0..count)
        .map(|index| {
            let mini = Rect::new(
                column.rect.x + COLUMN_PAD,
                column.content_top + index as i32 * (mini_h + COLUMN_GAP),
                column.rect.width - 2 * COLUMN_PAD,
                mini_h,
            );
            let label = Rect::new(mini.x, mini.y + mini_h - LABEL_OVERLAP, mini.width, LABEL_H);
            Slot {
                column: 0,
                mini,
                label,
            }
        })
        .collect()
}

/// The column a pointer at (`x`, `y`) is over, if any.
pub fn column_at(layout: &Layout, x: f64, y: f64) -> Option<usize> {
    layout
        .columns
        .iter()
        .position(|column| column.rect.contains(x, y))
}

/// Whether (`x`, `y`) hits the top-right "+ New workspace" button.
pub fn add_button_at(layout: &Layout, x: f64, y: f64) -> bool {
    layout.add_button.contains(x, y)
}

/// Which column's rename button (`22 × 22`) contains (`x`, `y`).
pub fn rename_button_at(layout: &Layout, x: f64, y: f64) -> Option<usize> {
    layout
        .columns
        .iter()
        .position(|column| column.rename_button.contains(x, y))
}

/// Which column's delete `×` button (`22 × 22`) contains (`x`, `y`).
pub fn delete_button_at(layout: &Layout, x: f64, y: f64) -> Option<usize> {
    layout
        .columns
        .iter()
        .position(|column| column.delete_button.contains(x, y))
}

/// Which column's header bar contains (`x`, `y`) (for double-click rename).
pub fn header_at(layout: &Layout, x: f64, y: f64) -> Option<usize> {
    layout
        .columns
        .iter()
        .position(|column| column.header.contains(x, y))
}

/// The `(column, slot)` a pointer is over, if any.
///
/// Uses the miniature plus its label: the label is the window's title line and
/// is as much a part of what the user is pointing at as the picture is.
pub fn slot_at(layout: &Layout, counts: &[usize], x: f64, y: f64) -> Option<(usize, usize)> {
    for (column_index, column) in layout.columns.iter().enumerate() {
        let count = counts.get(column_index).copied().unwrap_or(0);
        for (slot_index, slot) in slots(column, count).iter().enumerate() {
            let hit = Rect::new(
                slot.mini.x,
                slot.mini.y,
                slot.mini.width,
                slot.mini.height + LABEL_H - LABEL_OVERLAP,
            );
            if hit.contains(x, y) {
                return Some((column_index, slot_index));
            }
        }
    }
    None
}

/// The scale that fits a `content` window inside a `box` without cropping.
pub fn fit_scale(box_width: i32, box_height: i32, content: (i32, i32)) -> f32 {
    let (content_w, content_h) = (content.0.max(1), content.1.max(1));
    (box_width as f32 / content_w as f32)
        .min(box_height as f32 / content_h as f32)
        .clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference() -> Layout {
        // The design's 1440×900.
        layout(1440, 900)
    }

    #[test]
    fn there_are_four_columns_at_the_designs_geometry() {
        let layout = reference();
        assert_eq!(layout.columns.len(), 4);
        for column in &layout.columns {
            assert_eq!(column.rect.height, COLUMN_HEIGHT, "the design's 560 px");
            // 1440 − 100 left − 24 right − 3 gaps = 1316; four columns = 320.
            assert_eq!(column.rect.width, 320);
        }
        for pair in layout.columns.windows(2) {
            let gap = pair[1].rect.x - (pair[0].rect.x + pair[0].rect.width);
            assert_eq!(gap, GAP, "columns are 12 px apart");
        }
        // The box is deliberately not centred: the design's left padding is
        // 100 px to clear the Dock and the right is 24, so the columns sit
        // right of centre on purpose.
        let first = &layout.columns[0];
        let last = &layout.columns[3];
        assert_eq!(first.rect.x, PAD_LEFT);
        assert_eq!(1440 - (last.rect.x + last.rect.width), PAD_RIGHT);
    }

    #[test]
    fn the_header_rule_sits_below_the_number_and_above_the_first_miniature() {
        let layout = reference();
        let column = &layout.columns[0];
        assert!(column.header.y > column.rect.y + COLUMN_PAD - 1);
        assert!(column.header.height >= 20, "a 9.5 px line and a rule");
        assert!(
            column.content_top > column.header.y + column.header.height,
            "the first miniature starts below the header rule"
        );
    }

    #[test]
    fn two_miniatures_fit_at_the_design_height_and_a_third_shrinks_them() {
        let layout = reference();
        let column = &layout.columns[0];
        let two = slots(column, 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].mini.height, MINI_H, "two keep the 189 px height");
        let inner_bottom = column.rect.y + column.rect.height - COLUMN_PAD;
        assert!(
            two[1].label.y + two[1].label.height <= inner_bottom + LABEL_OVERLAP,
            "the second label stays inside the column"
        );

        let three = slots(column, 3);
        assert_eq!(three.len(), 3);
        assert!(
            three[0].mini.height < MINI_H,
            "a third miniature must shrink to fit"
        );
        assert!(
            three[2].label.y + three[2].label.height <= inner_bottom + LABEL_OVERLAP,
            "and the third still stays inside the column"
        );
        // Shrinking must not collapse the thumbnail to nothing.
        assert!(three[0].mini.height >= MINI_MIN_H);
    }

    #[test]
    fn a_crowded_workspace_keeps_every_slot_usable() {
        let layout = reference();
        let column = &layout.columns[0];
        let slots = slots(column, 6);
        assert_eq!(slots.len(), 6);
        for slot in &slots {
            assert!(slot.mini.height >= MINI_MIN_H, "slots never collapse");
            assert!(slot.mini.width > 0);
            // Every slot is painted and therefore hit-testable.
            assert_eq!(
                slot_at(
                    &layout,
                    &[6, 0, 0, 0],
                    slot.mini.x as f64 + 5.0,
                    slot.mini.y as f64 + 5.0
                ),
                Some((0, slots.iter().position(|s| s.mini == slot.mini).unwrap()))
            );
        }
    }

    #[test]
    fn an_empty_column_offers_a_drop_target_that_reaches_the_bottom() {
        let layout = reference();
        for column in &layout.columns {
            let empty = column.empty.expect("an empty column has a drop slot");
            assert!(empty.y >= column.content_top);
            assert_eq!(
                empty.y + empty.height,
                column.rect.y + column.rect.height - COLUMN_PAD,
                "the dashed slot fills the column"
            );
        }
    }

    #[test]
    fn slot_hit_testing_uses_the_label_too() {
        let layout = reference();
        let column = &layout.columns[0];
        let slot = slots(column, 1)[0];
        // A click on the picture and one on the title line both select it.
        assert_eq!(
            slot_at(
                &layout,
                &[1, 0, 0, 0],
                slot.mini.x as f64 + 10.0,
                slot.mini.y as f64 + 10.0
            ),
            Some((0, 0))
        );
        assert_eq!(
            slot_at(
                &layout,
                &[1, 0, 0, 0],
                slot.label.x as f64 + 10.0,
                slot.label.y as f64 + 8.0
            ),
            Some((0, 0))
        );
        // The gap between columns belongs to no column.
        let between = (column.rect.x + column.rect.width) as f64 + 4.0;
        assert_eq!(
            column_at(&layout, between, column.rect.y as f64 + 40.0),
            None
        );
    }

    #[test]
    fn a_small_output_shrinks_the_columns_instead_of_clipping_them() {
        // 1280×800 is the headless test size and a common laptop panel.
        let layout = layout(1280, 800);
        let last = &layout.columns[3];
        assert!(
            last.rect.x + last.rect.width <= 1280,
            "the fourth column must stay on screen"
        );
        assert!(
            layout.columns[0].rect.width < 320,
            "a narrower output gives narrower columns"
        );
        // And the whole thing fits vertically.
        assert!(layout.footer.y + layout.footer.height <= 800);
    }

    #[test]
    fn a_short_output_does_not_produce_negative_or_overflowing_rectangles() {
        // A 640×400 secondary output is below anything the design targets, but
        // `layout` must not generate negative sizes or place the footer
        // off-screen.
        let layout = layout(640, 400);
        for column in &layout.columns {
            assert!(column.rect.width > 0);
            assert!(column.rect.height > 0);
            assert!(column.rect.x + column.rect.width <= 640);
            assert!(column.rect.y + column.rect.height <= 400);
        }
        assert!(layout.footer.y + layout.footer.height <= 400);
    }

    #[test]
    fn a_thumbnail_is_scaled_to_fit_without_cropping_or_enlarging() {
        // A 720×470 window into a 298×189 miniature is height-limited:
        // 298/720 = 0.414 but 189/470 = 0.402, so the height wins.
        let scale = fit_scale(298, 189, (720, 470));
        assert!((scale - 189.0 / 470.0).abs() < 0.001);
        // A wide window is width-limited instead.
        let wide = fit_scale(298, 189, (2000, 400));
        assert!((wide - 298.0 / 2000.0).abs() < 0.001);
        // A tiny window is not blown up past 1:1.
        assert_eq!(fit_scale(298, 189, (100, 60)), 1.0);
        // A zero-size client cannot divide by zero.
        assert!(fit_scale(298, 189, (0, 0)) > 0.0);
    }

    #[test]
    fn dynamic_layouts_cover_one_through_nine_workspaces() {
        for count in MIN_COLUMNS..=MAX_COLUMNS {
            let l = layout_for(1440, 900, count);
            assert_eq!(l.columns.len(), count);
            if count <= 4 {
                assert_eq!(l.rows, 1);
                assert_eq!(l.cols, count);
            } else {
                assert_eq!(l.rows, 2);
                assert_eq!(l.cols, count.div_ceil(2));
            }
            for col in &l.columns {
                assert!(col.rect.width > 0 && col.rect.height > 0);
                assert!(col.rect.x >= PAD_LEFT && col.rect.x + col.rect.width <= 1440 - PAD_RIGHT);
                assert!(col.delete_button.x >= col.rename_button.x + col.rename_button.width);
                assert!(col.header.contains(
                    f64::from(col.delete_button.x + 2),
                    f64::from(col.delete_button.y + 2)
                ));
            }
            // Compact 800×600 never overflows or produces negative bounds.
            let compact = layout_for(800, 600, count);
            assert_eq!(compact.columns.len(), count);
            for col in &compact.columns {
                assert!(col.rect.width > 0 && col.rect.height > 0);
                assert!(col.rect.x + col.rect.width <= 800);
                assert!(col.rect.y + col.rect.height <= 600);
            }
        }
        // Sparse 1..=2 columns are capped at 420 px and centered.
        let one = layout_for(1440, 900, 1);
        assert_eq!(one.columns[0].rect.width, MAX_SPARSE_COL_W);
    }
}
