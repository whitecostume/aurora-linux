//! A multi-line text document: editing, selection, undo and find.
//!
//! Pure state, no Wayland and no rendering, so every editing rule is unit
//! testable without a compositor. `aurora-editor` paints it and forwards keys.
//!
//! The model is a `Vec<String>` of lines plus a caret `(line, column)`.
//! Columns are **character indices**, not byte offsets, so a line of CJK text
//! moves one caret step per character and `column` never lands inside a UTF-8
//! sequence.
//!
//! Undo is snapshot based with a natural grouping: consecutive typed
//! characters collapse into one step, and anything else (a caret move, a
//! delete, a paste) ends the run. That is what a person expects from Ctrl+Z
//! after typing a sentence: the sentence disappears, not its last letter.

use crate::input::Clipboard;

/// How many undo steps are kept. Each step is one snapshot of the lines.
const HISTORY_LIMIT: usize = 200;

/// A position in the document. `line` indexes `lines`; `column` is a character
/// index within that line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// A caret movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
    PageUp(usize),
    PageDown(usize),
}

/// One find result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub line: usize,
    /// Inclusive character range within the line.
    pub start: usize,
    pub end: usize,
}

#[derive(Clone)]
struct Snapshot {
    lines: Vec<String>,
    cursor: Position,
}

pub struct Document {
    lines: Vec<String>,
    cursor: Position,
    /// The fixed end of the selection while the caret moves. `None` means no
    /// selection.
    anchor: Option<Position>,
    /// The file this document came from or was last saved to.
    path: Option<std::path::PathBuf>,
    /// True when the buffer differs from what is on disk.
    modified: bool,
    /// Whether the loaded text ended with a newline; preserved on save so an
    /// editor round trip does not rewrite every file's last byte.
    trailing_newline: bool,
    history: Vec<Snapshot>,
    future: Vec<Snapshot>,
    /// True while a run of typed characters is open: another character joins
    /// the same undo step.
    typing_run: bool,
    find_query: String,
    find_matches: Vec<Match>,
    find_current: Option<usize>,
}

impl Document {
    pub fn empty() -> Self {
        Self {
            lines: vec![String::new()],
            cursor: Position::default(),
            anchor: None,
            path: None,
            modified: false,
            trailing_newline: true,
            history: Vec::new(),
            future: Vec::new(),
            typing_run: false,
            find_query: String::new(),
            find_matches: Vec::new(),
            find_current: None,
        }
    }

    /// Load a document from text.
    pub fn from_text(text: &str) -> Self {
        let trailing_newline = text.ends_with('\n');
        // A trailing newline is a line terminator, not an empty last line.
        let body = text.strip_suffix('\n').unwrap_or(text);
        let mut lines: Vec<String> = body.split('\n').map(str::to_string).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        let mut document = Self::empty();
        document.lines = lines;
        document.trailing_newline = trailing_newline;
        document
    }

