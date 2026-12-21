//! The launcher owns the only text-input-v3 session in the shell. Keep
//! composition separate from the query sent to search providers.
use super::*;
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentHint, ContentPurpose, Event, ZwpTextInputV3},
};

#[derive(Default)]
struct Batch {
    preedit: Option<(String, i32, i32)>,
    commit: Option<String>,
    delete: Option<(u32, u32)>,
}

#[derive(Default)]
pub struct SearchIme {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    entered: Option<wl_surface::WlSurface>,
    enabled: bool,
    pending: Batch,
    preedit: Option<(String, i32, i32)>,
    sent: Option<(String, i32, i32, [i32; 4])>,
}

fn offsets(field: &TextInput) -> (usize, usize) {
    let cursor = field.cursor();
    let anchor = field
        .selection()
        .map_or(cursor, |(a, b)| if a == cursor { b } else { a });
    let bytes = |pos| {
        field
            .text()
            .char_indices()
            .nth(pos)
            .map_or(field.text().len(), |(n, _)| n)
    };
    (bytes(cursor), bytes(anchor))
}

impl Batch {
    fn apply(&mut self, field: &mut TextInput) {
        if let Some((before, after)) = self.delete.take() {
            let (cursor, anchor) = offsets(field);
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
                field.delete_forward();
            } else {
                field.insert_str(&text);
            }
        }
    }
}

impl SearchIme {
    pub fn new(globals: &wayland_client::globals::GlobalList, qh: &QueueHandle<Shell>) -> Self {
        Self {
            manager: globals.bind(qh, 1..=1, ()).ok(),
            ..Default::default()
        }
    }
    pub fn bind(&mut self, seat: &wl_seat::WlSeat, qh: &QueueHandle<Shell>) {
        if let Some(manager) = &self.manager {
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
    pub fn sync(&mut self, launcher: &Launcher, rect: [i32; 4]) {
        if launcher.closing
            || launcher.mode != OverlayMode::Apps
            || launcher.focus != LauncherFocus::Search
            || self.entered.as_ref() != Some(launcher.surface.wl_surface())
        {
            self.disable();
            return;
        }
        let Some(input) = &self.input else {
            return;
        };
        let field = &launcher.search;
        let (cursor, anchor) = offsets(field);
        let current = (field.text().to_owned(), cursor as i32, anchor as i32, rect);
        if self.sent.as_ref() == Some(&current) {
            return;
        }
        if !self.enabled {
            input.enable();
            input.set_content_type(ContentHint::empty(), ContentPurpose::Normal);
            self.enabled = true;
        }
        // The launcher bounds committed queries to 64 Unicode scalars.
        input.set_surrounding_text(current.0.clone(), current.1, current.2);
        input.set_cursor_rectangle(rect[0], rect[1], rect[2], rect[3]);
        input.commit();
        self.sent = Some(current);
    }

    pub fn preview(&self, field: &TextInput) -> Option<(TextInput, bool)> {
        let (text, begin, end) = self.preedit.as_ref()?;
        if text.is_empty() {
            return None;
        }
        let mut copy = field.clone();
        let start = field.selection().map_or(field.cursor(), |r| r.0);
        copy.insert_str(text);
        let offset = |n: i32| {
            text.get(..n as usize).map_or(copy.cursor(), |prefix| {
                (start + prefix.chars().count()).min(copy.cursor())
            })
        };
        let (a, b) = (offset(*begin), offset(*end));
        copy.pointer_press(b, false);
        copy.pointer_press(a, true);
        Some((copy, *begin >= 0 && *end >= 0))
    }
}

wayland_client::delegate_noop!(Shell: ignore ZwpTextInputManagerV3);
impl Dispatch<ZwpTextInputV3, ()> for Shell {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let ime = &mut state.search_ime;
        if ime.input.as_ref() != Some(input) {
            return;
        }
        match event {
            Event::Enter { surface } => {
                ime.entered = Some(surface);
                if !state.launcher.as_ref().is_some_and(|l| {
                    l.mode == OverlayMode::Apps
                        && ime.entered.as_ref() == Some(l.surface.wl_surface())
                }) {
                    return;
                }
            }
            Event::Leave { .. } => {
                ime.entered = None;
                let repaint = ime.preedit.is_some();
                ime.disable();
                if !repaint {
                    return;
                }
            }
            Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } if ime.enabled => {
                ime.pending.preedit = Some((text.unwrap_or_default(), cursor_begin, cursor_end));
                return;
            }
            Event::CommitString { text } if ime.enabled => {
                ime.pending.commit = Some(text.unwrap_or_default());
                return;
            }
            Event::DeleteSurroundingText {
                before_length,
                after_length,
            } if ime.enabled => {
                ime.pending.delete = Some((before_length, after_length));
                return;
            }
            Event::Done { .. } if ime.enabled => {
                let mut batch = std::mem::take(&mut ime.pending);
                let Some(l) = state.launcher.as_mut().filter(|l| {
                    !l.closing
                        && l.mode == OverlayMode::Apps
                        && l.focus == LauncherFocus::Search
                        && ime.entered.as_ref() == Some(l.surface.wl_surface())
                }) else {
                    return;
                };
                let changed = batch.commit.is_some() || batch.delete.is_some();
                let previous = ime.preedit.take();
                ime.preedit = batch.preedit.take().filter(|p| !p.0.is_empty());
                if !changed && previous == ime.preedit {
                    return;
                }
                batch.apply(&mut l.search);
                if changed {
                    l.selected = 0;
                    l.offset = 0;
                }
                if aurora_text::LayoutDump::from_env().enabled() {
                    println!(
                        "launcher ime preedit={} committed={}",
                        ime.preedit.is_some(),
                        l.search.len()
                    );
                }
            }
            _ => return,
        }
        if let Err(error) = state.draw_launcher() {
            eprintln!("IME redraw failed: {error:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn composition_keeps_query_private_until_done() {
        let mut field = TextInput::new();
        field.set_text("a旧b");
        field.pointer_press(1, false);
        field.pointer_press(2, true);
        let ime = SearchIme {
            preedit: Some(("极𠀀光".into(), 7, 7)),
            ..Default::default()
        };
        let (view, visible) = ime.preview(&field).unwrap();
        assert!(visible);
        assert_eq!((view.text(), view.cursor()), ("a极𠀀光b", 3));
        assert_eq!(field.text(), "a旧b");
        Batch {
            commit: Some("你好".into()),
            ..Default::default()
        }
        .apply(&mut field);
        assert_eq!(field.text(), "a你好b");
    }
    #[test]
    fn delete_uses_utf8_bytes_and_preserves_the_selection() {
        let mut field = TextInput::new();
        field.set_text("A极B光C");
        field.pointer_press(2, false);
        field.pointer_press(3, true);
        for n in [1, 3] {
            Batch {
                delete: Some((n, n)),
                ..Default::default()
            }
            .apply(&mut field);
            assert_eq!(field.text(), if n == 1 { "A极B光C" } else { "ABC" });
            assert_eq!(field.selected_text().as_deref(), Some("B"));
        }
    }
}
