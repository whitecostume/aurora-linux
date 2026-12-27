//! Shared Wayland `zwp_text_input_v3` session and preedit helper.
//!
//! Keeps protocol state, UTF-8 surrounding-text windows, preedit isolation and
//! password-field safety independent of the rendering backend so every shell
//! surface and first-party app shares the same IME semantics both before and
//! after migrating to Skia.

use std::ops::Range;

use aurora_text::{
    InputRect, InputRenderer, InputStyle, RasterSurface, TextInput, draw_text_input_with_preedit,
};
use wayland_client::{
    Dispatch, QueueHandle,
    globals::GlobalList,
    protocol::{wl_seat, wl_surface},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentHint, ContentPurpose, Event, ZwpTextInputV3},
};

/// Wayland `set_surrounding_text` caps the transmitted UTF-8 payload at 4000 bytes.
const MAX_SURROUNDING_BYTES: usize = 4000;

/// Non-secret purposes exposed to input methods. Password and PIN fields are
/// never routed to an IME (see ADR-0004 / IM1) and therefore have no variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImePurpose {
    #[default]
    Normal,
    Name,
    Url,
    Terminal,
}

impl ImePurpose {
    fn into_protocol(self) -> ContentPurpose {
        match self {
            Self::Normal => ContentPurpose::Normal,
            Self::Name => ContentPurpose::Name,
            Self::Url => ContentPurpose::Url,
            Self::Terminal => ContentPurpose::Terminal,
        }
    }
}

/// Focused editable field description passed to [`TextInputSession::sync`].
pub struct ImeTarget<'a> {
    pub surface: &'a wl_surface::WlSurface,
    pub field: &'a TextInput,
    /// Cursor rectangle in surface-local logical coordinates (`[x, y, w, h]`).
    pub cursor_rect: [i32; 4],
    pub purpose: ImePurpose,
}

/// A cloned field view with active IME preedit text spliced at the caret.
#[derive(Debug, Clone)]
pub struct ImePreview {
    pub field: TextInput,
    /// Character range (Unicode scalar indices) occupied by the uncommitted preedit.
    pub preedit_range: Range<usize>,
    /// False when the IME hides the caret (`cursor_begin < 0 || cursor_end < 0`).
    pub show_caret: bool,
}

/// Outcome of applying a completed `zwp_text_input_v3::Event::Done` batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImeUpdate {
    /// True when committed text was inserted or surrounding text was deleted.
    pub committed: bool,
    /// True when the active preedit string or cursor range changed.
    pub preedit_changed: bool,
}

impl ImeUpdate {
    pub fn any(self) -> bool {
        self.committed || self.preedit_changed
    }
}

/// High-level result returned by [`TextInputSession::handle_event`].
#[derive(Debug, PartialEq, Eq)]
pub enum ImeOutcome {
    /// No client action required.
    None,
    /// The compositor moved text-input focus onto `surface`.
    Entered(wl_surface::WlSurface),
    /// Focus left the surface and any active preedit was cleared.
    Left { changed: bool },
    /// A `Done` event arrived while enabled on `surface`. The caller should
    /// call [`TextInputSession::apply_pending`] on the active field of that
    /// surface (or [`TextInputSession::discard_pending`] if none is focused).
    Ready { surface: wl_surface::WlSurface },
}

#[derive(Default)]
struct Batch {
    preedit: Option<(String, i32, i32)>,
    commit: Option<String>,
    delete: Option<(u32, u32)>,
}

#[derive(PartialEq, Eq)]
struct SyncedState {
    surface: wl_surface::WlSurface,
    text: String,
    cursor: i32,
    anchor: i32,
    rect: [i32; 4],
    purpose: ImePurpose,
}

/// Per-seat Wayland `text-input-v3` session shared across surfaces in one client.
#[derive(Default)]
pub struct TextInputSession {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    entered: Option<wl_surface::WlSurface>,
    enabled: bool,
    pending: Batch,
    preedit: Option<(String, i32, i32)>,
    sent: Option<SyncedState>,
}

fn char_to_byte(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(byte, _)| byte)
}

fn byte_offsets(field: &TextInput) -> (usize, usize) {
    let cursor = field.cursor();
    let anchor = field
        .selection()
        .map_or(cursor, |(a, b)| if a == cursor { b } else { a });
    let text = field.text();
    (char_to_byte(text, cursor), char_to_byte(text, anchor))
}

