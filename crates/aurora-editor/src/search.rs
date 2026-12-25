//! Character offsets in the Rope, not byte offsets from the regex engine.
use super::{App, document::Document};
use aurora_text::TextInput;
use std::ops::Range;

#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub expanded: bool,
    pub exact: bool,
    pub word: bool,
    pub regex: bool,
    pub query: TextInput,
    pub replacement: TextInput,
    pub hits: Vec<Range<usize>>,
    pub current: usize,
    pub invalid: bool,
}
impl Search {
    fn scan(&mut self, d: &Document) {
        self.hits.clear();
        self.invalid = false;
        self.current = 0;
        if !self.open || self.query.is_empty() {
            return;
        }
        let term = self.query.text();
        let expr = if self.regex {
            term.to_owned()
        } else {
            regex::escape(term)
        };
        let expr = if self.word {
            format!(r"\b(?:{expr})\b")
        } else {
            expr
        };
        let Ok(re) = regex::RegexBuilder::new(&expr)
            .case_insensitive(!self.exact)
            .size_limit(2 << 20)
            .build()
        else {
            self.invalid = true;
            return;
        };
        let mut base = 0;
        for line in d.body().lines() {
            let text = line.to_string();
            let mut byte = 0;
            let mut pos = base;
            for m in re
                .find_iter(text.trim_end_matches('\n'))
                .filter(|m| !m.is_empty())
            {
                pos += text[byte..m.start()].chars().count();
                let start = pos;
                pos += m.as_str().chars().count();
                byte = m.end();
                self.hits.push(start..pos);
            }
            base += line.len_chars()
        }
    }
}
impl App {
    pub fn scan(&mut self) {
        self.search.scan(&self.tabs[self.active].doc)
    }
    pub fn find_next(&mut self, delta: isize) {
        let count = self.search.hits.len();
        if count == 0 {
            return;
        }
        let i = (self.search.current as isize + delta).rem_euclid(count as isize) as usize;
        self.search.current = i;
        let r = self.search.hits[i].clone();
        self.tab_mut().doc.select(r);
        self.reveal()
    }
    pub fn replace_hits(&mut self, all: bool) {
        if self.search.hits.is_empty() {
            return;
        }
        let i = self.search.current;
        let hits = if all {
            &self.search.hits[..]
        } else {
            &self.search.hits[i..=i]
        };
        self.tabs[self.active]
            .doc
            .replace(hits, self.search.replacement.text());
        let after = self.tab().doc.caret();
        self.changed();
        if !all {
            self.search.current = self.search.hits.partition_point(|r| r.start < after)
                % self.search.hits.len().max(1);
            self.find_next(0)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn options_and_undo() {
        let mut d = Document::from_text("你好 Cat cat cats\nCAT");
        let mut s = Search {
            open: true,
            word: true,
            ..Default::default()
        };
        s.query.set_text("cat");
        s.scan(&d);
        assert_eq!(s.hits, [3..6, 7..10, 16..19]);
        s.exact = true;
        s.scan(&d);
        assert_eq!(s.hits.len(), 1);
        s.regex = true;
        s.query.set_text("[");
        s.scan(&d);
        assert!(s.invalid && s.hits.is_empty());
        s.query.set_text("[Cc]at");
        s.scan(&d);
        d.replace(&s.hits, "猫");
        assert_eq!(d.body(), "你好 猫 猫 cats\nCAT");
        d.key(super::super::Keysym::z, true, false, 1);
        assert_eq!(d.body(), "你好 Cat cat cats\nCAT")
    }
}
