//! Interface languages and process-wide locale state.
//!
//! All user-facing string catalogues, date templates, relative-time strings,
//! `en-XA` pseudo-localization, and ICU4X number formatting live in
//! `aurora-i18n` backed by `i18n/<lang>/<component>.ftl` (ADR-0005).
//!
//! This module retains only the dependency-light [`Language`] enum and the
//! process-wide language/pseudo-locale atomics shared across all crates.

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

/// Legacy two-language helper for hardware settings pages (retired in L3).
pub fn hardware_copy(chinese: &'static str, english: &'static str) -> &'static str {
    if language() == Language::ZhCn {
        chinese
    } else {
        english
    }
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
