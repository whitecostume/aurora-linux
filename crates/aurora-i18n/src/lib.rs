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
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Serialize tests that touch the process-global language/pseudo atomics.
    pub(crate) static GLOBAL_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn common_catalogue_formats_all_languages_without_isolation_marks() {
        for lang in Language::ALL {
            let ok = common::common_ok_for(lang);
            assert!(!ok.is_empty(), "{lang:?}");
            assert!(!ok.contains('\u{2068}') && !ok.contains('\u{2069}'));

            let ws = common::common_workspace_title_for(lang, 2);
            assert!(ws.contains('2'), "{lang:?}: {ws}");
            assert!(!ws.contains('\u{2068}') && !ws.contains('\u{2069}'));
        }
        assert_eq!(common::common_ai_confirm_for(Language::ZhCn), "允许并执行");
        assert_eq!(common::common_ai_confirm_for(Language::En), "Allow and run");
        assert_eq!(common::common_dnd_for(Language::De), "Nicht stören");
    }

    #[test]
    fn plurals_follow_cldr_rules_across_english_french_and_russian() {
        // English: 1 -> one, 0/2/5/21 -> other
        assert_eq!(common::common_app_count_for(Language::En, 0), "0 apps");
        assert_eq!(common::common_app_count_for(Language::En, 1), "1 app");
        assert_eq!(common::common_app_count_for(Language::En, 2), "2 apps");
        assert_eq!(common::common_app_count_for(Language::En, 5), "5 apps");
        assert_eq!(common::common_app_count_for(Language::En, 21), "21 apps");

        // French: 0 and 1 -> one, 2/5/21 -> other (CLDR French cardinal rule)
        assert_eq!(
            common::common_app_count_for(Language::Fr, 0),
            "0 application"
        );
        assert_eq!(
            common::common_app_count_for(Language::Fr, 1),
            "1 application"
        );
        assert_eq!(
            common::common_app_count_for(Language::Fr, 2),
            "2 applications"
        );
        assert_eq!(
            common::common_app_count_for(Language::Fr, 5),
            "5 applications"
        );
        assert_eq!(
            common::common_app_count_for(Language::Fr, 21),
            "21 applications"
        );

        // Russian: 1/21 -> one, 2 -> few, 0/5 -> many
        assert_eq!(
            common::common_app_count_for(Language::Ru, 0),
            "0 приложений"
        );
        assert_eq!(
            common::common_app_count_for(Language::Ru, 1),
            "1 приложение"
        );
        assert_eq!(
            common::common_app_count_for(Language::Ru, 2),
            "2 приложения"
        );
        assert_eq!(
            common::common_app_count_for(Language::Ru, 5),
            "5 приложений"
        );
        assert_eq!(
            common::common_app_count_for(Language::Ru, 21),
            "21 приложение"
        );

        // Chinese & Japanese
        assert_eq!(common::common_app_count_for(Language::ZhCn, 5), "5 个应用");
        assert_eq!(
            common::common_app_count_for(Language::Ja, 5),
            "5 個のアプリ"
        );
    }

    #[test]
    fn live_language_switch_and_en_xa_preserve_placeholders() {
        let _guard = GLOBAL_LOCK.lock().unwrap();
        let prev_lang = language();
        let prev_pseudo = pseudo_locale();

        set_pseudo_locale(false);
        set_language(Language::ZhCn);
        assert_eq!(common::common_cancel(), "取消");

        set_language(Language::De);
        assert_eq!(common::common_cancel(), "Abbrechen");

        // en-XA transforms the English bundle and preserves named variables & numbers.
        set_pseudo_locale(true);
        let pseudo_cancel = common::common_cancel();
        assert_ne!(pseudo_cancel, "Cancel");
        assert!(
            pseudo_cancel.contains('·'),
            "expected expansion dots: {pseudo_cancel}"
        );
        let pseudo_count = common::common_app_count(3);
        assert!(
            pseudo_count.starts_with("3 "),
            "placeholder value must remain intact: {pseudo_count}"
        );
        assert!(pseudo_count.contains('·'), "{pseudo_count}");
        assert!(!pseudo_count.contains("$count"));

        set_pseudo_locale(prev_pseudo);
        set_language(prev_lang);
    }

    #[test]
    fn missing_message_falls_back_to_english_and_logs_once() {
        let sources = [
            (Language::ZhCn, "present = 存在\n"),
            (
                Language::En,
                "present = Present\nonly-en = English fallback\n",
            ),
            (Language::Ja, "present = 存在\n"),
            (Language::It, "present = Presente\n"),
            (Language::De, "present = Vorhanden\n"),
            (Language::Fr, "present = Présent\n"),
            (Language::Es, "present = Presente\n"),
            (Language::Ru, "present = Есть\n"),
            (Language::PtBr, "present = Presente\n"),
        ];
        let bundle = ComponentBundle::new("test-fallback", sources, None);
        assert_eq!(
            bundle.format_for(Language::De, "only-en", None, &[]),
            "English fallback"
        );
        assert_eq!(bundle.missing_log_count(), 1);
        // Second call for the same missing key must not log again.
        assert_eq!(
            bundle.format_for(Language::De, "only-en", None, &[]),
            "English fallback"
        );
        assert_eq!(bundle.missing_log_count(), 1);
        // Completely absent key never leaks the raw key ID.
        assert_eq!(
            bundle.format_for(Language::De, "totally-absent", None, &[]),
            ""
        );
        assert_eq!(bundle.missing_log_count(), 2);
    }

    #[test]
    fn page_matches_localized_labels_in_each_language() {
        let _guard = GLOBAL_LOCK.lock().unwrap();
        let prev_lang = language();
        let prev_pseudo = pseudo_locale();
        set_pseudo_locale(false);

        let appearance = aurora_common::pages::PAGES
            .iter()
            .find(|page| page.id == aurora_common::pages::PageId::Appearance)
            .expect("appearance page");
        let lang_page = aurora_common::pages::PAGES
            .iter()
            .find(|page| page.id == aurora_common::pages::PageId::Language)
            .expect("language page");

        set_language(Language::De);
        assert!(page_matches(appearance, "darstellung"));
        assert!(page_matches(lang_page, "sprache"));

        set_language(Language::Ja);
        assert!(page_matches(appearance, "外観"));
        assert!(page_matches(lang_page, "言語"));

        set_language(Language::Fr);
        assert!(page_matches(appearance, "apparence"));

        set_pseudo_locale(prev_pseudo);
        set_language(prev_lang);
    }
}
