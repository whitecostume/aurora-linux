//! The calendar flyout's geometry and its month grid.
//!
//! The design (`prototype.html`'s `.cal`) is a 324 px panel anchored under the
//! ribbon's clock, 14 px of padding, a heading with two month arrows, a
//! seven-column grid of 28 px day cells, the selected day's events, and a
//! footer. It is a popover, not a drawer page: the design gives it its own
//! surface with `top:38px; right:190px`.
//!
//! Everything here is pure arithmetic over a `y/m/d` triple, so the month grid
//! — including which weekday a month starts on and where the trailing days of
//! the previous month go — is unit tested without a Wayland connection or a
//! clock. The shell supplies today's date; this module never reads the system
//! clock itself, so a test can ask for any month.

/// The panel, from `.cal { width:324px; padding:14px }`.
pub const WIDTH: i32 = 324;
pub const PAD: i32 = 14;
pub const RADIUS: f32 = 16.0;

/// The design's `.cal-day { height:28px }` and its 1 px grid gap.
pub const DAY_H: i32 = 28;
pub const DAY_GAP: i32 = 1;
pub const TOP: i32 = 38;
pub const NAV: i32 = 22;
pub const NAV_GAP: i32 = 2;
const HEAD_MARGIN: i32 = 9;
const WEEK_LINE: i32 = 11;
const WEEK_MARGIN: i32 = 4;
const EVENT_MARGIN: i32 = 6;
const EVENT_H: i32 = 36;
const EVENT_GAP: i32 = 6;
const EVENT_MAX: i32 = 96;
const FOOT_TOP: i32 = 8;

/// prototype.html .cal fixes the right inset independently of how much
/// space the current language and font size need for the clock.
pub fn panel_origin(output_width: i32) -> (i32, i32) {
    let x = output_width - 190 - WIDTH;
    // Clamp to the output: a 324 px panel on a narrow output must not run off
    // the left edge, and the design's right offset assumes a wide one.
    let x = x.clamp(8, (output_width - WIDTH - 8).max(8));
    (x, TOP)
}

/// A day cell in the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    /// 1..=31, or `None` for a leading blank (the design draws empty cells so
    /// the first day lands on its weekday column).
    pub day: Option<u32>,
    /// True for the selected day, which the design fills with the accent.
    pub today: bool,
    /// Whether the day has at least one event (the design's 3 px dot).
    pub has_event: bool,
}

/// A month, as the grid draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Month {
    pub year: i32,
    /// 1..=12, unlike the prototype's zero-based month: this is what the
    /// heading prints and what a caller passes back in.
    pub month: u32,
    /// Leading blanks plus the month's days, in week order. The length is
    /// always a multiple of seven.
    pub days: Vec<Day>,
}

/// Whether `year` is a leap year, in the Gregorian rule the calendar uses.
pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days in `month` (1..=12).
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        // Out of range never happens through the API, which normalises; a
        // zero keeps a hand-edited call from producing a 31-day "month 13".
        _ => 0,
    }
}

/// Days since 1970-01-01 for a Gregorian date.
///
/// Howard Hinnant's `days_from_civil`. The shell already carries a
/// `civil_from_days` for formatting; this is its inverse, and having both in
/// one place is what keeps the month grid agreeing with the clock.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = (year - era * 400) as i64;
    let month = i64::from(month);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i64::from(era) * 146_097 + doe - 719_468
}

/// The weekday of a date, 0 = Monday through 6 = Sunday.
///
/// The design's week row starts on 一 (Monday), which is why this is not the
/// `tm_wday` convention of 0 = Sunday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    // 1970-01-01 was a Thursday, which is index 3 in a Monday-first week.
    let days = days_from_civil(year, month, day);
    (days + 3).rem_euclid(7) as u32
}

