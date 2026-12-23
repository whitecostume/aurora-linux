use std::path::Path;

use aurora_apps::DefaultCategoryRow;
use aurora_text::{WEIGHT_LABEL, WEIGHT_TITLE};

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{
    Action, default_category_description, default_category_label, draw_app_icon, layout,
    power_profile::IconCache, tr,
};

// settings-accessibility.css .defaults-change, .default-candidate and .note.
const MIN_TARGET: i32 = 34;
const BUTTON_H: i32 = 26;
const BUTTON_PAD: i32 = 10;
const CANDIDATE_MARGIN: i32 = 6;
const CANDIDATE_PAD: i32 = 8;
const ROW_GAP: i32 = 12;
const ICON_SIZE: i32 = 20;

pub(super) struct DefaultsPage<'a> {
    card: Card,
    rows: Vec<Entry<'a>>,
    restore_row: Row,
    restore_bounds: Rect,
    restore_button: Rect,
    summary: String,
    status: String,
    footer: Rect,
}

struct Entry<'a> {
    row: Row,
    icon_path: Option<&'a Path>,
    icon_fallback: String,
    bounds: Rect,
    button: Rect,
    enabled: bool,
    expanded: bool,
    choices: Vec<Choice<'a>>,
}

struct Choice<'a> {
    name: &'a str,
    icon_path: Option<&'a Path>,
    bounds: Rect,
    current: bool,
    label_height: i32,
}

impl<'a> DefaultsPage<'a> {
    pub(super) fn new(
        paint: &mut Paint<'_>,
        column: &mut Column,
        bounds: Rect,
        app_rows: &'a [DefaultCategoryRow],
        open: Option<usize>,
        status: &'a str,
    ) -> Self {
        let mut card = Card::new(paint, bounds);
        let mut y = card.inner.y;
        let rows = app_rows
            .iter()
            .enumerate()
            .map(|(index, item)| {
                y += i32::from(index > 0);
                let expanded = open == Some(index) && !item.candidates.is_empty();
                let entry = Entry::new(
                    paint,
                    column,
                    rect(card.inner.x, y, card.inner.width, 0),
                    index,
                    item,
                    expanded,
                );
                y += entry.bounds.height;
                entry
            })
            .collect();

        // Restore defaults row (settings.html:363).
        y += 1;
        let restore_label = tr::t(tr::Key::RestoreDefaults);
        let style = paint.style(9.0, 13.0);
        let restore_btn_w = (paint.text.measure_styled(&restore_label, style).ceil() as i32
            + 2 * (paint.px(BUTTON_PAD) + 1))
            .min((card.inner.width / 2).max(1));
        let restore_btn_h = paint.px(BUTTON_H).max(MIN_TARGET);
        let restore_row = Row::new(
            paint,
            (card.inner.width - restore_btn_w - paint.px(ROW_GAP)).max(1),
            tr::Key::RestoreDefaults,
            tr::Key::RestoreDefaultsDetail,
        );
        let restore_bounds = rect(card.inner.x, y, card.inner.width, restore_row.height);
        let restore_button = rect(
            restore_bounds.x + restore_bounds.width - restore_btn_w,
            restore_bounds.y + (restore_row.height - restore_btn_h) / 2,
            restore_btn_w,
            restore_btn_h,
        );
        column.control(restore_button, Action::DefaultsRestore);
        y += restore_row.height;

        card.finish(y - card.inner.y);
        let configured = app_rows.iter().filter(|row| row.is_configured()).count();
        let summary = tr::two(tr::Key::DefaultsConfigured, configured, app_rows.len());
        let status = if status.is_empty() {
            tr::t(tr::Key::DefaultsNote)
        } else {
            status.to_string()
        };
        let mut footer = card.next(paint.px(10));
        footer.height = paint.text.measure_wrapped_styled(
            &status,
            paint.style(8.5, 13.0),
            footer.width.max(1) as f32,
        );
        column.extent = footer.y + footer.height + paint.px(layout::CONTENT_PAD_Y);
        Self {
            card,
            rows,
            restore_row,
            restore_bounds,
            restore_button,
            summary,
            status,
            footer,
        }
    }

