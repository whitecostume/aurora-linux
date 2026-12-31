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
