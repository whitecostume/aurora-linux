//! Find commands and match feedback for the active tab.

use super::{App, PromptKind, Status, editor};

impl App {
    pub(super) fn open_find(&mut self) {
        let existing = self.tabs[self.active_tab].document.find_query().to_string();
        self.open_prompt(PromptKind::Find, &existing);
    }

    pub(super) fn find(&mut self, value: String) {
        let document = &mut self.tabs[self.active_tab].document;
        document.set_find_query(&value);
        if document.find_matches().is_empty() {
            self.status = Some(Status::NoMatches(value));
        } else {
            document.find_next(true);
            self.status = Some(Status::MatchCount(document.find_matches().len()));
            self.ensure_caret_visible();
        }
    }

    pub(super) fn find_label(&self) -> String {
        let document = &self.tabs[self.active_tab].document;
        let count = document.find_matches().len();
        if count == 0 {
            if document.find_query().is_empty() {
                editor::t(editor::Key::Find).to_string()
            } else {
                editor::t(editor::Key::NoMatchesShort).to_string()
            }
        } else {
            let current = document.find_current().map(|index| index + 1).unwrap_or(0);
            format!("{current}/{count}")
        }
    }
}
