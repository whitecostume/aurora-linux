use aurora_common::{settings::Settings, theme::ACCENTS};

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{Action, TextColor, layout, tr};

// settings-accessibility.css .themes, .theme-card, .theme-prev, .accents,
// and .appearance-toggle. The shared row supplies the wrapping text column.
const PREVIEW_GAP: i32 = 8;
const PREVIEW_PAD: i32 = 7;
const PREVIEW_H: i32 = 46;
const SWATCH_SIZE: i32 = 24;
const SWATCH_GAP: i32 = 9;
const MIN_TARGET: i32 = 34;
const SWITCH_WIDTH: i32 = 36;
const SWITCH_HEIGHT: i32 = 26;

impl Paint<'_> {
    pub(super) fn appearance(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        settings: &Settings,
        focus: Option<&Action>,
    ) -> crate::SceneNode {
        let next = self.theme_previews(col, bounds, settings.dark);
        let next = self.accent_swatches(col, next, settings.accent);
        let (page, controls) = crate::input_devices::page(
            crate::Tab::Appearance,
            settings,
            &Default::default(),
            "",
            focus,
            self,
            bounds.width,
        );
        for (name, action) in controls {
            let r = page.rect(name).expect("named Dock control");
            col.control(
                rect(next.x + r.left, next.y + r.top, r.width(), r.height()),
                action,
            );
        }
        let mut node = page.root;
        let offset = next.y - bounds.y;
        node.bounds.top += offset;
        node.bounds.bottom += offset;
        self.appearance_switches(
            col,
            rect(
                next.x,
                bounds.y + node.bounds.bottom + self.px(12),
                bounds.width,
                0,
            ),
            settings,
        );
        node
    }

    fn theme_previews(&mut self, col: &mut Column, bounds: Rect, dark: bool) -> Rect {
        let mut card = Card::new(self, bounds);
        if self.scale == 1.0 {
            card.pad_y -= 3;
            card.inner.y -= 3;
            card.title_y -= 3;
        }
        let gap = self.px(PREVIEW_GAP);
        let pad = self.px(PREVIEW_PAD) + 1;
        let preview_h = self.px(PREVIEW_H);
        let label_gap = self.px(5);
        let label_style = self.style(9.0, 13.0);
        let available = card.inner.width - 2 * gap;
        let narrowest = (available / 3 - 2 * pad).max(1);
        let choices = [
            (tr::Key::ThemeLight, Some(false)),
            (tr::Key::ThemeDark, Some(true)),
            (tr::Key::ThemeAuto, None),
        ];
        let label_h = choices
            .iter()
            .map(|(label, _)| {
                self.text
                    .measure_wrapped_styled(&tr::t(*label), label_style, narrowest as f32)
            })
            .max()
            .unwrap_or(0);
        let height = 2 * pad + preview_h + label_gap + label_h;
        card.finish(height);
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(
            col,
            card.header(),
            &tr::t(tr::Key::Theme),
            &tr::t(tr::Key::ThemeFollowSunset),
        );

        for (index, (label, choice)) in choices.into_iter().enumerate() {
            let part = index as i32;
            let offset = available * part / 3;
            let at = rect(
                card.inner.x + offset + gap * part,
                card.inner.y,
                available * (part + 1) / 3 - offset,
                height,
            );
            let selected = choice == Some(dark);
            let disabled = choice.is_none();
            let mut edge = if selected {
                self.theme.focus
            } else {
                self.theme.hairline
            };
            if disabled {
                edge[3] /= 2;
            }
            fill(&mut col.canvas, at, 9.0, color(self.theme.surface));
            stroke(&mut col.canvas, at, 9.0, color(edge));

            let preview = rect(at.x + pad, at.y + pad, at.width - 2 * pad, preview_h);
            self.theme_preview(col, preview, choice);
            let text = tr::t(label);
            let label_at = rect(
                preview.x,
                preview.y + preview.height + label_gap,
                preview.width,
                label_h,
            );
            let ink = if disabled {
                self.theme.text_3
            } else {
                self.theme.text_2
            };
            if self.text.measure_styled(&text, label_style) + 2.0 <= preview.width as f32 {
                self.center(col, &text, label_at, label_style, ink);
            } else {
                self.text(col, &text, label_at, label_style, ink);
            }
            if let Some(dark) = choice {
                col.control(at, Action::ToggleDarkIf(dark));
            }
        }
        card.next(self.px(12))
    }

    fn theme_preview(&self, col: &mut Column, at: Rect, dark: Option<bool>) {
        // settings.html .theme-prev keeps preview chrome at its original size.
        let light = TextColor::rgb(0xF3, 0xF7, 0xF5);
        let dark_ink = TextColor::rgb(0x0B, 0x10, 0x14);
        let (bar, block) = if dark == Some(false) {
            (
                TextColor::rgba(11, 26, 22, 30),
                TextColor::rgba(11, 26, 22, 18),
            )
        } else {
            (
                TextColor::rgba(255, 255, 255, 40),
                TextColor::rgba(255, 255, 255, 26),
            )
        };
        if let Some(dark) = dark {
            fill(&mut col.canvas, at, 6., if dark { dark_ink } else { light });
        } else {
            let left = TextColor::rgba(11, 16, 20, 128);
            let right = TextColor::rgba(243, 247, 245, 128);
            let split = (at.width / 2) as f32 / at.width as f32;
            col.canvas.fill_linear_gradient_css(
                at.into(),
                6.,
                1.,
                [(0., left), (split, left), (split, right), (1., right)],
            );
        }
        stroke(&mut col.canvas, at, 6.0, color(self.theme.hairline));
        fill(
            &mut col.canvas,
            rect(at.x + 7, at.y + 7, at.width - 14, 5),
            3.0,
            bar,
        );
        fill(
            &mut col.canvas,
            rect(at.x + 7, at.y + 15, (at.width - 2) * 54 / 100, 22),
            4.0,
            block,
        );
    }

    fn accent_swatches(&mut self, col: &mut Column, bounds: Rect, selected: usize) -> Rect {
        let mut card = Card::new(self, bounds);
        if self.scale == 1.0 {
            card.pad_y -= 3;
            card.inner.y -= 3;
            card.title_y -= 3;
        }
        let size = self.px(SWATCH_SIZE).max(MIN_TARGET);
        let gap = self.px(SWATCH_GAP);
        let order = [2, 0, 1, 3];
        let columns = ((card.inner.width + gap) / (size + gap)).clamp(1, order.len() as i32);
        let rows = (order.len() as i32 + columns - 1) / columns;
        card.finish(rows * (size + gap) - gap);
        self.card(col, card.outer, layout::CARD_RADIUS);
        let name = ["Blue", "Violet", "Mint", "Amber"]
            .get(selected)
            .copied()
            .unwrap_or("Mint");
        self.card_header(col, card.header(), &tr::t(tr::Key::Accent), name);
        for (position, index) in order.into_iter().enumerate() {
            let position = position as i32;
            let at = rect(
                card.inner.x + (position % columns) * (size + gap),
                card.inner.y + (position / columns) * (size + gap),
                size,
                size,
            );
            let radius = size as f32 / 2.0;
            let [r, g, b] = ACCENTS[index];
            if index == selected {
                let border = rect(at.x - 3, at.y - 3, size + 6, size + 6);
                fill(
                    &mut col.canvas,
                    border,
                    radius + 3.0,
                    color(self.theme.focus),
                );
                let inset = rect(at.x - 2, at.y - 2, size + 4, size + 4);
                fill(
                    &mut col.canvas,
                    inset,
                    radius + 2.0,
                    color(self.theme.surface),
                );
            }
            fill(&mut col.canvas, at, radius, TextColor::rgb(r, g, b));
            if index == selected {
                stroke(&mut col.canvas, at, radius, color(self.theme.text));
            }
            col.control(at, Action::Accent(index));
        }
        card.next(self.px(12))
    }

    fn appearance_switches(&mut self, col: &mut Column, bounds: Rect, settings: &Settings) {
        let controls = [
            (
                tr::Key::ReduceMotion,
                tr::Key::ReduceMotionDetail,
                settings.reduce_motion,
                Action::ToggleMotion,
            ),
            (
                tr::Key::ReduceTransparency,
                tr::Key::ReduceTransparencyDetail,
                settings.reduce_transparency,
                Action::ToggleTransparency,
            ),
        ];
        let card = self.toggle_card(col, bounds, tr::Key::MotionTransparency, controls);
        col.extent = card.outer.y + card.outer.height + self.px(layout::CONTENT_PAD_Y);
    }

    pub(super) fn toggle_size(&self) -> (i32, i32) {
        (
            self.px(SWITCH_WIDTH),
            self.px(SWITCH_HEIGHT).max(MIN_TARGET),
        )
    }

    pub(super) fn toggle_card<const N: usize>(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        heading: tr::Key,
        controls: [(tr::Key, tr::Key, bool, Action); N],
    ) -> Card {
        let mut card = Card::new(self, bounds);
        if heading == tr::Key::MotionTransparency && self.scale == 1.0 {
            card.pad_y -= 3;
            card.inner.y -= 3;
            card.title_y -= 3;
        }
        let (width, height) = self.toggle_size();
        let text_width = (card.inner.width - width - self.px(12)).max(1);
        let rows = controls.map(|(label, detail, on, action)| {
            (Row::new(self, text_width, label, detail), on, action)
        });
        card.finish(rows.iter().map(|(row, _, _)| row.height).sum());
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), &tr::t(heading), "");
        let mut y = card.inner.y;
        for (index, (row, on, action)) in rows.into_iter().enumerate() {
            row.draw(
                self,
                col,
                rect(card.inner.x, y, card.inner.width, row.height),
                index > 0,
            );
            let at = rect(
                card.inner.x + card.inner.width - width,
                y + (row.height - height) / 2,
                width,
                height,
            );
            self.appearance_toggle(&mut col.canvas, at, on, Some(&action));
            col.control(at, action);
            y += row.height;
        }
        card
    }

    pub(super) fn appearance_toggle(
        &mut self,
        canvas: &mut aurora_ui::scene::GpuPainter,
        at: Rect,
        on: bool,
        action: Option<&Action>,
    ) {
        let (background, edge, knob) = if on {
            (
                color(self.theme.accent),
                self.theme.focus,
                self.theme.on_accent,
            )
        } else {
            (
                color(self.theme.card_hover()),
                self.theme.hairline,
                self.theme.text_2,
            )
        };
        let diameter = self.px(12);
        let gap = self.px(4) + 1;
        let progress = action.map_or(f32::from(on), |key| self.switches.position(key.clone(), on));
        let thumb = aurora_ui::switch_thumb(at.into(), diameter, gap, progress);
        fill(canvas, at, 18.0, background);
        stroke(canvas, at, 18.0, color(edge));
        fill(
            canvas,
            rect(thumb.x.round() as i32, thumb.y as i32, diameter, diameter),
            diameter as f32 / 2.0,
            color(knob),
        );
    }
}