/// Slice a valid UTF-8 surrounding-text window of at most 4000 bytes around
/// the active cursor/selection so long inputs never violate `text-input-v3`.
fn surrounding_window(field: &TextInput) -> (String, i32, i32) {
    let text = field.text();
    let (cursor, anchor) = byte_offsets(field);
    if text.len() <= MAX_SURROUNDING_BYTES {
        return (text.to_owned(), cursor as i32, anchor as i32);
    }
    let from = cursor.min(anchor);
    let to = cursor.max(anchor);
    let mid = from + (to - from) / 2;
    let half = MAX_SURROUNDING_BYTES / 2;
    let mut start = mid.saturating_sub(half);
    let mut end = (start + MAX_SURROUNDING_BYTES).min(text.len());
    start = end.saturating_sub(MAX_SURROUNDING_BYTES);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    while end > start && !text.is_char_boundary(end) {
        end -= 1;
    }
    let rel_cursor = cursor.clamp(start, end) - start;
    let rel_anchor = anchor.clamp(start, end) - start;
    (
        text[start..end].to_owned(),
        rel_cursor as i32,
        rel_anchor as i32,
    )
}

impl Batch {
    fn apply(&mut self, field: &mut TextInput) -> bool {
        if field.masked() {
            self.delete = None;
            self.commit = None;
            return false;
        }
        let mut changed = false;
        if let Some((before, after)) = self.delete.take() {
            let (cursor, anchor) = byte_offsets(field);
            let text = field.text();
            let from = cursor.min(anchor);
            let to = cursor.max(anchor);
            // Delete around the selection. Invalid UTF-8 offsets must not
            // split a scalar or cause a partial deletion.
            if let Some(a) = from.checked_sub(before as usize)
                && let Some(b) = to.checked_add(after as usize)
                && text.is_char_boundary(a)
                && text.is_char_boundary(b)
            {
                let start = text[..a].chars().count();
                let end = start + text[from..to].chars().count();
                let new = format!("{}{}{}", &text[..a], &text[from..to], &text[b..]);
                changed |= new != text;
                field.set_text(new);
                let (a, b) = if cursor < anchor {
                    (end, start)
                } else {
                    (start, end)
                };
                field.pointer_press(a, false);
                field.pointer_press(b, true);
            }
        }
        if let Some(text) = self.commit.take() {
            if text.is_empty() && field.selection().is_some() {
                changed |= field.delete_forward();
            } else {
                changed |= field.insert_str(&text);
            }
        }
        changed
    }
}

impl TextInputSession {
    pub fn new<D>(globals: &GlobalList, qh: &QueueHandle<D>) -> Self
    where
        D: Dispatch<ZwpTextInputManagerV3, ()> + 'static,
    {
        Self {
            manager: globals.bind(qh, 1..=1, ()).ok(),
            ..Default::default()
        }
    }

    pub fn bind<D>(&mut self, seat: &wl_seat::WlSeat, qh: &QueueHandle<D>)
    where
        D: Dispatch<ZwpTextInputV3, ()> + 'static,
    {
        if let Some(manager) = &self.manager {
            if let Some(old) = self.input.take() {
                old.destroy();
            }
            self.input = Some(manager.get_text_input(seat, qh, ()));
        }
    }

    pub fn unbind(&mut self) {
        self.disable();
        self.entered = None;
        if let Some(input) = self.input.take() {
            input.destroy();
        }
    }

    pub fn disable(&mut self) {
        if self.enabled
            && let Some(input) = &self.input
        {
            input.disable();
            input.commit();
        }
        self.enabled = false;
        self.sent = None;
        self.preedit = None;
        self.pending = Batch::default();
    }

    pub fn entered_surface(&self) -> Option<&wl_surface::WlSurface> {
        self.entered.as_ref()
    }

    pub fn is_entered(&self, surface: &wl_surface::WlSurface) -> bool {
        self.entered.as_ref() == Some(surface)
    }

    pub fn has_preedit(&self) -> bool {
        self.preedit.is_some()
    }