/// Build a month's grid.
///
/// `today` is `Some((year, month, day))` when the displayed month is the
/// current one; the grid fills that cell. `events` is the list of days with at
/// least one event, so the dot is a fact about the calendar rather than a
/// decoration.
pub fn month_grid(year: i32, month: u32, today: Option<(i32, u32, u32)>, events: &[u32]) -> Month {
    let first = weekday(year, month, 1);
    let count = days_in_month(year, month);
    let mut days = Vec::with_capacity(((first + count) as usize).div_ceil(7) * 7);
    // Leading blanks: the cell before the 1st is empty, as the design draws
    // it (`cal-day dim` with no text).
    for _ in 0..first {
        days.push(Day {
            day: None,
            today: false,
            has_event: false,
        });
    }
    for day in 1..=count {
        days.push(Day {
            day: Some(day),
            today: today == Some((year, month, day)),
            has_event: events.contains(&day),
        });
    }
    // Trailing blanks, so the last row is a full week and the grid's height
    // does not depend on where the month ends.
    while days.len() % 7 != 0 {
        days.push(Day {
            day: None,
            today: false,
            has_event: false,
        });
    }
    Month { year, month, days }
}

/// Move a month by `delta` months, carrying the year.
pub fn step(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let zero = year * 12 + (month as i32 - 1) + delta;
    (zero.div_euclid(12), (zero.rem_euclid(12) + 1) as u32)
}

/// Panel-local geometry from prototype.html's .cal, .cal-events and .cal-foot.
pub struct Layout {
    pub pad: i32,
    pub nav: i32,
    #[cfg(test)]
    pub grid_y: i32,
    pub day: i32,
    pub event_row: i32,
    pub event_gap: i32,
    pub event_height: i32,
    pub event_scroll_max: i32,
    pub footer_height: i32,
    pub height: i32,
}

impl Layout {
    pub fn new(
        scale: f32,
        rows: i32,
        entries: usize,
        empty_height: i32,
        output_height: i32,
    ) -> Self {
        let px = |value| (value as f32 * scale).round() as i32;
        let large = scale > 1.0;
        let pad = px(PAD);
        let nav = px(NAV);
        let week_y = pad + nav + px(HEAD_MARGIN) + i32::from(large);
        let grid_y = week_y + px(WEEK_LINE) + px(WEEK_MARGIN);
        let day = px(DAY_H);
        let event_y = grid_y + rows * (day + DAY_GAP) - DAY_GAP + px(EVENT_MARGIN);
        let event_row = px(EVENT_H);
        let event_gap = px(EVENT_GAP);
        let event_content = if entries == 0 {
            empty_height + 17
        } else {
            1 + entries as i32 * (event_row + event_gap)
        };
        let footer_height = if large { px(20) } else { 12 };
        let footer_gap = px(FOOT_TOP);
        let available = output_height - TOP - 8 - event_y - footer_gap - footer_height - pad;
        let event_height = event_content.min(px(EVENT_MAX)).min(available.max(1));
        let footer_y = event_y + event_height + footer_gap;
        Self {
            pad,
            nav,
            #[cfg(test)]
            grid_y,
            day,
            event_row,
            event_gap,
            event_height,
            event_scroll_max: event_content - event_height,
            footer_height,
            height: footer_y + footer_height + pad,
        }
    }
}

