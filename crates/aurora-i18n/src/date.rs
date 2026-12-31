//! Date and relative-time formatting driven by `i18n/<lang>/common.ftl`.
//!
//! Every template, month table (including Russian nominative vs. genitive),
//! and weekday table matches `aurora-studio/docs/localization.md` §5 verbatim.

use aurora_common::i18n::{Language, language};

use crate::common::{self, Key};

const WEEKDAYS_NARROW_KEYS: [Key; 7] = [
    Key::DateWeekdayNarrowMon,
    Key::DateWeekdayNarrowTue,
    Key::DateWeekdayNarrowWed,
    Key::DateWeekdayNarrowThu,
    Key::DateWeekdayNarrowFri,
    Key::DateWeekdayNarrowSat,
    Key::DateWeekdayNarrowSun,
];

const WEEKDAYS_SHORT_KEYS: [Key; 7] = [
    Key::DateWeekdayShort1,
    Key::DateWeekdayShort2,
    Key::DateWeekdayShort3,
    Key::DateWeekdayShort4,
    Key::DateWeekdayShort5,
    Key::DateWeekdayShort6,
    Key::DateWeekdayShort7,
];

const WEEKDAYS_LONG_KEYS: [Key; 7] = [
    Key::DateWeekdayLong1,
    Key::DateWeekdayLong2,
    Key::DateWeekdayLong3,
    Key::DateWeekdayLong4,
    Key::DateWeekdayLong5,
    Key::DateWeekdayLong6,
    Key::DateWeekdayLong7,
];

const WEEKDAYS_LOCK_KEYS: [Key; 7] = [
    Key::DateWeekdayLock1,
    Key::DateWeekdayLock2,
    Key::DateWeekdayLock3,
    Key::DateWeekdayLock4,
    Key::DateWeekdayLock5,
    Key::DateWeekdayLock6,
    Key::DateWeekdayLock7,
];

const MONTHS_KEYS: [Key; 12] = [
    Key::DateMonth1,
    Key::DateMonth2,
    Key::DateMonth3,
    Key::DateMonth4,
    Key::DateMonth5,
    Key::DateMonth6,
    Key::DateMonth7,
    Key::DateMonth8,
    Key::DateMonth9,
    Key::DateMonth10,
    Key::DateMonth11,
    Key::DateMonth12,
];

const MONTHS_SHORT_KEYS: [Key; 12] = [
    Key::DateMonthShort1,
    Key::DateMonthShort2,
    Key::DateMonthShort3,
    Key::DateMonthShort4,
    Key::DateMonthShort5,
    Key::DateMonthShort6,
    Key::DateMonthShort7,
    Key::DateMonthShort8,
    Key::DateMonthShort9,
    Key::DateMonthShort10,
    Key::DateMonthShort11,
    Key::DateMonthShort12,
];

const MONTHS_GENITIVE_KEYS: [Key; 12] = [
    Key::DateMonthGenitive1,
    Key::DateMonthGenitive2,
    Key::DateMonthGenitive3,
    Key::DateMonthGenitive4,
    Key::DateMonthGenitive5,
    Key::DateMonthGenitive6,
    Key::DateMonthGenitive7,
    Key::DateMonthGenitive8,
    Key::DateMonthGenitive9,
    Key::DateMonthGenitive10,
    Key::DateMonthGenitive11,
    Key::DateMonthGenitive12,
];

const MONTHS_LOCK_KEYS: [Key; 12] = [
    Key::DateMonthLock1,
    Key::DateMonthLock2,
    Key::DateMonthLock3,
    Key::DateMonthLock4,
    Key::DateMonthLock5,
    Key::DateMonthLock6,
    Key::DateMonthLock7,
    Key::DateMonthLock8,
    Key::DateMonthLock9,
    Key::DateMonthLock10,
    Key::DateMonthLock11,
    Key::DateMonthLock12,
];

const SHORT_MONTH_KEYS: [Key; 12] = [
    Key::DateShortMonth1,
    Key::DateShortMonth2,
    Key::DateShortMonth3,
    Key::DateShortMonth4,
    Key::DateShortMonth5,
    Key::DateShortMonth6,
    Key::DateShortMonth7,
    Key::DateShortMonth8,
    Key::DateShortMonth9,
    Key::DateShortMonth10,
    Key::DateShortMonth11,
    Key::DateShortMonth12,
];

fn month_index(month: u32) -> usize {
    (month.clamp(1, 12) - 1) as usize
}