    pub(super) fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn draw(
        &self,
        paint: &mut Paint<'_>,
        column: &mut Column,
        icons: &mut IconCache,
        offset: i32,
        height: i32,
    ) {
        column.clip_to_viewport(offset, height);
        paint.card(
            column,
            translate(self.card.outer, offset),
            layout::CARD_RADIUS,
        );
        let header = translate(self.card.header(), offset);
        if header.y + paint.px(16) > 0 {
            paint.card_header(
                column,
                header,
                &tr::t(tr::Key::FilesAndLinks),
                &self.summary,
            );
        }
        for (index, entry) in self.rows.iter().enumerate() {
            if visible(entry.bounds, offset, height) {
                entry.draw(paint, column, icons, offset, height, index > 0);
            }
        }
        if visible(self.restore_bounds, offset, height) {
            let at = translate(self.restore_bounds, offset);
            self.restore_row.draw(paint, column, at, true);
            let btn = translate(self.restore_button, offset);
            fill(&mut column.canvas, btn, 6.0, color(paint.theme.card()));
            stroke(&mut column.canvas, btn, 6.0, color(paint.theme.hairline));
            paint.center(
                column,
                &tr::t(tr::Key::RestoreDefaults),
                btn,
                paint.style(9.0, 13.0),
                paint.theme.text,
            );
        }
        if visible(self.footer, offset, height) {
            paint.text(
                column,
                &self.status,
                translate(self.footer, offset),
                paint.style(8.5, 13.0),
                paint.theme.text_2,
            );
        }
    }
}

impl<'a> Entry<'a> {
    fn new(
        paint: &mut Paint<'_>,
        column: &mut Column,
        at: Rect,
        index: usize,
        item: &'a DefaultCategoryRow,
        expanded: bool,
    ) -> Self {
        let label = tr::t(if expanded {
            tr::Key::Collapse
        } else {
            tr::Key::Change
        });
        let style = paint.style(9.0, 13.0);
        let button_width = (paint.text.measure_styled(&label, style).ceil() as i32
            + 2 * (paint.px(BUTTON_PAD) + 1))
            .min((at.width / 2).max(1));
        let button_height = paint.px(BUTTON_H).max(MIN_TARGET);
        let icon_inset = paint.px(ICON_SIZE) + paint.px(10);
        let text_width = (at.width - button_width - paint.px(ROW_GAP) - icon_inset).max(1);
        let description = default_category_description(item);
        let detail = format!("{} · {}", item.category.hint, description);
        let row = Row::with_text(
            paint,
            text_width,
            default_category_label(item.category).into(),
            detail.into(),
        );
        let button = rect(
            at.x + at.width - button_width,
            at.y + (row.height - button_height) / 2,
            button_width,
            button_height,
        );
        let enabled = !item.candidates.is_empty();
        if enabled {
            column.control(button, Action::DefaultOpen(index));
        }

        let mut y = at.y + row.height;
        let mut choices = Vec::new();
        if expanded {
            let margin = paint.px(CANDIDATE_MARGIN);
            for (choice, candidate) in item.candidates.iter().enumerate() {
                let current = item.current_id.as_deref() == Some(candidate.id.as_str());
                let mut bounds = rect(at.x + margin, y, (at.width - 2 * margin).max(1), 0);
                let text = choice_label(paint, bounds, current);
                let label_height = paint.text.measure_wrapped_styled(
                    &candidate.name,
                    paint.style(10.5, 14.0),
                    text.width as f32,
                );
                bounds.height = button_height.max(label_height + 2 * paint.px(6));
                choices.push(Choice {
                    name: &candidate.name,
                    icon_path: candidate
                        .icon_path
                        .as_deref()
                        .or(item.fallback_icon_path.as_deref()),
                    bounds,
                    current,
                    label_height,
                });
                column.control(bounds, Action::DefaultPick(index, choice));
                y += bounds.height;
            }
        }
        let bounds = rect(at.x, at.y, at.width, y - at.y);
        Self {
            row,
            icon_path: item.display_icon(),
            icon_fallback: description,
            bounds,
            button,
            enabled,
            expanded,
            choices,
        }
    }