impl crate::Shell {
    /// Paint the calendar flyout via `aurora-scene` + Skia.
    ///
    /// Matches `prototype.html`'s `.cal`: a 16 px rounded glass card with a
    /// month heading, two arrows, a Monday/Sunday-first week row, 28 px day
    /// cells, a clipped scrollable event list, and a footer.
    pub(super) fn draw_calendar(&mut self) -> anyhow::Result<()> {
        use crate::dock::{scale_alpha, submit_with_effects};
        use crate::{
            CALENDAR_SHADOW, CalendarControl, Region, calendar_month_grid, l10n, week_starts_sunday,
        };
        use aurora_common::i18n;
        use aurora_scene::{Label as SceneLabel, Semantics, TextAlign};
        use aurora_text::{TextStyle, WEIGHT_LABEL, WEIGHT_STRONG, WEIGHT_TITLE};
        use chrono::Datelike;
        use smithay_client_toolkit::{reexports::client::Proxy, shell::WaylandSurface};

        let palette = self.palette();
        let theme = aurora_common::theme::Theme::from(&self.settings);
        let focus_ink = theme.focus;
        let Some(panel) = self.calendar.as_mut().filter(|panel| panel.configured) else {
            return Ok(());
        };
        panel.feedback.sample(theme.reduce_motion);
        let width = panel.width as i32;
        let (year, month, selected) = (panel.year, panel.month, panel.selected);
        let appear = panel.appear.position().clamp(0.0, 1.0);
        let month_slide = if theme.reduce_motion {
            0.0
        } else {
            panel.month_slide.position()
        };
        let shadow = CALENDAR_SHADOW;
        let scale = self.settings.text_size.factor();
        let px = |value| (value as f32 * scale).round() as i32;
        let style = |font, line| TextStyle::new(font * scale, line * scale, "Inter");

        let today = chrono::Local::now().date_naive();
        let agenda = aurora_ics::Agenda::load();
        let marked: Vec<_> = (1..=days_in_month(year, month))
            .filter(|&day| {
                chrono::NaiveDate::from_ymd_opt(year, month, day)
                    .is_some_and(|date| !agenda.on(date).is_empty())
            })
            .collect();
        let grid = calendar_month_grid(
            year,
            month,
            Some((today.year(), today.month(), today.day())),
            &marked,
        );
        let rows = (grid.days.len() / 7) as i32;
        let entries = chrono::NaiveDate::from_ymd_opt(year, month, selected)
            .map(|date| agenda.on(date))
            .unwrap_or_default();
        let content_w = WIDTH - 2 * px(PAD);
        let empty = aurora_i18n::common::calendar_empty();
        let fonts = self.ribbon_text.engine();
        let empty_height = if entries.is_empty() {
            fonts.measure_wrapped_styled(&empty, style(9.5, 13.0), (content_w - 12) as f32)
        } else {
            0
        };
        let layout = Layout::new(
            scale,
            rows,
            entries.len(),
            empty_height,
            self.screen_size.1 as i32,
        );
        let focus = match panel.focus {
            Some(CalendarControl::Events) if layout.event_scroll_max == 0 => {
                Some(CalendarControl::Open)
            }
            focus => focus,
        };
        let event_scroll = panel.event_scroll.clamp(0, layout.event_scroll_max);
        let height = layout.height + shadow * 2;
        let resize = panel.height != height as u32;
        let offset = ((1.0 - appear) * -6.0).round() as i32;
        let panel_reg = Region::new(shadow, shadow + offset, WIDTH, layout.height);

        // .cal owns its glass colour. Only blur the backdrop behind the live card.
        if let Some(acrylic) = &panel.acrylic {
            acrylic.set_region(panel_reg.x, panel_reg.y, panel_reg.width, panel_reg.height);
            acrylic.set_tint(0., 0., 0., 0.);
            acrylic.set_enabled(i32::from(
                !self.settings.opaque_panels()
                    && appear > 0.
                    && (acrylic.version() >= 2 || appear == 1.),
            ));
            if acrylic.version() >= 2 {
                acrylic.set_opacity(f64::from(appear));
            }
        }

        use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};

        let mut root_el = E::box_()
            .size(width as f32, height as f32)
            .relative()
            .semantics(Semantics {
                role: "dialog".into(),
                label: "calendar".into(),
                disabled: false,
            });

        // Soft shadow ring under the `.cal` card.
        for (index, alpha) in [(3_i32, 18u8), (2, 30), (1, 46)] {
            root_el = root_el.child(
                E::box_()
                    .size((WIDTH + index * 2) as f32, (layout.height + index) as f32)
                    .radius(RADIUS + index as f32)
                    .bg([0x02, 0x05, 0x06, alpha])
                    .absolute()
                    .inset(
                        Some((panel_reg.y as i32 + index * 2) as f32),
                        None,
                        None,
                        Some((panel_reg.x as i32 - index) as f32),
                    ),
            );
        }

