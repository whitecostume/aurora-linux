use aurora_text::WEIGHT_MEDIUM;

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{layout, machine::Machine, tr};

// settings-accessibility.css .info-grid.
const FACT_COLUMN_GAP: i32 = 18;
const FACT_ROW_GAP: i32 = 8;
const FACT_LABEL_WIDTH: i32 = 90;
const FACT_GAP: i32 = 10;
const FACT_PAD_Y: i32 = 4;

impl Paint<'_> {
    fn readout_card(
        &mut self,
        col: &mut Column,
        card: &Card,
        title: &str,
        note: &str,
        rows: &[Row],
    ) {
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), title, note);
        let mut y = card.inner.y;
        for (index, row) in rows.iter().enumerate() {
            row.draw(
                self,
                col,
                rect(card.inner.x, y, card.inner.width, row.height),
                index > 0,
            );
            y += row.height;
        }
    }

    pub(super) fn about_page(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        (machine, update): (&Machine, &crate::UpdateInfo),
        spaces: usize,
        compact: bool,
        subpage: crate::AboutSubpage,
    ) {
        if subpage != crate::AboutSubpage::Overview {
            let style = self.style(9.0, 13.0);
            let back_label = tr::t(tr::Key::AccountBack);
            let back_w =
                self.text.measure_styled(&back_label, style).ceil() as i32 + 2 * (self.px(10) + 1);
            let back_h = self.toggle_size().1;
            let back_btn = rect(bounds.x, bounds.y, back_w, back_h);
            fill(&mut col.canvas, back_btn, 6.0, color(self.theme.card()));
            stroke(&mut col.canvas, back_btn, 6.0, color(self.theme.hairline));
            self.center(col, &back_label, back_btn, style, self.theme.text);
            col.control(
                back_btn,
                crate::Action::AboutSubpage(crate::AboutSubpage::Overview),
            );

            let card_bounds = rect(bounds.x, bounds.y + back_h + self.px(12), bounds.width, 0);
            let mut card = Card::new(self, card_bounds);
            match subpage {
                crate::AboutSubpage::Licenses => {
                    let rows: Vec<_> = crate::power_profile::OPEN_SOURCE_LICENSES
                        .iter()
                        .map(|(name, spdx, summary)| {
                            Row::with_text(
                                self,
                                card.inner.width,
                                format!("{name} ({spdx})").into(),
                                (*summary).into(),
                            )
                        })
                        .collect();
                    card.finish(rows.iter().map(|row| row.height).sum());
                    self.readout_card(col, &card, &tr::t(tr::Key::AboutLicensesTitle), "", &rows);
                    let note_at = card.next(self.px(10));
                    let note_h = self.text(
                        col,
                        &tr::t(tr::Key::AboutLicensesNote),
                        note_at,
                        self.style(8.5, 13.0),
                        self.theme.text_2,
                    );
                    col.extent = note_at.y + note_h + self.px(layout::CONTENT_PAD_Y);
                }
                crate::AboutSubpage::Privacy => {
                    let perm_label = tr::t(tr::Key::AboutOpenPermissions);
                    let btn_w = self.text.measure_styled(&perm_label, style).ceil() as i32
                        + 2 * (self.px(10) + 1);
                    let items = [
                        (
                            tr::Key::AboutPrivacyTelemetry,
                            tr::Key::AboutPrivacyTelemetryDetail,
                            false,
                        ),
                        (
                            tr::Key::AboutPrivacySandbox,
                            tr::Key::AboutPrivacySandboxDetail,
                            true,
                        ),
                        (
                            tr::Key::AboutPrivacyAudit,
                            tr::Key::AboutPrivacyAuditDetail,
                            false,
                        ),
                        (
                            tr::Key::AboutPrivacyAi,
                            tr::Key::AboutPrivacyAiDetail,
                            false,
                        ),
                    ];
                    let rows: Vec<_> = items
                        .into_iter()
                        .map(|(label, detail, has_btn)| {
                            let w = if has_btn {
                                (card.inner.width - btn_w - self.px(12)).max(1)
                            } else {
                                card.inner.width
                            };
                            (Row::new(self, w, label, detail), has_btn)
                        })
                        .collect();
                    card.finish(rows.iter().map(|(row, _)| row.height).sum());
                    self.card(col, card.outer, layout::CARD_RADIUS);
                    self.card_header(col, card.header(), &tr::t(tr::Key::AboutPrivacyTitle), "");
                    let mut y = card.inner.y;
                    for (index, (row, has_btn)) in rows.into_iter().enumerate() {
                        row.draw(
                            self,
                            col,
                            rect(card.inner.x, y, card.inner.width, row.height),
                            index > 0,
                        );
                        if has_btn {
                            let btn_h = self.toggle_size().1;
                            let btn = rect(
                                card.inner.x + card.inner.width - btn_w,
                                y + (row.height - btn_h) / 2,
                                btn_w,
                                btn_h,
                            );
                            fill(&mut col.canvas, btn, 6.0, color(self.theme.card()));
                            stroke(&mut col.canvas, btn, 6.0, color(self.theme.hairline));
                            self.center(col, &perm_label, btn, style, self.theme.text);
                            col.control(btn, crate::Action::Tab(crate::Tab::Permissions));
                        }
                        y += row.height;
                    }
                    col.extent = card.outer.y + card.outer.height + self.px(layout::CONTENT_PAD_Y);
                }
                crate::AboutSubpage::Overview
                | crate::AboutSubpage::Drivers
                | crate::AboutSubpage::Storage => unreachable!(),
            }
            return;
        }
        let version = format!("Aurora {}", update.display_version());
        let [(_, kernel), (_, cpu), (_, memory), (_, graphics)] = machine.rows();
        let facts = [
            (tr::t(tr::Key::System), version.clone()),
            (tr::t(tr::Key::Session), "Wayland · aurora-comp".into()),
            ("Shell".to_string(), "Aurora Shell · wl_shm".into()),
            (
                tr::t(tr::Key::Sandbox),
                tr::one(tr::Key::AppSpacesCount, spaces),
            ),
            (tr::t(tr::Key::Fonts), "Inter / Noto Sans CJK".into()),
            (tr::t(tr::Key::Updates), "bootc + cosign".into()),
            (tr::t(tr::Key::Kernel), kernel),
            (tr::t(tr::Key::Processor), cpu),
            (tr::t(tr::Key::Memory), memory),
            (tr::t(tr::Key::Graphics), graphics),
        ];
        let mut card = Card::new(self, bounds);
        let columns = if compact { 1 } else { 2 };
        let column_gap = self.px(FACT_COLUMN_GAP);
        let row_gap = self.px(FACT_ROW_GAP);
        let gap = self.px(FACT_GAP);
        let pad = self.px(FACT_PAD_Y);
        let column_w = (card.inner.width - (columns - 1) * column_gap) / columns;
        let label_w = self.px(FACT_LABEL_WIDTH).min(column_w * 38 / 100).max(1);
        let value_w = (column_w - label_w - gap).max(1);
        let style = self.style(9.0, 13.0);
        let value_style = style.weight(WEIGHT_MEDIUM);
        let mut y = card.inner.y;
        let bands: Vec<_> = facts
            .chunks(columns as usize)
            .map(|band| {
                let height = band
                    .iter()
                    .map(|(label, value)| {
                        self.text
                            .measure_wrapped_styled(label, style, label_w as f32)
                            .max(self.text.measure_wrapped_styled(
                                value,
                                value_style,
                                value_w as f32,
                            ))
                    })
                    .max()
                    .unwrap_or(0)
                    + 2 * pad
                    + 1;
                let top = y;
                y += height + row_gap;
                (band, top, height)
            })
            .collect();
        card.finish(y - card.inner.y - row_gap);
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), &version, "immutable · signed");
        for (band, top, height) in bands {
            for (index, (label, value)) in band.iter().enumerate() {
                let x = card.inner.x + index as i32 * (column_w + column_gap);
                self.text(
                    col,
                    label,
                    rect(x, top + pad, label_w, height),
                    style,
                    self.theme.text_2,
                );
                self.text(
                    col,
                    value,
                    rect(x + label_w + gap, top + pad, value_w, height),
                    value_style,
                    self.theme.text,
                );
                col.canvas
                    .fill_rect(x, top + height - 1, column_w, 1, color(self.theme.hairline));
            }
        }

        let mut notes = Card::new(self, card.next(self.px(16)));
        let controls = [
            (
                tr::Key::OpenSource,
                tr::Key::OpenSourceDetail,
                tr::Key::ViewLicenses,
                crate::AboutSubpage::Licenses,
            ),
            (
                tr::Key::Privacy,
                tr::Key::PrivacyDetail,
                tr::Key::PrivacySettings,
                crate::AboutSubpage::Privacy,
            ),
        ];
        let rows = controls.map(|(label, detail, button, target)| {
            let right = self.text.measure_styled(&tr::t(button), style).ceil() as i32
                + 2 * (self.px(10) + 1);
            let row = Row::new(
                self,
                (notes.inner.width - right - self.px(12)).max(1),
                label,
                detail,
            );
            (row, button, right, target)
        });
        notes.finish(rows.iter().map(|(row, _, _, _)| row.height).sum());
        self.card(col, notes.outer, layout::CARD_RADIUS);
        self.card_header(col, notes.header(), &tr::t(tr::Key::LicensesAndCredits), "");
        let mut y = notes.inner.y;
        for (index, (row, button, width, target)) in rows.into_iter().enumerate() {
            row.draw(
                self,
                col,
                rect(notes.inner.x, y, notes.inner.width, row.height),
                index > 0,
            );
            let height = self.toggle_size().1;
            let at = rect(
                notes.inner.x + notes.inner.width - width,
                y + (row.height - height) / 2,
                width,
                height,
            );
            fill(&mut col.canvas, at, 6.0, color(self.theme.card()));
            stroke(&mut col.canvas, at, 6.0, color(self.theme.hairline));
            self.center(col, &tr::t(button), at, style, self.theme.text);
            col.control(at, crate::Action::AboutSubpage(target));
            y += row.height;
        }
        col.extent = notes.outer.y + notes.outer.height + self.px(layout::CONTENT_PAD_Y);
    }
}
