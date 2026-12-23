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
mod tests {
    use super::*;
    use crate::tests::GLOBAL_LOCK;
    use aurora_common::i18n::{pseudo_locale, set_language, set_pseudo_locale};

    /// Every cell of `aurora-studio/docs/localization.md` §5 across all nine 1.0 languages.
    ///
    /// Year 2026, month 12, day 5 is a Saturday (`weekday = 5`, Monday = 0).
    #[test]
    fn date_formats_match_localization_spec_across_all_nine_languages() {
        let _guard = GLOBAL_LOCK.lock().unwrap();
        let prev_lang = language();
        let prev_pseudo = pseudo_locale();
        set_pseudo_locale(false);

        let rows = [
            (
                Language::ZhCn,
                "12月5日 周六",
                "2026 年 12 月",
                "2026年12月5日 星期六 · 已锁定",
            ),
            (
                Language::En,
                "Sat, Dec 5",
                "December 2026",
                "Saturday, December 5, 2026 · Locked",
            ),
            (
                Language::Ja,
                "12月5日(土)",
                "2026年12月",
                "2026年12月5日（土） · ロック中",
            ),
            (
                Language::It,
                "sab 5 dic",
                "dicembre 2026",
                "sabato 5 dicembre 2026 · Bloccato",
            ),
            (
                Language::De,
                "Sa., 5. Dez.",
                "Dezember 2026",
                "Samstag, 5. Dezember 2026 · Gesperrt",
            ),
            (
                Language::Fr,
                "sam. 5 déc.",
                "décembre 2026",
                "samedi 5 décembre 2026 · Verrouillé",
            ),
            (
                Language::Es,
                "sáb, 5 dic",
                "diciembre de 2026",
                "sábado, 5 de diciembre de 2026 · Bloqueado",
            ),
            (
                Language::Ru,
                "сб, 5 дек.",
                "Декабрь 2026",
                "суббота, 5 декабря 2026 · Заблокировано",
            ),
            (
                Language::PtBr,
                "sáb., 5 de dez.",
                "dezembro de 2026",
                "sábado, 5 de dezembro de 2026 · Bloqueado",
            ),
        ];

        for (lang, ribbon, calendar, lock) in rows {
            set_language(lang);
            assert_eq!(month_day(12, 5, 5), ribbon, "{lang:?} ribbon");
            assert_eq!(month_year(2026, 12), calendar, "{lang:?} calendar");
            assert_eq!(lock_date(2026, 12, 5, 5), lock, "{lang:?} lock");
        }

        // Russian keeps nominative in calendar heading and genitive with a day.
        set_language(Language::Ru);
        assert_eq!(month_year(2026, 12), "Декабрь 2026");
        assert_eq!(
            lock_date(2026, 12, 5, 5),
            "суббота, 5 декабря 2026 · Заблокировано"
        );
        assert_eq!(greeter_date(12, 5, 5, false), "суббота, 5 декабря");
        assert_eq!(today_date(12, 5), "Сегодня: 5 декабря");

        // Delivered Italian "today" row and Chinese/English/Japanese rows.
        set_language(Language::It);
        assert_eq!(today_date(12, 5), "Oggi: 5 dicembre");
        set_language(Language::ZhCn);
        assert_eq!(today_date(12, 5), "今天：12 月 5 日");
        set_language(Language::En);
        assert_eq!(today_date(12, 5), "Today: December 5");
        set_language(Language::Ja);
        assert_eq!(today_date(12, 5), "今日：12月5日");

        // Relative times.
        set_language(Language::ZhCn);
        assert_eq!(relative_time(10), "刚刚");
        assert_eq!(relative_time(90), "1 分钟前");
        assert_eq!(relative_time(7200), "2 小时前");
        set_language(Language::En);
        assert_eq!(relative_time(10), "just now");
        assert_eq!(relative_time(90), "1 min ago");
        assert_eq!(relative_time(7200), "2 hr ago");
        assert_eq!(relative_time(86400), "1 day ago");
        assert_eq!(relative_time(172800), "2 days ago");

        // Short dates for Files rows (B41: fr/es/it/pt-BR use DD/MM/YYYY).
        assert_eq!(short_date_for(Language::En, 2026, 1, 2), "Jan 2, 2026");
        assert_eq!(short_date_for(Language::ZhCn, 2026, 1, 2), "2026/01/02");
        assert_eq!(short_date_for(Language::Ja, 2026, 1, 2), "2026/01/02");
        assert_eq!(short_date_for(Language::De, 2026, 1, 2), "02.01.2026");
        assert_eq!(short_date_for(Language::Ru, 2026, 1, 2), "02.01.2026");
        assert_eq!(short_date_for(Language::Fr, 2026, 1, 2), "02/01/2026");
        assert_eq!(short_date_for(Language::Es, 2026, 1, 2), "02/01/2026");
        assert_eq!(short_date_for(Language::It, 2026, 1, 2), "02/01/2026");
        assert_eq!(short_date_for(Language::PtBr, 2026, 1, 2), "02/01/2026");

        // en-XA accents words while keeping numeric tokens intact.
        set_language(Language::En);
        set_pseudo_locale(true);
        let xa_ribbon = month_day(12, 5, 5);
        assert!(xa_ribbon.contains('Ð'), "{xa_ribbon}");
        assert!(xa_ribbon.contains('5'), "{xa_ribbon}");

        set_pseudo_locale(prev_pseudo);
        set_language(prev_lang);
    }
}
