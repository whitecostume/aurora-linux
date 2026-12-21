//! Interface languages and process-wide locale state.
//!
//! User-facing string catalogues live in `i18n/<lang>/<component>.ftl` and are
//! served through `aurora-i18n` (ADR-0005). This module holds the core
//! [`Language`] enum and the process-wide atomics shared across crates, plus
//! the date helpers (moved to `aurora-i18n` / `common.ftl` in L4).

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// The interface language. The wire/file spelling is the BCP-47 tag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en")]
    En,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "it")]
    It,
    #[serde(rename = "de")]
    De,
    #[serde(rename = "fr")]
    Fr,
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "ru")]
    Ru,
    #[serde(rename = "pt-BR")]
    PtBr,
}

impl Language {
    /// Every language the picker offers, in its display order.
    pub const ALL: [Language; 9] = [
        Self::ZhCn,
        Self::En,
        Self::Ja,
        Self::It,
        Self::De,
        Self::Fr,
        Self::Es,
        Self::Ru,
        Self::PtBr,
    ];

    /// The language's own name, as a language picker shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::En => "English",
            Self::Ja => "日本語",
            Self::It => "Italiano",
            Self::De => "Deutsch",
            Self::Fr => "Français",
            Self::Es => "Español",
            Self::Ru => "Русский",
            Self::PtBr => "Português (Brasil)",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::En => "en",
            Self::Ja => "ja",
            Self::It => "it",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Es => "es",
            Self::Ru => "ru",
            Self::PtBr => "pt-BR",
        }
    }

    /// The index in [`Self::ALL`], used by the settings picker and the atomic.
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0)
    }

    /// The language for a BCP-47 tag or a locale (`zh_CN.UTF-8`).
    ///
    /// Regional variants share the interface language; an unknown locale
    /// falls back to English so a non-Chinese user is not dropped into a
    /// language they may not read.
    pub fn from_locale(locale: &str) -> Self {
        let locale = locale.to_lowercase();
        if locale.starts_with("zh") {
            Self::ZhCn
        } else if locale.starts_with("ja") {
            Self::Ja
        } else if locale.starts_with("it") {
            Self::It
        } else if locale.starts_with("de") {
            Self::De
        } else if locale.starts_with("fr") {
            Self::Fr
        } else if locale.starts_with("es") {
            Self::Es
        } else if locale.starts_with("ru") {
            Self::Ru
        } else if locale.starts_with("pt") {
            Self::PtBr
        } else {
            Self::En
        }
    }
}

/// The language the current process renders. Set once at startup and again
/// when the settings file changes.
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_language(language: Language) {
    CURRENT.store(language.index() as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    Language::ALL
        .get(CURRENT.load(Ordering::Relaxed) as usize)
        .copied()
        .unwrap_or(Language::ZhCn)
}

/// Environment variable that turns on pseudo-localization: `en-XA`.
pub const PSEUDO_LOCALE_ENV: &str = "AURORA_PSEUDO_LOCALE";

const PSEUDO_UNKNOWN: u8 = 0;
const PSEUDO_OFF: u8 = 1;
const PSEUDO_ON: u8 = 2;
static PSEUDO_LOCALE: AtomicU8 = AtomicU8::new(PSEUDO_UNKNOWN);

/// Whether this process renders pseudo-localized `en-XA` text.
pub fn pseudo_locale() -> bool {
    match PSEUDO_LOCALE.load(Ordering::Relaxed) {
        PSEUDO_ON => true,
        PSEUDO_OFF => false,
        _ => {
            let enabled = std::env::var(PSEUDO_LOCALE_ENV)
                .map(|value| value.eq_ignore_ascii_case("en-XA"))
                .unwrap_or(false);
            PSEUDO_LOCALE.store(
                if enabled { PSEUDO_ON } else { PSEUDO_OFF },
                Ordering::Relaxed,
            );
            enabled
        }
    }
}

/// Force the pseudo-localization mode, ignoring the environment.
pub fn set_pseudo_locale(enabled: bool) {
    PSEUDO_LOCALE.store(
        if enabled { PSEUDO_ON } else { PSEUDO_OFF },
        Ordering::Relaxed,
    );
}

/// Pseudo-localize a string built at runtime (dates, formatted status lines).
pub fn pseudo_string(text: &str) -> String {
    if pseudo_locale() {
        pseudo_expand(text)
    } else {
        text.to_string()
    }
}

fn pseudo_expand(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() * 2);
    let mut plain_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'{'
            && let Some(offset) = text[index..].find('}')
        {
            let end = index + offset + 1;
            out.push_str(&pseudo_plain(&text[plain_start..index]));
            out.push_str(&text[index..end]);
            index = end;
            plain_start = end;
            continue;
        }
        index += 1;
    }
    out.push_str(&pseudo_plain(&text[plain_start..]));
    out
}

