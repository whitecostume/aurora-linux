//! Editor layout, rendering and hit regions shared with the event handlers.

use super::syntax::document_language;
use super::{App, PromptKind, Rect, SceneNode, Settings, Status, TextSize, editor};
use aurora_common::theme::Theme;
use aurora_text::{RasterSurface, RowSpan, TextColor, TextStyle, TextWeight, WEIGHT_BODY};
use aurora_ui::scene::canvas_node;

const FONT_FAMILY: &str = "JetBrains Mono";
/// The design's `.ed-code` is 12 px at 1.95 line-height.
const FONT_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 23.4;
/// The design's `.ed-tabs` is 36 px; the tab strip is one row now, so the
/// toolbar shrank from 44 when it also carried a shortcut hint.
pub(super) const TOOLBAR: i32 = 36;
/// `.ed-tabs { padding: 0 10px }`.
const TABS_PADDING: i32 = 10;
/// `.ed-tab { height: 27px; padding: 0 9px }`; the 36 px strip centres it.
const TAB_HEIGHT: i32 = 27;
const TAB_PADDING: i32 = 9;
/// `.ed-tab .app-ic { width:14px; height:14px; border-radius:4px }`.
const TAB_ICON: i32 = 14;
/// `gap: 6px` inside `.ed-tab`.
const TAB_GAP: i32 = 6;
/// `.ed-status { gap: 15px }` between its entries.
const STATUS_GAP: i32 = 15;
/// The design's `.ed-status` is 25 px.
pub(super) const STATUS: i32 = 25;
/// `.ed-status { padding: 0 13px }`.
const STATUS_PADDING: i32 = 13;
pub(super) const FIND_HEIGHT: i32 = 40;
/// The design's `.ed-gutter` is 44 px at its 11.5 px line numbers.
pub(super) const GUTTER: i32 = 44;
pub(super) const PADDING: i32 = 12;

/// The design's `.ed-rail`: 178 px, a headed resource tree.
pub(super) const RAIL: i32 = 178;
/// A rail row, from `.ed-item { height:27px }`.
pub(super) const RAIL_ROW: i32 = 27;
/// The heading's own band, `.ed-rail-head`.
pub(super) const RAIL_HEAD: i32 = 30;

/// The shipped `resources/assets/icons/png/apps/editor-32.png` colours: a
/// violet tile with a pale document glyph. The tab strip has no image loader,
/// so the 14 px icon is this two-colour vector version of the same mark.
const EDITOR_ICON_BG: TextColor = TextColor::rgb(0x8A, 0x64, 0xF9);
const EDITOR_ICON_GLYPH: TextColor = TextColor::rgb(0xE1, 0xD7, 0xFD);

/// Horizontal slots of the `.ed-status` band.
///
/// The caret position keeps its full measured width; the metadata and the
/// filename are fixed slots. A transient action message only gets what is left
/// (and is dropped entirely when that is too little), because the position is
/// information the user needs and the message is a hint.
#[derive(Debug, PartialEq, Eq)]
struct StatusLayout {
    left: i32,
    left_width: i32,
    meta_x: i32,
    meta_visible: bool,
    message_x: i32,
    message_room: i32,
    file_x: i32,
    file_visible: bool,
}

