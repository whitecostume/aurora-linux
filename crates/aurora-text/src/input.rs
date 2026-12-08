//! A small single-line text input: caret, selection and clipboard editing.
//!
//! This is pure state with no Wayland or rendering dependency, so every
//! editing rule (selection anchoring, word jumps, masking, filtering, limits)
//! is unit-testable without a compositor. `aurora_text::draw_text_input` and
//! `TextRenderer::measure_input` paint it, and the host app forwards keys,
//! pointer events and a `Clipboard` implementation.
//!
//! Indices are character indices, not byte offsets: a password made of
//! multi-byte characters must mask and move one caret step per character.

use std::borrow::Cow;

/// Which characters a field accepts. A rejected character never reaches the
/// buffer and never moves the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharFilter {
    /// Anything printable (spaces allowed).
    Any,
    /// ASCII letters and digits, no spaces or punctuation.
    Alphanumeric,
    /// Account names: lowercase letters, digits, `_` and `-`.
    Account,
    /// ASCII graphic characters (no space, no control).
    Graphic,
}

impl CharFilter {
    pub fn accepts(self, character: char) -> bool {
        match self {
            Self::Any => !character.is_control(),
            Self::Alphanumeric => character.is_ascii_alphanumeric(),
            // Account names are stored lower-case; `TextInput::with_lowercase`
            // performs the folding so pasted text is normalised too.
            Self::Account => {
                character.is_ascii_alphanumeric() || character == '_' || character == '-'
            }
            Self::Graphic => character.is_ascii_graphic(),
        }
    }
}

/// A caret movement. `extend` (Shift) turns a move into a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

/// Clipboard access. The host implements this with its Wayland data device;
/// tests use an in-memory implementation.
pub trait Clipboard {
    /// Publish `text` as the session selection (Ctrl+C).
    fn set(&mut self, text: &str);
    /// The current selection, if any (Ctrl+V). Reading may be asynchronous in
    /// a real implementation, in which case it returns `None` now and the host
    /// feeds the text back through `paste` when it arrives.
    fn get(&mut self) -> Option<String>;
}

/// An in-memory clipboard, useful for hosts without a data device and for
/// tests.
#[derive(Debug, Default)]
pub struct MemoryClipboard {
    contents: Option<String>,
}

impl MemoryClipboard {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Clipboard for MemoryClipboard {
    fn set(&mut self, text: &str) {
        self.contents = Some(text.to_string());
    }