fn pseudo_plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut word = String::new();
    for character in text.chars() {
        if character.is_whitespace() {
            push_pseudo_word(&mut out, &word);
            word.clear();
            out.push(character);
        } else {
            word.push(character);
        }
    }
    push_pseudo_word(&mut out, &word);
    out
}

fn push_pseudo_word(out: &mut String, word: &str) {
    if !word.is_empty() && word.chars().any(|c| c.is_ascii_alphabetic()) {
        let mut accented = String::with_capacity(word.len() * 2);
        for character in word.chars() {
            accented.push(xa_char(character));
        }
        let dots = ((accented.chars().count() as f32) * 0.4).round().max(1.0) as usize;
        out.push_str(&accented);
        for _ in 0..dots {
            out.push('·');
        }
    } else {
        out.push_str(word);
    }
}

fn xa_char(character: char) -> char {
    match character {
        'a' => 'á',
        'b' => 'ƀ',
        'c' => 'ç',
        'd' => 'ð',
        'e' => 'é',
        'f' => 'ƒ',
        'g' => 'ĝ',
        'h' => 'ĥ',
        'i' => 'í',
        'j' => 'ĵ',
        'k' => 'ķ',
        'l' => 'ļ',
        'm' => 'ɱ',
        'n' => 'ñ',
        'o' => 'ó',
        'p' => 'þ',
        'q' => 'œ',
        'r' => 'ŕ',
        's' => 'š',
        't' => 'ţ',
        'u' => 'ú',
        'v' => 'ṽ',
        'w' => 'ŵ',
        'x' => 'ẋ',
        'y' => 'ý',
        'z' => 'ž',
        'A' => 'Á',
        'B' => 'Ɓ',
        'C' => 'Ç',
        'D' => 'Ð',
        'E' => 'É',
        'F' => 'Ƒ',
        'G' => 'Ĝ',
        'H' => 'Ĥ',
        'I' => 'Í',
        'J' => 'Ĵ',
        'K' => 'Ķ',
        'L' => 'Ļ',
        'M' => 'Ṁ',
        'N' => 'Ñ',
        'O' => 'Ó',
        'P' => 'Þ',
        'Q' => 'Œ',
        'R' => 'Ŕ',
        'S' => 'Š',
        'T' => 'Ţ',
        'U' => 'Ú',
        'V' => 'Ṽ',
        'W' => 'Ŵ',
        'X' => 'Ẋ',
        'Y' => 'Ý',
        'Z' => 'Ž',
        other => other,
    }
}

/// Legacy two-language helper for hardware settings pages (retired in L3).
pub fn hardware_copy(chinese: &'static str, english: &'static str) -> &'static str {
    if language() == Language::ZhCn {
        chinese
    } else {
        english
    }
}

const LOCKED: [&str; 9] = [
    "已锁定",
    "Locked",
    "ロック中",
    "Bloccato",
    "Gesperrt",
    "Verrouillé",
    "Bloqueado",
    "Заблокировано",
    "Bloqueado",
];