/// Narrow weekday header for the compact calendar popover grid, Monday = 0.
pub fn weekday_narrow(index: usize) -> String {
    common::t(WEEKDAYS_NARROW_KEYS[index % 7])
}

/// The short weekday name, Monday = 0.
pub fn weekday_short(index: usize) -> String {
    common::t(WEEKDAYS_SHORT_KEYS[index % 7])
}

/// The full weekday name, Monday = 0.
pub fn weekday_long(index: usize) -> String {
    common::t(WEEKDAYS_LONG_KEYS[index % 7])
}

/// The ribbon's short date line, shaped per `localization.md` §5:
/// `"12月5日 周六"` / `"Sat, Dec 5"` / `"Sa., 5. Dez."` / `"sáb., 5 de dez."`.
pub fn month_day(month: u32, day: u32, weekday: usize) -> String {
    let month_short = common::t(MONTHS_SHORT_KEYS[month_index(month)]);
    let weekday_short = weekday_short(weekday);
    common::date_ribbon(month_short, day, weekday_short)
}

/// The calendar's heading: `"2026 年 12 月"` / `"December 2026"` / `"Декабрь 2026"`.
pub fn month_year(year: i32, month: u32) -> String {
    let month_name = common::t(MONTHS_KEYS[month_index(month)]);
    common::date_month_year(year, month_name)
}

/// `greeter.html` `.greeter-date`. Only the session owner's lock carries the
/// locked suffix; the public login screen has no session to unlock yet.
pub fn greeter_date(month: u32, day: u32, weekday: usize, locked: bool) -> String {
    let month_lock = common::t(MONTHS_LOCK_KEYS[month_index(month)]);
    let weekday_lock = common::t(WEEKDAYS_LOCK_KEYS[weekday % 7]);
    let date = common::date_greeter(month_lock, day, weekday_lock);
    if locked {
        common::date_greeter_locked(date, common::locked())
    } else {
        date
    }
}

/// The lock screen's date line with the year, shaped per `localization.md` §5:
/// `"2026年12月5日 星期六 · 已锁定"` / `"Saturday, December 5, 2026 · Locked"`.
pub fn lock_date(year: i32, month: u32, day: u32, weekday: usize) -> String {
    let month_lock = common::t(MONTHS_LOCK_KEYS[month_index(month)]);
    let weekday_lock = common::t(WEEKDAYS_LOCK_KEYS[weekday % 7]);
    common::date_lock(year, month_lock, day, weekday_lock, common::locked())
}

/// The calendar footer's date: `"今天：12 月 5 日"` / `"Oggi: 5 dicembre"`.
pub fn today_date(month: u32, day: u32) -> String {
    let month_genitive = common::t(MONTHS_GENITIVE_KEYS[month_index(month)]);
    common::date_today(month_genitive, day)
}

/// A compact relative timestamp: `"刚刚"`, `"12 分钟前"` / `"just now"`, `"12 min ago"`.
pub fn relative_time(seconds: u64) -> String {
    match seconds {
        0..=59 => common::date_relative_just_now(),
        60..=3599 => common::date_relative_minutes((seconds / 60) as i64),
        3600..=86399 => common::date_relative_hours((seconds / 3600) as i64),
        _ => common::date_relative_days((seconds / 86400) as i64),
    }
}

/// A short numeric/abbreviated date for older rows in Files (`Jan 2, 2026` / `2026/01/02` / `02.01.2026`).
pub fn short_date(year: i32, month: u32, day: u32) -> String {
    let lang = language();
    let padded = common::date_short_pad_for(lang) == "yes";
    let year_str = format!("{year:04}");
    let month_str = common::t(SHORT_MONTH_KEYS[month_index(month)]);
    let day_str = if padded {
        format!("{day:02}")
    } else {
        day.to_string()
    };
    common::date_short(year_str, month_str, day_str)
}

/// Explicit-language variant of [`short_date`] (without global `en-XA`).
pub fn short_date_for(lang: Language, year: i32, month: u32, day: u32) -> String {
    let padded = common::date_short_pad_for(lang) == "yes";
    let year_str = format!("{year:04}");
    let month_str = common::text(lang, SHORT_MONTH_KEYS[month_index(month)]);
    let day_str = if padded {
        format!("{day:02}")
    } else {
        day.to_string()
    };
    common::date_short_for(lang, year_str, month_str, day_str)
}

#[cfg(test)]
mod tests;