    /// Read a file. Non-UTF-8 content is an error the caller shows as-is.
    pub fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        let text = String::from_utf8(bytes)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "not UTF-8 text"))?;
        let mut document = Self::from_text(&text);
        document.path = Some(path.to_path_buf());
        document.modified = false;
        Ok(document)
    }

    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        if self.trailing_newline {
            text.push('\n');
        }
        text
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        let Some(path) = self.path.clone() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the document has no path; use save-as",
            ));
        };
        std::fs::write(&path, self.text())?;
        self.modified = false;
        Ok(())
    }

    /// Save under a new path (or the first path).
    pub fn save_as(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        self.path = Some(path.to_path_buf());
        self.save()
    }

    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// Remember a path without reading or writing it. Used when the editor is
    /// started with a file that does not exist yet: Ctrl+S then creates it.
    pub fn set_path(&mut self, path: &std::path::Path) {
        self.path = Some(path.to_path_buf());
    }

    pub fn modified(&self) -> bool {
        self.modified
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn line(&self, index: usize) -> &str {
        self.lines.get(index).map(String::as_str).unwrap_or("")
    }

    pub fn cursor(&self) -> Position {
        self.cursor
    }

    /// The selection as an ordered range, if any.
    pub fn selection(&self) -> Option<(Position, Position)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some(if anchor < self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        })
    }

    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.slice(start, end))
    }

    fn slice(&self, start: Position, end: Position) -> String {
        if start.line == end.line {
            let line = self.line(start.line);
            return line
                .chars()
                .skip(start.column)
                .take(end.column.saturating_sub(start.column))
                .collect();
        }
        let mut text = String::new();
        let first = self.line(start.line);
        text.extend(first.chars().skip(start.column));
        for line in start.line + 1..end.line {
            text.push('\n');
            text.push_str(self.line(line));
        }
        text.push('\n');
        let last = self.line(end.line);
        text.extend(last.chars().take(end.column));
        text
    }

    fn column_chars(&self, line: usize) -> usize {
        self.line(line).chars().count()
    }

    /// Clamp a position into the document.
    fn clamp(&self, position: Position) -> Position {
        let line = position.line.min(self.lines.len().saturating_sub(1));
        Position::new(line, position.column.min(self.column_chars(line)))
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            lines: self.lines.clone(),
            cursor: self.cursor,
        }
    }

    /// Record an undo step before a change. `coalesce` keeps a run of typed
    /// characters in one step.
    fn push_history(&mut self, coalesce: bool) {
        if coalesce && self.typing_run {
            return;
        }
        self.history.push(self.snapshot());
        if self.history.len() > HISTORY_LIMIT {
            self.history.remove(0);
        }
        self.future.clear();
        self.typing_run = coalesce;
    }

    /// End any typing run without editing (a caret move does this).
    pub fn break_typing_run(&mut self) {
        self.typing_run = false;
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.history.pop() else {
            return false;
        };
        self.future.push(self.snapshot());
        self.lines = snapshot.lines;
        self.cursor = self.clamp(snapshot.cursor);
        self.anchor = None;
        self.modified = true;
        self.typing_run = false;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.future.pop() else {
            return false;
        };
        self.history.push(self.snapshot());
        self.lines = snapshot.lines;
        self.cursor = self.clamp(snapshot.cursor);
        self.anchor = None;
        self.modified = true;
        self.typing_run = false;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Insert one character at the caret, replacing the selection.
    pub fn insert_char(&mut self, character: char) -> bool {
        if character.is_control() && character != '\t' {
            return false;
        }
        self.push_history(true);
        self.delete_selection();
        let byte = self.char_byte(self.cursor.line, self.cursor.column);
        self.lines[self.cursor.line].insert(byte, character);
        self.cursor.column += 1;
        self.modified = true;
        true
    }

    /// Insert a whole string, splitting on newlines. Used by paste and by the
    /// test hooks; `insert_char` keeps the typing-run grouping.
    pub fn insert_text(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.push_history(false);
        self.delete_selection();
        for (index, part) in text.split('\n').enumerate() {
            if index > 0 {
                self.split_line();
            }
            for character in part.chars() {
                if character.is_control() && character != '\t' {
                    continue;
                }
                let byte = self.char_byte(self.cursor.line, self.cursor.column);
                self.lines[self.cursor.line].insert(byte, character);
                self.cursor.column += 1;
            }
        }
        self.modified = true;
        true
    }

    /// Split the current line at the caret (Enter).
    pub fn newline(&mut self) -> bool {
        self.push_history(false);
        self.delete_selection();
        self.split_line();
        self.modified = true;
        true
    }

    fn split_line(&mut self) {
        let byte = self.char_byte(self.cursor.line, self.cursor.column);
        let tail = self.lines[self.cursor.line].split_off(byte);
        self.cursor.line += 1;
        self.cursor.column = 0;
        self.lines.insert(self.cursor.line, tail);
    }

    /// Delete the selection, or the character before the caret.
    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            self.modified = true;
            self.typing_run = false;
            return true;
        }
        if self.cursor.column > 0 {
            self.push_history(false);
            let end = self.char_byte(self.cursor.line, self.cursor.column);
            let start = self.char_byte(self.cursor.line, self.cursor.column - 1);
            self.lines[self.cursor.line].replace_range(start..end, "");
            self.cursor.column -= 1;
            self.modified = true;
            return true;
        }
        if self.cursor.line == 0 {
            return false;
        }
        self.push_history(false);
        let line = self.cursor.line;
        let previous_len = self.column_chars(line - 1);
        let tail = self.lines.remove(line);
        self.lines[line - 1].push_str(&tail);
        self.cursor = Position::new(line - 1, previous_len);
        self.modified = true;
        true
    }

    /// Delete the selection, or the character after the caret.
    pub fn delete_forward(&mut self) -> bool {
        if self.delete_selection() {
            self.modified = true;
            self.typing_run = false;
            return true;
        }
        let line_chars = self.column_chars(self.cursor.line);
        if self.cursor.column < line_chars {
            self.push_history(false);
            let start = self.char_byte(self.cursor.line, self.cursor.column);
            let end = self.char_byte(self.cursor.line, self.cursor.column + 1);
            self.lines[self.cursor.line].replace_range(start..end, "");
            self.modified = true;
            return true;
        }
        if self.cursor.line + 1 >= self.lines.len() {
            return false;
        }
        self.push_history(false);
        let next = self.lines.remove(self.cursor.line + 1);
        self.lines[self.cursor.line].push_str(&next);
        self.modified = true;
        true
    }

    /// Delete the selection (the delete path shared by every edit). Returns
    /// true when there was one.
    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection() else {
            self.anchor = None;
            return false;
        };
        if start.line == end.line {
            let line = &mut self.lines[start.line];
            let start_byte = char_byte(line, start.column);
            let end_byte = char_byte(line, end.column);
            line.replace_range(start_byte..end_byte, "");
        } else {
            // Keep the head of the first line and the tail of the last, then
            // drop everything between. `truncate` already removes the lines
            // after the first, so no second drain is needed (and a drain by the
            // old index range would be out of bounds).
            let tail: String = self.lines[end.line].chars().skip(end.column).collect();
            self.lines.truncate(start.line + 1);
            let first = &mut self.lines[start.line];
            let start_byte = char_byte(first, start.column);
            first.truncate(start_byte);
            first.push_str(&tail);
        }
        self.cursor = start;
        self.anchor = None;
        true
    }

    /// Byte offset of a character index within a line.
    fn char_byte(&self, line: usize, column: usize) -> usize {
        char_byte(&self.lines[line], column)
    }

    /// Move the caret. With `extend` (Shift) the selection anchor is kept.
    pub fn move_caret(&mut self, movement: Move, extend: bool) {
        self.break_typing_run();
        let target = match movement {
            Move::Left => self.left(),
            Move::Right => self.right(),
            Move::Up => self.vertical(-1),
            Move::Down => self.vertical(1),
            Move::WordLeft => self.word_left(),
            Move::WordRight => self.word_right(),
            Move::LineStart => Position::new(self.cursor.line, 0),
            Move::LineEnd => Position::new(self.cursor.line, self.column_chars(self.cursor.line)),
            Move::DocumentStart => Position::default(),
            Move::DocumentEnd => {
                let line = self.lines.len().saturating_sub(1);
                Position::new(line, self.column_chars(line))
            }
            Move::PageUp(page) => self.vertical(-(page as isize)),
            Move::PageDown(page) => self.vertical(page as isize),
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = self.clamp(target);
    }

    fn left(&self) -> Position {
        if self.cursor.column > 0 {
            Position::new(self.cursor.line, self.cursor.column - 1)
        } else if self.cursor.line > 0 {
            let line = self.cursor.line - 1;
            Position::new(line, self.column_chars(line))
        } else {
            self.cursor
        }
    }

    fn right(&self) -> Position {
        let line_chars = self.column_chars(self.cursor.line);
        if self.cursor.column < line_chars {
            Position::new(self.cursor.line, self.cursor.column + 1)
        } else if self.cursor.line + 1 < self.lines.len() {
            Position::new(self.cursor.line + 1, 0)
        } else {
            self.cursor
        }
    }

    fn vertical(&self, delta: isize) -> Position {
        let line = (self.cursor.line as isize + delta)
            .clamp(0, self.lines.len().saturating_sub(1) as isize) as usize;
        Position::new(line, self.cursor.column.min(self.column_chars(line)))
    }

    fn word_left(&self) -> Position {
        let chars: Vec<char> = self.line(self.cursor.line).chars().collect();
        let mut column = self.cursor.column;
        if column == 0 {
            return self.left();
        }
        while column > 0 && !chars[column - 1].is_alphanumeric() {
            column -= 1;
        }
        while column > 0 && chars[column - 1].is_alphanumeric() {
            column -= 1;
        }
        Position::new(self.cursor.line, column)
    }

    fn word_right(&self) -> Position {
        let chars: Vec<char> = self.line(self.cursor.line).chars().collect();
        let mut column = self.cursor.column;
        while column < chars.len() && !chars[column].is_alphanumeric() {
            column += 1;
        }
        while column < chars.len() && chars[column].is_alphanumeric() {
            column += 1;
        }
        Position::new(self.cursor.line, column)
    }

    /// Set the caret directly (pointer click). `extend` keeps the anchor.
    pub fn set_caret(&mut self, position: Position, extend: bool) {
        self.break_typing_run();
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = Some(position);
        }
        self.cursor = self.clamp(position);
    }

    pub fn select_all(&mut self) {
        self.break_typing_run();
        let last = self.lines.len().saturating_sub(1);
        self.anchor = Some(Position::default());
        self.cursor = Position::new(last, self.column_chars(last));
    }

    pub fn copy<C: Clipboard>(&self, clipboard: &mut C) -> Option<String> {
        let text = self.selected_text()?;
        clipboard.set(&text);
        Some(text)
    }

    pub fn cut<C: Clipboard>(&mut self, clipboard: &mut C) -> Option<String> {
        let text = self.selected_text()?;
        clipboard.set(&text);
        self.push_history(false);
        self.delete_selection();
        self.modified = true;
        Some(text)
    }

    pub fn paste<C: Clipboard>(&mut self, clipboard: &mut C) -> bool {
        let Some(text) = clipboard.get() else {
            return false;
        };
        self.insert_text(&text)
    }

    /// Replace the whole buffer (open a file into this window). Clears history.
    pub fn reset(&mut self, text: &str) {
        let mut document = Self::from_text(text);
        std::mem::swap(&mut self.lines, &mut document.lines);
        std::mem::swap(&mut self.trailing_newline, &mut document.trailing_newline);
        self.cursor = Position::default();
        self.anchor = None;
        self.history.clear();
        self.future.clear();
        self.typing_run = false;
        self.modified = false;
        self.find_query.clear();
        self.find_matches.clear();
        self.find_current = None;
    }

    // ---- find ----------------------------------------------------------

    pub fn set_find_query(&mut self, query: &str) {
        self.find_query = query.to_string();
        self.find_matches = self.compute_matches(&self.find_query);
        self.find_current = if self.find_matches.is_empty() {
            None
        } else {
            Some(0)
        };
    }

    pub fn find_query(&self) -> &str {
        &self.find_query
    }

    pub fn find_matches(&self) -> &[Match] {
        &self.find_matches
    }

    pub fn find_current(&self) -> Option<usize> {
        self.find_current
    }

    /// Case-insensitive substring search over every line.
    fn compute_matches(&self, query: &str) -> Vec<Match> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle: Vec<char> = query.to_lowercase().chars().collect();
        let mut matches = Vec::new();
        for (line_index, line) in self.lines.iter().enumerate() {
            let haystack: Vec<char> = line.to_lowercase().chars().collect();
            if needle.len() > haystack.len() {
                continue;
            }
            for start in 0..=haystack.len() - needle.len() {
                if haystack[start..start + needle.len()] == needle[..] {
                    matches.push(Match {
                        line: line_index,
                        start,
                        end: start + needle.len(),
                    });
                }
            }
        }
        matches
    }

    /// Move to the next (or previous) match and select it. Returns false when
    /// there is no match.
    pub fn find_next(&mut self, forward: bool) -> bool {
        if self.find_matches.is_empty() {
            return false;
        }
        let count = self.find_matches.len();
        let current = self.find_current.unwrap_or(0);
        let next = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        self.find_current = Some(next);
        let found = self.find_matches[next].clone();
        self.anchor = Some(Position::new(found.line, found.start));
        self.cursor = Position::new(found.line, found.end);
        self.break_typing_run();
        true
    }

    /// Recompute matches after an edit so the highlight follows the text.
    pub fn refresh_find(&mut self) {
        if self.find_query.is_empty() {
            self.find_matches.clear();
            self.find_current = None;
            return;
        }
        self.find_matches = self.compute_matches(&self.find_query);
        if self.find_matches.is_empty() {
            self.find_current = None;
        } else if self
            .find_current
            .is_none_or(|index| index >= self.find_matches.len())
        {
            self.find_current = Some(0);
        }
    }

    /// The caret's 1-based line and column, for the status bar.
    pub fn caret_line_column(&self) -> (usize, usize) {
        (self.cursor.line + 1, self.cursor.column + 1)
    }
}