    fn get(&mut self) -> Option<String> {
        self.contents.clone()
    }
}

/// How long the caret stays on (and off) while idle, in milliseconds.
pub const CARET_BLINK_MS: u64 = 530;

#[derive(Debug, Clone)]
pub struct TextInput {
    text: String,
    /// Caret position in characters.
    cursor: usize,
    /// Fixed end of the selection while the caret moves. `None` means no
    /// selection.
    anchor: Option<usize>,
    max_chars: usize,
    filter: CharFilter,
    masked: bool,
    /// Fold accepted letters to lower case (account names, hostnames).
    lowercase: bool,
    /// Characters the field refuses even when the filter would accept them
    /// (a password may contain any printable byte except `:`, which would
    /// corrupt the passwd record).
    rejected: Vec<char>,
    /// Time since the last edit or caret move. Resets the blink so the caret
    /// is solid while the user is typing.
    idle_ms: u64,
    /// Horizontal scroll in logical pixels, maintained by the renderer.
    scroll: f32,
}

impl TextInput {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: None,
            max_chars: usize::MAX,
            filter: CharFilter::Any,
            masked: false,
            lowercase: false,
            rejected: Vec::new(),
            idle_ms: 0,
            scroll: 0.0,
        }
    }

    /// Refuse one character even when the filter would accept it.
    pub fn reject_char(mut self, character: char) -> Self {
        if !self.rejected.contains(&character) {
            self.rejected.push(character);
        }
        self
    }

    fn accepts(&self, character: char) -> bool {
        self.filter.accepts(character) && !self.rejected.contains(&character)
    }

    pub fn with_filter(mut self, filter: CharFilter) -> Self {
        self.filter = filter;
        self
    }

    pub fn with_lowercase(mut self, lowercase: bool) -> Self {
        self.lowercase = lowercase;
        self
    }

    pub fn with_max_chars(mut self, max_chars: usize) -> Self {
        self.max_chars = max_chars;
        self
    }

    pub fn with_masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn masked(&self) -> bool {
        self.masked
    }

    /// Replace the whole value and put the caret at the end.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        if self.len() > self.max_chars {
            self.text = self.text.chars().take(self.max_chars).collect();
        }
        self.cursor = self.len();
        self.anchor = None;
        self.idle_ms = 0;
        self.scroll = 0.0;
    }

    /// Drop the value and the selection (the "clear after submit" path).
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
        self.idle_ms = 0;
        self.scroll = 0.0;
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Sorted selection as a character range.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            None
        } else if anchor < self.cursor {
            Some((anchor, self.cursor))
        } else {
            Some((self.cursor, anchor))
        }
    }

    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.text.chars().skip(start).take(end - start).collect())
    }

    /// The text a renderer should show: dots when masked.
    pub fn display_text(&self) -> Cow<'_, str> {
        if self.masked {
            Cow::Owned("•".repeat(self.len()))
        } else {
            Cow::Borrowed(&self.text)
        }
    }

    /// Time bookkeeping for the caret. Call once per event-loop tick with the
    /// elapsed milliseconds.
    pub fn tick(&mut self, elapsed_ms: u64) {
        self.idle_ms = self.idle_ms.saturating_add(elapsed_ms);
    }

    pub fn caret_visible(&self) -> bool {
        (self.idle_ms / CARET_BLINK_MS).is_multiple_of(2)
    }

    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// The renderer records how far it scrolled, so a later key press can keep
    /// the caret in view.
    pub fn set_scroll(&mut self, scroll: f32) {
        self.scroll = scroll.max(0.0);
    }

    fn char_to_byte(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(self.text.len())
    }

    /// Insert one character at the caret, replacing the selection. Returns
    /// true when the value changed.
    pub fn insert(&mut self, character: char) -> bool {
        if !self.accepts(character) {
            return false;
        }
        let character = self.normalize(character);
        if self.len() >= self.max_chars && !self.has_selection() {
            return false;
        }
        self.collapse_selection();
        let byte = self.char_to_byte(self.cursor);
        self.text.insert(byte, character);
        self.cursor += 1;
        self.idle_ms = 0;
        true
    }

    fn normalize(&self, character: char) -> char {
        if self.lowercase {
            character.to_ascii_lowercase()
        } else {
            character
        }
    }

    /// Insert a run of text (paste). Returns true when the value changed.
    ///
    /// Control characters are dropped, not treated as a failure: a pasted
    /// newline from a terminal should not block the rest of the line.
    pub fn insert_str(&mut self, text: &str) -> bool {
        let mut changed = false;
        let chars: Vec<char> = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        if chars.is_empty() {
            return false;
        }
        self.collapse_selection();
        for character in chars {
            if !self.accepts(character) {
                continue;
            }
            let character = self.normalize(character);
            if self.len() >= self.max_chars {
                break;
            }
            let byte = self.char_to_byte(self.cursor);
            self.text.insert(byte, character);
            self.cursor += 1;
            changed = true;
        }
        if changed {
            self.idle_ms = 0;
        }
        changed
    }

    /// Delete the selection, or the character before the caret.
    pub fn backspace(&mut self) -> bool {
        if self.collapse_selection() {
            self.idle_ms = 0;
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let start = self.char_to_byte(self.cursor - 1);
        let end = self.char_to_byte(self.cursor);
        self.text.replace_range(start..end, "");
        self.cursor -= 1;
        self.idle_ms = 0;
        true
    }

    /// Delete the selection, or the character after the caret.
    pub fn delete_forward(&mut self) -> bool {
        if self.collapse_selection() {
            self.idle_ms = 0;
            return true;
        }
        if self.cursor >= self.len() {
            return false;
        }
        let start = self.char_to_byte(self.cursor);
        let end = self.char_to_byte(self.cursor + 1);
        self.text.replace_range(start..end, "");
        self.idle_ms = 0;
        true
    }

    /// Apply a pending edit's effect on the selection: delete it if there is
    /// one and always drop the anchor, so a click-then-type sequence cannot
    /// leave a phantom selection behind.
    fn collapse_selection(&mut self) -> bool {
        let deleted = self.delete_selection();
        self.anchor = None;
        deleted
    }

    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection() else {
            return false;
        };
        let start_byte = self.char_to_byte(start);
        let end_byte = self.char_to_byte(end);
        self.text.replace_range(start_byte..end_byte, "");
        self.cursor = start;
        self.anchor = None;
        true
    }

    /// Move the caret. With `extend`, the selection anchor stays where it was
    /// (or is created at the old caret position).
    pub fn move_caret(&mut self, movement: Movement, extend: bool) {
        let len = self.len();
        let target = match movement {
            Movement::Left => self.cursor.saturating_sub(1),
            Movement::Right => (self.cursor + 1).min(len),
            Movement::WordLeft => self.word_left(),
            Movement::WordRight => self.word_right(),
            Movement::Home => 0,
            Movement::End => len,
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = target.min(len);
        self.idle_ms = 0;
    }

    fn word_left(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut index = self.cursor;
        while index > 0 && !chars[index - 1].is_alphanumeric() {
            index -= 1;
        }
        while index > 0 && chars[index - 1].is_alphanumeric() {
            index -= 1;
        }
        index
    }

    fn word_right(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut index = self.cursor;
        while index < chars.len() && !chars[index].is_alphanumeric() {
            index += 1;
        }
        while index < chars.len() && chars[index].is_alphanumeric() {
            index += 1;
        }
        index
    }

    pub fn select_all(&mut self) {
        if self.text.is_empty() {
            return;
        }
        self.anchor = Some(0);
        self.cursor = self.len();
        self.idle_ms = 0;
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    /// Copy the selection into `clipboard`. Returns the copied text, if any.
    pub fn copy<C: Clipboard>(&self, clipboard: &mut C) -> Option<String> {
        let text = self.selected_text()?;
        clipboard.set(&text);
        Some(text)
    }

    /// Copy and delete the selection.
    pub fn cut<C: Clipboard>(&mut self, clipboard: &mut C) -> Option<String> {
        let text = self.selected_text()?;
        clipboard.set(&text);
        let (start, end) = self.selection()?;
        let mut chars: Vec<char> = self.text.chars().collect();
        chars.drain(start..end);
        self.text = chars.into_iter().collect();
        self.cursor = start;
        self.anchor = None;
        self.idle_ms = 0;
        Some(text)
    }

    /// Paste from `clipboard` at the caret, replacing the selection.
    pub fn paste<C: Clipboard>(&mut self, clipboard: &mut C) -> bool {
        let Some(text) = clipboard.get() else {
            return false;
        };
        self.insert_str(&text)
    }

    /// Pointer press: place the caret at `char_index`. The press point becomes
    /// the drag anchor, so a following drag selects from here. With `extend`
    /// (Shift-click) an existing anchor is kept.
    pub fn pointer_press(&mut self, char_index: usize, extend: bool) {
        let index = char_index.min(self.len());
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = Some(index);
        }
        self.cursor = index;
        self.idle_ms = 0;
    }

    /// Pointer drag: move the caret while keeping the anchor recorded by the
    /// press, so the whole sweep is one contiguous selection.
    pub fn pointer_drag(&mut self, char_index: usize) {
        let index = char_index.min(self.len());
        if self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        self.cursor = index;
        self.idle_ms = 0;
    }

    /// Move the caret to a character index without touching the selection
    /// (used by an async paste to keep the caret where the user left it).
    pub fn set_cursor(&mut self, char_index: usize) {
        self.cursor = char_index.min(self.len());
        self.idle_ms = 0;
    }
}

