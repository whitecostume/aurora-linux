//! Per-surface string catalogues for the first-party applications.
//!
//! The shared desktop catalogue lives in [`crate::i18n`] and is owned by the
//! shell/settings/lock work. An application has its own catalogue here so that
//! five app migrations can land in parallel without editing the same file:
//!
//! | module | app |
//! |---|---|
//! | [`files`] | Files |
//! | [`editor`] | Text Editor |
//! | [`term`] | Terminal |
//! | [`store`] | Store |
//! | [`settings`] | Settings (app chrome not covered by the shared catalogue) |
//!
//! **Each app agent edits exactly one file in this directory.** Do not add keys
//! to [`crate::i18n`] or to another app's module; a key belongs to the surface
//! that paints it. Adding a variant to the module's `Key` enum is the whole
//! contract: the macro below generates `ALL`, `text`, `t`, `one`, `two` and
//! `three`, and the coverage test in this file checks all nine languages.
//!
//! ```ignore
//! use aurora_common::i18n::{self, Language};
//! use aurora_common::i18n_apps::files;
//!
//! i18n::set_language(Language::De);
//! window.set_title(files::t(files::Key::WindowTitle));
//! status.set_text(files::two(files::Key::Copied, count, name));
//! let row = files::text(Language::Ja, files::Key::EmptyFolder);
//! ```
//!
//! Rules that come from the delivery:
//!
//! - Nine languages, in [`Language::ALL`] order: zh-Hans, en, ja, it, de, fr,
//!   es, ru, pt-BR. Every variant carries all nine strings inline, so a missing
//!   translation is a compile error, not a runtime fallback.
//! - Placeholders are `{}` (positional, left to right), the same marker the
//!   shared catalogue uses. `one`/`two`/`three` fill them.
//! - Catalogue lookups are pseudo-localized automatically when the process
//!   runs with `AURORA_PSEUDO_LOCALE=en-XA`; app code does not branch on it.
//!   Strings built at runtime should go through
//!   [`crate::i18n::pseudo_string`].
//! - Language names are never translated here: a picker always shows each
//!   language in its own name.

pub mod calendar;
pub mod editor;
pub mod files;
pub mod polkit;
pub mod settings;
pub mod store;
pub mod term;

use crate::i18n::Language;

/// Build a typed nine-language catalogue for one application surface.
///
/// Invoke it once per module with a `Key` enum whose variants map to a tuple
/// of nine string literals in [`Language::ALL`] order. The macro generates:
///
/// - `pub const ALL: &[Key]` — every variant, for the coverage test;
/// - `pub fn text(Language, Key) -> &'static str` — explicit language;
/// - `pub fn t(Key) -> &'static str` — the process language;
/// - `pub fn one/two/three(Key, ...) -> String` — with `{}` filled in order.
///
/// The row order is the one contract the compiler cannot check, so the table
/// header in each module repeats it.
macro_rules! catalogue {
    (
        $(#[$enum_meta:meta])*
        pub enum $name:ident {
            $(
                $(#[$variant_meta:meta])*
                $variant:ident => (
                    $zh:literal, $en:literal, $ja:literal, $it:literal,
                    $de:literal, $fr:literal, $es:literal, $ru:literal, $pt:literal $(,)?
                ),
            )*
        }
    ) => {
        $(#[$enum_meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $(
                $(#[$variant_meta])*
                $variant,
            )*
        }

        /// Every key this surface defines, for the catalogue-coverage test.
        pub const ALL: &[$name] = &[ $( $name::$variant, )* ];

        /// The nine strings for `key`, in [`Language::ALL`] order.
        pub(crate) fn row(key: $name) -> [&'static str; 9] {
            match key {
                $(
                    $name::$variant => [
                        $zh, $en, $ja, $it, $de, $fr, $es, $ru, $pt,
                    ],
                )*
            }
        }

        /// `key` in `language` (pseudo-localized when en-XA is active).
        pub fn text(language: $crate::i18n::Language, key: $name) -> &'static str {
            $crate::i18n::pseudo_text($crate::i18n_apps::pick(language, row(key)))
        }

        /// `key` in the process language.
        pub fn t(key: $name) -> &'static str {
            text($crate::i18n::language(), key)
        }

        /// `key` with one `{}` replaced.
        pub fn one(key: $name, value: impl ::std::fmt::Display) -> String {
            $crate::i18n_apps::fill(t(key), &[value.to_string()])
        }

        /// `key` with two `{}` replaced, left to right.
        pub fn two(
            key: $name,
            first: impl ::std::fmt::Display,
            second: impl ::std::fmt::Display,
        ) -> String {
            $crate::i18n_apps::fill(t(key), &[first.to_string(), second.to_string()])
        }

        /// `key` with three `{}` replaced, left to right.
        pub fn three(
            key: $name,
            first: impl ::std::fmt::Display,
            second: impl ::std::fmt::Display,
            third: impl ::std::fmt::Display,
        ) -> String {
            $crate::i18n_apps::fill(
                t(key),
                &[first.to_string(), second.to_string(), third.to_string()],
            )
        }
    };
}

