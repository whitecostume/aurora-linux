//! Each tab owns its document, caret history and viewport, even while active.

use super::{App, Document, Path, Status, editor};

pub(super) struct EditorTab {
    pub(super) document: Document,
    pub(super) scroll_line: usize,
    pub(super) scroll_column: usize,
}

impl EditorTab {
    pub(super) fn new(document: Document) -> Self {
        Self {
            document,
            scroll_line: 0,
            scroll_column: 0,
        }
    }
}

impl App {
    /// Close the window unless the buffer has unsaved changes.
    ///
    /// The compositor's close button and the tab's × share this path: there is
    /// no modal dialog yet, so an unsaved buffer keeps the window open and says
    /// how to save or discard.
    pub(super) fn try_close(&mut self) {
        if self.tabs[self.active_tab].document.modified()
            && !self.tabs[self.active_tab]
                .document
                .lines()
                .iter()
                .all(|line| line.is_empty())
        {
            self.status = Some(Status::UnsavedChanges);
            self.needs_redraw = true;
            return;
        }
        self.exit = true;
    }

    pub(super) fn title(&self) -> String {
        let name = self.tabs[self.active_tab]
            .document
            .path()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
        if self.tabs[self.active_tab].document.modified() {
            editor::one(editor::Key::WindowTitleModified, name)
        } else {
            editor::one(editor::Key::WindowTitle, name)
        }
    }

    pub(super) fn refresh_title(&mut self) {
        self.needs_redraw = true;
    }

    pub(super) fn tab_label(&self, idx: usize) -> String {
        let doc = &self.tabs[idx].document;
        let base = doc
            .path()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
        if doc.modified() {
            format!("• {base}")
        } else {
            base
        }
    }

    pub(super) fn switch_to_tab(&mut self, index: usize) {
        if index == self.active_tab || index >= self.tabs.len() {
            return;
        }
        self.active_tab = index;
        if let Some(parent) = self.tabs[self.active_tab]
            .document
            .path()
            .and_then(Path::parent)
        {
            self.rail_root = parent.to_path_buf();
        }
        self.refresh_title();
        self.ensure_caret_visible();
    }

    /// Create and focus a new blank tab while keeping every existing tab's
    /// document, caret and unsaved edits untouched (UF2).
    pub(super) fn new_tab(&mut self) {
        self.tabs.push(EditorTab::new(Document::empty()));
        self.active_tab = self.tabs.len() - 1;
        self.prompt = None;
        self.refresh_title();
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.try_close();
            return;
        }
        if index != self.active_tab {
            self.switch_to_tab(index);
        }
        if self.tabs[self.active_tab].document.modified() {
            self.status = Some(Status::UnsavedChanges);
            self.needs_redraw = true;
            return;
        }
        self.tabs.remove(index);
        let next = index.min(self.tabs.len() - 1);
        self.active_tab = next;
        self.refresh_title();
        self.ensure_caret_visible();
    }

    pub(super) fn find_open_tab(&self, path: &Path) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.document.path() == Some(path))
    }
}
