use aurora_common::{
    power::{BLANK_CHOICES, PowerSettings, SUSPEND_CHOICES},
    settings::Settings,
};
use aurora_text::WEIGHT_MEDIUM;
use aurora_ui::app::AppKeysym as Keysym;

use super::{Card, Column, Paint, Rect, Row, color, fill, rect, stroke};
use crate::{Action, TextColor, WEIGHT_TITLE, draw_polyline, layout, timer_label, tr};

pub fn device_key(focus: Option<&Action>, key: Keysym, settings: &Settings) -> Option<Action> {
    let forward = match key {
        Keysym::Left | Keysym::Down => false,
        Keysym::Right | Keysym::Up => true,
        _ => {
            return match (focus, key) {
                (Some(Action::Range(s)), Keysym::Home) => Some(Action::SetRange(*s, 0)),
                (Some(Action::Range(s)), Keysym::End) => Some(Action::SetRange(*s, s.max())),
                _ => None,
            };
        }
    };
    match focus? {
        Action::Range(s) => Some(Action::SetRange(
            *s,
            (s.step(settings) + if forward { 1 } else { -1 }).clamp(0, s.max()),
        )),
        Action::PowerBlank(_) => Some(Action::PowerBlank(forward)),
        Action::PowerSuspend(_) => Some(Action::PowerSuspend(forward)),
        _ => None,
    }
}

// settings-accessibility.css .power-stepper, .power-inhibit.
const CONTROL_H: i32 = 26;
const TARGET_MIN: i32 = 34;
const STEPPER_W: i32 = 24;
const STEPPER_GAP: i32 = 5;
const TIMER_W: i32 = 78;
const INHIBIT_W: i32 = 64;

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

    pub(super) fn power_page(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        power: &PowerSettings,
        daemon_connected: bool,
        power_status: &str,
    ) {
        let timer_bounds = self.power_modes(col, bounds, power.profile, daemon_connected);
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
        self.card_header(col, card.header(), &tr::t(tr::Key::ScreenAndSleep), "");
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
            &aurora_i18n::common::t(if power.inhibit {
                aurora_i18n::common::Key::On
            } else {
                aurora_i18n::common::Key::Off
            }),
            power.inhibit,
        );
        col.control(toggle, Action::PowerInhibit);
        let note = if !power_status.is_empty() {
            power_status.to_string()
        } else {
            tr::t(if power.suspend_before_blank() {
                tr::Key::SuspendBeforeBlankNote
            } else {
                tr::Key::PowerPolicyNote
            })
        };
        self.device_note(col, card.next(0), &note, true);
    }

    fn power_modes(
        &mut self,
        col: &mut Column,
        bounds: Rect,
        active: aurora_common::power::PowerProfile,
        daemon_connected: bool,
    ) -> Rect {
        use aurora_common::power::PowerProfile;
        // settings.html .themes, .theme-card, .theme-prev and the three fills.
        let mut card = Card::new(self, bounds);
        let gap = self.px(8);
        let padding = self.px(7) + 1;
        let preview_h = self.px(46);
        let label_gap = self.px(5);
        let label_h = self.px(13);
        let height = 2 * padding + preview_h + label_gap + label_h;
        let title = tr::t(tr::Key::PowerModes);
        let note = tr::one(
            if daemon_connected {
                tr::Key::PowerModeActive
            } else {
                tr::Key::PowerModeOffline
            },
            crate::power_profile_label(active),
        );
        let note_style = self.style(8.5, 12.0);
        let note_w = self.text.measure_styled(&note, note_style).ceil() as i32 + 1;
        let title_w = self
            .text
            .measure_styled(&title, self.style(11.5, 16.0).weight(WEIGHT_TITLE))
            .ceil() as i32;
        let wrapped = note_w + title_w + self.px(8) > card.inner.width;
        if wrapped {
            let note_h =
                self.text
                    .measure_wrapped_styled(&note, note_style, card.inner.width as f32);
            card.inner.y += self.px(4) + note_h;
        }
        card.finish(height);
        self.card(col, card.outer, layout::CARD_RADIUS);
        self.card_header(col, card.header(), &title, if wrapped { "" } else { &note });
        if wrapped {
            let width = card.inner.width.min(note_w);
            self.text(
                col,
                &note,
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
        let previews: [(PowerProfile, tr::Key, [u8; 3], [u8; 3]); 3] = [
            (
                PowerProfile::Balanced,
                tr::Key::Balanced,
                [0x3D, 0xDB, 0xA0],
                [0x40, 0x6E, 0xFF],
            ),
            (
                PowerProfile::Performance,
                tr::Key::Performance,
                [0xF5, 0xB9, 0x4C],
                [0xF9, 0x73, 0x16],
            ),
            (
                PowerProfile::PowerSaver,
                tr::Key::Saver,
                [0x3E, 0xE0, 0xA8],
                [0x0E, 0x9B, 0x6C],
            ),
        ];
        let available = card.inner.width - 2 * gap;
        for (index, (profile, label, from, to)) in previews.into_iter().enumerate() {
            let part = index as i32;
            let width = available * (part + 1) / 3 - available * part / 3;
            let x = card.inner.x + available * part / 3 + gap * part;
            let preview = rect(x, card.inner.y, width, height);
            let selected = active == profile;
            let edge = if selected {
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
            col.canvas.fill_linear_gradient_css(
                swatch.into(),
                6.,
                swatch.width as f32 / (swatch.width + swatch.height) as f32,
                [
                    (0., TextColor::rgb(from[0], from[1], from[2])),
                    (1., TextColor::rgb(to[0], to[1], to[2])),
                ],
            );
            stroke(&mut col.canvas, swatch, 6.0, color(self.theme.hairline));
            self.center(
                col,
                &tr::t(label),
                rect(x, swatch.y + swatch.height + label_gap, width, label_h),
                self.style(9.0, 13.0),
                if selected {
                    self.theme.text
                } else {
                    self.theme.text_2
                },
            );
            col.control(preview, Action::PowerMode(profile));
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