    /// Synchronize protocol focus, surrounding text and cursor rectangle with
    /// the currently focused field (or `None` to disable the IME).
    pub fn sync(&mut self, target: Option<ImeTarget<'_>>) {
        let Some(target) = target else {
            self.disable();
            return;
        };
        if target.field.masked() || self.entered.as_ref() != Some(target.surface) {
            self.disable();
            return;
        }
        let Some(input) = &self.input else {
            return;
        };
        let (text, cursor, anchor) = surrounding_window(target.field);
        let current = SyncedState {
            surface: target.surface.clone(),
            text,
            cursor,
            anchor,
            rect: target.cursor_rect,
            purpose: target.purpose,
        };
        if self.sent.as_ref() == Some(&current) {
            return;
        }
        let purpose_changed = self
            .sent
            .as_ref()
            .is_none_or(|prev| prev.purpose != current.purpose);
        if !self.enabled {
            input.enable();
            self.enabled = true;
        }
        if purpose_changed {
            input.set_content_type(ContentHint::empty(), current.purpose.into_protocol());
        }
        input.set_surrounding_text(current.text.clone(), current.cursor, current.anchor);
        input.set_cursor_rectangle(
            current.rect[0],
            current.rect[1],
            current.rect[2].max(1),
            current.rect[3].max(1),
        );
        input.commit();
        self.sent = Some(current);
    }

    /// Synchronize protocol focus and cursor rectangle for a non-`TextInput`
    /// surface such as a terminal PTY (without surrounding text). Pass `None`
    /// to disable the IME (e.g. when PTY `ECHO` is off).
    pub fn sync_raw(
        &mut self,
        surface: &wl_surface::WlSurface,
        target: Option<([i32; 4], ImePurpose)>,
    ) {
        let Some((rect, purpose)) = target else {
            self.disable();
            return;
        };
        if self.entered.as_ref() != Some(surface) {
            self.disable();
            return;
        }
        let Some(input) = &self.input else {
            return;
        };
        let current = SyncedState {
            surface: surface.clone(),
            text: String::new(),
            cursor: 0,
            anchor: 0,
            rect,
            purpose,
        };
        if self.sent.as_ref() == Some(&current) {
            return;
        }
        let purpose_changed = self
            .sent
            .as_ref()
            .is_none_or(|prev| prev.purpose != current.purpose);
        if !self.enabled {
            input.enable();
            self.enabled = true;
        }
        if purpose_changed {
            input.set_content_type(ContentHint::empty(), purpose.into_protocol());
        }
        input.set_cursor_rectangle(rect[0], rect[1], rect[2].max(1), rect[3].max(1));
        input.commit();
        self.sent = Some(current);
    }

    /// Active uncommitted IME preedit text and UTF-8 byte caret offsets
    /// `(text, cursor_begin, cursor_end)` when present.
    pub fn preedit(&self) -> Option<(&str, i32, i32)> {
        self.preedit
            .as_ref()
            .filter(|p| !p.0.is_empty())
            .map(|(text, begin, end)| (text.as_str(), *begin, *end))
    }

    /// Take the committed text from the pending `Done` batch without applying
    /// it to a `TextInput` (used by terminal PTYs).
    pub fn take_commit(&mut self) -> Option<String> {
        self.take_raw().0
    }

    /// Take committed text and report whether the active preedit changed
    /// (used by non-`TextInput` surfaces such as the code editor and terminal
    /// PTY that render inline preedit directly).
    pub fn take_raw(&mut self) -> (Option<String>, bool) {
        let mut batch = std::mem::take(&mut self.pending);
        let previous = self.preedit.take();
        self.preedit = batch.preedit.take().filter(|p| !p.0.is_empty());
        let preedit_changed = previous != self.preedit;
        (batch.commit.take(), preedit_changed)
    }