/// A compact relative timestamp: "刚刚", "12 分钟前" / "just now", "12 min ago".
pub fn relative_time(seconds: u64) -> String {
    let line = match language() {
        Language::ZhCn => match seconds {
            0..=59 => "刚刚".to_string(),
            60..=3599 => format!("{} 分钟前", seconds / 60),
            3600..=86399 => format!("{} 小时前", seconds / 3600),
            _ => format!("{} 天前", seconds / 86400),
        },
        Language::En => match seconds {
            0..=59 => "just now".to_string(),
            60..=3599 => {
                let minutes = seconds / 60;
                if minutes == 1 {
                    "1 min ago".to_string()
                } else {
                    format!("{minutes} min ago")
                }
            }
            3600..=86399 => {
                let hours = seconds / 3600;
                if hours == 1 {
                    "1 hr ago".to_string()
                } else {
                    format!("{hours} hr ago")
                }
            }
            _ => {
                let days = seconds / 86400;
                if days == 1 {
                    "1 day ago".to_string()
                } else {
                    format!("{days} days ago")
                }
            }
        },
        Language::Ja => match seconds {
            0..=59 => "たった今".to_string(),
            60..=3599 => format!("{} 分前", seconds / 60),
            3600..=86399 => format!("{} 時間前", seconds / 3600),
            _ => format!("{} 日前", seconds / 86400),
        },
        Language::It => match seconds {
            0..=59 => "proprio ora".to_string(),
            60..=3599 => format!("{} min fa", seconds / 60),
            3600..=86399 => format!("{} h fa", seconds / 3600),
            _ => format!("{} giorni fa", seconds / 86400),
        },
        Language::De => match seconds {
            0..=59 => "gerade eben".to_string(),
            60..=3599 => format!("vor {} Min.", seconds / 60),
            3600..=86399 => format!("vor {} Std.", seconds / 3600),
            _ => format!("vor {} Tagen", seconds / 86400),
        },
        Language::Fr => match seconds {
            0..=59 => "à l’instant".to_string(),
            60..=3599 => format!("il y a {} min", seconds / 60),
            3600..=86399 => format!("il y a {} h", seconds / 3600),
            _ => format!("il y a {} j", seconds / 86400),
        },
        Language::Es => match seconds {
            0..=59 => "ahora mismo".to_string(),
            60..=3599 => format!("hace {} min", seconds / 60),
            3600..=86399 => format!("hace {} h", seconds / 3600),
            _ => format!("hace {} d", seconds / 86400),
        },
        Language::Ru => match seconds {
            0..=59 => "только что".to_string(),
            60..=3599 => format!("{} мин назад", seconds / 60),
            3600..=86399 => format!("{} ч назад", seconds / 3600),
            _ => format!("{} дн. назад", seconds / 86400),
        },
        Language::PtBr => match seconds {
            0..=59 => "agora mesmo".to_string(),
            60..=3599 => format!("há {} min", seconds / 60),
            3600..=86399 => format!("há {} h", seconds / 3600),
            _ => format!("há {} dias", seconds / 86400),
        },
    };
    pseudo_string(&line)
}

