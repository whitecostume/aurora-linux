use super::{
    App, PathBuf,
    codec::Encoding,
    dialogs::{Focus, Modal},
    document::Document,
    editor::{Key, one, t},
    syntax,
};
#[derive(Default)]
pub struct Tab {
    pub doc: Document,
    pub path: Option<PathBuf>,
    pub stamp: Option<super::io::Stamp>,
    pub encoding: Encoding,
    pub utf16_without_bom: bool,
    pub wrap_offset: usize,
    pub crlf: bool,
    pub saved_crlf: bool,
    pub language: Option<&'static str>,
    pub spaces: bool,
    pub indent: usize,
    pub top: usize,
    pub left: usize,
    pub wrap: bool,
    pub split: bool,
    pub external: bool,
    pub ignore_change: bool,
    pub outline: Vec<(usize, String)>,
    pub outline_top: usize,
}
impl Tab {
    pub fn blank() -> Self {
        Self {
            spaces: true,
            indent: 4,
            ..Default::default()
        }
    }
    pub fn dirty(&self) -> bool {
        self.doc.modified() || self.crlf != self.saved_crlf
    }
    pub fn lang(&self) -> &'static str {
        self.language
            .unwrap_or_else(|| syntax::document_language(self.path.as_deref()))
    }
    pub fn name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| t(Key::Untitled))
    }
    pub fn outline(&mut self) {
        self.outline.clear();
        if self.lang() != "Markdown" || self.doc.body().len_bytes() > 2 * 1024 * 1024 {
            return;
        }
        for (i, row) in self.doc.body().lines().enumerate() {
            if row.get_char(0) == Some('#') {
                let s: String = row.chars().take(120).collect();
                let head = s.trim_start_matches('#');
                if head.starts_with(' ') {
                    self.outline.push((i, head.trim().to_string()))
                }
            }
        }
    }
}
impl App {
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    pub fn title(&self) -> String {
        if self.home {
            return t(Key::AppTitle);
        }
        one(
            if self.tab().dirty() {
                Key::WindowTitleModified
            } else {
                Key::WindowTitle
            },
            self.tab().name(),
        )
    }
    pub fn switch(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.active = i;
        self.home = false;
        self.focus = Focus::Body;
        self.menu = None;
        self.error = None;
        self.scan();
    }
    pub fn add(&mut self, tab: Tab) {
        if self.home {
            self.tabs.clear()
        }
        self.tabs.push(tab);
        self.switch(self.tabs.len() - 1);
    }
    pub fn close_tab(&mut self, i: usize) {
        if self.home || i >= self.tabs.len() {
            return;
        }
        if self.tabs[i].dirty() {
            self.switch(i);
            self.modal = Some(Modal::Close(false));
            return;
        }
        self.remove(i)
    }
    fn remove(&mut self, i: usize) {
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            // Keep a non-editable empty backing buffer for the welcome scene.
            self.tabs.push(Tab::blank());
            self.switch(0);
            self.home = true;
            self.search.open = false;
        } else {
            self.switch((self.active - usize::from(i < self.active)).min(self.tabs.len() - 1))
        }
    }
    pub fn close_window(&mut self) {
        if self.pending.is_some() || self.modal.is_some() {
            return;
        }
        if let Some(i) = self.tabs.iter().position(Tab::dirty) {
            self.switch(i);
            self.modal = Some(Modal::Close(true));
        } else {
            self.exit = true
        }
    }
    pub fn finish_close(&mut self, window: bool) {
        self.remove(self.active);
        if window {
            self.close_window()
        }
    }
}