        // `.cal-head`: month/year heading + previous/next buttons.
        let prev_hover_amt = panel.feedback.opacity(panel.previous);
        let next_hover_amt = panel.feedback.opacity(panel.next);
        let nav_btn = |name: &str, control: CalendarControl, glyph: &str, hover: f32| {
            let mut btn = E::label(
                SceneLabel::new(glyph, style(13.0, 16.0))
                    .color(
                        if hover > 0.0 {
                            palette.text
                        } else {
                            palette.tertiary
                        }
                        .as_rgba(),
                    )
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            )
            .name(name)
            .size(layout.nav as f32, layout.nav as f32)
            .radius(5.0)
            .interactive()
            .flex_shrink(0.0);
            if hover > 0.0 {
                btn = btn.bg(scale_alpha(theme.card_overlay(), hover));
            }
            if focus == Some(control) {
                btn = btn.border(focus_ink, 2.0);
            }
            btn
        };
        let head_top_adj = i32::from(scale == 1.0);
        let head_bottom_gap = px(HEAD_MARGIN) + i32::from(scale > 1.0) - head_top_adj;
        let cal_head = E::row()
            .w_full()
            .h(layout.nav as f32)
            .margin(head_top_adj as f32, 0.0, head_bottom_gap.max(0) as f32, 0.0)
            .align_items(LayoutAlignItems::CENTER)
            .child(
                E::label(
                    SceneLabel::new(
                        aurora_i18n::month_year(year, month),
                        style(11.5, 16.0).weight(WEIGHT_TITLE),
                    )
                    .color(palette.text.as_rgba())
                    .single_line()
                    .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h(px(16).max(1) as f32)
                .margin(0.0, 8.0, 0.0, 0.0),
            )
            .child(
                E::row()
                    .gap(NAV_GAP as f32)
                    .flex_shrink(0.0)
                    .child(nav_btn(
                        "cal.prev",
                        CalendarControl::Previous,
                        "‹",
                        prev_hover_amt,
                    ))
                    .child(nav_btn(
                        "cal.next",
                        CalendarControl::Next,
                        "›",
                        next_hover_amt,
                    )),
            );

        // `.cal-week`: 7-column CSS Grid of weekday labels.
        let week_start = usize::from(week_starts_sunday(i18n::language())) * 6;
        let week_style = style(8.0, 11.0);
        let mut cal_week = E::grid_fr(7, 1)
            .w_full()
            .h(px(WEEK_LINE).max(1) as f32)
            .gap_xy(DAY_GAP as f32, 0.0)
            .margin(0.0, 0.0, px(WEEK_MARGIN) as f32, 0.0);
        for index in 0..7 {
            let label = aurora_i18n::weekday_narrow((week_start + index) % 7);
            cal_week = cal_week.child(
                E::label(
                    SceneLabel::new(label, week_style)
                        .color(palette.tertiary.as_rgba())
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                )
                .h(px(WEEK_LINE).max(1) as f32),
            );
        }

        // `.cal-grid`: 7-column CSS Grid of 28 px day cells.
        let prev_days = panel.days.clone();
        let mut cal_grid = E::grid_fr(7, rows as usize)
            .name("cal.grid")
            .w_full()
            .gap(DAY_GAP as f32);
        for (index, day) in grid.days.iter().enumerate() {
            let Some(number) = day.day else {
                cal_grid = cal_grid.child(
                    E::box_()
                        .name(format!("cal.day.{index}"))
                        .h(layout.day as f32),
                );
                continue;
            };
            let hover = prev_days
                .get(index)
                .map_or(0.0, |(r, _)| panel.feedback.opacity(*r));
            let mut day_style = style(9.5, 13.0);
            if day.today {
                day_style = day_style.weight(WEIGHT_STRONG);
            } else if selected == number {
                day_style = day_style.weight(WEIGHT_LABEL);
            }
            let ink = if day.today {
                palette.on_accent.as_rgba()
            } else if selected == number {
                focus_ink
            } else {
                palette.secondary.as_rgba()
            };
            let mut cell_el = E::column()
                .name(format!("cal.day.{index}"))
                .h(layout.day as f32)
                .radius(5.0)
                .relative()
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
                .interactive()
                .child(
                    E::label(
                        SceneLabel::new(number.to_string(), day_style)
                            .color(ink)
                            .align(TextAlign::Center)
                            .single_line()
                            .vertical_center(),
                    )
                    .w_full()
                    .h_full(),
                );
            if day.today {
                cell_el = cell_el.bg(palette.accent.as_rgba());
            } else if hover > 0.0 {
                cell_el = cell_el.bg(scale_alpha(theme.card_overlay(), hover));
            }
            if focus == Some(CalendarControl::Day(number)) {
                let ring = if day.today {
                    palette.on_accent.as_rgba()
                } else {
                    focus_ink
                };
                cell_el = cell_el.border(ring, 2.0);
            } else if !day.today && selected == number {
                cell_el = cell_el.border(focus_ink, 1.0);
            }
            if day.has_event {
                cell_el = cell_el.child(
                    E::box_()
                        .size(3.0, 3.0)
                        .radius(1.5)
                        .bg(if day.today {
                            palette.on_accent.as_rgba()
                        } else {
                            palette.accent.as_rgba()
                        })
                        .absolute()
                        .inset(Some((layout.day - 7) as f32), None, None, None),
                );
            }
            cal_grid = cal_grid.child(cell_el);
        }

        // `.cal-events`: clipped scrollable Flex column.
        let right_pad = px(6) + i32::from(layout.event_scroll_max > 0) * 6;
        let title_style = style(9.5, 13.0).weight(WEIGHT_LABEL);
        let time_style = style(8.0, 11.0);
        let mut events_inner = E::column()
            .w_full()
            .h(layout.event_height as f32)
            .clip()
            .child(
                E::box_()
                    .w_full()
                    .h(1.0)
                    .bg(palette.hairline.as_rgba())
                    .flex_shrink(0.0),
            );
        events_inner.scroll_y = event_scroll;
        if entries.is_empty() {
            events_inner = events_inner.child(
                E::label(
                    SceneLabel::new(&empty, style(9.5, 13.0)).color(palette.tertiary.as_rgba()),
                )
                .w_full()
                .h(empty_height.max(1) as f32)
                .margin(8.0, 6.0, 0.0, 6.0)
                .flex_shrink(0.0),
            );
        } else {
            for (index, entry) in entries.iter().enumerate() {
                let bar_color = if index == 1 {
                    [0x6F, 0xA8, 0xFF, 255]
                } else {
                    palette.accent.as_rgba()
                };
                events_inner = events_inner.child(
                    E::row()
                        .w_full()
                        .h(layout.event_row as f32)
                        .margin(layout.event_gap as f32, 0.0, 0.0, 0.0)
                        .padding(0.0, right_pad as f32, 0.0, px(6) as f32)
                        .gap(px(8) as f32)
                        .align_items(LayoutAlignItems::CENTER)
                        .flex_shrink(0.0)
                        .child(
                            E::box_()
                                .size(3.0, 22.0)
                                .radius(2.0)
                                .bg(bar_color)
                                .flex_shrink(0.0),
                        )
                        .child(
                            E::column()
                                .flex_1()
                                .min_w(1.0)
                                .gap(1.0)
                                .child(
                                    E::label(
                                        SceneLabel::new(&entry.event.title, title_style)
                                            .color(palette.text.as_rgba())
                                            .single_line(),
                                    )
                                    .w_full()
                                    .h(px(13).max(1) as f32),
                                )
                                .child(
                                    E::label(
                                        SceneLabel::new(entry.event.time_label(), time_style)
                                            .color(palette.tertiary.as_rgba())
                                            .single_line(),
                                    )
                                    .w_full()
                                    .h(px(11).max(1) as f32),
                                ),
                        ),
                );
            }
        }
        let mut events_wrap = E::box_()
            .name("cal.events")
            .w_full()
            .h(layout.event_height as f32)
            .margin(px(EVENT_MARGIN) as f32, 0.0, 0.0, 0.0)
            .relative()
            .child(events_inner);
        if layout.event_scroll_max > 0 {
            let h = layout.event_height;
            let thumb = (h * h / (h + layout.event_scroll_max)).clamp(h.min(8), h);
            let sy = (h - thumb) * event_scroll / layout.event_scroll_max;
            events_wrap = events_wrap.child(
                E::box_()
                    .size(3.0, thumb as f32)
                    .bg(palette.hairline.as_rgba())
                    .absolute()
                    .inset(Some(sy as f32), Some(0.0), None, None),
            );
        }
        if focus == Some(CalendarControl::Events) {
            events_wrap = events_wrap.radius(2.0).border(focus_ink, 2.0);
        }

        // `.cal-foot`: today's date + "Open Calendar" button.
        let foot_style = style(8.5, 12.0);
        let open_label = l10n::t(l10n::Key::CalendarOpen);
        let open_w = fonts.measure_styled(&open_label, foot_style).ceil() as i32;
        let open_h = layout.footer_height.max(20);
        let mut open_btn = E::label(
            SceneLabel::new(&open_label, foot_style)
                .color(palette.secondary.as_rgba())
                .align(TextAlign::Center)
                .single_line()
                .vertical_center(),
        )
        .name("cal.open")
        .size((open_w + 16) as f32, open_h as f32)
        .radius(5.0)
        .interactive()
        .flex_shrink(0.0);
        if focus == Some(CalendarControl::Open) {
            open_btn = open_btn.border(focus_ink, 2.0);
        }
        let cal_foot = E::row()
            .w_full()
            .h(layout.footer_height as f32)
            .margin(px(FOOT_TOP) as f32, 0.0, 0.0, 0.0)
            .align_items(LayoutAlignItems::CENTER)
            .justify_content(LayoutJustify::SPACE_BETWEEN)
            .child(
                E::label(
                    SceneLabel::new(
                        aurora_i18n::today_date(today.month(), today.day()),
                        foot_style,
                    )
                    .color(palette.tertiary.as_rgba())
                    .single_line()
                    .vertical_center(),
                )
                .flex_1()
                .min_w(1.0)
                .h(px(12).max(1) as f32)
                .margin(0.0, 8.0, 0.0, 0.0),
            )
            .child(open_btn);

        let card = E::column()
            .name("cal.card")
            .size(WIDTH as f32, layout.height as f32)
            .p(layout.pad as f32)
            .radius(RADIUS)
            .clip()
            .bg(palette.launcher_bg.as_rgba())
            .border(palette.glass_border.as_rgba(), 1.0)
            .absolute()
            .inset(
                Some(panel_reg.y as f32),
                None,
                None,
                Some(panel_reg.x as f32),
            )
            .child(cal_head)
            .child(cal_week)
            .child(cal_grid)
            .child(events_wrap)
            .child(cal_foot);

        root_el = root_el.child(card);
        let out = layout_to_scene(root_el, width, height, Some(fonts));
        let to_reg = |name: &str| {
            let r = out.rect(name).unwrap();
            Region::new(r.left, r.top, r.width(), r.height())
        };
        let previous = to_reg("cal.prev");
        let next = to_reg("cal.next");
        let events = to_reg("cal.events");
        let open = to_reg("cal.open");
        let grid_reg = to_reg("cal.grid");
        let day_hits: Vec<(Region, Option<u32>)> = grid
            .days
            .iter()
            .enumerate()
            .map(|(i, d)| (to_reg(&format!("cal.day.{i}")), d.day))
            .collect();
        let mut root = out.root;
        if month_slide.abs() > 0.2 {
            fn slide_cal_grid(node: &mut aurora_scene::Node, dx: f32) {
                if node.name.as_deref() == Some("cal.grid") {
                    node.transform = Some(aurora_scene::NodeTransform::translate(dx, 0.0));
                    node.opacity = (1.0 - (dx.abs() / 36.0)).clamp(0.45, 1.0);
                    return;
                }
                for child in &mut node.children {
                    slide_cal_grid(child, dx);
                }
            }
            slide_cal_grid(&mut root, month_slide);
        }

        let dump = aurora_text::LayoutDump::from_env();
        if dump.enabled() {
            let screen_w = self.screen_size.0 as i32;
            let (x, top_y) = panel_origin(screen_w);
            let place = |name, region: Region| {
                dump.rect(
                    name,
                    aurora_text::layout::Rect::new(
                        (x as f64 + region.x - f64::from(shadow)) as f32,
                        (top_y as f64 + region.y - f64::from(shadow)) as f32,
                        region.width as f32,
                        region.height as f32,
                    ),
                );
            };
            place("calendar.flyout.panel", panel_reg);
            place("calendar.flyout.previous", previous);
            place("calendar.flyout.events", events);
            place("calendar.footer_open", open);
            place("calendar.flyout.grid", grid_reg);
            if let Some(control) = focus {
                let rect = match control {
                    CalendarControl::Previous => Some(previous),
                    CalendarControl::Next => Some(next),
                    CalendarControl::Events => Some(events),
                    CalendarControl::Open => Some(open),
                    CalendarControl::Day(day) => day_hits
                        .iter()
                        .find_map(|(rect, number)| (*number == Some(day)).then_some(*rect)),
                };
                if let Some(rect) = rect {
                    place(&format!("calendar.flyout.focus.{control:?}"), rect);
                }
            }
        }

        let Some(calendar) = self.calendar.as_mut() else {
            return Ok(());
        };
        if resize {
            calendar.height = height as u32;
            calendar.surface.set_size(calendar.width, calendar.height);
            let region = smithay_client_toolkit::compositor::Region::new(&self.compositor_state)?;
            region.add(shadow, shadow, WIDTH, layout.height);
            calendar
                .surface
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }
        calendar.days = day_hits;
        calendar.previous = previous;
        calendar.next = next;
        calendar.open_app = open;
        calendar.events = events;
        calendar.event_scroll = event_scroll;
        calendar.event_scroll_max = layout.event_scroll_max;
        calendar.focus = focus;
        submit_with_effects(
            &calendar.surface,
            &mut calendar.pool,
            fonts,
            &theme,
            &root,
            (width, height),
            appear,
            calendar.feedback.effects(
                &theme,
                calendar
                    .days
                    .iter()
                    .filter(|(_, day)| day.is_some())
                    .map(|(r, _)| r.background())
                    .chain([previous.background(), next.background(), open.custom()]),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_designs_panel_size_is_324_by_14() {
        // `.cal { width:324px; padding:14px }`.
        assert_eq!(WIDTH, 324);
        assert_eq!(PAD, 14);
        // Two events — the design's own screenshot — is the reference height.
        let rows = month_grid(2026, 12, None, &[]).days.len() as i32 / 7;
        assert_eq!(rows, 5);
        let layout = Layout::new(1.0, rows, 2, 13, 900);
        assert_eq!(layout.grid_y, 60);
        assert_eq!(layout.event_height, 85);
        assert_eq!(layout.height, 329);
    }

    #[test]
    fn a_month_begins_on_its_own_weekday() {
        // 2026-12-01 is a Tuesday: one blank before it in a Monday-first grid.
        let december = month_grid(2026, 12, None, &[]);
        assert_eq!(december.days[0].day, None);
        assert_eq!(december.days[1].day, Some(1));
        assert_eq!(weekday(2026, 12, 1), 1, "Tuesday is index 1");
        // 2026-06-01 is a Monday: no blank at all.
        let june = month_grid(2026, 6, None, &[]);
        assert_eq!(june.days[0].day, Some(1));
        assert_eq!(weekday(2026, 6, 1), 0);
        // 2026-03-01 is a Sunday: six blanks.
        let march = month_grid(2026, 3, None, &[]);
        assert_eq!(march.days[6].day, Some(1));
        assert_eq!(weekday(2026, 3, 1), 6);
    }

    #[test]
    fn every_grid_is_a_whole_number_of_weeks() {
        // The panel's height is computed from the row count, so a ragged grid
        // would make the panel too short and clip the last week.
        for year in 2024..=2028 {
            for month in 1..=12 {
                let grid = month_grid(year, month, None, &[]);
                assert_eq!(grid.days.len() % 7, 0, "{year}-{month} is not whole weeks");
                let filled = grid.days.iter().filter(|day| day.day.is_some()).count();
                assert_eq!(filled as u32, days_in_month(year, month));
            }
        }
    }

    #[test]
    fn february_follows_the_gregorian_leap_rule() {
        assert!(is_leap(2024));
        assert!(!is_leap(2025));
        assert!(!is_leap(2100), "a century that is not a multiple of 400");
        assert!(is_leap(2000));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2025, 2), 28);
        assert_eq!(days_in_month(2100, 2), 28);
    }

    #[test]
    fn the_selected_day_and_event_dots_are_facts_not_decorations() {
        let grid = month_grid(2026, 12, Some((2026, 12, 4)), &[4, 9, 16, 24]);
        let marked: Vec<u32> = grid
            .days
            .iter()
            .filter(|day| day.has_event)
            .filter_map(|day| day.day)
            .collect();
        assert_eq!(marked, [4, 9, 16, 24]);
        let today: Vec<u32> = grid
            .days
            .iter()
            .filter(|day| day.today)
            .filter_map(|day| day.day)
            .collect();
        assert_eq!(today, [4]);
        // A month that is not the current one has no today cell, even when the
        // same day number exists.
        let other = month_grid(2026, 11, Some((2026, 12, 4)), &[]);
        assert!(!other.days.iter().any(|day| day.today));
    }

    #[test]
    fn stepping_a_month_carries_the_year_both_ways() {
        assert_eq!(step(2026, 12, 1), (2027, 1));
        assert_eq!(step(2026, 1, -1), (2025, 12));
        assert_eq!(step(2026, 6, 0), (2026, 6));
        // Twelve steps is exactly a year, which catches a month-13 that only
        // carries when the step is one.
        assert_eq!(step(2026, 3, 12), (2027, 3));
        assert_eq!(step(2026, 3, -12), (2025, 3));
    }

    #[test]
    fn the_panel_hangs_from_the_clock_and_stays_on_the_output() {
        // The design's calendar sits under the clock (`right:190px`), not under
        // the tray at the far right. At 1440 that is x = 926..1250.
        let clock = crate::chrome::ribbon_layout(1440, 4, 0, 32, 156, 10).clock;
        let (x, y) = panel_origin(1440);
        assert_eq!(x, 926);
        assert_eq!(x + WIDTH, 1250);
        // The calendar uses its own CSS right inset, independent of .c-right.
        assert_eq!(clock.x + clock.width, 1227.);
        assert_eq!(y, 38);
        // The clock above it stays readable: the panel starts below it.
        assert!(f64::from(y) > clock.y + clock.height);
        // The tray to the right stays uncovered.
        assert!(x + WIDTH < 1400);
        // On a narrow output the panel is pulled in rather than overhanging.
        let (x, _) = panel_origin(450);
        assert!(x >= 8);
        assert!(x + WIDTH <= 450 - 8);
    }
}
