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
    pub week_y: i32,
    pub grid_y: i32,
    pub day: i32,
    pub event_y: i32,
    pub event_row: i32,
    pub event_gap: i32,
    pub event_height: i32,
    pub event_scroll_max: i32,
    pub footer_y: i32,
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
            week_y,
            grid_y,
            day,
            event_y,
            event_row,
            event_gap,
            event_height,
            event_scroll_max: event_content - event_height,
            footer_y,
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
        use crate::dock::{
            IdGen, push_control_highlight, region_rect, scale_alpha, submit_with_effects,
        };
        use crate::{
            CALENDAR_SHADOW, CalendarControl, Region, calendar_month_grid, l10n, week_starts_sunday,
        };
        use aurora_common::i18n;
        use aurora_scene::{
            Fill, Label as SceneLabel, Node as SceneNode, Rect as SceneRect, Semantics, Stroke,
            TextAlign,
        };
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

        let mut ids = IdGen(2);
        let mut root = SceneNode::new(1, SceneRect::xywh(0, 0, width, height));
        root.semantics = Some(Semantics {
            role: "dialog".into(),
            label: "calendar".into(),
            disabled: false,
        });

        // Soft shadow ring under the `.cal` card.
        for (index, alpha) in [(3_i32, 18u8), (2, 30), (1, 46)] {
            let mut sh = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    panel_reg.x as i32 - index,
                    panel_reg.y as i32 + index * 2,
                    WIDTH + index * 2,
                    layout.height + index,
                ),
            );
            sh.radius = RADIUS + index as f32;
            sh.fill = Some(Fill::Solid([0x02, 0x05, 0x06, alpha]));
            root.children.push(sh);
        }

        // Glass card.
        let mut card = SceneNode::new(ids.next(), region_rect(panel_reg));
        card.radius = RADIUS;
        card.fill = Some(Fill::Solid(palette.launcher_bg.as_rgba()));
        card.stroke = Some(Stroke::new(palette.glass_border.as_rgba(), 1.0));
        root.children.push(card);

        let content_x = panel_reg.x as i32 + layout.pad;
        let top = panel_reg.y as i32;
        let nav_y = top + layout.pad + i32::from(scale == 1.0);
        let next = Region::new(
            content_x + content_w - layout.nav,
            nav_y,
            layout.nav,
            layout.nav,
        );
        let previous = Region::new(
            next.x as i32 - layout.nav - NAV_GAP,
            nav_y,
            layout.nav,
            layout.nav,
        );

        let mut heading = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                content_x,
                nav_y + (layout.nav - px(16)) / 2,
                (previous.x as i32 - content_x - 8).max(1),
                px(16).max(1),
            ),
        );
        heading.label = Some(
            SceneLabel::new(
                aurora_i18n::month_year(year, month),
                style(11.5, 16.0).weight(WEIGHT_TITLE),
            )
            .color(palette.text.as_rgba())
            .single_line()
            .vertical_center(),
        );
        root.children.push(heading);

        for (control, region, glyph) in [
            (CalendarControl::Previous, previous, "‹"),
            (CalendarControl::Next, next, "›"),
        ] {
            let mut btn = SceneNode::new(ids.next(), region_rect(region));
            btn.radius = 5.0;
            btn.interactive = true;
            // prototype.html .cal-head button has a transparent resting state.
            let hover = panel.feedback.opacity(region);
            if hover > 0. {
                btn.fill = Some(Fill::Solid(scale_alpha(theme.card_overlay(), hover)));
            }
            if focus == Some(control) {
                btn.stroke = Some(Stroke::new(focus_ink, 2.0));
            }
            btn.label = Some(
                SceneLabel::new(glyph, style(13.0, 16.0))
                    .color(
                        if hover > 0. {
                            palette.text
                        } else {
                            palette.tertiary
                        }
                        .as_rgba(),
                    )
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            );
            root.children.push(btn);
        }

        let week_start = usize::from(week_starts_sunday(i18n::language())) * 6;
        let usable = content_w - 6 * DAY_GAP;
        let column = |index| {
            let left = index * usable / 7;
            (
                content_x + left + index * DAY_GAP,
                (index + 1) * usable / 7 - left,
            )
        };
        let week_style = style(8.0, 11.0);
        for index in 0..7 {
            let label = aurora_i18n::weekday_narrow((week_start + index) % 7);
            let (x, col_w) = column(index as i32);
            let mut wd = SceneNode::new(
                ids.next(),
                SceneRect::xywh(x, top + layout.week_y, col_w, px(11).max(1)),
            );
            wd.label = Some(
                SceneLabel::new(label, week_style)
                    .color(palette.tertiary.as_rgba())
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            );
            root.children.push(wd);
        }

        let mut day_hits = Vec::with_capacity(grid.days.len());
        for (index, day) in grid.days.iter().enumerate() {
            let (x, col_w) = column((index % 7) as i32);
            let y = top + layout.grid_y + (index / 7) as i32 * (layout.day + DAY_GAP);
            let cell = Region::new(x, y, col_w, layout.day);
            day_hits.push((cell, day.day));
            let Some(number) = day.day else {
                continue;
            };
            let mut day_node = SceneNode::new(ids.next(), region_rect(cell));
            day_node.radius = 5.0;
            day_node.interactive = true;
            // prototype.html .cal-day:hover keeps today's accent unchanged.
            let hover = panel.feedback.opacity(cell);
            if !day.today && hover > 0. {
                day_node.fill = Some(Fill::Solid(scale_alpha(theme.card_overlay(), hover)));
            }
            let ink = if day.today {
                day_node.fill = Some(Fill::Solid(palette.accent.as_rgba()));
                palette.on_accent.as_rgba()
            } else if selected == number {
                day_node.stroke = Some(Stroke::new(focus_ink, 1.0));
                focus_ink
            } else {
                palette.secondary.as_rgba()
            };
            if focus == Some(CalendarControl::Day(number)) {
                let ring = if day.today {
                    palette.on_accent.as_rgba()
                } else {
                    focus_ink
                };
                day_node.stroke = Some(Stroke::new(ring, 2.0));
            }
            let mut day_style = style(9.5, 13.0);
            if day.today {
                day_style = day_style.weight(WEIGHT_STRONG);
            } else if selected == number {
                day_style = day_style.weight(WEIGHT_LABEL);
            }
            day_node.label = Some(
                SceneLabel::new(number.to_string(), day_style)
                    .color(ink)
                    .align(TextAlign::Center)
                    .single_line()
                    .vertical_center(),
            );
            if day.has_event {
                let dot_x = (col_w as f32 * 0.5 - 1.5).round() as i32;
                let mut dot =
                    SceneNode::new(ids.next(), SceneRect::xywh(dot_x, layout.day - 7, 3, 3));
                dot.radius = 1.5;
                dot.fill = Some(Fill::Solid(if day.today {
                    palette.on_accent.as_rgba()
                } else {
                    palette.accent.as_rgba()
                }));
                day_node.children.push(dot);
            }
            root.children.push(day_node);
        }

        // Scrollable, clipped event list (`.cal-events`).
        let events = Region::new(
            content_x,
            top + layout.event_y,
            content_w,
            layout.event_height,
        );
        let mut list_node = SceneNode::new(ids.next(), region_rect(events));
        list_node.clip_children = true;
        let mut sep = SceneNode::new(ids.next(), SceneRect::xywh(0, -event_scroll, content_w, 1));
        sep.fill = Some(Fill::Solid(palette.hairline.as_rgba()));
        list_node.children.push(sep);

        if entries.is_empty() {
            let mut empty_node = SceneNode::new(
                ids.next(),
                SceneRect::xywh(
                    6,
                    9 - event_scroll,
                    (content_w - 12).max(1),
                    empty_height.max(1),
                ),
            );
            empty_node.label =
                Some(SceneLabel::new(&empty, style(9.5, 13.0)).color(palette.tertiary.as_rgba()));
            list_node.children.push(empty_node);
        }
        let title_style = style(9.5, 13.0).weight(WEIGHT_LABEL);
        let time_style = style(8.0, 11.0);
        let text_x = px(6) + 3 + px(8);
        let right_pad = px(6) + i32::from(layout.event_scroll_max > 0) * 6;
        let text_w = (content_w - text_x - right_pad).max(1);
        for (index, entry) in entries.iter().enumerate() {
            let y = 1 + layout.event_gap + index as i32 * (layout.event_row + layout.event_gap)
                - event_scroll;
            if y + layout.event_row <= 0 {
                continue;
            }
            if y >= layout.event_height {
                break;
            }
            let bar_color = if index == 1 {
                [0x6F, 0xA8, 0xFF, 255]
            } else {
                palette.accent.as_rgba()
            };
            let mut bar = SceneNode::new(
                ids.next(),
                SceneRect::xywh(px(6), y + (layout.event_row - 22) / 2, 3, 22),
            );
            bar.radius = 2.0;
            bar.fill = Some(Fill::Solid(bar_color));
            list_node.children.push(bar);

            let text_y = y + (layout.event_row - px(13) - px(11) - 1) / 2;
            let mut title_n = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y, text_w, px(13).max(1)),
            );
            title_n.label = Some(
                SceneLabel::new(&entry.event.title, title_style)
                    .color(palette.text.as_rgba())
                    .single_line(),
            );
            list_node.children.push(title_n);

            let mut time_n = SceneNode::new(
                ids.next(),
                SceneRect::xywh(text_x, text_y + px(13) + 1, text_w, px(11).max(1)),
            );
            time_n.label = Some(
                SceneLabel::new(entry.event.time_label(), time_style)
                    .color(palette.tertiary.as_rgba())
                    .single_line(),
            );
            list_node.children.push(time_n);
        }
        if layout.event_scroll_max > 0 {
            let h = layout.event_height;
            let thumb = (h * h / (h + layout.event_scroll_max)).clamp(h.min(8), h);
            let sy = (h - thumb) * event_scroll / layout.event_scroll_max;
            let mut bar = SceneNode::new(ids.next(), SceneRect::xywh(content_w - 3, sy, 3, thumb));
            bar.fill = Some(Fill::Solid(palette.hairline.as_rgba()));
            list_node.children.push(bar);
        }
        root.children.push(list_node);
        if focus == Some(CalendarControl::Events) {
            push_control_highlight(
                &mut root,
                &mut ids,
                region_rect(events),
                2.0,
                false,
                true,
                focus_ink,
                palette.card.as_rgba(),
            );
        }

        // Footer (`.cal-foot`).
        let foot_style = style(8.5, 12.0);
        let foot_y = top + layout.footer_y;
        let open_label = l10n::t(l10n::Key::CalendarOpen);
        let open_w = fonts.measure_styled(&open_label, foot_style).ceil() as i32;
        let open = Region::new(
            content_x + content_w - open_w - 16,
            foot_y - (20 - layout.footer_height).max(0) / 2,
            open_w + 16,
            layout.footer_height.max(20),
        );
        let label_y = foot_y + (layout.footer_height - px(12)) / 2;
        let mut today_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                content_x,
                label_y,
                (open.x as i32 - content_x - 8).max(1),
                px(12).max(1),
            ),
        );
        today_n.label = Some(
            SceneLabel::new(
                aurora_i18n::today_date(today.month(), today.day()),
                foot_style,
            )
            .color(palette.tertiary.as_rgba())
            .single_line(),
        );
        root.children.push(today_n);

        let mut open_n = SceneNode::new(
            ids.next(),
            SceneRect::xywh(
                open.x as i32 + 8,
                label_y,
                (open_w + 1).max(1),
                px(12).max(1),
            ),
        );
        open_n.label = Some(
            SceneLabel::new(&open_label, foot_style)
                .color(palette.secondary.as_rgba())
                .single_line(),
        );
        root.children.push(open_n);
        if focus == Some(CalendarControl::Open) {
            push_control_highlight(
                &mut root,
                &mut ids,
                region_rect(open),
                5.0,
                false,
                true,
                focus_ink,
                palette.card.as_rgba(),
            );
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
            place(
                "calendar.flyout.grid",
                Region::new(
                    content_x,
                    panel_reg.y as i32 + layout.grid_y,
                    content_w,
                    rows * (layout.day + DAY_GAP) - DAY_GAP,
                ),
            );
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