    /// Handle one `ZwpTextInputV3` event from the Wayland dispatcher.
    pub fn handle_event(&mut self, input: &ZwpTextInputV3, event: Event) -> ImeOutcome {
        if self.input.as_ref() != Some(input) {
            return ImeOutcome::None;
        }
        match event {
            Event::Enter { surface } => {
                self.entered = Some(surface.clone());
                ImeOutcome::Entered(surface)
            }
            Event::Leave { .. } => {
                self.entered = None;
                let changed = self.preedit.is_some();
                self.disable();
                ImeOutcome::Left { changed }
            }
            Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } if self.enabled => {
                self.pending.preedit = Some((text.unwrap_or_default(), cursor_begin, cursor_end));
                ImeOutcome::None
            }
            Event::CommitString { text } if self.enabled => {
                self.pending.commit = Some(text.unwrap_or_default());
                ImeOutcome::None
            }
            Event::DeleteSurroundingText {
                before_length,
                after_length,
            } if self.enabled => {
                self.pending.delete = Some((before_length, after_length));
                ImeOutcome::None
            }
            Event::Done { .. } if self.enabled => {
                if let Some(surface) = self.entered.clone() {
                    ImeOutcome::Ready { surface }
                } else {
                    self.discard_pending();
                    ImeOutcome::None
                }
            }
            _ => ImeOutcome::None,
        }
    }

    /// Apply the pending `Done` batch to `field` and update preedit state.
    pub fn apply_pending(&mut self, field: &mut TextInput) -> ImeUpdate {
        let mut batch = std::mem::take(&mut self.pending);
        if field.masked() {
            let preedit_changed = self.preedit.take().is_some();
            return ImeUpdate {
                committed: false,
                preedit_changed,
            };
        }
        let committed = batch.commit.is_some() || batch.delete.is_some();
        let previous = self.preedit.take();
        self.preedit = batch.preedit.take().filter(|p| !p.0.is_empty());
        let preedit_changed = previous != self.preedit;
        if committed {
            batch.apply(field);
        }
        ImeUpdate {
            committed,
            preedit_changed,
        }
    }

    /// Drop a pending `Done` batch when the entered surface has no editable focus.
    pub fn discard_pending(&mut self) {
        self.pending = Batch::default();
    }

    /// Build a temporary preview field with the uncommitted preedit spliced at
    /// the current caret/selection without mutating `field`.
    pub fn preview(&self, field: &TextInput) -> Option<ImePreview> {
        let (text, begin, end) = self.preedit.as_ref()?;
        preview_with_preedit(field, text, *begin, *end)
    }

    /// Draw `field` (or its active preedit preview with underline when `active`
    /// is true) through `renderer`, keeping horizontal scroll synchronized.
    /// Returns `(caret_x, show_caret)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_field(
        &self,
        canvas: &mut RasterSurface,
        renderer: &mut (impl InputRenderer + ?Sized),
        field: &mut TextInput,
        rect: InputRect,
        style: &InputStyle<'_>,
        focused: bool,
        active_ime: bool,
        placeholder: &str,
    ) -> (i32, bool) {
        if active_ime && let Some(mut preview) = self.preview(field) {
            let caret = draw_text_input_with_preedit(
                canvas,
                renderer,
                &mut preview.field,
                rect,
                style,
                focused && preview.show_caret,
                placeholder,
                Some(preview.preedit_range),
            );
            field.set_scroll(preview.field.scroll());
            return (caret, preview.show_caret);
        }
        let caret = draw_text_input_with_preedit(
            canvas,
            renderer,
            field,
            rect,
            style,
            focused,
            placeholder,
            None,
        );
        (caret, true)
    }

    /// Pure GPU `SceneNode` counterpart of [`Self::draw_field`], emitting
    /// native Skia Ganesh text-input nodes into [`crate::scene::GpuPainter`].
    #[allow(clippy::too_many_arguments)]
    pub fn draw_field_gpu(
        &self,
        painter: &mut crate::scene::GpuPainter,
        fonts: &aurora_text::TextRenderer,
        field: &mut TextInput,
        rect: InputRect,
        style: &InputStyle<'static>,
        focused: bool,
        active_ime: bool,
        placeholder: &str,
    ) -> (i32, bool) {
        if active_ime && let Some(mut preview) = self.preview(field) {
            let caret = painter.draw_text_input_caret(
                fonts,
                &mut preview.field,
                rect,
                style,
                focused && preview.show_caret,
                placeholder,
                Some(preview.preedit_range),
            );
            field.set_scroll(preview.field.scroll());
            return (caret, preview.show_caret);
        }
        let caret =
            painter.draw_text_input_caret(fonts, field, rect, style, focused, placeholder, None);
        (caret, true)
    }
}