const WEEKDAYS_SHORT: [[&str; 7]; 9] = [
    ["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    ["月", "火", "水", "木", "金", "土", "日"],
    ["lun", "mar", "mer", "gio", "ven", "sab", "dom"],
    ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."],
    ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."],
    ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"],
    ["пн", "вт", "ср", "чт", "пт", "сб", "вс"],
    ["seg", "ter", "qua", "qui", "sex", "sáb.", "dom"],
];

const WEEKDAYS_LONG: [[&str; 7]; 9] = [
    [
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
        "星期日",
    ],
    [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ],
    [
        "月曜日",
        "火曜日",
        "水曜日",
        "木曜日",
        "金曜日",
        "土曜日",
        "日曜日",
    ],
    [
        "lunedì",
        "martedì",
        "mercoledì",
        "giovedì",
        "venerdì",
        "sabato",
        "domenica",
    ],
    [
        "Montag",
        "Dienstag",
        "Mittwoch",
        "Donnerstag",
        "Freitag",
        "Samstag",
        "Sonntag",
    ],
    [
        "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
    ],
    [
        "lunes",
        "martes",
        "miércoles",
        "jueves",
        "viernes",
        "sábado",
        "domingo",
    ],
    [
        "понедельник",
        "вторник",
        "среда",
        "четверг",
        "пятница",
        "суббота",
        "воскресенье",
    ],
    [
        "segunda-feira",
        "terça-feira",
        "quarta-feira",
        "quinta-feira",
        "sexta-feira",
        "sábado",
        "domingo",
    ],
];

const MONTHS: [[&str; 12]; 9] = [
    [
        "1 月", "2 月", "3 月", "4 月", "5 月", "6 月", "7 月", "8 月", "9 月", "10 月", "11 月",
        "12 月",
    ],
    [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ],
    [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
    [
        "gennaio",
        "febbraio",
        "marzo",
        "aprile",
        "maggio",
        "giugno",
        "luglio",
        "agosto",
        "settembre",
        "ottobre",
        "novembre",
        "dicembre",
    ],
    [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ],
    [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ],
    [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ],
    [
        "Январь",
        "Февраль",
        "Март",
        "Апрель",
        "Май",
        "Июнь",
        "Июль",
        "Август",
        "Сентябрь",
        "Октябрь",
        "Ноябрь",
        "Декабрь",
    ],
    [
        "janeiro",
        "fevereiro",
        "março",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ],
];

const MONTHS_GENITIVE_RU: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

const MONTHS_SHORT: [[&str; 12]; 9] = [
    [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
    [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ],
    [
        "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
    ],
    [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ],
    [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ],
    [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
    ],
    [
        "янв.",
        "февр.",
        "мар.",
        "апр.",
        "мая",
        "июня",
        "июля",
        "авг.",
        "сент.",
        "окт.",
        "нояб.",
        "дек.",
    ],
    [
        "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.",
        "dez.",
    ],
];

fn month_name(language: Language, month: u32) -> &'static str {
    MONTHS[language.index()][(month.clamp(1, 12) - 1) as usize]
}

fn month_short(language: Language, month: u32) -> &'static str {
    MONTHS_SHORT[language.index()][(month.clamp(1, 12) - 1) as usize]
}

fn month_genitive(language: Language, month: u32) -> &'static str {
    if language == Language::Ru {
        MONTHS_GENITIVE_RU[(month.clamp(1, 12) - 1) as usize]
    } else {
        month_name(language, month)
    }
}

/// The short weekday name, Monday = 0.
pub fn weekday_short(index: usize) -> &'static str {
    WEEKDAYS_SHORT[language().index()][index % 7]
}

/// The full weekday name, Monday = 0.
pub fn weekday_long(index: usize) -> &'static str {
    WEEKDAYS_LONG[language().index()][index % 7]
}

/// The ribbon's short date line, shaped per `localization.md` §5.
pub fn month_day(month: u32, day: u32, weekday: usize) -> String {
    let language = language();
    let month_text = month_short(language, month);
    let week = weekday_short(weekday);
    let line = match language {
        Language::ZhCn => format!("{month}月{day}日 {week}"),
        Language::En => format!("{week}, {month_text} {day}"),
        Language::Ja => format!("{month}月{day}日({week})"),
        Language::It => format!("{week} {day} {month_text}"),
        Language::De => format!("{week}, {day}. {month_text}"),
        Language::Fr => format!("{week} {day} {month_text}"),
        Language::Es => format!("{week}, {day} {month_text}"),
        Language::Ru => format!("{week}, {day} {month_text}"),
        Language::PtBr => format!("{week}, {day} de {month_text}"),
    };
    pseudo_string(&line)
}

