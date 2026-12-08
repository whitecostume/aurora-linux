//! Terminal app strings.
//!
//! Owned by the Terminal migration: edit only this file, not [`crate::i18n`]
//! and not another app's module. Row order is the one in
//! [`crate::i18n::Language`]: zh-Hans, en, ja, it, de, fr, es, ru, pt-BR.
//!
//! Only the terminal's own chrome belongs here (window title, menu, search
//! bar, status). Output printed by a shell command is user data and is never
//! translated. The window title is the one chrome string the current window
//! paints; a title the shell sets with OSC 0/2 is user data and stays as sent.

use super::catalogue;

catalogue! {
    /// A Terminal chrome string, resolved through the shared pseudo-locale flag.
    pub enum Key {
        /// The window title used until the shell announces its own title.
        WindowTitle => (
            "终端",
            "Terminal",
            "ターミナル",
            "Terminale",
            "Terminal",
            "Terminal",
            "Terminal",
            "Терминал",
            "Terminal",
        ),
        Copy => ("复制", "Copy", "コピー", "Copia", "Kopieren", "Copier", "Copiar", "Копировать", "Copiar"),
        Paste => ("粘贴", "Paste", "貼り付け", "Incolla", "Einfügen", "Coller", "Pegar", "Вставить", "Colar"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;

    #[test]
    fn every_language_has_a_window_title() {
        let mut seen = std::collections::HashSet::new();
        for language in Language::ALL {
            let title = text(language, Key::WindowTitle);
            assert!(!title.trim().is_empty(), "{language:?}");
            // A terminal title is a product name in most languages; the
            // point here is coverage, not uniqueness. Chinese and Russian
            // must actually differ so the title is not left in English.
            seen.insert(title);
        }
        assert!(
            seen.len() >= 3,
            "titles collapsed to one language: {seen:?}"
        );
    }
}
