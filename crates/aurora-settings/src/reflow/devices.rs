use aurora_common::{
    power::{BLANK_CHOICES, PowerSettings, SUSPEND_CHOICES},
    settings::{POINTER_SPEED_STEPS, PointerSettings},
};
use aurora_text::WEIGHT_MEDIUM;
use smithay_client_toolkit::seat::keyboard::Keysym;

use super::{Column, Paint, Rect, color, fill, rect, stroke};
use crate::{
    Action, TextColor, TextKey, WEIGHT_LABEL, WEIGHT_TITLE, draw_polyline, i18n, layout,
    timer_label, tr,
};

pub fn device_key(focus: Option<&Action>, key: Keysym, speed: i32) -> Option<Action> {
    let forward = match key {
        Keysym::Left | Keysym::Down => false,
        Keysym::Right | Keysym::Up => true,
        _ => {
            return match (focus, key) {
                (Some(Action::PointerSpeed), Keysym::Home) => Some(Action::PointerStep(0)),
                (Some(Action::PointerSpeed), Keysym::End) => {
                    Some(Action::PointerStep(POINTER_SPEED_STEPS))
                }
                _ => None,
            };
        }
    };
    match focus? {
        Action::PointerSpeed => Some(Action::PointerStep(
            (speed + if forward { 1 } else { -1 }).clamp(0, POINTER_SPEED_STEPS),
        )),
        Action::PowerBlank(_) => Some(Action::PowerBlank(forward)),
        Action::PowerSuspend(_) => Some(Action::PowerSuspend(forward)),
        _ => None,
    }
}

// settings-accessibility.css .pointer-speed, .seg, .power-stepper, .power-inhibit.
const SPEED_H: i32 = 28;
const TRACK_H: i32 = 4;
const THUMB: i32 = 12;
const TRACK_INSET: i32 = 9;
const CONTROL_H: i32 = 26;
const TARGET_MIN: i32 = 34;
const SEGMENT_W: i32 = 54;
const SEGMENT_GAP: i32 = 3;
const SEGMENT_PAD: i32 = 3;
const STEPPER_W: i32 = 24;
const STEPPER_GAP: i32 = 5;
const TIMER_W: i32 = 78;
const INHIBIT_W: i32 = 64;

struct Card {
    outer: Rect,
    inner: Rect,
    title_y: i32,
    pad_y: i32,
}

impl Card {
    fn new(paint: &Paint<'_>, bounds: Rect) -> Self {
        // .card and .card-h keep the shared border, scaled padding and title.
        let pad_x = paint.px(16) + 1;
        let pad_y = paint.px(14) + 1;
        let title_y = bounds.y + pad_y;
        Self {
            outer: bounds,
            inner: rect(
                bounds.x + pad_x,
                title_y + paint.px(16) + paint.px(8),
                bounds.width - 2 * pad_x,
                0,
            ),
            title_y,
            pad_y,
        }
    }

    fn finish(&mut self, height: i32) {
        self.outer.height = self.inner.y - self.outer.y + height + self.pad_y;
    }

    fn header(&self) -> Rect {
        rect(self.inner.x, self.title_y, self.inner.width, 0)
    }

    fn next(&self, gap: i32) -> Rect {
        rect(
            self.outer.x,
            self.outer.y + self.outer.height + gap,
            self.outer.width,
            0,
        )
    }
}

struct Row {
    label: &'static str,
    detail: &'static str,
    width: i32,
    label_h: i32,
    detail_h: i32,
    height: i32,
}

impl Row {
    fn new(paint: &mut Paint<'_>, width: i32, label: tr::Key, detail: tr::Key) -> Self {
        // .row and .row .txt. Measure wraps before reserving the control column.
        let label = tr::t(label);
        let detail = tr::t(detail);
        let label_style = paint.style(10.5, 14.0).weight(WEIGHT_LABEL);
        let detail_style = paint.style(8.5, 12.0);
        let label_h = paint
            .text
            .measure_wrapped_styled(label, label_style, width as f32);
        let detail_h = paint
            .text
            .measure_wrapped_styled(detail, detail_style, width as f32);
        Self {
            label,
            detail,
            width,
            label_h,
            detail_h,
            height: paint
                .px(layout::ROW_H)
                .max(label_h + detail_h + 1 + 2 * paint.px(6)),
        }
    }