fn lay_out_status(
    width: i32,
    status_left: i32,
    left_width: i32,
    meta_total: i32,
    file_width: i32,
    gap: i32,
    padding: i32,
) -> StatusLayout {
    let file_x = width - padding - file_width;
    let file_visible = status_left + left_width + gap <= file_x;
    let file_right = if file_visible {
        file_x - gap
    } else {
        width - padding
    };
    let meta_x = status_left + left_width + gap;
    let meta_visible = meta_x + meta_total <= file_right;
    let message_x = meta_x + meta_total + gap;
    let message_room = if meta_visible {
        (file_right - message_x).max(0)
    } else {
        0
    };
    StatusLayout {
        left: status_left,
        left_width,
        meta_x,
        meta_visible,
        message_x,
        message_room,
        file_x,
        file_visible,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TabHit {
    pub(super) index: usize,
    pub(super) bounds: Rect,
    pub(super) close: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolbarLayout {
    open_btn: Rect,
    new_btn: Rect,
    add_btn: Rect,
    state_x: i32,
    tabs_left: i32,
    tabs_right: i32,
    visible_tabs: Vec<(usize, Rect)>,
}

/// Compute `.ed-tabs` toolbar geometry so the visible menu "Open"/"New" buttons
/// and the pinned right-end `+` button stay visible and clickable even when tabs
/// overflow (UF2).
#[allow(clippy::too_many_arguments)]
fn compute_toolbar_layout(
    width: i32,
    toolbar_h: i32,
    tab_h: i32,
    open_w: i32,
    new_w: i32,
    state_w: i32,
    tab_widths: &[i32],
    active_tab: usize,
) -> ToolbarLayout {
    let tab_y = (toolbar_h - tab_h) / 2;
    let open_btn = Rect {
        x: TABS_PADDING,
        y: tab_y,
        width: open_w.max(36),
        height: tab_h,
    };
    let new_btn = Rect {
        x: open_btn.x + open_btn.width + 6,
        y: tab_y,
        width: new_w.max(36),
        height: tab_h,
    };
    let state_x = (width - TABS_PADDING - state_w).max(new_btn.x + new_btn.width + 40);
    let add_w = tab_h.clamp(24, 34);
    let add_btn = Rect {
        x: (state_x - 8 - add_w).max(new_btn.x + new_btn.width + 8),
        y: tab_y,
        width: add_w,
        height: tab_h,
    };
    let tabs_left = new_btn.x + new_btn.width + 12;
    let tabs_right = (add_btn.x - 6).max(tabs_left);
    let avail = (tabs_right - tabs_left).max(0);

    let mut visible_tabs = Vec::new();
    if avail > 0 && !tab_widths.is_empty() {
        let count = tab_widths.len();
        let active = active_tab.min(count - 1);
        let gap = 4;
        let total: i32 = tab_widths.iter().sum::<i32>() + gap * (count.saturating_sub(1) as i32);
        if total <= avail {
            let mut x = tabs_left;
            for (i, &w) in tab_widths.iter().enumerate() {
                visible_tabs.push((
                    i,
                    Rect {
                        x,
                        y: tab_y,
                        width: w,
                        height: tab_h,
                    },
                ));
                x += w + gap;
            }
        } else {
            // Overflow: fit as many tabs as possible anchored around active_tab
            // without ever colliding with the pinned `+` button.
            let min_w = 72;
            let per_tab =
                ((avail - gap * (count.saturating_sub(1) as i32)) / count as i32).clamp(min_w, 180);
            let max_visible = ((avail + gap) / (per_tab + gap)).max(1) as usize;
            let visible_count = max_visible.min(count);
            let start = active
                .saturating_sub(visible_count / 2)
                .min(count.saturating_sub(visible_count));
            let end = (start + visible_count).min(count);
            let slot_w = ((avail - gap * (visible_count.saturating_sub(1) as i32))
                / visible_count as i32)
                .max(32);
            let mut x = tabs_left;
            for i in start..end {
                let w = slot_w.min(tabs_right - x).max(0);
                if w <= 0 {
                    break;
                }
                visible_tabs.push((
                    i,
                    Rect {
                        x,
                        y: tab_y,
                        width: w,
                        height: tab_h,
                    },
                ));
                x += w + gap;
            }
        }
    }
    ToolbarLayout {
        open_btn,
        new_btn,
        add_btn,
        state_x,
        tabs_left,
        tabs_right,
        visible_tabs,
    }
}

impl App {
    pub(super) fn ime_cursor(&mut self, x: i32, y: i32, height: i32) {
        self.ime_cursor = Some([x, y, 2, height]);
    }

    // prototype.html .ed-code, .ed-gutter, .ed-tabs, .ed-status and .ed-size-find.
    pub(super) fn update_text_metrics(&mut self) {
        self.cell_width = self.text.monospace_advance(self.font_size(), FONT_FAMILY);
    }

    fn font_size(&self) -> f32 {
        FONT_SIZE * self.text_size.factor()
    }

    pub(super) fn line_height(&self) -> i32 {
        (LINE_HEIGHT * self.text_size.factor()).floor() as i32
    }

    pub(super) fn chrome_px(&self, base: i32) -> i32 {
        (base as f32 * self.text_size.factor()).round() as i32
    }

    pub(super) fn chrome_style(&self, font: f32, line: f32, family: &'static str) -> TextStyle {
        let factor = self.text_size.factor();
        TextStyle::new(font * factor, line * factor, family)
    }

    pub(super) fn visible_rows(&self) -> usize {
        let find = self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::Find);
        let find_height = if find && self.text_size != TextSize::Normal {
            self.chrome_px(FIND_HEIGHT)
        } else {
            0
        };
        let available = self.height as i32
            - self.chrome_px(TOOLBAR)
            - self.chrome_px(STATUS)
            - PADDING * 2
            - find_height;
        (available / self.line_height()).max(1) as usize
    }

    fn visible_columns(&self) -> usize {
        let rail = if self.text_size == TextSize::Normal {
            0
        } else {
            RAIL
        };
        let width = self.width as i32 - rail - self.chrome_px(GUTTER) - PADDING;
        if self.cell_width <= 0.0 {
            return 1;
        }
        ((width as f32 / self.cell_width).floor() as usize).max(1)
    }

    fn line_caret_x(&mut self, line: usize, column: usize) -> i32 {
        let prefix: String = self.tabs[self.active_tab]
            .document
            .line(line)
            .chars()
            .take(column)
            .skip(self.tabs[self.active_tab].scroll_column)
            .collect();
        self.text
            .measure_row(
                &prefix,
                self.font_size(),
                LINE_HEIGHT * self.text_size.factor(),
                FONT_FAMILY,
            )
            .round() as i32
    }

    /// Keep the caret inside the visible area.
    pub(super) fn ensure_caret_visible(&mut self) {
        let rows = self.visible_rows();
        let columns = self.visible_columns();
        let tab = &mut self.tabs[self.active_tab];
        let cursor = tab.document.cursor();
        tab.scroll_line = tab
            .scroll_line
            .clamp((cursor.line + 1).saturating_sub(rows), cursor.line);
        tab.scroll_column = tab
            .scroll_column
            .clamp((cursor.column + 1).saturating_sub(columns), cursor.column);
    }

    /// Truncate `text` to one line with an ellipsis when it exceeds `max_width`.
    ///
    /// The delivery's single-line labels (`.ed-item`, `.ed-tab`, the status
    /// band) are `nowrap`, while [`aurora_text::TextRenderer::draw_styled`] wraps by
    /// default: a long German or Portuguese word would otherwise flow into the
    /// next 27 px rail row. Measuring with the same [`TextStyle`] the caller
    /// paints with keeps weight and tracking in the fit.
    pub(super) fn fit_line(&mut self, text: &str, style: TextStyle, max_width: f32) -> String {
        if text.is_empty() || self.text.measure_styled(text, style) <= max_width {
            return text.to_string();
        }
        let ellipsis = "…";
        let ellipsis_width = self.text.measure_styled(ellipsis, style);
        let mut fitted = String::new();
        for character in text.chars() {
            let mut candidate = fitted.clone();
            candidate.push(character);
            if self.text.measure_styled(&candidate, style) + ellipsis_width > max_width {
                break;
            }
            fitted = candidate;
        }
        fitted.push('…');
        fitted
    }

    pub(super) fn cursor_hint_at(&self, x: f64, y: f64) -> aurora_ui::CursorHint {
        if self.prompt.is_some() {
            return aurora_ui::CursorHint::Text;
        }
        if self.menu_open_btn.is_some_and(|r| r.contains(x, y))
            || self.menu_new_btn.is_some_and(|r| r.contains(x, y))
            || self.add_tab_btn.is_some_and(|r| r.contains(x, y))
            || self
                .tab_hits
                .iter()
                .any(|t| t.bounds.contains(x, y) || t.close.contains(x, y))
            || self.rail_hits.iter().any(|(r, _)| r.contains(x, y))
        {
            return aurora_ui::CursorHint::Pointer;
        }
        let toolbar = f64::from(self.chrome_px(TOOLBAR));
        let status_top = f64::from(self.height as i32 - self.chrome_px(STATUS));
        if x >= f64::from(RAIL + self.chrome_px(GUTTER)) && y >= toolbar && y < status_top {
            return aurora_ui::CursorHint::Text;
        }
        aurora_ui::CursorHint::Default
    }

    pub(super) fn draw(&mut self, feedback: &mut aurora_ui::Feedback) -> SceneNode {
        aurora_common::profile_scope!("editor.draw");
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let toolbar = self.chrome_px(TOOLBAR);
        let tab_height = self.chrome_px(TAB_HEIGHT);
        let gutter = self.chrome_px(GUTTER);
        let status_height = self.chrome_px(STATUS);
        let font_size = self.font_size();
        let row_height = self.line_height();
        let line_height = if self.text_size == TextSize::Normal {
            LINE_HEIGHT
        } else {
            row_height as f32
        };
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "editor-layout width={width} height={height} text_size={} rows={} row_height={row_height} toolbar={toolbar} gutter={gutter} status={status_height} find={} font_size={font_size}",
                u16::from(self.text_size),
                self.visible_rows(),
                self.prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.kind == PromptKind::Find)
            );
            let canvas_x = RAIL + gutter;
            let canvas_w = (width - canvas_x).max(1);
            let canvas_h = (height - toolbar - status_height).max(1);
            eprintln!(
                "layout name=editor.canvas x={canvas_x} y={toolbar} w={canvas_w} h={canvas_h}"
            );
        }

        let palette = self.palette;
        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, palette.background);
        self.ensure_caret_visible();

        // The tab strip is the design's `.ed-tabs`: visible menu Open/New buttons,
        // active & inactive tabs, and a pinned `+` button on the far right that stays
        // clickable even when tabs overflow (UF2).
        canvas.fill_rect(0, 0, width, toolbar, palette.toolbar);
        canvas.fill_rect(0, toolbar - 1, width, 1, palette.card);
        let tab_style = self.chrome_style(10.0, 15.0, "Inter").weight(WEIGHT_BODY);
        let btn_style = self.chrome_style(10.0, 14.0, "Inter").weight(WEIGHT_BODY);
        let close_style = self.chrome_style(10.0, 13.0, "Inter").weight(WEIGHT_BODY);
        let close_width = self.text.measure_styled("×", close_style).ceil() as i32;

        let open_label = editor::t(editor::Key::MenuOpen);
        let new_label = editor::t(editor::Key::MenuNew);
        let open_w = self.text.measure_styled(&open_label, btn_style).ceil() as i32 + 16;
        let new_w = self.text.measure_styled(&new_label, btn_style).ceil() as i32 + 16;

        let state = if self.tabs[self.active_tab].document.modified() {
            editor::t(editor::Key::Unsaved)
        } else {
            editor::t(editor::Key::Saved)
        };
        let state_colour = if self.tabs[self.active_tab].document.modified() {
            palette.find_current
        } else {
            palette.gutter_text
        };
        let state_style = self.chrome_style(8.5, 13.0, "Inter").weight(WEIGHT_BODY);
        let state_width = self.text.measure_styled(&state, state_style).ceil() as i32;

        let tab_labels: Vec<String> = (0..self.tabs.len()).map(|i| self.tab_label(i)).collect();
        let tab_widths: Vec<i32> = tab_labels
            .iter()
            .map(|lbl| {
                let tw = self.text.measure_styled(lbl, tab_style).ceil().min(180.0) as i32;
                (TAB_PADDING + TAB_ICON + TAB_GAP + tw + TAB_GAP + 2 + close_width + TAB_PADDING)
                    .clamp(84, 240)
            })
            .collect();
        let bar = compute_toolbar_layout(
            width,
            toolbar,
            tab_height,
            open_w,
            new_w,
            state_width,
            &tab_widths,
            self.active_tab,
        );

        // Visible menu buttons: "Open" and "New".
        for (rect, label, dump_name) in [
            (bar.open_btn, open_label.as_str(), "editor.menu.open"),
            (bar.new_btn, new_label.as_str(), "editor.menu.new"),
        ] {
            canvas.fill_rounded_rect(
                rect.x as f32,
                rect.y as f32,
                rect.width as f32,
                rect.height as f32,
                6.0,
                palette.card,
            );
            let tw = self.text.measure_styled(label, btn_style).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                label,
                rect.x + ((rect.width - tw) / 2).max(4),
                rect.y + (rect.height - self.chrome_px(14)) / 2,
                (rect.width - 6).max(16) as f32,
                btn_style,
                palette.text,
            );
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!(
                    "layout name={dump_name} x={} y={} w={} h={}",
                    rect.x, rect.y, rect.width, rect.height
                );
            }
        }
        // Subtle separator between menu actions and tab strip.
        canvas.fill_rect(
            bar.new_btn.x + bar.new_btn.width + 6,
            bar.new_btn.y + 5,
            1,
            (bar.new_btn.height - 10).max(8),
            palette.card,
        );

        // Tabs.
        self.tab_hits.clear();
        self.tab_close = None;
        for (idx, tab_rect) in &bar.visible_tabs {
            let active = *idx == self.active_tab;
            let bg = if active {
                palette.background
            } else {
                palette.card
            };
            canvas.fill_rounded_rect(
                tab_rect.x as f32,
                tab_rect.y as f32,
                tab_rect.width as f32,
                12.0,
                6.0,
                bg,
            );
            canvas.fill_rect(
                tab_rect.x,
                tab_rect.y + 6,
                tab_rect.width,
                (tab_rect.height - 6).max(0),
                bg,
            );
            let icon_x = tab_rect.x + TAB_PADDING;
            let icon_y = tab_rect.y + (tab_rect.height - TAB_ICON) / 2;
            canvas.fill_rounded_rect(
                icon_x as f32,
                icon_y as f32,
                TAB_ICON as f32,
                TAB_ICON as f32,
                4.0,
                EDITOR_ICON_BG,
            );
            canvas.fill_rounded_rect(
                (icon_x + 4) as f32,
                (icon_y + 3) as f32,
                6.0,
                8.0,
                1.5,
                EDITOR_ICON_GLYPH,
            );
            for line in 0..3 {
                canvas.fill_rect(icon_x + 5, icon_y + 5 + line * 2, 4, 1, EDITOR_ICON_BG);
            }
            let close_x = (tab_rect.x + tab_rect.width - TAB_PADDING - close_width)
                .max(icon_x + TAB_ICON + 6);
            let text_x = icon_x + TAB_ICON + TAB_GAP;
            let text_room = (close_x - text_x - TAB_GAP).max(16) as f32;
            let fitted = self.fit_line(&tab_labels[*idx], tab_style, text_room);
            self.text.draw_styled(
                &mut canvas,
                &fitted,
                text_x,
                tab_rect.y + (tab_rect.height - self.chrome_px(15)) / 2,
                text_room,
                tab_style,
                if active {
                    palette.text
                } else {
                    palette.secondary
                },
            );
            self.text.draw_styled(
                &mut canvas,
                "×",
                close_x,
                tab_rect.y + (tab_rect.height - self.chrome_px(13)) / 2,
                (close_width + 4) as f32,
                close_style,
                palette.muted,
            );
            if active {
                canvas.fill_rect(
                    tab_rect.x,
                    tab_rect.y + tab_rect.height - 2,
                    tab_rect.width,
                    2,
                    palette.accent,
                );
            }
            let close_rect = Rect {
                x: close_x - 2,
                y: tab_rect.y,
                width: close_width + 4,
                height: tab_rect.height,
            };
            if active {
                self.tab_close = Some(close_rect);
            }
            self.tab_hits.push(TabHit {
                index: *idx,
                bounds: *tab_rect,
                close: close_rect,
            });
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                eprintln!(
                    "layout name=editor.tab.{idx} x={} y={} w={} h={}",
                    tab_rect.x, tab_rect.y, tab_rect.width, tab_rect.height
                );
            }
        }

        // Pinned `+` button on the far right of the tab bar (always clickable even
        // when tabs overflow).
        canvas.fill_rounded_rect(
            bar.add_btn.x as f32,
            bar.add_btn.y as f32,
            bar.add_btn.width as f32,
            bar.add_btn.height as f32,
            6.0,
            palette.card,
        );
        let plus_style = self.chrome_style(13.0, 15.0, "Inter").weight(WEIGHT_BODY);
        let plus_w = self.text.measure_styled("+", plus_style).ceil() as i32;
        self.text.draw_styled(
            &mut canvas,
            "+",
            bar.add_btn.x + ((bar.add_btn.width - plus_w) / 2).max(2),
            bar.add_btn.y + (bar.add_btn.height - self.chrome_px(15)) / 2,
            (bar.add_btn.width - 2).max(10) as f32,
            plus_style,
            palette.text,
        );
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "layout name=editor.tab.add x={} y={} w={} h={}",
                bar.add_btn.x, bar.add_btn.y, bar.add_btn.width, bar.add_btn.height
            );
        }
        self.menu_open_btn = Some(bar.open_btn);
        self.menu_new_btn = Some(bar.new_btn);
        self.add_tab_btn = Some(bar.add_btn);

        self.text.draw_styled(
            &mut canvas,
            &state,
            bar.state_x,
            10,
            (state_width + 4) as f32,
            state_style,
            state_colour,
        );

        // The rail takes the design's 178 px from the toolbar down to the
        // status bar; the editor pane starts to its right.
        let pane_x = RAIL;
        self.draw_rail(&mut canvas, height, feedback);

        // Text area.
        let text_top = toolbar + PADDING;
        let rows = self.visible_rows();
        let tab = &self.tabs[self.active_tab];
        let line_count = tab.document.line_count();
        let selection = tab.document.selection();
        let matches = tab.document.find_matches();
        let current_match = tab
            .document
            .find_current()
            .and_then(|index| matches.get(index));

        // Gutter. It sits at the left edge of the pane, not of the window.
        canvas.fill_rect(
            pane_x,
            toolbar,
            gutter,
            height - toolbar - status_height,
            palette.gutter,
        );
        for row in 0..rows {
            let line_index = tab.scroll_line + row;
            if line_index >= line_count {
                break;
            }
            let label = format!("{}", line_index + 1);
            let style = TextStyle::new(11.5 * self.text_size.factor(), line_height, FONT_FAMILY);
            let label_width = self.text.measure_styled(&label, style).ceil() as i32;
            let x = pane_x + gutter - 12 - label_width;
            self.text.draw_styled(
                &mut canvas,
                &label,
                x,
                text_top + (row as i32) * row_height + 1,
                48.0,
                style.tabular(true),
                palette.gutter_text,
            );
        }

        for row in 0..rows {
            let line_index = tab.scroll_line + row;
            if line_index >= line_count {
                break;
            }
            let line = tab.document.line(line_index);
            let chars: Vec<char> = line.chars().collect();
            let y = text_top + (row as i32) * row_height;
            let x = pane_x + gutter + PADDING;

            // Selection highlight for this line.
            if let Some((start, end)) = selection
                && line_index >= start.line
                && line_index <= end.line
            {
                let from = if line_index == start.line {
                    start.column
                } else {
                    0
                };
                let to = if line_index == end.line {
                    end.column
                } else {
                    chars.len()
                };
                let from = from.saturating_sub(tab.scroll_column);
                let to = to.saturating_sub(tab.scroll_column);
                if to > from {
                    canvas.fill_rect(
                        x + (from as f32 * self.cell_width) as i32,
                        y,
                        ((to - from) as f32 * self.cell_width) as i32,
                        row_height,
                        palette.accent_soft,
                    );
                }
            }
            // Find highlights.
            for found in matches.iter().filter(|found| found.line == line_index) {
                let is_current = current_match == Some(found);
                let from = found.start.saturating_sub(tab.scroll_column);
                let to = found.end.saturating_sub(tab.scroll_column);
                if to > from {
                    canvas.fill_rect(
                        x + (from as f32 * self.cell_width) as i32,
                        y,
                        ((to - from) as f32 * self.cell_width) as i32,
                        row_height,
                        if is_current {
                            palette.find_current
                        } else {
                            palette.find_other
                        },
                    );
                }
            }

            // Visible slice of the line.
            if tab.scroll_column < chars.len() {
                let visible: String = chars
                    .iter()
                    .skip(tab.scroll_column)
                    .take(self.visible_columns())
                    .collect();
                self.text.draw_row(
                    &mut canvas,
                    &[RowSpan {
                        text: &visible,
                        color: palette.text,
                        weight: TextWeight::NORMAL,
                    }],
                    x,
                    y,
                    font_size,
                    line_height,
                    FONT_FAMILY,
                );
            }
        }

        // Caret.
        if self.prompt.is_none() {
            let cursor = tab.document.cursor();
            if cursor.line >= tab.scroll_line && cursor.line < tab.scroll_line + rows {
                let row = cursor.line - tab.scroll_line;
                let x = pane_x + gutter + PADDING + self.line_caret_x(cursor.line, cursor.column);
                let y = text_top + (row as i32) * row_height;
                self.ime_cursor(x, y, row_height);
                if self.caret_visible {
                    canvas.fill_rect(x, y + 2, 2, row_height - 4, palette.caret);
                }
            }
        }

        // Status bar.
        canvas.fill_rect(
            pane_x,
            height - status_height,
            width - pane_x,
            status_height,
            palette.status,
        );
        let (line, column) = self.tabs[self.active_tab].document.caret_line_column();
        let state = if self.tabs[self.active_tab].document.modified() {
            editor::t(editor::Key::Unsaved)
        } else {
            editor::t(editor::Key::Saved)
        };
        let left = format!(
            "{}   {state}",
            editor::three(
                editor::Key::StatusLine,
                line,
                column,
                self.tabs[self.active_tab].document.line_count()
            )
        );
        let status_style = self.chrome_style(8.5, 14.0, "JetBrains Mono").tabular(true);
        // `.ed-status` sits inside the pane and has 13 px horizontal padding:
        // the left text starts at RAIL + 13, not at the window's 12 px page
        // margin (which would paint it over the rail).
        let status_left = pane_x + STATUS_PADDING;
        let status_y = height - status_height + self.chrome_px(6);
        // The delivery's metadata slot: Markdown/Text, UTF-8, LF, each 15 px
        // apart. This editor always decodes UTF-8 and stores LF, so the two
        // technical tokens are facts rather than placeholders.
        let meta = [
            document_language(self.tabs[self.active_tab].document.path()),
            "UTF-8",
            "LF",
        ];
        let meta_widths = [
            self.text.measure_styled(meta[0], status_style).ceil() as i32,
            self.text.measure_styled(meta[1], status_style).ceil() as i32,
            self.text.measure_styled(meta[2], status_style).ceil() as i32,
        ];
        let meta_total = meta_widths.iter().sum::<i32>() + STATUS_GAP * (meta.len() as i32 - 1);

        // The position string is not an ellipsizable slot: measure it whole
        // and let only the transient message yield. (The delivery's status
        // entries are fixed labels; a truncated caret position is not useful.)
        let left_width = self.text.measure_styled(&left, status_style).ceil() as i32;
        let file_name = self.tabs[self.active_tab]
            .document
            .path()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
        let file_name = self.fit_line(&file_name, status_style, (width / 3) as f32);
        let file_width = self.text.measure_styled(&file_name, status_style).ceil() as i32;
        let layout = lay_out_status(
            width,
            status_left,
            left_width,
            meta_total,
            file_width,
            STATUS_GAP,
            STATUS_PADDING,
        );
        let message = self.status.as_ref().map(Status::text);
        let message_failed = self.status.as_ref().is_some_and(Status::is_error);
        let mut message_line: Option<(String, i32)> = None;
        if layout.meta_visible
            && layout.message_room >= 40
            && let Some(message) = message
        {
            let message = self.fit_line(&message, status_style, layout.message_room as f32);
            message_line = Some((message, layout.message_x));
        }
        self.text.draw_styled(
            &mut canvas,
            &left,
            layout.left,
            status_y,
            (layout.left_width + 4) as f32,
            status_style,
            palette.gutter_text,
        );
        if layout.meta_visible {
            let mut meta_draw_x = layout.meta_x;
            for (entry, entry_width) in meta.iter().zip(meta_widths) {
                self.text.draw_styled(
                    &mut canvas,
                    entry,
                    meta_draw_x,
                    status_y,
                    (entry_width + 4) as f32,
                    status_style,
                    palette.gutter_text,
                );
                meta_draw_x += entry_width + STATUS_GAP;
            }
        }
        // Failures are the one status colour that is not text-3: an unreadable
        // file or a failed save in the success mint would read as good news.
        if let Some((message, message_x)) = message_line {
            let message_colour = if message_failed {
                palette.danger
            } else {
                palette.gutter_text
            };
            let message_width = self.text.measure_styled(&message, status_style).ceil() as i32;
            self.text.draw_styled(
                &mut canvas,
                &message,
                message_x,
                status_y,
                (message_width + 4) as f32,
                status_style,
                message_colour,
            );
        }
        if layout.file_visible {
            self.text.draw_styled(
                &mut canvas,
                &file_name,
                layout.file_x,
                status_y,
                (file_width + 4) as f32,
                status_style,
                palette.gutter_text,
            );
        }

        // A drag hovering the window: a two-pixel accent frame inside the
        // editor pane. The delivery has no screen for a cross-application
        // drag, so this reuses `--accent` rather than introducing a token or
        // a measurement.
        if self.drop_active {
            let frame_x = pane_x + 1;
            let frame_y = toolbar + 1;
            let frame_w = width - pane_x - 2;
            let frame_h = height - toolbar - status_height - 2;
            canvas.stroke_rect(frame_x, frame_y, frame_w, frame_h, palette.accent);
            canvas.stroke_rect(
                frame_x + 1,
                frame_y + 1,
                frame_w - 2,
                frame_h - 2,
                palette.accent,
            );
        }

        // Find bar sits above the status bar.
        if let Some(prompt) = self.prompt.as_ref()
            && prompt.kind == PromptKind::Find
        {
            let y = height - status_height - self.chrome_px(FIND_HEIGHT);
            let from = if self.text_size == TextSize::Normal {
                0
            } else {
                pane_x
            };
            canvas.fill_rect(
                from,
                y,
                width - from,
                self.chrome_px(FIND_HEIGHT),
                palette.toolbar,
            );
            let label = self.find_label();
            return self.draw_prompt(canvas, width, y, &label, feedback);
        }

        // Path prompt (open / save as) is a centred card over everything.
        if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind != PromptKind::Find)
        {
            self.draw_path_prompt(&mut canvas, width, height);
        }

        self.commit(canvas, width, height, feedback)
    }

    pub(super) fn commit(
        &mut self,
        mut canvas: RasterSurface,
        width: i32,
        height: i32,
        feedback: &mut aurora_ui::Feedback,
    ) -> SceneNode {
        let interactive = self.prompt.is_none();
        let controls = self
            .menu_open_btn
            .into_iter()
            .chain(self.menu_new_btn)
            .chain(self.add_tab_btn)
            .map(|r| aurora_ui::Region::from(r).rounded(6.))
            .chain(
                self.tab_hits
                    .iter()
                    .map(|t| aurora_ui::Region::from(t.close).rounded(4.)),
            )
            .chain(
                self.rail_hits
                    .iter()
                    .map(|(r, _)| aurora_ui::Region::from(*r).background()),
            )
            .filter(|_| interactive);
        feedback.paint(&mut canvas, &self.palette.tokens, controls);

        let mut ids = aurora_ui::scene::IdGen::new(2);
        let mut overlays = Vec::new();
        let toolbar = self.chrome_px(TOOLBAR);
        let status_h = self.chrome_px(STATUS);
        let gutter = self.chrome_px(GUTTER);
        overlays.push(
            aurora_scene::Node::new(
                ids.next_id(),
                aurora_scene::Rect::xywh(
                    RAIL + gutter,
                    toolbar,
                    (width - RAIL - gutter).max(1),
                    (height - toolbar - status_h).max(1),
                ),
            )
            .with_name("editor.canvas")
            .with_interactive(true)
            .with_cursor(aurora_scene::CursorHint::Text),
        );
        for (rect, name, role, label) in [
            (
                self.menu_open_btn,
                "editor.menu.open",
                "button",
                editor::t(editor::Key::MenuOpen),
            ),
            (
                self.menu_new_btn,
                "editor.menu.new",
                "button",
                editor::t(editor::Key::MenuNew),
            ),
            (
                self.add_tab_btn,
                "editor.tab.add",
                "button",
                "+".to_string(),
            ),
        ] {
            if let Some(r) = rect {
                if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                    eprintln!(
                        "layout name={name} x={} y={} w={} h={}",
                        r.x, r.y, r.width, r.height
                    );
                }
                overlays.push(
                    aurora_scene::Node::new(
                        ids.next_id(),
                        aurora_scene::Rect::xywh(r.x, r.y, r.width, r.height),
                    )
                    .with_name(name)
                    .with_interactive(interactive)
                    .with_cursor(aurora_scene::CursorHint::Pointer)
                    .with_semantics(aurora_scene::Semantics::new(role, label)),
                );
            }
        }
        for hit in &self.tab_hits {
            overlays.push(
                aurora_scene::Node::new(
                    ids.next_id(),
                    aurora_scene::Rect::xywh(
                        hit.bounds.x,
                        hit.bounds.y,
                        hit.bounds.width,
                        hit.bounds.height,
                    ),
                )
                .with_name(format!("editor.tab.{}", hit.index))
                .with_interactive(interactive)
                .with_cursor(aurora_scene::CursorHint::Pointer)
                .with_semantics(aurora_scene::Semantics::new(
                    "tab",
                    self.tab_label(hit.index),
                )),
            );
        }
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            let caret = self.tabs[self.active_tab].document.cursor();
            eprintln!(
                "editor-state tabs={} active={} caret={}:{} modified={} lines={} chars={} picker_open={}",
                self.tabs.len(),
                self.active_tab,
                caret.line,
                caret.column,
                self.tabs[self.active_tab].document.modified(),
                self.tabs[self.active_tab].document.line_count(),
                self.tabs[self.active_tab].document.text().chars().count(),
                self.picker_rx.is_some()
            );
        }
        canvas_node(1, width, height, &canvas, overlays)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) tokens: Theme,
    background: TextColor,
    toolbar: TextColor,
    status: TextColor,
    pub(super) gutter: TextColor,
    pub(super) gutter_text: TextColor,
    pub(super) card: TextColor,
    pub(super) text: TextColor,
    pub(super) secondary: TextColor,
    pub(super) accent: TextColor,
    /// The design's 14 % `--accent-soft`: rail current row and code selection.
    pub(super) accent_soft: TextColor,
    pub(super) find_current: TextColor,
    find_other: TextColor,
    caret: TextColor,
    /// Failure status text (`theme.danger`); success stays on text-3.
    danger: TextColor,
    /// text-3 at 50 %, for the tab's close × (`.ed-tab .x { opacity:.5 }`).
    muted: TextColor,
}