    fn draw(
        &self,
        paint: &mut Paint<'_>,
        column: &mut Column,
        icons: &mut IconCache,
        offset: i32,
        height: i32,
        rule: bool,
    ) {
        let at = translate(self.bounds, offset);
        if self.expanded {
            fill(&mut column.canvas, at, 9.0, color(paint.theme.accent_soft));
        }
        if rule {
            column
                .canvas
                .fill_rect(at.x, at.y - 1, at.width, 1, color(paint.theme.hairline));
        }
        if at.y < height && at.y + self.row.height > 0 {
            let icon_px = paint.px(ICON_SIZE);
            draw_app_icon(
                &mut column.canvas,
                paint.text,
                icons,
                self.icon_path,
                &self.icon_fallback,
                at.x,
                at.y + (self.row.height - icon_px) / 2,
                icon_px,
                paint.theme,
            );
            let shifted = rect(
                at.x + icon_px + paint.px(10),
                at.y,
                at.width - icon_px - paint.px(10),
                at.height,
            );
            self.row.draw(paint, column, shifted, false);
            let button = translate(self.button, offset);
            let mut edge = paint.theme.hairline;
            if !self.enabled {
                edge[3] /= 2;
            }
            fill(&mut column.canvas, button, 6.0, color(paint.theme.card()));
            stroke(&mut column.canvas, button, 6.0, color(edge));
            paint.center(
                column,
                &tr::t(if self.expanded {
                    tr::Key::Collapse
                } else {
                    tr::Key::Change
                }),
                button,
                paint.style(9.0, 13.0),
                if self.enabled {
                    paint.theme.text
                } else {
                    paint.theme.text_2
                },
            );
        }
        for choice in &self.choices {
            if visible(choice.bounds, offset, height) {
                choice.draw(paint, column, icons, translate(choice.bounds, offset));
            }
        }
    }
}

impl Choice<'_> {
    fn draw(&self, paint: &mut Paint<'_>, column: &mut Column, icons: &mut IconCache, at: Rect) {
        let icon_px = paint.px(18);
        let mut label = choice_label(paint, at, self.current);
        label.y += (at.height - self.label_height) / 2;
        if self.current {
            fill(&mut column.canvas, at, 6.0, color(paint.theme.card_hover()));
            let x = label.x + label.width + paint.px(ROW_GAP);
            let width = at.x + at.width - paint.px(CANDIDATE_PAD) - x;
            paint.text(
                column,
                &tr::t(tr::Key::Current),
                rect(x, at.y + (at.height - paint.px(11)) / 2, width, 0),
                paint.style(8.0, 11.0).weight(WEIGHT_TITLE),
                paint.theme.focus,
            );
        }
        draw_app_icon(
            &mut column.canvas,
            paint.text,
            icons,
            self.icon_path,
            self.name,
            at.x + paint.px(CANDIDATE_PAD),
            at.y + (at.height - icon_px) / 2,
            icon_px,
            paint.theme,
        );
        paint.text(
            column,
            self.name,
            label,
            paint.style(10.5, 14.0).weight(WEIGHT_LABEL),
            paint.theme.text,
        );
    }
}

fn choice_label(paint: &mut Paint<'_>, at: Rect, current: bool) -> Rect {
    let marker = if current {
        let style = paint.style(8.0, 11.0).weight(WEIGHT_TITLE);
        paint
            .text
            .measure_styled(&tr::t(tr::Key::Current), style)
            .ceil() as i32
            + 1
            + paint.px(ROW_GAP)
    } else {
        0
    };
    let pad = paint.px(CANDIDATE_PAD);
    let icon_space = paint.px(18) + paint.px(8);
    rect(
        at.x + pad + icon_space,
        at.y,
        (at.width - 2 * pad - icon_space - marker).max(1),
        0,
    )
}

fn translate(mut at: Rect, offset: i32) -> Rect {
    at.y -= offset;
    at
}

fn visible(at: Rect, offset: i32, height: i32) -> bool {
    at.y < offset + height && at.y + at.height > offset
}