/// Build a temporary preview field with `preedit` spliced at the active
/// caret/selection without mutating `field`.
pub fn preview_with_preedit(
    field: &TextInput,
    text: &str,
    begin: i32,
    end: i32,
) -> Option<ImePreview> {
    if field.masked() || text.is_empty() {
        return None;
    }
    let mut copy = field.clone();
    let start = field.selection().map_or(field.cursor(), |r| r.0);
    let preedit_chars = text.chars().count();
    copy.insert_str(text);
    let inserted_end = copy.cursor();
    let offset = |n: i32| {
        if n < 0 {
            return inserted_end;
        }
        let n = (n as usize).min(text.len());
        let mut clamped = n;
        while clamped > 0 && !text.is_char_boundary(clamped) {
            clamped -= 1;
        }
        (start + text[..clamped].chars().count()).min(inserted_end)
    };
    let (a, b) = (offset(begin), offset(end));
    copy.pointer_press(b, false);
    copy.pointer_press(a, true);
    Some(ImePreview {
        field: copy,
        preedit_range: start..(start + preedit_chars).min(inserted_end),
        show_caret: begin >= 0 && end >= 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_keeps_query_private_and_marks_preedit_range() {
        let mut field = TextInput::new();
        field.set_text("a旧b");
        field.pointer_press(1, false);
        field.pointer_press(2, true);
        let session = TextInputSession {
            preedit: Some(("极𠀀光".into(), 7, 7)),
            ..Default::default()
        };
        let preview = session.preview(&field).unwrap();
        assert!(preview.show_caret);
        assert_eq!(preview.field.text(), "a极𠀀光b");
        assert_eq!(preview.field.cursor(), 3);
        assert_eq!(preview.preedit_range, 1..4);
        assert_eq!(field.text(), "a旧b");

        let mut session = session;
        session.pending.commit = Some("你好".into());
        let update = session.apply_pending(&mut field);
        assert!(update.committed);
        assert!(update.preedit_changed);
        assert!(!session.has_preedit());
        assert_eq!(field.text(), "a你好b");
    }

    #[test]
    fn preedit_selection_and_hidden_caret_follow_protocol_offsets() {
        let mut field = TextInput::new();
        field.set_text("x");
        field.pointer_press(1, false);
        let session = TextInputSession {
            preedit: Some(("ni hao".into(), 0, 2)),
            ..Default::default()
        };
        let preview = session.preview(&field).unwrap();
        assert!(preview.show_caret);
        assert_eq!(preview.preedit_range, 1..7);
        assert_eq!(preview.field.selection(), Some((1, 3)));

        let hidden = TextInputSession {
            preedit: Some(("ni".into(), -1, -1)),
            ..Default::default()
        };
        let preview = hidden.preview(&field).unwrap();
        assert!(!preview.show_caret);
        assert_eq!(preview.preedit_range, 1..3);
    }

    #[test]
    fn delete_uses_utf8_bytes_and_preserves_the_selection() {
        let mut field = TextInput::new();
        field.set_text("A极B光C");
        field.pointer_press(2, false);
        field.pointer_press(3, true);
        for n in [1, 3] {
            let mut batch = Batch {
                delete: Some((n, n)),
                ..Default::default()
            };
            batch.apply(&mut field);
            assert_eq!(field.text(), if n == 1 { "A极B光C" } else { "ABC" });
            assert_eq!(field.selected_text().as_deref(), Some("B"));
        }
    }

    #[test]
    fn masked_fields_refuse_ime_preview_and_commits() {
        let mut field = TextInput::new().with_masked(true);
        field.set_text("secret");
        let mut session = TextInputSession {
            preedit: Some(("ni".into(), 2, 2)),
            pending: Batch {
                commit: Some("你好".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(session.preview(&field).is_none());
        let update = session.apply_pending(&mut field);
        assert!(!update.committed);
        assert_eq!(field.text(), "secret");
    }

    #[test]
    fn surrounding_window_stays_within_protocol_byte_limit() {
        let mut field = TextInput::new();
        // 2000 CJK chars = 6000 UTF-8 bytes > 4000 byte Wayland limit.
        let long = "极".repeat(2000);
        field.set_text(long);
        field.pointer_press(1500, false);
        let (window, cursor, anchor) = surrounding_window(&field);
        assert!(window.len() <= MAX_SURROUNDING_BYTES);
        assert!(window.is_char_boundary(cursor as usize));
        assert!(window.is_char_boundary(anchor as usize));
        assert_eq!(cursor, anchor);
    }

    #[test]
    fn take_raw_reports_preedit_transitions_and_exposes_inline_preedit() {
        let mut session = TextInputSession::default();
        session.pending.preedit = Some(("s'd'fa".into(), 6, 6));
        let (commit, changed) = session.take_raw();
        assert_eq!(commit, None);
        assert!(changed);
        assert_eq!(session.preedit(), Some(("s'd'fa", 6, 6)));

        session.pending.commit = Some("手动阀".into());
        let (commit, changed) = session.take_raw();
        assert_eq!(commit.as_deref(), Some("手动阀"));
        assert!(changed);
        assert_eq!(session.preedit(), None);
    }
}
