use super::{
    App, KeyInput, Keysym, PathBuf, Tab,
    codec::{ENCODINGS, Encoding},
    editor::{Key as K, one, t},
    io::{Save, Stamp},
    num,
    syntax::LANGUAGES,
};
use aurora_text::{Movement, TextInput};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Body,
    Query,
    Replacement,
    Field,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    More,
    Tabs,
    Encoding,
    Reopen,
    Convert,
    Indent,
    Eol,
    Language,
    Zoom,
}
impl Menu {
    pub fn anchor(self) -> Self {
        match self {
            Self::Reopen | Self::Convert => Self::Encoding,
            _ => self,
        }
    }
    pub fn title(self) -> String {
        t(match self {
            Self::More => return String::new(),
            Self::Tabs => K::AllTabs,
            Self::Encoding => K::Encoding,
            Self::Reopen => K::Reopen,
            Self::Convert => K::Convert,
            Self::Indent => K::Indent,
            Self::Eol => K::Eol,
            Self::Language => K::Language,
            Self::Zoom => K::Zoom,
        })
    }
}
pub enum Modal {
    Quick,
    Jump,
    Close(bool),
    Reload(Option<Encoding>),
    Convert(Encoding),
    Overwrite(PathBuf, Stamp, Save),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    New,
    Open,
    Quick,
    Side,
    Save,
    SaveAs,
    Tab(usize),
    Close(usize),
    File(PathBuf),
    Folder(PathBuf),
    Jump,
    Line(usize),
    Menu(Menu),
    Decode(Encoding),
    Encode(Encoding),
    Eol(bool),
    Lang(&'static str),
    Zoom(usize),
    Indent(bool, usize),
    Wrap,
    Preview,
    Find(bool),
    Expand,
    Hide,
    Exact,
    Word,
    Regex,
    Next(isize),
    Replace(bool),
    Input(Focus),
    Cancel,
    Discard,
    Accept,
    Reload,
    Keep,
    Dismiss,
    Restore,
    Scroll(bool),
    Select,
    Block,
}
impl App {
    pub fn options(&self, m: Menu) -> Vec<(String, Action, bool)> {
        use Action as A;
        let tab = self.tab();
        match m {
            Menu::Tabs => self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, d)| (d.name(), A::Tab(i), i == self.active))
                .collect(),
            Menu::More => {
                let mut list = vec![(format!("{}    Ctrl P", t(K::Quick)), A::Quick, false)];
                if !self.home {
                    list.extend([
                        (
                            format!("{}…    Ctrl Shift S", t(K::SaveAs)),
                            A::SaveAs,
                            false,
                        ),
                        (format!("{}    Ctrl H", t(K::Replace)), A::Find(true), false),
                        (format!("{}    Ctrl G", t(K::Jump)), A::Jump, false),
                        (format!("{}    Alt Z", t(K::Wrap)), A::Wrap, tab.wrap),
                        (t(K::Zoom), A::Menu(Menu::Zoom), false),
                        (
                            format!("{}    Ctrl W", t(K::CloseTab)),
                            A::Close(self.active),
                            false,
                        ),
                    ])
                }
                list
            }
            Menu::Encoding => vec![
                (t(K::Reopen), A::Menu(Menu::Reopen), false),
                (t(K::Convert), A::Menu(Menu::Convert), false),
            ],
            Menu::Reopen | Menu::Convert => ENCODINGS
                .into_iter()
                .map(|e| {
                    (
                        e.label().into(),
                        if m == Menu::Reopen {
                            A::Decode(e)
                        } else {
                            A::Encode(e)
                        },
                        e == tab.encoding,
                    )
                })
                .collect(),
            Menu::Eol => vec![
                ("LF".into(), A::Eol(false), !tab.crlf),
                ("CRLF".into(), A::Eol(true), tab.crlf),
            ],
            Menu::Language => LANGUAGES
                .iter()
                .map(|&l| (l.into(), A::Lang(l), l == tab.lang()))
                .collect(),
            Menu::Zoom => [75, 90, 100, 110, 125, 150, 175, 200]
                .into_iter()
                .map(|z| (format!("{}%", num(z)), A::Zoom(z), z == self.zoom))
                .collect(),
            Menu::Indent => [true, false]
                .into_iter()
                .flat_map(|spaces| {
                    [2, 4, 8].into_iter().map(move |n| {
                        (
                            indent_label(spaces, n),
                            A::Indent(spaces, n),
                            spaces == tab.spaces && n == tab.indent,
                        )
                    })
                })
                .collect(),
        }
    }
    pub fn act(&mut self, a: Action) {
        use Action as A;
        use aurora_common::ipc::{SoundEvent, emit_sound_event};
        let old = self.menu.take();
        match &a {
            A::Menu(_) | A::Input(_) | A::Select | A::Block | A::Scroll(_) => {}
            A::Tab(i) if *i != self.active => emit_sound_event(SoundEvent::TabSwitch, None),
            A::Tab(_) => {}
            _ => emit_sound_event(SoundEvent::ButtonClick, None),
        }
        match a {
            A::Menu(m) => {
                self.menu = aurora_ui::widgets::chrome::toggle_menu(old, m, Menu::anchor);
                if self.menu.is_some() {
                    emit_sound_event(SoundEvent::MenuOpen, None);
                    self.index = self.options(m).iter().position(|r| r.2).unwrap_or(0);
                    self.appear = std::time::Instant::now()
                } else {
                    emit_sound_event(SoundEvent::MenuClose, None);
                }
            }
            A::Open => self.picker(None),
            A::New => self.add(Tab::blank()),
            A::Side => self.side = !self.side,
            A::Quick => {
                self.field.clear();
                self.index = 0;
                self.modal = Some(Modal::Quick);
                self.files.clear();
                let (tx, rx) = std::sync::mpsc::channel();
                self.project = Some(rx);
                let root = self.root.clone();
                std::thread::spawn(move || super::sidebar::project_files(root, tx));
            }
            A::File(p) => {
                self.modal = None;
                self.project = None;
                self.open(&p)
            }
            A::Folder(p) => {
                if self.expanded.contains(&p) {
                    self.expanded.retain(|path| path != &p)
                } else {
                    self.expanded.push(p)
                }
                self.refresh_tree()
            }
            A::Save => self.save(Save::default()),
            A::SaveAs => self.picker(Some(Save::default())),
            A::Tab(i) => self.switch(i),
            A::Close(i) => self.close_tab(i),
            A::Jump => {
                self.field.set_text(format!(
                    "{},{}",
                    self.tab().doc.row() + 1,
                    self.tab().doc.column() + 1
                ));
                self.field.select_all();
                self.modal = Some(Modal::Jump)
            }
            A::Line(i) => {
                if self.width <= super::view::metrics::COMPACT {
                    self.side = false
                }
                self.tab_mut().doc.jump(i, 0);
                self.focus = Focus::Body;
                self.reveal()
            }
            A::Decode(e) => {
                if self.tab().path.is_some() {
                    if self.tab().dirty() {
                        self.modal = Some(Modal::Reload(Some(e)))
                    } else {
                        self.reload(Some(e))
                    }
                }
            }
            A::Encode(e) => self.modal = Some(Modal::Convert(e)),
            A::Indent(spaces, n) => {
                self.tab_mut().spaces = spaces;
                self.tab_mut().indent = n
            }
            A::Eol(crlf) => self.tab_mut().crlf = crlf,
            A::Lang(lang) => {
                let tab = self.tab_mut();
                tab.language = Some(lang);
                if lang != "Markdown" {
                    tab.split = false
                }
                tab.outline()
            }
            A::Zoom(z) => {
                self.zoom = z.clamp(75, 200);
                self.reveal()
            }
            A::Wrap => {
                let tab = self.tab_mut();
                tab.wrap = !tab.wrap;
                tab.wrap_offset = 0;
                tab.left = 0;
                self.reveal()
            }
            A::Preview => {
                if self.tab().lang() == "Markdown" {
                    let tab = self.tab_mut();
                    tab.split = !tab.split;
                    tab.wrap_offset = 0;
                    tab.wrap = true;
                    tab.left = 0;
                    self.reveal()
                }
            }
            A::Find(expanded) => {
                self.search.open = true;
                self.search.expanded = expanded;
                self.focus = Focus::Query;
                if let Some(s) = self
                    .tab()
                    .doc
                    .selected()
                    .filter(|s| !s.contains('\n') && s.len() < 512)
                {
                    self.search.query.set_text(s)
                }
                self.search.query.select_all();
                self.scan();
                self.find_next(0)
            }
            A::Expand => {
                self.search.expanded = !self.search.expanded;
                self.focus = Focus::Query
            }
            A::Hide => {
                self.search.open = false;
                self.focus = Focus::Body;
                self.scan()
            }
            A::Exact | A::Word | A::Regex => {
                let s = &mut self.search;
                match a {
                    A::Exact => s.exact = !s.exact,
                    A::Word => s.word = !s.word,
                    _ => s.regex = !s.regex,
                }
                self.scan();
                self.find_next(0)
            }
            A::Next(d) => self.find_next(d),
            A::Replace(all) => self.replace_hits(all),
            A::Input(f) => {
                if f != Focus::Field {
                    self.focus = f
                }
            }
            A::Cancel => {
                self.modal = None;
                self.project = None
            }
            A::Discard => {
                if let Some(Modal::Close(window)) = self.modal.take() {
                    self.finish_close(window)
                }
            }
            A::Accept => match self.modal.take() {
                Some(Modal::Jump) => {
                    let mut parts = self
                        .field
                        .text()
                        .split([',', ':'])
                        .map(|s| s.trim().parse::<usize>().unwrap_or(0));
                    let row = parts.next().unwrap_or(0);
                    let col = parts.next().unwrap_or(1);
                    if row == 0
                        || row > self.tab().doc.lines()
                        || col == 0
                        || parts.next().is_some()
                    {
                        self.modal = Some(Modal::Jump);
                        self.field.select_all()
                    } else {
                        self.tab_mut().doc.jump(row - 1, col - 1);
                        self.focus = Focus::Body;
                        self.reveal()
                    }
                }
                Some(Modal::Close(window)) => self.save(Save {
                    close: Some(window),
                    encoding: None,
                }),
                Some(Modal::Reload(enc)) => self.reload(enc),
                Some(Modal::Convert(enc)) => self.save(Save {
                    encoding: Some(enc),
                    close: None,
                }),
                Some(Modal::Overwrite(path, s, save)) => self.commit(path, Some(s), save),
                _ => {}
            },
            A::Reload => self.modal = Some(Modal::Reload(None)),
            A::Keep => self.tab_mut().ignore_change = true,
            A::Dismiss => {
                self.error = None;
                self.draft = None
            }
            A::Restore => self.restore(),
            A::Scroll(_) | A::Select | A::Block => {}
        }
    }
    pub fn input(&mut self) -> Option<&mut TextInput> {
        match self.modal {
            Some(Modal::Jump | Modal::Quick) => Some(&mut self.field),
            Some(_) => None,
            None => match self.focus {
                Focus::Query => Some(&mut self.search.query),
                Focus::Replacement => Some(&mut self.search.replacement),
                _ => None,
            },
        }
    }
    pub fn update_input(&mut self) {
        if self.modal.is_some() {
            self.index = 0
        } else if self.focus == Focus::Query {
            self.scan();
            self.find_next(0)
        }
    }
    pub fn results(&self) -> Vec<PathBuf> {
        let q = self.field.text().to_lowercase();
        self.files
            .iter()
            .filter(|p| {
                p.strip_prefix(&self.root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&q)
            })
            .cloned()
            .collect()
    }
    pub fn overlay_key(&mut self, event: &KeyInput) -> bool {
        use Action as A;
        use Keysym as K;
        let k = event.keysym;
        let enter = matches!(k, K::Return | K::KP_Enter);
        if k == K::Escape {
            if aurora_ui::widgets::chrome::dismiss_menu(
                &mut self.menu,
                &mut self.trigger_focus,
                Menu::anchor,
            ) {
                return true;
            }
            if self.modal.is_some() {
                self.act(A::Cancel)
            } else if self.search.open {
                self.act(A::Hide)
            } else if self.width <= super::view::metrics::COMPACT && self.side {
                self.side = false
            } else {
                self.close_window()
            }
            return true;
        }
        if let Some(m) = self.trigger_focus.take()
            && (enter || k == K::space || k == K::Down)
        {
            self.act(A::Menu(m));
            return true;
        }
        if let Some(m) = self.menu {
            let items = self.options(m);
            if enter || k == K::space {
                if let Some(option) = items.get(self.index) {
                    self.act(option.1.clone())
                }
            } else {
                self.navigate(event, items.len());
            }
            return true;
        }
        match self.modal {
            Some(Modal::Quick) => {
                let results = self.results();
                if event.modifiers.ctrl && k == K::o {
                    self.picker(None);
                    return true;
                }
                if enter {
                    if let Some(p) = results.get(self.index) {
                        self.act(A::File(p.clone()))
                    }
                    return true;
                }
                if self.navigate(event, results.len()) {
                    return true;
                }
            }
            Some(Modal::Jump) => {
                if enter {
                    self.act(A::Accept);
                    return true;
                }
            }
            Some(_) => {
                let buttons = if matches!(self.modal, Some(Modal::Close(_))) {
                    3
                } else {
                    2
                };
                if enter || k == K::space {
                    self.act([A::Cancel, A::Accept, A::Discard][self.index % buttons].clone())
                } else {
                    self.navigate(event, buttons);
                }
                return true;
            }
            None => {
                if self.search.open {
                    if k == K::F3 || enter && self.focus != Focus::Body {
                        self.act(if enter && self.focus == Focus::Replacement {
                            A::Replace(false)
                        } else {
                            A::Next(if event.modifiers.shift { -1 } else { 1 })
                        });
                        return true;
                    }
                    if !event.modifiers.ctrl
                        && self.focus != Focus::Body
                        && matches!(k, K::Tab | K::ISO_Left_Tab)
                    {
                        self.focus = if self.focus == Focus::Query && self.search.expanded {
                            Focus::Replacement
                        } else {
                            Focus::Query
                        };
                        return true;
                    }
                }
            }
        }
        false
    }
    fn navigate(&mut self, event: &KeyInput, count: usize) -> bool {
        let backwards = match event.keysym {
            Keysym::Up | Keysym::ISO_Left_Tab => true,
            Keysym::Down => false,
            Keysym::Tab => event.modifiers.shift,
            _ => return false,
        };
        self.index = aurora_ui::widgets::chrome::cycle_focus(self.index, count, backwards);
        true
    }
}
pub fn edit_field(input: &mut TextInput, e: &KeyInput) {
    let shift = e.modifiers.shift;
    match e.keysym {
        Keysym::a if e.modifiers.ctrl => input.select_all(),
        Keysym::BackSpace => {
            input.backspace();
        }
        Keysym::Delete => {
            input.delete_forward();
        }
        Keysym::Left => input.move_caret(Movement::Left, shift),
        Keysym::Right => input.move_caret(Movement::Right, shift),
        Keysym::Home => input.move_caret(Movement::Home, shift),
        Keysym::End => input.move_caret(Movement::End, shift),
        _ => {
            if let Some(s) = &e.utf8
                && !e.modifiers.ctrl
            {
                input.insert_str(s);
            }
        }
    }
}
pub fn indent_label(spaces: bool, n: usize) -> String {
    if spaces {
        one(K::Spaces, num(n))
    } else {
        format!("Tab {}", num(n))
    }
}
