//! Persistent Rope snapshots keep undo proportional to the edited chunks.
use super::Keysym;
use ropey::Rope;
use std::ops::Range;

#[derive(Clone, Default)]
struct Snapshot {
    body: Rope,
    anchor: usize,
    caret: usize,
    revision: u64,
}
#[derive(Default)]
pub struct Document {
    state: Snapshot,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    serial: u64,
    saved: u64,
    typing: bool,
}
impl Document {
    pub fn from_text(text: &str) -> Self {
        Self {
            state: Snapshot {
                body: Rope::from_str(text),
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub fn body(&self) -> &Rope {
        &self.state.body
    }
    pub fn len(&self) -> usize {
        self.body().len_chars()
    }
    pub fn lines(&self) -> usize {
        self.body().len_lines()
    }
    pub fn start(&self, row: usize) -> usize {
        self.body().line_to_char(row.min(self.lines()))
    }
    pub fn end(&self, row: usize) -> usize {
        self.start(row + 1) - usize::from(row + 1 < self.lines())
    }
    pub fn row(&self) -> usize {
        self.body().char_to_line(self.caret())
    }
    pub fn column(&self) -> usize {
        self.caret() - self.start(self.row())
    }
    pub fn caret(&self) -> usize {
        self.state.caret
    }
    pub fn selection(&self) -> Range<usize> {
        let (a, b) = (self.state.anchor, self.caret());
        a.min(b)..a.max(b)
    }
    pub fn selected(&self) -> Option<String> {
        let r = self.selection();
        (!r.is_empty()).then(|| self.body().slice(r).to_string())
    }
    pub fn modified(&self) -> bool {
        self.saved != self.state.revision
    }
    pub fn revision(&self) -> u64 {
        self.state.revision
    }
    pub fn mark_saved(&mut self) {
        self.saved = self.state.revision;
        self.typing = false
    }
    pub fn select(&mut self, r: Range<usize>) {
        self.set(r.start, false);
        self.set(r.end, true)
    }
    pub fn set(&mut self, pos: usize, extend: bool) {
        self.typing = false;
        self.state.caret = pos.min(self.len());
        if !extend {
            self.state.anchor = self.caret()
        }
    }
    pub fn jump(&mut self, row: usize, col: usize) {
        let row = row.min(self.lines() - 1);
        self.set(
            self.start(row).saturating_add(col).min(self.end(row)),
            false,
        )
    }
    fn checkpoint(&mut self, typing: bool) {
        if !(typing && self.typing) {
            if self.undo.len() == 256 {
                self.undo.remove(0);
            }
            self.undo.push(self.state.clone());
        }
        self.redo.clear();
        self.serial += 1;
        self.state.revision = self.serial;
        self.typing = typing;
    }
    pub fn replace(&mut self, ranges: &[Range<usize>], value: &str) {
        if ranges.is_empty() {
            return;
        }
        self.checkpoint(false);
        for range in ranges.iter().rev() {
            self.state.body.remove(range.clone());
            if !value.is_empty() {
                self.state.body.insert(range.start, value)
            }
        }
        self.set(ranges[0].start + value.chars().count(), false);
    }
    pub fn insert(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let r = self.selection();
        if !r.is_empty() || text.contains('\n') {
            self.replace(&[r], text);
            return;
        }
        self.checkpoint(text.chars().count() == 1);
        self.state.body.insert(r.start, text);
        self.state.caret += text.chars().count();
        self.state.anchor = self.caret();
    }
    fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(old) = from.pop() {
            to.push(std::mem::replace(&mut self.state, old));
            self.typing = false
        }
    }
    fn word(&self, forward: bool) -> usize {
        let mut i = self.caret();
        let mut chars = self.body().chars_at(i);
        let mut seen = false;
        while let Some(c) = if forward { chars.next() } else { chars.prev() } {
            if c.is_whitespace() && seen {
                break;
            }
            seen |= !c.is_whitespace();
            if forward { i += 1 } else { i -= 1 }
        }
        i
    }
    pub fn key(&mut self, key: Keysym, ctrl: bool, shift: bool, page: usize) -> bool {
        let i = self.caret();
        let row = self.row();
        let sel = self.selection();
        let dest = match key {
            Keysym::a if ctrl => {
                self.select(0..self.len());
                return true;
            }
            Keysym::Z | Keysym::z | Keysym::y if ctrl => {
                self.history(shift || key == Keysym::y);
                return true;
            }
            Keysym::Home => {
                if ctrl {
                    0
                } else {
                    self.start(row)
                }
            }
            Keysym::End => {
                if ctrl {
                    self.len()
                } else {
                    self.end(row)
                }
            }
            Keysym::Left | Keysym::Right if ctrl => self.word(key == Keysym::Right),
            Keysym::Left => {
                if !shift && !sel.is_empty() {
                    sel.start
                } else {
                    i.saturating_sub(1)
                }
            }
            Keysym::Right => {
                if !shift && !sel.is_empty() {
                    sel.end
                } else {
                    i + 1
                }
            }
            Keysym::Up | Keysym::Down | Keysym::Page_Up | Keysym::Page_Down => {
                let d = if matches!(key, Keysym::Page_Up | Keysym::Page_Down) {
                    page.max(1)
                } else {
                    1
                };
                let to = if matches!(key, Keysym::Up | Keysym::Page_Up) {
                    row.saturating_sub(d)
                } else {
                    (row + d).min(self.lines() - 1)
                };
                (self.start(to) + self.column()).min(self.end(to))
            }
            Keysym::BackSpace | Keysym::Delete => {
                let r = if !sel.is_empty() {
                    sel
                } else if key == Keysym::BackSpace {
                    i.saturating_sub(1)..i
                } else {
                    i..(i + 1).min(self.len())
                };
                if !r.is_empty() {
                    self.replace(&[r], "")
                }
                return true;
            }
            _ => return false,
        };
        self.set(dest, shift);
        true
    }
    pub fn newline(&mut self, step: &str, code: bool) {
        if !code {
            self.insert("\n");
            return;
        }
        let i = self.selection().start;
        let indent: String = self
            .body()
            .slice(self.start(self.body().char_to_line(i))..i)
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        let before = self.body().get_char(i.wrapping_sub(1));
        let open = matches!(before, Some('{' | '(' | '['));
        let mut text = format!("\n{indent}");
        if open {
            text.push_str(step)
        }
        let at = i + text.chars().count();
        if open && self.body().get_char(self.selection().end) == before.and_then(pair) {
            text.push('\n');
            text.push_str(&indent)
        }
        self.insert(&text);
        self.set(at, false)
    }
    pub fn type_text(&mut self, text: &str, code: bool) {
        if code && text.len() == 1 {
            let c = text.as_bytes()[0] as char;
            if let Some(close) = pair(c) {
                let r = self.selection();
                let selected = self.body().slice(r.clone());
                let value = format!("{c}{selected}{close}");
                self.replace(std::slice::from_ref(&r), &value);
                self.select(r.start + 1..r.end + 1);
                return;
            }
            if ")]}".contains(c)
                && self.body().get_char(self.caret()) == Some(c)
                && self.selection().is_empty()
            {
                self.set(self.caret() + 1, false);
                return;
            }
        }
        self.insert(text)
    }
    pub fn move_line(&mut self, up: bool) {
        let row = self.row();
        let col = self.column();
        if up && row == 0 || !up && row + 1 == self.lines() {
            return;
        }
        let first = row - usize::from(up);
        let (a, b) = (self.start(first), self.end(first + 1));
        let value = format!(
            "{}\n{}",
            self.body().slice(self.start(first + 1)..b),
            self.body().slice(a..self.end(first))
        );
        self.replace(std::slice::from_ref(&(a..b)), &value);
        self.jump(first + usize::from(!up), col)
    }
    pub fn comment(&mut self, prefix: &str) {
        let row = self.row();
        let col = self.column();
        let start = self.start(row);
        let skip = self
            .body()
            .slice(start..self.end(row))
            .chars()
            .take_while(|c| c.is_whitespace())
            .count();
        let i = start + skip;
        if self
            .body()
            .slice(i..)
            .chars()
            .take(prefix.len())
            .eq(prefix.chars())
        {
            self.replace(std::slice::from_ref(&(i..i + prefix.len())), "");
            self.jump(row, col.saturating_sub(prefix.len()));
        } else {
            self.replace(std::slice::from_ref(&(i..i)), prefix);
            self.jump(row, col + prefix.len());
        }
    }
    pub fn brackets(&self) -> Option<(usize, usize)> {
        let pos = self
            .caret()
            .checked_sub(1)
            .filter(|&i| "()[]{}".contains(self.body().char(i)))
            .unwrap_or(self.caret());
        let c = self.body().get_char(pos)?;
        let (other, forward) = match pair(c) {
            Some(p) => (p, true),
            None => (
                match c {
                    ')' => '(',
                    ']' => '[',
                    '}' => '{',
                    _ => return None,
                },
                false,
            ),
        };
        let mut chars = self.body().chars_at(if forward { pos + 1 } else { pos });
        let mut depth = 1;
        for distance in 1..=8192 {
            let ch = if forward {
                chars.next()?
            } else {
                chars.prev()?
            };
            if ch == c {
                depth += 1
            } else if ch == other {
                depth -= 1
            }
            if depth == 0 {
                return Some((
                    pos,
                    if forward {
                        pos + distance
                    } else {
                        pos - distance
                    },
                ));
            }
        }
        None
    }
}
fn pair(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_undo_keeps_save_boundary() {
        let mut d = Document::from_text("你好\n");
        d.jump(0, 2);
        d.insert("a");
        d.mark_saved();
        d.insert("b");
        d.insert("c");
        d.history(false);
        assert!(!d.modified());
        assert_eq!(d.body(), "你好a\n");
        d.history(false);
        assert!(d.modified());
    }
    #[test]
    fn pairs_and_lines() {
        let mut d = Document::from_text("fn\n  ");
        d.jump(1, 2);
        d.type_text("{", true);
        assert_eq!(d.brackets(), Some((5, 6)));
        d.newline("  ", true);
        assert_eq!(d.body(), "fn\n  {\n    \n  }");
        d.move_line(true);
        assert_eq!(d.row(), 1);
        d.comment("// ");
        d.comment("// ");
        assert_eq!(d.body(), "fn\n    \n  {\n  }");
    }
}