/// The calendar's heading: "2026 年 12 月" / "December 2026".
pub fn month_year(year: i32, month: u32) -> String {
    let language = language();
    let line = match language {
        Language::ZhCn => format!("{year} 年 {month} 月"),
        Language::Ja => format!("{year}年{month}月"),
        Language::It => format!("{} {year}", month_name(language, month)),
        Language::Es | Language::PtBr => {
            format!("{} de {year}", month_name(language, month))
        }
        _ => format!("{} {year}", month_name(language, month)),
    };
    pseudo_string(&line)
}

/// `greeter.html` `.greeter-date`.
pub fn greeter_date(month: u32, day: u32, weekday: usize, locked: bool) -> String {
    let locale = language();
    let name = month_name(locale, month);
    let week = weekday_long(weekday);
    let mut date = match locale {
        Language::ZhCn => format!("{month}月{day}日 {week}"),
        Language::Ja => format!("{month}月{day}日（{}）", weekday_short(weekday)),
        Language::En => format!("{week}, {name} {day}"),
        Language::It => format!("{week} {day} {name}"),
        Language::De => format!("{week}, {day}. {name}"),
        Language::Fr => format!("{week} {day} {name}"),
        Language::Es | Language::PtBr => format!("{week}, {day} de {name}"),
        Language::Ru => format!("{week}, {day} {}", month_genitive(locale, month)),
    };
    if locked {
        date.push_str(" · ");
        date.push_str(LOCKED[locale.index()]);
    }
    pseudo_string(&date)
}

/// The lock screen's date line with the year.
pub fn lock_date(year: i32, month: u32, day: u32, weekday: usize) -> String {
    let language = language();
    let month_text = month_name(language, month);
    let locked = LOCKED[language.index()];
    let line = match language {
        Language::ZhCn => {
            format!(
                "{year}年{month}月{day}日 {} · {locked}",
                weekday_long(weekday)
            )
        }
        Language::En => format!(
            "{}, {month_text} {day}, {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Ja => format!(
            "{year}年{month}月{day}日（{}） · {locked}",
            weekday_short(weekday)
        ),
        Language::It => format!(
            "{} {day} {month_text} {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::De => format!(
            "{}, {day}. {month_text} {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Fr => format!(
            "{} {day} {month_text} {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Es => format!(
            "{}, {day} de {month_text} de {year} · {locked}",
            weekday_long(weekday)
        ),
        Language::Ru => format!(
            "{}, {day} {} {year} · {locked}",
            weekday_long(weekday),
            month_genitive(language, month)
        ),
        Language::PtBr => format!(
            "{}, {day} de {month_text} de {year} · {locked}",
            weekday_long(weekday)
        ),
    };
    pseudo_string(&line)
}

/// The calendar footer's date: "今天：12 月 4 日" / "Oggi: 5 dicembre".
pub fn today_date(month: u32, day: u32) -> String {
    let language = language();
    let line = match language {
        Language::ZhCn => format!("今天：{month} 月 {day} 日"),
        Language::En => format!("Today: {} {day}", month_name(language, month)),
        Language::Ja => format!("今日：{month}月{day}日"),
        Language::It => format!("Oggi: {day} {}", month_name(language, month)),
        Language::De => format!("Heute: {day}. {}", month_name(language, month)),
        Language::Fr => format!("Aujourd’hui : {day} {}", month_name(language, month)),
        Language::Es => format!("Hoy: {day} de {}", month_name(language, month)),
        Language::Ru => format!("Сегодня: {day} {}", month_genitive(language, month)),
        Language::PtBr => format!("Hoje: {day} de {}", month_name(language, month)),
    };
    pseudo_string(&line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn the_default_is_the_desktop_s_language() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(Language::default(), Language::ZhCn);
        assert_eq!(language(), Language::ZhCn);
    }

    #[test]
    fn language_codes_and_labels_stay_intact() {
        assert_eq!(Language::ALL.len(), 9);
        assert_eq!(Language::ZhCn.code(), "zh-CN");
        assert_eq!(Language::En.code(), "en");
        assert_eq!(Language::ZhCn.label(), "简体中文");
    }
}
