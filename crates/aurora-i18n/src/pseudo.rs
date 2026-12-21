//! `en-XA` pseudo-localization over Fluent ASTs.
//!
//! Follows `localization.md` §7:
//! 1. Replace every ASCII Latin letter with an accented equivalent.
//! 2. Append middle dots (`·`) worth ~40% of each Latin word's length.
//! 3. Preserve all Fluent placeables (`{ $count }`, `{ $name }`, `{ -term }`)
//!    and plural selectors intact by transforming only AST `TextElement` nodes.

use aurora_common::i18n::pseudo_locale;
use fluent_syntax::ast::{Entry, Expression, Pattern, PatternElement, Resource};
use fluent_syntax::{parser, serializer};

/// Pseudo-localize a runtime-constructed string when `AURORA_PSEUDO_LOCALE=en-XA` is active.
pub fn pseudo_string(text: &str) -> String {
    if pseudo_locale() {
        pseudo_plain(text)
    } else {
        text.to_string()
    }
}

/// Transform a Fluent source string into its `en-XA` pseudo-localized form.
pub fn pseudo_ftl(source: &str) -> String {
    let Ok(mut resource) = parser::parse(source.to_string()) else {
        return source.to_string();
    };
    transform_resource(&mut resource);
    serializer::serialize(&resource)
}

fn transform_resource(resource: &mut Resource<String>) {
    for entry in &mut resource.body {
        match entry {
            Entry::Message(msg) => {
                if let Some(value) = &mut msg.value {
                    transform_pattern(value);
                }
                for attr in &mut msg.attributes {
                    transform_pattern(&mut attr.value);
                }
            }
            Entry::Term(term) => {
                transform_pattern(&mut term.value);
                for attr in &mut term.attributes {
                    transform_pattern(&mut attr.value);
                }
            }
            Entry::Comment(_)
            | Entry::GroupComment(_)
            | Entry::ResourceComment(_)
            | Entry::Junk { .. } => {}
        }
    }
}

fn transform_pattern(pattern: &mut Pattern<String>) {
    for element in &mut pattern.elements {
        match element {
            PatternElement::TextElement { value } => {
                *value = pseudo_plain(value);
            }
            PatternElement::Placeable { expression } => {
                if let Expression::Select { variants, .. } = expression {
                    for variant in variants {
                        transform_pattern(&mut variant.value);
                    }
                }
            }
        }
    }
}

fn pseudo_plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            push_pseudo_word(&mut out, &word);
            word.clear();
            out.push(ch);
        } else {
            word.push(ch);
        }
    }
    push_pseudo_word(&mut out, &word);
    out
}

fn push_pseudo_word(out: &mut String, word: &str) {
    if word.is_empty() {
        return;
    }
    let mut had_latin = false;
    let mut len = 0usize;
    for ch in word.chars() {
        len += 1;
        if let Some(mapped) = accent_ascii(ch) {
            had_latin = true;
            out.push(mapped);
        } else {
            out.push(ch);
        }
    }
    if had_latin {
        let dots = ((len as f32 * 0.4).round() as usize).max(1);
        for _ in 0..dots {
            out.push('·');
        }
    }
}

fn accent_ascii(ch: char) -> Option<char> {
    // Matches the design delivery's `XA_MAP` (`shell-states.html`) verbatim.
    Some(match ch {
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
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pseudo_ftl_expands_words_and_keeps_named_placeholders() {
        let src = "greeting = Hello { $name }, { $count ->\n    [one] { $count } file\n   *[other] { $count } files\n}\n";
        let out = pseudo_ftl(src);
        assert!(out.contains("{ $name }"), "{out}");
        assert!(out.contains("{ $count ->"), "{out}");
        assert!(out.contains("[one] { $count } "), "{out}");
        assert!(out.contains("·"), "{out}");
        assert!(!out.contains("Hello"), "{out}");
    }

    #[test]
    fn pseudo_plain_matches_design_xa_map() {
        assert_eq!(pseudo_plain("Files"), "Ƒíļéš··");
        assert_eq!(pseudo_plain("Set"), "Šéţ·");
        assert_eq!(pseudo_plain("Language"), "Ļáñĝúáĝé···");
        assert_eq!(pseudo_plain("12 月"), "12 月");
        assert_eq!(pseudo_plain("已锁定"), "已锁定");
    }
}