pub(crate) use catalogue;

/// Pick a catalogue row by language. The row is always in `Language::ALL`
/// order, which is also `Language::index()` order.
pub(crate) fn pick(language: Language, row: [&'static str; 9]) -> &'static str {
    row[language.index()]
}

/// Fill `{}` placeholders left to right.
pub(crate) fn fill(template: &str, values: &[String]) -> String {
    crate::i18n::fill_template(template, values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Language, TEST_LOCK};
    use std::collections::HashSet;

    /// A test-only surface: the macro must generate the same typed API for a
    /// fresh module that an app agent will get when they add their first key.
    mod demo {
        catalogue! {
            /// Test-only catalogue used by the formatter test.
            pub enum Key {
                Items => (
                    "共 {} 项", "{} items", "{} 件", "{} elementi",
                    "{} Elemente", "{} éléments", "{} elementos",
                    "{} элементов", "{} itens",
                ),
                Steps => (
                    "第 {} 步，共 {} 步：{}", "Step {} of {}: {}",
                    "{} / {} ステップ：{}", "Passo {} di {}: {}",
                    "Schritt {} von {}: {}", "Étape {} sur {} : {}",
                    "Paso {} de {}: {}", "Шаг {} из {}: {}",
                    "Etapa {} de {}: {}",
                ),
                Counts => (
                    "{} / {}", "{} / {}", "{} / {}", "{} / {}",
                    "{} / {}", "{} / {}", "{} / {}", "{} / {}", "{} / {}",
                ),
            }
        }
    }

    macro_rules! check_surface {
        ($label:literal, $module:ident) => {{
            assert!(
                !$module::ALL.is_empty(),
                concat!($label, ": the catalogue has no keys")
            );
            let mut seen = HashSet::new();
            for key in $module::ALL {
                assert!(
                    seen.insert(*key),
                    concat!($label, ": {:?} is listed twice"),
                    key
                );
                for (index, text) in $module::row(*key).iter().enumerate() {
                    assert!(
                        !text.trim().is_empty(),
                        concat!($label, ": {:?} has no text for language index {}"),
                        key,
                        index
                    );
                }
                for language in Language::ALL {
                    assert!(
                        !$module::text(language, *key).trim().is_empty(),
                        concat!($label, ": {:?} is empty in {:?}"),
                        key,
                        language
                    );
                }
            }
        }};
    }

    /// The guard every app agent gets for free: a key without nine
    /// translations fails the workspace test, and `ALL` cannot silently drop
    /// a variant (the macro builds it from the same list).
    #[test]
    fn every_surface_key_has_nine_languages() {
        check_surface!("calendar", calendar);
        check_surface!("files", files);
        check_surface!("polkit", polkit);
        check_surface!("editor", editor);
        check_surface!("term", term);
        check_surface!("store", store);
        check_surface!("settings", settings);
    }

    #[test]
    fn surface_placeholders_fill_in_order() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        crate::i18n::set_pseudo_locale(false);
        crate::i18n::set_language(Language::ZhCn);
        assert_eq!(demo::ALL.len(), 3);
        assert_eq!(demo::one(demo::Key::Items, 3), "共 3 项");
        assert_eq!(demo::two(demo::Key::Counts, 1, 2), "1 / 2");
        assert_eq!(
            demo::three(demo::Key::Steps, 1, 3, "打开"),
            "第 1 步，共 3 步：打开"
        );
        assert_eq!(demo::text(Language::En, demo::Key::Items), "{} items");
        crate::i18n::set_language(Language::En);
        assert_eq!(demo::one(demo::Key::Items, 3), "3 items");
        assert_eq!(
            demo::three(demo::Key::Steps, 1, 3, "Open"),
            "Step 1 of 3: Open"
        );
        crate::i18n::set_language(Language::ZhCn);
    }
}
