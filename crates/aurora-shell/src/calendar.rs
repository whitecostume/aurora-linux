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

use crate::chrome::Region;

/// The panel, from `.cal { width:324px; padding:14px }`.
pub const WIDTH: i32 = 324;
pub const PAD: i32 = 14;
pub const RADIUS: f32 = 16.0;

/// The design's `.cal-day { height:28px }` and its 1 px grid gap.
pub const DAY_H: i32 = 28;
pub const DAY_GAP: i32 = 1;
/// `.cal-week` is one 8 px line plus a 4 px margin.
pub const WEEK_H: i32 = 15;
/// `.cal-head` is a 22 px arrow row with a 9 px bottom margin.
pub const HEAD_H: i32 = 31;
/// `.cal-events` is 10 px above the first event, then 36 px rows 6 px apart.
pub const EVENTS_TOP: i32 = 10;
pub const EVENT_H: i32 = 36;
pub const EVENT_GAP: i32 = 6;
/// `.cal-foot` is 8 px below the last event.
pub const FOOT_TOP: i32 = 8;
pub const FOOT_H: i32 = 12;

/// How the panel is positioned under the ribbon.
///
/// The design pins it to `top:38px; right:190px`: the panel sits under the
/// clock, not under the tray. `anchor` is the clock's right edge at 1440, which
/// is what makes the design's fixed right offset mean the same thing at any
/// output width.
pub fn panel_origin(anchor: Region, output_width: i32) -> (i32, i32) {
    // The design's `.cal { right:190px }` at 1440 puts the panel's right edge
    // 2 px inside the clock's. The anchor is the clock's right edge.
    let x = (anchor.x + anchor.width - 2.0 - WIDTH as f64).round() as i32;
    // Clamp to the output: a 324 px panel on a narrow output must not run off
    // the left edge, and the design's right offset assumes a wide one.
    let x = x.clamp(8, (output_width - WIDTH - 8).max(8));
    (x, 38)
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

/// The panel's height for `rows` grid rows and `events` event rows.
///
/// The events section is part of the panel's height, so a day with four events
/// gets a taller panel instead of clipping the last one. The design's own
/// screenshot has two.
pub fn panel_height(rows: i32, events: i32) -> i32 {
    let grid = rows * DAY_H + (rows - 1).max(0) * DAY_GAP;
    let events = if events > 0 {
        EVENTS_TOP + events * EVENT_H + (events - 1).max(0) * EVENT_GAP
    } else {
        0
    };
    2 * PAD + HEAD_H + WEEK_H + grid + events + FOOT_TOP + FOOT_H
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
        let height = panel_height(rows, 2);
        // 2×14 + 31 + 15 + (5×28 + 4×1) + (10 + 2×36 + 6) + 8 + 12 = 326.
        // The design's own capture measures ~322 at this content, which is the
        // same sum with a 4 px footer line instead of a 12 px one.
        assert_eq!(height, 326);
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
        let clock = Region::new(1128, 5, 124, 22);
        let (x, y) = panel_origin(clock, 1440);
        assert_eq!(x, 926);
        assert_eq!(x + WIDTH, 1250);
        assert_eq!(y, 38);
        // The clock above it stays readable: the panel starts below it.
        assert!(f64::from(y) > clock.y + clock.height);
        // The tray to the right stays uncovered.
        assert!(x + WIDTH < 1400);
        // On a narrow output the panel is pulled in rather than overhanging.
        let (x, _) = panel_origin(clock, 900);
        assert!(x >= 8);
        assert!(x + WIDTH <= 900 - 8 + 1);
    }
}