impl Default for TextInput {
    fn default() -> Self {
        Self::new()
    }
}

/// A masked field holds a password: wipe it when the widget goes away so the
/// plaintext does not survive in freed heap memory (S8 in the plan).
impl Drop for TextInput {
    fn drop(&mut self) {
        if self.masked {
            zeroize::Zeroize::zeroize(&mut self.text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(text: &str) -> TextInput {
        let mut input = TextInput::new();
        input.set_text(text);
        input
    }

    #[test]
    fn typing_moves_the_caret_and_respects_the_filter() {
        let mut field = TextInput::new().with_filter(CharFilter::Account);
        assert!(field.insert('a'));
        assert!(field.insert('1'));
        assert!(!field.insert(' '));
        assert_eq!(field.text(), "a1");
        assert_eq!(field.cursor(), 2);
    }

    #[test]
    fn account_fields_fold_case() {
        let mut field = TextInput::new()
            .with_filter(CharFilter::Account)
            .with_lowercase(true);
        assert!(field.insert('A'));
        assert_eq!(field.text(), "a");
        let mut clipboard = MemoryClipboard::new();
        clipboard.set("MiXeD_Name");
        field.set_text("");
        assert!(field.paste(&mut clipboard));
        assert_eq!(field.text(), "mixed_name");
    }

    #[test]
    fn backspace_removes_the_character_before_the_caret() {
        let mut field = input("abc");
        field.move_caret(Movement::Left, false);
        assert!(field.backspace());
        assert_eq!(field.text(), "ac");
        assert_eq!(field.cursor(), 1);
        assert!(!input("").backspace());
    }

    #[test]
    fn a_selection_replaces_itself_on_typing() {
        let mut field = input("hello");
        field.move_caret(Movement::Home, false);
        field.move_caret(Movement::Right, true);
        field.move_caret(Movement::Right, true);
        assert_eq!(field.selection(), Some((0, 2)));
        field.insert('J');
        assert_eq!(field.text(), "Jllo");
        assert_eq!(field.cursor(), 1);
        assert!(!field.has_selection());
    }

    #[test]
    fn shift_selection_extends_from_the_anchor() {
        let mut field = input("abcdef");
        field.move_caret(Movement::Home, false);
        field.move_caret(Movement::Right, true);
        field.move_caret(Movement::Right, true);
        field.move_caret(Movement::Right, true);
        assert_eq!(field.selected_text().as_deref(), Some("abc"));
        field.move_caret(Movement::Left, true);
        assert_eq!(field.selected_text().as_deref(), Some("ab"));
        field.move_caret(Movement::Left, true);
        field.move_caret(Movement::Left, true);
        assert_eq!(field.selection(), None, "crossing the anchor clears it");
    }

    #[test]
    fn word_movement_skips_punctuation_and_word_bodies() {
        let mut field = input("one two-three");
        field.move_caret(Movement::End, false);
        field.move_caret(Movement::WordLeft, false);
        assert_eq!(field.cursor(), 8, "start of 'three'");
        field.move_caret(Movement::WordLeft, false);
        assert_eq!(field.cursor(), 4, "start of 'two'");
        field.move_caret(Movement::WordRight, false);
        assert_eq!(field.cursor(), 7, "end of 'two'");
        field.move_caret(Movement::Home, false);
        assert_eq!(field.cursor(), 0);
    }

    #[test]
    fn copy_cut_and_paste_round_trip_through_the_clipboard() {
        let mut clipboard = MemoryClipboard::new();
        let mut field = input("secret");
        field.select_all();
        assert_eq!(field.copy(&mut clipboard).as_deref(), Some("secret"));
        assert_eq!(field.text(), "secret", "copy must not modify the field");

        assert_eq!(field.cut(&mut clipboard).as_deref(), Some("secret"));
        assert_eq!(field.text(), "");
        assert_eq!(field.cursor(), 0);

        assert!(field.paste(&mut clipboard));
        assert_eq!(field.text(), "secret");
        assert_eq!(field.cursor(), 6);
    }

    #[test]
    fn paste_filters_and_drops_control_characters() {
        let mut clipboard = MemoryClipboard::new();
        let mut field = TextInput::new()
            .with_filter(CharFilter::Account)
            .with_lowercase(true);
        clipboard.set("ab\nCD ef");
        assert!(field.paste(&mut clipboard));
        // The newline and the space are dropped; upper case is folded.
        assert_eq!(field.text(), "abcdef");
    }

    #[test]
    fn max_chars_stops_input_but_not_replacement() {
        let mut field = TextInput::new().with_max_chars(3);
        assert!(field.insert('a'));
        assert!(field.insert('b'));
        assert!(field.insert('c'));
        assert!(!field.insert('d'));
        assert_eq!(field.text(), "abc");
        field.select_all();
        assert!(
            field.insert('z'),
            "a selection can be replaced at the limit"
        );
        assert_eq!(field.text(), "z");
    }

    #[test]
    fn masked_fields_mask_dots_per_character() {
        let mut field = TextInput::new().with_masked(true);
        field.insert_str("päss");
        assert_eq!(field.text(), "päss");
        assert_eq!(field.display_text(), "••••");
        assert_eq!(field.len(), 4);
        field.backspace();
        assert_eq!(field.text(), "päs", "one caret step per character");
    }

    #[test]
    fn pointer_press_and_drag_select_a_range() {
        let mut field = input("abcdef");
        field.pointer_press(2, false);
        assert_eq!(field.selection(), None);
        assert_eq!(field.cursor(), 2);
        field.pointer_drag(5);
        assert_eq!(field.selected_text().as_deref(), Some("cde"));
        // Dragging back past the press keeps the press as the anchor.
        field.pointer_drag(1);
        assert_eq!(field.selected_text().as_deref(), Some("b"));
        // A drag past the end is clamped, not a panic.
        field.pointer_drag(99);
        assert_eq!(field.selection(), Some((2, 6)));
    }

    #[test]
    fn typing_after_a_click_does_not_leave_a_phantom_selection() {
        let mut field = input("abc");
        field.pointer_press(1, false);
        // No drag: the press anchor equals the caret, so nothing is selected.
        assert!(!field.has_selection());
        field.insert('X');
        assert_eq!(field.text(), "aXbc");
        assert!(!field.has_selection(), "editing must clear the drag anchor");
        assert_eq!(field.cursor(), 2);
    }

    #[test]
    fn shift_click_keeps_the_existing_anchor() {
        let mut field = input("abcdef");
        field.pointer_press(1, false);
        field.pointer_press(4, true);
        assert_eq!(field.selected_text().as_deref(), Some("bcd"));
    }

    #[test]
    fn the_caret_blinks_on_a_half_second_clock() {
        let mut field = input("x");
        assert!(field.caret_visible());
        field.tick(CARET_BLINK_MS);
        assert!(!field.caret_visible());
        field.tick(CARET_BLINK_MS);
        assert!(field.caret_visible());
        // Editing resets the blink so the caret is solid while typing.
        field.tick(CARET_BLINK_MS);
        field.insert('y');
        assert!(field.caret_visible());
    }

    #[test]
    fn clear_drops_text_and_selection() {
        let mut field = input("abc");
        field.select_all();
        field.clear();
        assert_eq!(field.text(), "");
        assert_eq!(field.cursor(), 0);
        assert!(!field.has_selection());
        assert_eq!(field.display_text(), "");
    }
}