/// Byte offset of character index `column` in `line`.
fn char_byte(line: &str, column: usize) -> usize {
    line.char_indices()
        .nth(column)
        .map(|(byte, _)| byte)
        .unwrap_or(line.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::MemoryClipboard;

    fn doc(text: &str) -> Document {
        Document::from_text(text)
    }

    #[test]
    fn text_round_trips_and_preserves_the_trailing_newline() {
        let with_newline = doc("one\ntwo\n");
        assert_eq!(with_newline.lines(), ["one", "two"]);
        assert_eq!(with_newline.text(), "one\ntwo\n");

        let mut without = doc("one\ntwo");
        assert_eq!(without.text(), "one\ntwo");
        without.move_caret(Move::DocumentEnd, false);
        assert!(without.insert_text("!"));
        assert_eq!(without.text(), "one\ntwo!");

        // A file of one empty line is not two lines.
        let empty = doc("");
        assert_eq!(empty.line_count(), 1);
        assert_eq!(empty.line(0), "");
    }

    #[test]
    fn typing_inserts_at_the_caret_and_splits_on_newline() {
        let mut document = doc("");
        for character in "hello".chars() {
            assert!(document.insert_char(character));
        }
        assert_eq!(document.line(0), "hello");
        assert_eq!(document.cursor(), Position::new(0, 5));
        document.newline();
        document.insert_text("world");
        assert_eq!(document.lines(), ["hello", "world"]);
        assert_eq!(document.cursor(), Position::new(1, 5));
        assert!(document.modified());
    }

    #[test]
    fn backspace_joins_lines_and_delete_forward_joins_the_next() {
        let mut document = doc("abc\ndef");
        document.set_caret(Position::new(1, 0), false);
        assert!(document.backspace());
        assert_eq!(document.lines(), ["abcdef"]);
        assert_eq!(document.cursor(), Position::new(0, 3));

        // Delete-forward at a line end pulls the next line up.
        let mut document = doc("abc\ndef");
        document.set_caret(Position::new(0, 3), false);
        assert!(document.delete_forward());
        assert_eq!(document.lines(), ["abcdef"]);
        assert_eq!(document.cursor(), Position::new(0, 3));

        // At the very end of the document there is nothing to delete.
        document.move_caret(Move::DocumentEnd, false);
        assert!(!document.delete_forward());
    }

    #[test]
    fn vertical_movement_keeps_the_column_and_clamps_short_lines() {
        let mut document = doc("long line\nshort\nx");
        document.set_caret(Position::new(0, 8), false);
        document.move_caret(Move::Down, false);
        assert_eq!(document.cursor(), Position::new(1, 5), "clamped to 'short'");
        document.move_caret(Move::Down, false);
        assert_eq!(document.cursor(), Position::new(2, 1));
        document.move_caret(Move::Up, false);
        assert_eq!(document.cursor(), Position::new(1, 1));
    }

    #[test]
    fn left_and_right_cross_line_boundaries() {
        let mut document = doc("ab\ncd");
        document.set_caret(Position::new(0, 0), false);
        document.move_caret(Move::Left, false);
        assert_eq!(document.cursor(), Position::new(0, 0), "at the very start");
        document.set_caret(Position::new(0, 2), false);
        document.move_caret(Move::Right, false);
        assert_eq!(
            document.cursor(),
            Position::new(1, 0),
            "wraps to the next line"
        );
        document.set_caret(Position::new(1, 0), false);
        document.move_caret(Move::Left, false);
        assert_eq!(document.cursor(), Position::new(0, 2), "wraps back");
    }

    #[test]
    fn selection_spans_lines_and_typing_replaces_it() {
        let mut document = doc("hello\nworld");
        document.set_caret(Position::new(0, 2), false);
        document.move_caret(Move::DocumentEnd, true);
        assert_eq!(document.selected_text().as_deref(), Some("llo\nworld"));
        document.insert_char('X');
        assert_eq!(document.lines(), ["heX"]);
        assert_eq!(document.cursor(), Position::new(0, 3));
        assert!(!document.has_selection());
    }

    #[test]
    fn shift_movement_extends_and_collapses_the_selection() {
        let mut document = doc("abcdef");
        document.set_caret(Position::new(0, 1), false);
        document.move_caret(Move::Right, true);
        document.move_caret(Move::Right, true);
        assert_eq!(document.selected_text().as_deref(), Some("bc"));
        document.move_caret(Move::Left, true);
        assert_eq!(document.selected_text().as_deref(), Some("b"));
        document.move_caret(Move::Left, true);
        assert_eq!(document.selection(), None, "crossing the anchor clears it");
        document.move_caret(Move::Right, false);
        assert_eq!(document.selection(), None, "plain movement drops it");
    }

    #[test]
    fn word_movement_skips_punctuation() {
        let mut document = doc("one two-three");
        document.set_caret(Position::new(0, 13), false);
        document.move_caret(Move::WordLeft, false);
        assert_eq!(document.cursor().column, 8);
        document.move_caret(Move::WordLeft, false);
        assert_eq!(document.cursor().column, 4);
        document.move_caret(Move::WordRight, false);
        assert_eq!(document.cursor().column, 7);
    }

    #[test]
    fn a_run_of_typed_characters_undoes_as_one_step() {
        let mut document = doc("");
        for character in "abc".chars() {
            document.insert_char(character);
        }
        document.insert_char('!');
        assert_eq!(document.line(0), "abc!");
        assert!(document.undo());
        assert_eq!(document.line(0), "", "the whole run is one undo step");
        assert!(!document.undo());
        assert!(document.redo());
        assert_eq!(document.line(0), "abc!");
    }

    #[test]
    fn a_caret_move_ends_the_typing_run() {
        let mut document = doc("");
        document.insert_char('a');
        document.insert_char('b');
        document.move_caret(Move::Left, false);
        document.move_caret(Move::Right, false);
        document.insert_char('c');
        // Two steps: the "ab" run and the "c" after the move.
        assert!(document.undo());
        assert_eq!(document.line(0), "ab");
        assert!(document.undo());
        assert_eq!(document.line(0), "");
    }

    #[test]
    fn undo_and_redo_cover_deletes_and_pastes() {
        let mut document = doc("abc");
        document.set_caret(Position::new(0, 3), false);
        document.backspace();
        assert_eq!(document.line(0), "ab");
        assert!(document.undo());
        assert_eq!(document.line(0), "abc");
        assert!(document.redo());
        assert_eq!(document.line(0), "ab");
        assert!(!document.can_redo() || document.redo());

        let mut clipboard = MemoryClipboard::new();
        clipboard.set("XY");
        document.paste(&mut clipboard);
        assert_eq!(document.line(0), "abXY");
        assert!(document.undo());
        assert_eq!(document.line(0), "ab");
    }

    #[test]
    fn copy_cut_and_paste_use_the_clipboard() {
        let mut clipboard = MemoryClipboard::new();
        let mut document = doc("hello world");
        document.set_caret(Position::new(0, 6), false);
        document.move_caret(Move::LineEnd, true);
        assert_eq!(document.copy(&mut clipboard).as_deref(), Some("world"));
        assert_eq!(document.line(0), "hello world", "copy does not edit");

        assert_eq!(document.cut(&mut clipboard).as_deref(), Some("world"));
        assert_eq!(document.line(0), "hello ");
        document.set_caret(Position::new(0, 0), false);
        assert!(document.paste(&mut clipboard));
        assert_eq!(document.line(0), "worldhello ");
    }

    #[test]
    fn unicode_columns_are_characters_not_bytes() {
        let mut document = doc("你好世界");
        document.set_caret(Position::new(0, 2), false);
        assert!(document.insert_char('X'));
        assert_eq!(document.line(0), "你好X世界");
        assert_eq!(document.cursor().column, 3);
        assert!(document.backspace());
        assert_eq!(document.line(0), "你好世界");
        assert_eq!(document.selected_text(), None);
        // Joining lines with CJK content keeps the caret on a character edge.
        let mut document = doc("你好\nworld");
        document.set_caret(Position::new(1, 0), false);
        document.backspace();
        assert_eq!(document.lines(), ["你好world"]);
        assert_eq!(document.cursor(), Position::new(0, 2));
    }

    #[test]
    fn find_is_case_insensitive_and_wraps() {
        let mut document = doc("Alpha beta\nalpha gamma\nalpha");
        document.set_find_query("ALPHA");
        assert_eq!(document.find_matches().len(), 3);
        assert_eq!(document.find_current(), Some(0));
        assert!(document.find_next(true));
        assert_eq!(document.find_matches()[1].line, 1);
        assert_eq!(document.selected_text().as_deref(), Some("alpha"));
        assert!(document.find_next(true));
        assert!(document.find_next(true), "wraps to the first match");
        assert_eq!(document.find_current(), Some(0));
        assert!(document.find_next(false));
        assert_eq!(document.find_current(), Some(2));
    }

    #[test]
    fn find_results_follow_edits() {
        let mut document = doc("one\ntwo");
        document.set_find_query("two");
        assert_eq!(document.find_matches().len(), 1);
        document.set_caret(Position::new(1, 3), false);
        document.backspace();
        document.refresh_find();
        assert_eq!(
            document.find_matches().len(),
            0,
            "the text no longer matches"
        );
        assert_eq!(document.find_current(), None);
    }

    #[test]
    fn an_empty_query_matches_nothing() {
        let mut document = doc("anything");
        document.set_find_query("");
        assert!(document.find_matches().is_empty());
        assert!(!document.find_next(true));
    }

    #[test]
    fn save_writes_the_file_and_clears_modified() {
        let dir = std::env::temp_dir().join(format!(
            "aurora-editor-doc-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.txt");
        std::fs::write(&path, "hello\n").unwrap();

        let mut document = Document::open(&path).unwrap();
        assert!(!document.modified());
        document.set_caret(Position::new(0, 5), false);
        document.insert_text("!");
        assert!(document.modified());
        document.save().unwrap();
        assert!(!document.modified());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello!\n");

        let saved_as = dir.join("copy.txt");
        document.save_as(&saved_as).unwrap();
        assert_eq!(document.path(), Some(saved_as.as_path()));
        assert_eq!(std::fs::read_to_string(&saved_as).unwrap(), "hello!\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_a_pathless_document_needs_save_as() {
        let mut document = doc("x");
        assert!(document.save().is_err());
    }

    #[test]
    fn reset_drops_history_and_marks_clean() {
        let mut document = doc("a");
        document.insert_text("b");
        assert!(document.can_undo());
        document.reset("fresh\n");
        assert_eq!(document.text(), "fresh\n");
        assert!(!document.can_undo());
        assert!(!document.modified());
        assert_eq!(document.cursor(), Position::default());
    }

    #[test]
    fn caret_line_column_is_one_based() {
        let mut document = doc("ab\ncd");
        document.set_caret(Position::new(1, 1), false);
        assert_eq!(document.caret_line_column(), (2, 2));
    }
}
