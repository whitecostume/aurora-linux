//! Fluent localization runtime and ICU4X number formatting for Aurora.
//!
//! See `docs/adr/0005-localization.md`:
//! - Each crate embeds only its own `i18n/<lang>/<component>.ftl` (plus
//!   `common.ftl`) via `aurora-i18n-build`.
//! - Only the active language and the English fallback are parsed at runtime.
//! - Fluent Unicode isolation marks are disabled (`use_isolating = false`).
//! - Missing messages fall back to English and log once; keys are never shown.
//! - Numbers are formatted with ICU4X using CLDR data baked for only the nine
//!   supported 1.0 languages.

mod bundle;
pub mod date;
mod number;
mod pseudo;

pub use aurora_common::i18n::{
    Language, PSEUDO_LOCALE_ENV, language, pseudo_locale, set_language, set_pseudo_locale,
};
pub use bundle::{Arg, ComponentBundle};
pub use date::{
    greeter_date, lock_date, month_day, month_year, relative_time, short_date, short_date_for,
    today_date, weekday_long, weekday_narrow, weekday_short,
};
pub use number::{
    format_bytes_binary, format_bytes_binary_current, format_bytes_decimal,
    format_bytes_decimal_current, format_decimal, format_decimal_current, format_fixed,
    format_fixed_current, format_int, format_int_current, format_store_size, format_u64,
    format_u64_current,
};
pub use pseudo::{pseudo_ftl, pseudo_string};

/// Typed bindings for `i18n/<lang>/common.ftl`.
pub mod common {
    use crate as aurora_i18n;
    include!(concat!(env!("OUT_DIR"), "/i18n_common.rs"));
}

/// Format an error message with the active language's localized colon separator.
pub fn error(prefix: impl AsRef<str>, err: impl std::fmt::Display) -> String {
    common::common_error_line(prefix.as_ref(), err.to_string())
}

fn page_key(id: aurora_common::pages::PageId) -> common::Key {
    use aurora_common::pages::PageId;
    match id {
        PageId::Drivers => common::Key::PageDriversLabel,
        PageId::Startup => common::Key::PageStartupLabel,
        PageId::Storage => common::Key::PageStorageLabel,
        PageId::Printers => common::Key::PagePrintersLabel,
        PageId::Accessibility => common::Key::PageAccessibilityLabel,
        PageId::Appearance => common::Key::PageAppearanceLabel,
        PageId::Wallpaper => common::Key::PageWallpaperLabel,
        PageId::Lock => common::Key::PageLockLabel,
        PageId::Accounts => common::Key::PageAccountsLabel,
        PageId::Display => common::Key::PageDisplayLabel,
        PageId::Pointer => common::Key::PagePointerLabel,
        PageId::Keyboard => common::Key::PageKeyboardLabel,
        PageId::Sound => common::Key::PageSoundLabel,
        PageId::Power => common::Key::PagePowerLabel,
        PageId::Updates => common::Key::PageUpdatesLabel,
        PageId::Network => common::Key::PageNetworkLabel,
        PageId::Bluetooth => common::Key::PageBluetoothLabel,
        PageId::Permissions => common::Key::PagePermissionsLabel,
        PageId::Defaults => common::Key::PageDefaultsLabel,
        PageId::About => common::Key::PageAboutLabel,
        PageId::InputMethod => common::Key::PageInputMethodLabel,
        PageId::Language => common::Key::PageLanguageLabel,
    }
}

/// The localized label of a settings page (used by Settings and the Shell launcher).
pub fn page_label(id: aurora_common::pages::PageId) -> String {
    common::t(page_key(id))
}

/// The localized heading of a settings navigation group.
pub fn group_label(group: usize) -> String {
    common::t(match group {
        0 => common::Key::GroupPersonal,
        1 => common::Key::GroupSystem,
        2 => common::Key::GroupConnection,
        3 => common::Key::GroupSecurity,
        _ => common::Key::GroupAbout,
    })
}

/// Short chip label for an AI suggestion (`common.ftl` `.chip` attribute).
pub fn ai_chip_label(key: common::Key) -> String {
    common::attr(key, "chip")
}

fn page_id_matches(id: aurora_common::pages::PageId, needle: &str) -> bool {
    let key = page_key(id);
    page_label(id).to_lowercase().contains(needle)
        || common::attr(key, "keywords")
            .to_lowercase()
            .contains(needle)
        || common::attr_for(Language::En, key, "keywords")
            .to_lowercase()
            .contains(needle)
}

/// Whether a lower-cased query matches a settings page in the current language
/// (via its localized label, `.keywords` attribute, absorbed sub-pages, group
/// heading, or English name and keywords).
pub fn page_matches(page: &aurora_common::pages::Page, needle: &str) -> bool {
    page.matches(needle)
        || page_id_matches(page.id, needle)
        || page
            .id
            .sub_pages()
            .iter()
            .any(|sub| page_id_matches(*sub, needle))
        || group_label(page.group).to_lowercase().contains(needle)
}

#[cfg(test)]
mod tests;
