//! Keyboard editing and caret navigation for the focused document.

use super::{App, Keysym};
use aurora_text::Move as CaretMove;

impl App {
    pub(super) fn edit_key(&mut self, keysym: Keysym, ctrl: bool, shift: bool) -> bool {
        let page = self.visible_rows().saturating_sub(1).max(1);
        let document = &mut self.tabs[self.active_tab].document;
        if ctrl {
            match keysym {
                Keysym::a => {
                    document.select_all();
                    return true;
                }
                Keysym::z => {
                    if shift {
                        document.redo();
                    } else {
                        document.undo();
                    }
                    document.refresh_find();
                    return true;
                }
                Keysym::y => {
                    document.redo();
                    document.refresh_find();
                    return true;
                }
                _ => return false,
            }
        }
        let movement = match keysym {
            Keysym::Left => CaretMove::Left,
            Keysym::Right => CaretMove::Right,
            Keysym::Up => CaretMove::Up,
            Keysym::Down => CaretMove::Down,
            Keysym::Home => CaretMove::LineStart,
            Keysym::End => CaretMove::LineEnd,
            Keysym::Page_Up => CaretMove::PageUp(page),
            Keysym::Page_Down => CaretMove::PageDown(page),
            _ => {
                return match keysym {
                    Keysym::BackSpace => {
                        document.backspace();
                        document.refresh_find();
                        true
                    }
                    Keysym::Delete => {
                        document.delete_forward();
                        document.refresh_find();
                        true
                    }
                    _ => false,
                };
            }
        };
        document.move_caret(movement, shift);
        true
    }
}