    fn draw(&self, paint: &mut Paint<'_>, col: &mut Column, at: Rect, rule: bool) {
        if rule {
            col.canvas
                .fill_rect(at.x, at.y, at.width, 1, color(paint.theme.hairline));
        }
        let y = at.y + (self.height - self.label_h - self.detail_h) / 2;
        paint.text(
            col,
            self.label,
            rect(at.x, y, self.width, 0),
            paint.style(10.5, 14.0).weight(WEIGHT_LABEL),
            paint.theme.text,
        );
        paint.text(
            col,
            self.detail,
            rect(at.x, y + self.label_h + 1, self.width, 0),
            paint.style(8.5, 12.0),
            paint.theme.text_2,
        );
    }
}

impl Paint<'_> {
    fn device_button(&mut self, col: &mut Column, at: Rect, label: &str, selected: bool) {
        let (background, edge) = if selected {
            (self.theme.accent_soft, self.theme.focus)
        } else {
            (self.theme.card_hover(), self.theme.hairline)
        };
        fill(&mut col.canvas, at, 6.0, color(background));
        stroke(&mut col.canvas, at, 6.0, color(edge));
        self.center(
            col,
            label,
            at,
            self.style(9.0, 13.0).weight(WEIGHT_MEDIUM),
            self.theme.text,
        );
    }

    pub(super) fn pointer_page(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        pointer: &PointerSettings,
        status: &str,
    ) {
        let mut speed = Card::new(self, bounds);
        let slider_h = self.px(SPEED_H);
        let segment_w = self.px(SEGMENT_W);
        let segment_width = 2 * (segment_w + SEGMENT_PAD) + SEGMENT_GAP;
        let acceleration = Row::new(
            self,
            speed.inner.width - segment_width - self.px(12),
            tr::Key::Acceleration,
            if pointer.acceleration {
                tr::Key::AccelerationAdaptiveDetail
            } else {
                tr::Key::AccelerationFlatDetail
            },
        );
        speed.finish(slider_h + acceleration.height);
        self.card(col, speed.outer, layout::CARD_RADIUS);
        let step = pointer.speed_step();
        let percent = format!("{}%", step * 100 / POINTER_SPEED_STEPS);
        self.card_header(col, speed.header(), tr::t(tr::Key::PointerSpeed), &percent);
        self.speed_slider(
            col,
            rect(speed.inner.x, speed.inner.y, speed.inner.width, slider_h),
            step,
            &percent,
        );

        let row = rect(
            speed.inner.x,
            speed.inner.y + slider_h,
            speed.inner.width,
            acceleration.height,
        );
        acceleration.draw(self, col, row, false);
        let button_h = self.px(CONTROL_H).max(TARGET_MIN);
        let group = rect(
            row.x + row.width - segment_width,
            row.y + (row.height - button_h) / 2 - SEGMENT_PAD,
            segment_width,
            button_h + 2 * SEGMENT_PAD,
        );
        self.card(col, group, 7.0);
        for (index, label) in ["Adaptive", "Flat"].into_iter().enumerate() {
            let at = rect(
                group.x + SEGMENT_PAD + index as i32 * (segment_w + SEGMENT_GAP),
                group.y + SEGMENT_PAD,
                segment_w,
                button_h,
            );
            let adaptive = index == 0;
            self.device_button(col, at, label, adaptive == pointer.acceleration);
            col.control(at, Action::PointerAcceleration(adaptive));
        }

        let test_bounds = self.touchpad(col, speed.next(self.px(16)));
        let mut test = Card::new(self, test_bounds);
        let pad_height = self.px(60);
        test.finish(pad_height);
        self.card(col, test.outer, layout::CARD_RADIUS);
        self.card_header(col, test.header(), tr::t(tr::Key::Test), "");
        let pad = rect(test.inner.x, test.inner.y, test.inner.width, pad_height);
        // .empty remains a passive target where the changed pointer can be felt.
        stroke(&mut col.canvas, pad, 9.0, color(self.theme.hairline));
        let label_h = self.px(14);
        let detail_h = self.px(13);
        let label_y = pad.y + (pad.height - label_h - detail_h - 3) / 2;
        self.center(
            col,
            tr::t(tr::Key::MovePointerHere),
            rect(pad.x, label_y, pad.width, label_h),
            self.style(10.0, 14.0).weight(WEIGHT_LABEL),
            self.theme.text_2,
        );
        self.center(
            col,
            tr::t(tr::Key::FeelPointerHere),
            rect(pad.x, label_y + label_h + 3, pad.width, detail_h),
            self.style(9.0, 13.0),
            self.theme.text_2,
        );
        self.device_note(col, test.next(0), status, false);
    }

    fn speed_slider(&mut self, col: &mut Column, row: Rect, step: i32, percent: &str) {
        let value_w = self.px(32);
        let control = rect(row.x, row.y, row.width - value_w - self.px(8), row.height);
        let track_h = self.px(TRACK_H);
        let center = row.y + row.height / 2;
        let track = rect(
            control.x + TRACK_INSET,
            center - track_h / 2,
            control.width - 2 * TRACK_INSET,
            track_h,
        );
        let position = |step| (track.width * step + POINTER_SPEED_STEPS / 2) / POINTER_SPEED_STEPS;
        let filled = position(step);
        let channel = |index| {
            ((4 * u16::from(self.theme.text_2[index]) + u16::from(self.theme.surface[index])) / 5)
                as u8
        };
        let track_color = TextColor::rgb(channel(0), channel(1), channel(2));
        fill(&mut col.canvas, track, 2.0, track_color);
        if filled > 0 {
            fill(
                &mut col.canvas,
                rect(track.x, track.y, filled, track.height),
                2.0,
                color(self.theme.accent),
            );
        }
        let diameter = self.px(THUMB);
        let thumb = rect(
            track.x + filled - diameter / 2,
            center - diameter / 2,
            diameter,
            diameter,
        );
        fill(
            &mut col.canvas,
            thumb,
            diameter as f32 / 2.0,
            TextColor::rgb(255, 255, 255),
        );
        stroke(
            &mut col.canvas,
            thumb,
            diameter as f32 / 2.0,
            color(self.theme.text_2),
        );
        let style = self.style(8.5, 12.0);
        let width = self.text.measure_styled(percent, style).ceil() as i32 + 1;
        self.text(
            col,
            percent,
            rect(
                row.x + row.width - width,
                center - self.px(12) / 2,
                width,
                0,
            ),
            style,
            self.theme.text_2,
        );

        // Halfway boundaries between adjacent steps leave no dead stripes at
        // fractional layout widths. The slider itself is one keyboard stop.
        let mut left = control.x;
        for index in 0..=POINTER_SPEED_STEPS {
            let right = if index == POINTER_SPEED_STEPS {
                control.x + control.width
            } else {
                track.x + (position(index) + position(index + 1)) / 2
            };
            col.control(
                rect(left, row.y, right - left, row.height),
                Action::PointerStep(index),
            );
            left = right;
        }
        col.control(control, Action::PointerSpeed);
    }

    fn touchpad(&mut self, col: &mut Column, bounds: Rect) -> Rect {
        let mut card = Card::new(self, bounds);
        let enabled = tr::t(tr::Key::Enabled);
        let badge_style = self.style(8.0, 11.0).weight(WEIGHT_TITLE);
        let badge_w = self.text.measure_styled(enabled, badge_style).ceil() as i32 + 2 * self.px(6);
        let badge_h = self.px(11) + 2 * self.px(3);
        let width = card.inner.width - badge_w - self.px(12);
        let rows = [
            Row::new(
                self,
                width,
                tr::Key::NaturalScroll,
                tr::Key::NaturalScrollDetail,
            ),
            Row::new(self, width, tr::Key::TapToClick, tr::Key::TapToClickDetail),
            Row::new(
                self,
                width,
                tr::Key::ThreeFingerSwipe,
                tr::Key::ThreeFingerSwipeDetail,
            ),
        ];
        card.finish(rows.iter().map(|row| row.height).sum());
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), tr::t(tr::Key::Touchpad), "");
        let mut at = card.inner;
        for row in rows {
            row.draw(self, col, at, true);
            let badge = rect(
                at.x + at.width - badge_w,
                at.y + (row.height - badge_h) / 2,
                badge_w,
                badge_h,
            );
            fill(&mut col.canvas, badge, 5.0, color(self.theme.accent_soft));
            self.center(col, enabled, badge, badge_style, self.theme.focus);
            at.y += row.height;
        }
        card.next(self.px(16))
    }

    pub(super) fn power_page(&mut self, col: &mut Column, bounds: Rect, power: &PowerSettings) {
        let timer_bounds = self.power_modes(col, bounds);
        let mut card = Card::new(self, timer_bounds);
        let button_h = self.px(CONTROL_H).max(TARGET_MIN);
        let arrow_w = self.px(STEPPER_W).max(TARGET_MIN);
        let value_w = self.px(TIMER_W);
        let control_width = 2 * (arrow_w + STEPPER_GAP) + value_w;
        let text_width = card.inner.width - control_width - self.px(12);
        let blank = Row::new(
            self,
            text_width,
            tr::Key::BlankScreen,
            tr::Key::BlankScreenDetail,
        );
        let suspend = Row::new(
            self,
            text_width,
            tr::Key::AutoSuspend,
            tr::Key::AutoSuspendDetail,
        );
        let inhibit = Row::new(
            self,
            card.inner.width - self.px(INHIBIT_W + 12),
            tr::Key::PreventSleep,
            if power.inhibit {
                tr::Key::PreventSleepOnDetail
            } else {
                tr::Key::PreventSleepOffDetail
            },
        );
        card.finish(blank.height + suspend.height + inhibit.height);
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), tr::t(tr::Key::ScreenAndSleep), "");
        let timers = [
            (
                blank,
                power.blank_minutes(),
                power.blank_choice(),
                BLANK_CHOICES,
                [Action::PowerBlank(false), Action::PowerBlank(true)],
            ),
            (
                suspend,
                power.suspend_minutes(),
                power.suspend_choice(),
                SUSPEND_CHOICES,
                [Action::PowerSuspend(false), Action::PowerSuspend(true)],
            ),
        ];
        let mut at = card.inner;
        for (row, minutes, choice, choices, actions) in timers {
            row.draw(self, col, at, true);
            let x = at.x + at.width - control_width;
            let y = at.y + (row.height - button_h) / 2;
            for (index, action) in actions.into_iter().enumerate() {
                let arrow = rect(
                    x + index as i32 * (arrow_w + STEPPER_GAP),
                    y,
                    arrow_w,
                    button_h,
                );
                self.card(col, arrow, 6.0);
                let target = if index == 0 {
                    choice.saturating_sub(1)
                } else {
                    (choice + 1).min(choices.len() - 1)
                };
                let ink = if choices[target] != minutes {
                    self.theme.focus
                } else {
                    self.theme.text_2
                };
                let cx = arrow.x + arrow.width / 2;
                let cy = arrow.y + arrow.height / 2;
                let dir = if index == 0 { -1 } else { 1 };
                draw_polyline(
                    &mut col.canvas,
                    &[
                        (cx - dir * 2, cy - 4),
                        (cx + dir * 2, cy),
                        (cx - dir * 2, cy + 4),
                    ],
                    color(ink),
                );
                col.control(arrow, action);
            }
            let value = rect(at.x + at.width - value_w, y, value_w, button_h);
            self.card(col, value, 6.0);
            self.center(
                col,
                &timer_label(minutes),
                value,
                self.style(9.0, 13.0).weight(WEIGHT_MEDIUM),
                self.theme.text,
            );
            at.y += row.height;
        }
        inhibit.draw(self, col, at, true);
        let width = self.px(INHIBIT_W);
        let toggle = rect(
            at.x + at.width - width,
            at.y + (inhibit.height - button_h) / 2,
            width,
            button_h,
        );
        self.device_button(
            col,
            toggle,
            i18n::t(if power.inhibit {
                TextKey::On
            } else {
                TextKey::Off
            }),
            power.inhibit,
        );
        col.control(toggle, Action::PowerInhibit);
        let note = tr::t(if power.suspend_before_blank() {
            tr::Key::SuspendBeforeBlankNote
        } else {
            tr::Key::PowerPolicyNote
        });
        self.device_note(col, card.next(0), note, true);
    }

    fn power_modes(&mut self, col: &mut Column, bounds: Rect) -> Rect {
        // settings.html .themes, .theme-card, .theme-prev and the three fills.
        let mut card = Card::new(self, bounds);
        let gap = self.px(8);
        let padding = self.px(7) + 1;
        let preview_h = self.px(46);
        let label_gap = self.px(5);
        let label_h = self.px(13);
        let height = 2 * padding + preview_h + label_gap + label_h;
        let title = tr::t(tr::Key::PowerModes);
        let note = tr::t(tr::Key::PowerModeNote);
        let note_style = self.style(8.5, 12.0);
        let note_w = self.text.measure_styled(note, note_style).ceil() as i32 + 1;
        let title_w = self
            .text
            .measure_styled(title, self.style(11.5, 16.0).weight(WEIGHT_TITLE))
            .ceil() as i32;
        let wrapped = note_w + title_w + self.px(8) > card.inner.width;
        if wrapped {
            let note_h =
                self.text
                    .measure_wrapped_styled(note, note_style, card.inner.width as f32);
            card.inner.y += self.px(4) + note_h;
        }
        card.finish(height);
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), title, if wrapped { "" } else { note });
        if wrapped {
            let width = card.inner.width.min(note_w);
            self.text(
                col,
                note,
                rect(
                    card.inner.x + card.inner.width - width,
                    card.title_y + self.px(20),
                    width,
                    0,
                ),
                note_style,
                self.theme.text_2,
            );
        }
        let previews: [(tr::Key, [u8; 3], [u8; 3]); 3] = [
            (tr::Key::Balanced, [0x3D, 0xDB, 0xA0], [0x40, 0x6E, 0xFF]),
            (tr::Key::Performance, [0xF5, 0xB9, 0x4C], [0xF9, 0x73, 0x16]),
            (tr::Key::Saver, [0x3E, 0xE0, 0xA8], [0x0E, 0x9B, 0x6C]),
        ];
        let available = card.inner.width - 2 * gap;
        for (index, (label, from, to)) in previews.into_iter().enumerate() {
            let part = index as i32;
            let width = available * (part + 1) / 3 - available * part / 3;
            let x = card.inner.x + available * part / 3 + gap * part;
            let preview = rect(x, card.inner.y, width, height);
            let edge = if index == 0 {
                self.theme.focus
            } else {
                self.theme.hairline
            };
            fill(&mut col.canvas, preview, 9.0, color(self.theme.surface));
            stroke(&mut col.canvas, preview, 9.0, color(edge));
            let swatch = rect(
                preview.x + padding,
                preview.y + padding,
                preview.width - 2 * padding,
                preview_h,
            );
            col.canvas.fill_rounded_rect_with(
                swatch.x as f32,
                swatch.y as f32,
                swatch.width as f32,
                swatch.height as f32,
                6.0,
                |x, y| {
                    let t = ((x - swatch.x as f32) + (y - swatch.y as f32))
                        / (swatch.width + swatch.height) as f32;
                    let mix =
                        |i| (f32::from(from[i]) * (1.0 - t) + f32::from(to[i]) * t).round() as u8;
                    TextColor::rgb(mix(0), mix(1), mix(2))
                },
            );
            stroke(&mut col.canvas, swatch, 6.0, color(self.theme.hairline));
            self.center(
                col,
                tr::t(label),
                rect(x, swatch.y + swatch.height + label_gap, width, label_h),
                self.style(9.0, 13.0),
                self.theme.text_2,
            );
        }
        card.next(self.px(16))
    }

    fn device_note(&mut self, col: &mut Column, at: Rect, note: &str, info: bool) {
        let mut bottom = at.y;
        if !note.is_empty() {
            let y = at.y + self.px(10);
            let inset = if info { 18 } else { 0 };
            if info {
                stroke(
                    &mut col.canvas,
                    rect(at.x + 2, y + 3, 9, 9),
                    4.5,
                    color(self.theme.focus),
                );
                col.canvas
                    .fill_rect(at.x + 6, y + 5, 1, 1, color(self.theme.focus));
                col.canvas
                    .fill_rect(at.x + 6, y + 7, 1, 3, color(self.theme.focus));
            }
            let height = self.text(
                col,
                note,
                rect(at.x + inset, y, at.width - inset, 0),
                self.style(8.5, 13.0),
                self.theme.text_2,
            );
            bottom = y + height;
        }
        col.extent = bottom + self.px(layout::CONTENT_PAD_Y);
    }
}