impl Palette {
    /// The editor's palette, from the shared tokens.
    ///
    /// `dark()` used to hardcode a fourth private palette; a light theme
    /// therefore opened a black editor with white text on a white titlebar.
    /// Every colour now comes from `Theme`, and the two highlight colours are
    /// derived from the accent and warning tokens so all four accents keep a
    /// readable selection.
    pub(super) fn from_settings(settings: &Settings) -> Self {
        let theme = Theme::from(settings);
        let colour = |rgba: [u8; 4]| TextColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        let [cr, cg, cb, _] = theme.card();
        let accent = colour(theme.accent);
        Self {
            tokens: theme,
            background: colour(theme.surface),
            // The toolbar and the gutter are the design's `--titlebar` and
            // `--surface-2`, so the editor's chrome matches a window's.
            toolbar: colour(theme.titlebar),
            status: colour(theme.titlebar),
            gutter: colour(theme.surface_2),
            gutter_text: colour(theme.text_3),
            card: TextColor::rgb(cr, cg, cb),
            text: colour(theme.text),
            secondary: colour(theme.text_2),
            accent,
            // Both `.ed-item.on` and `.ed-code .sel` use `--accent-soft`
            // (14 %), not half-opacity accent.
            accent_soft: colour(theme.accent_soft),
            find_current: colour(theme.warning),
            find_other: TextColor::rgba(theme.warning[0], theme.warning[1], theme.warning[2], 90),
            caret: accent,
            danger: colour(theme.danger),
            muted: TextColor::rgba(theme.text_3[0], theme.text_3[1], theme.text_3[2], 128),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_uses_the_designed_row_and_status_tokens() {
        let settings = Settings::default();
        let palette = Palette::from_settings(&settings);
        let theme = Theme::from(&settings);
        assert_eq!(palette.accent_soft.as_rgba(), theme.accent_soft);
        assert_eq!(
            palette.accent_soft.a(),
            36,
            "the rail highlight is the 14 % accent-soft token, not 25 %"
        );
        assert_eq!(palette.secondary.as_rgba(), theme.text_2);
        assert_eq!(palette.gutter_text.as_rgba(), theme.text_3);
        assert_eq!(palette.card.as_rgba(), theme.card());
        assert_eq!(palette.danger.as_rgba(), theme.danger);
        assert_eq!(
            palette.muted.as_rgba(),
            [theme.text_3[0], theme.text_3[1], theme.text_3[2], 128]
        );
    }

    #[test]
    fn the_tab_icon_uses_the_shipped_editor_mark_colours() {
        assert_eq!(EDITOR_ICON_BG.as_rgba(), [0x8A, 0x64, 0xF9, 0xFF]);
        assert_eq!(EDITOR_ICON_GLYPH.as_rgba(), [0xE1, 0xD7, 0xFD, 0xFF]);
    }

    #[test]
    fn the_status_position_keeps_its_width_when_an_error_message_is_long() {
        // German at the 800 px reference: 217 px position, 85 px metadata and
        // 45 px filename. The transient message only gets the remainder.
        let layout = lay_out_status(800, 191, 217, 85, 45, STATUS_GAP, STATUS_PADDING);
        assert_eq!(layout.left, 191);
        assert_eq!(layout.left_width, 217);
        assert!(layout.meta_visible);
        assert!(layout.file_visible);
        assert!(layout.message_room >= 40);
        assert!(
            layout.message_room < 291,
            "the German error message must yield before the position does"
        );

        // At the 560 px minimum the fixed slots no longer fit together; the
        // position and filename survive, the metadata and message are dropped.
        let narrow = lay_out_status(560, 191, 217, 85, 45, STATUS_GAP, STATUS_PADDING);
        assert_eq!(narrow.left_width, 217);
        assert!(!narrow.meta_visible);
        assert_eq!(narrow.message_room, 0);
        assert!(narrow.file_visible);
    }

    #[test]
    fn uf2_toolbar_keeps_open_new_and_pinned_plus_clickable_on_tab_overflow() {
        // 25 wide tabs inside a 680 px window must never clip or collide with
        // the visible menu Open/New buttons or the pinned right-end `+` button.
        let tabs = vec![140; 25];
        let bar = compute_toolbar_layout(680, 36, 27, 48, 48, 44, &tabs, 18);
        assert!(bar.open_btn.x >= 0 && bar.open_btn.width >= 36);
        assert!(bar.new_btn.x > bar.open_btn.x + bar.open_btn.width);
        assert!(bar.add_btn.x > bar.new_btn.x + bar.new_btn.width);
        assert!(bar.add_btn.x + bar.add_btn.width <= bar.state_x);
        assert!(bar.state_x + 44 <= 680);
        assert!(!bar.visible_tabs.is_empty());
        assert!(
            bar.visible_tabs.iter().any(|(idx, _)| *idx == 18),
            "active tab must remain visible during overflow"
        );
        for (_, rect) in &bar.visible_tabs {
            assert!(rect.x >= bar.tabs_left);
            assert!(
                rect.x + rect.width <= bar.add_btn.x,
                "tab overlapped pinned + button: {rect:?} vs {:?}",
                bar.add_btn
            );
        }
    }
}
