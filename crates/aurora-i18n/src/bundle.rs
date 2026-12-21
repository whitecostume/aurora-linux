//! Per-component Fluent bundle loader with live switching and English fallback.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::{Mutex, RwLock};

use aurora_common::i18n::{Language, language, pseudo_locale};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use unic_langid::LanguageIdentifier;

use crate::pseudo::pseudo_ftl;

/// Typed argument passed into a generated Fluent message function.
#[derive(Clone, Debug)]
pub enum Arg<'a> {
    Str(Cow<'a, str>),
    Int(i64),
    Float(f64),
}

impl<'a> Arg<'a> {
    fn into_fluent(self) -> FluentValue<'a> {
        match self {
            Self::Str(s) => FluentValue::String(s),
            Self::Int(n) => FluentValue::from(n),
            Self::Float(f) => FluentValue::from(f),
        }
    }
}

impl<'a> From<&'a str> for Arg<'a> {
    fn from(value: &'a str) -> Self {
        Self::Str(Cow::Borrowed(value))
    }
}

impl From<String> for Arg<'_> {
    fn from(value: String) -> Self {
        Self::Str(Cow::Owned(value))
    }
}

impl<'a> From<&'a String> for Arg<'a> {
    fn from(value: &'a String) -> Self {
        Self::Str(Cow::Borrowed(value.as_str()))
    }
}

impl From<i64> for Arg<'_> {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<i32> for Arg<'_> {
    fn from(value: i32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<u32> for Arg<'_> {
    fn from(value: u32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<usize> for Arg<'_> {
    fn from(value: usize) -> Self {
        Self::Int(i64::try_from(value).unwrap_or(i64::MAX))
    }
}

impl From<u64> for Arg<'_> {
    fn from(value: u64) -> Self {
        Self::Int(i64::try_from(value).unwrap_or(i64::MAX))
    }
}

impl From<f64> for Arg<'_> {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

struct LoadedState {
    active_lang: Language,
    active_pseudo: bool,
    active: FluentBundle<FluentResource>,
    english: FluentBundle<FluentResource>,
}

/// Thread-safe Fluent catalogue for one component.
///
/// Only the active language and the English fallback are parsed. Switching
/// [`Language`] or `en-XA` pseudo-locale swaps the active bundle lazily on the
/// next format call.
pub struct ComponentBundle {
    component: &'static str,
    sources: [(Language, &'static str); 9],
    common: Option<[(Language, &'static str); 9]>,
    state: RwLock<Option<LoadedState>>,
    logged_missing: Mutex<HashSet<(&'static str, String)>>,
}

impl ComponentBundle {
    pub fn new(
        component: &'static str,
        sources: [(Language, &'static str); 9],
        common: Option<[(Language, &'static str); 9]>,
    ) -> Self {
        Self {
            component,
            sources,
            common,
            state: RwLock::new(None),
            logged_missing: Mutex::new(HashSet::new()),
        }
    }

    /// Format a message (or attribute) in the process's current language.
    pub fn format(&self, id: &str, attr: Option<&str>, args: &[(&str, Arg<'_>)]) -> String {
        self.format_impl(language(), pseudo_locale(), id, attr, args)
    }

    /// Format a message (or attribute) for an explicit language (without
    /// applying the global `en-XA` toggle).
    pub fn format_for(
        &self,
        lang: Language,
        id: &str,
        attr: Option<&str>,
        args: &[(&str, Arg<'_>)],
    ) -> String {
        self.format_impl(lang, false, id, attr, args)
    }

    fn format_impl(
        &self,
        lang: Language,
        pseudo: bool,
        id: &str,
        attr: Option<&str>,
        args: &[(&str, Arg<'_>)],
    ) -> String {
        self.ensure_loaded(lang, pseudo);

        let guard = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.as_ref().expect("bundle initialized above");

        let fluent_args = if args.is_empty() {
            None
        } else {
            let mut map = FluentArgs::with_capacity(args.len());
            for (name, value) in args {
                map.set(*name, value.clone().into_fluent());
            }
            Some(map)
        };

        if let Some(text) = format_from_bundle(&state.active, id, attr, fluent_args.as_ref()) {
            return text;
        }

        // Fall back to English and record this missing key at most once.
        self.log_missing_once(lang, id, attr);
        if let Some(text) = format_from_bundle(&state.english, id, attr, fluent_args.as_ref()) {
            return text;
        }

        // Never surface raw message IDs in the UI (ADR-0005 §6).
        String::new()
    }

    fn ensure_loaded(&self, lang: Language, pseudo: bool) {
        {
            let guard = self
                .state
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = guard.as_ref()
                && state.active_lang == lang
                && state.active_pseudo == pseudo
            {
                return;
            }
        }

        let mut guard = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = guard.as_ref()
            && state.active_lang == lang
            && state.active_pseudo == pseudo
        {
            return;
        }

        let english = match guard.take() {
            Some(existing) => existing.english,
            None => self.build_bundle(Language::En, false),
        };
        let active = self.build_bundle(lang, pseudo);
        *guard = Some(LoadedState {
            active_lang: lang,
            active_pseudo: pseudo,
            active,
            english,
        });
    }

    fn build_bundle(&self, lang: Language, pseudo: bool) -> FluentBundle<FluentResource> {
        let effective_lang = if pseudo { Language::En } else { lang };
        let langid: LanguageIdentifier = effective_lang
            .code()
            .parse()
            .expect("Language::code() is a valid BCP-47 tag");
        let mut bundle = FluentBundle::new_concurrent(vec![langid]);
        // All nine 1.0 languages are LTR; isolation marks (U+2068/U+2069) would
        // pollute text measurement and string assertions (ADR-0005 §1).
        bundle.set_use_isolating(false);

        if let Some(common) = self.common {
            let src = lookup_source(&common, effective_lang);
            add_resource(&mut bundle, src, pseudo);
        }
        let src = lookup_source(&self.sources, effective_lang);
        add_resource(&mut bundle, src, pseudo);
        bundle
    }

    fn log_missing_once(&self, lang: Language, id: &str, attr: Option<&str>) {
        let key = match attr {
            Some(a) => format!("{id}.{a}"),
            None => id.to_string(),
        };
        let mut logged = self
            .logged_missing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if logged.insert((lang.code(), key.clone())) {
            eprintln!(
                "aurora-i18n: missing message `{key}` in `{}` for `{}` (falling back to English)",
                self.component,
                lang.code()
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn missing_log_count(&self) -> usize {
        self.logged_missing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

fn lookup_source(sources: &[(Language, &'static str); 9], lang: Language) -> &'static str {
    sources
        .iter()
        .find(|(l, _)| *l == lang)
        .map(|(_, s)| *s)
        .unwrap_or("")
}

fn add_resource(bundle: &mut FluentBundle<FluentResource>, source: &str, pseudo: bool) {
    let text = if pseudo {
        pseudo_ftl(source)
    } else {
        source.to_string()
    };
    let resource = match FluentResource::try_new(text) {
        Ok(res) => res,
        Err((res, _)) => res,
    };
    bundle.add_resource_overriding(resource);
}

fn format_from_bundle(
    bundle: &FluentBundle<FluentResource>,
    id: &str,
    attr: Option<&str>,
    args: Option<&FluentArgs<'_>>,
) -> Option<String> {
    let msg = bundle.get_message(id)?;
    let pattern = match attr {
        Some(name) => msg.get_attribute(name)?.value(),
        None => msg.value()?,
    };
    let mut errors = Vec::new();
    let formatted = bundle.format_pattern(pattern, args, &mut errors);
    Some(formatted.into_owned())
}
