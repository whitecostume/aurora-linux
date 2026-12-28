//! Native Aurora editor. AppRunner owns the window, clipboard and input method.
use aurora_common::{
    i18n,
    settings::{FilePlaces, Settings},
    theme::Theme,
};
use aurora_text::{TextInput, TextRenderer};
use aurora_ui::{
    PixelRect as Rect,
    app::{
        AppConfig, AppContext, AppKeysym as Keysym, AppPointerKind, AuroraApp, DropPayload,
        KeyInput, PointerInput, ScrollSteps, run_app,
    },
    ime::{ImePurpose, TextInputSession},
    scene::{CursorHint, HitInfo, SceneNode},
};
use std::{
    env,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};
mod editor {
    include!(concat!(env!("OUT_DIR"), "/i18n_editor.rs"));
}
mod codec;
mod content;
mod dialogs;
mod document;
mod drafts;
mod io;
mod search;
mod sidebar;
mod syntax;
mod tabs;
mod view;
use dialogs::{Action, Focus, Menu, Modal};
use editor::t;
use tabs::Tab;
use view::Frame;
fn num(n: usize) -> String {
    aurora_i18n::format_u64_current(n as u64)
}
fn main() -> anyhow::Result<()> {
    let initial = env::args_os()
        .skip(1)
        .find(|a| !a.to_string_lossy().starts_with('-'))
        .map(PathBuf::from)
        .map(std::path::absolute)
        .transpose()?;
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let mut app = App::new(&settings, initial);
    app.drafts_start();
    // .ev window outer 1184×752 / 696×544 minus the compositor's 1px border and 34px SSD.
    let mut config = AppConfig::new("org.aurora.Editor", app.title(), 1182, 716);
    config.initial_size_from_output =
        Some(|w, h| ((w - 106).clamp(560, 1182), (h - 92).clamp(360, 716)));
    config.min_size = Some((560, 360));
    config.watch_settings = true;
    config.watch_data_files = vec!["recent.json"];
    config.enable_ime = true;
    config.enable_clipboard = true;
    config.enable_drop = true;
    config.tick_interval = Duration::from_millis(100);
    config.settings = Some(settings);
    run_app(config, app)?;
    Ok(())
}
struct App {
    tabs: Vec<Tab>,
    active: usize,
    home: bool,
    home_top: i32,
    exit: bool,
    root: PathBuf,
    expanded: Vec<PathBuf>,
    tree: Vec<sidebar::RailRow>,
    side: bool,
    rail_top: usize,
    recent: Vec<PathBuf>,
    files: Vec<PathBuf>,
    project: Option<mpsc::Receiver<Vec<PathBuf>>>,
    pending: Option<io::Picker>,
    error: Option<String>,
    drop_active: bool,
    follow_caret: bool,
    search: search::Search,
    focus: Focus,
    field: TextInput,
    modal: Option<Modal>,
    menu: Option<Menu>,
    index: usize,
    theme: Theme,
    scale: f32,
    output_scale: f32,
    trigger_focus: Option<Menu>,
    pressed: Option<String>,
    zoom: usize,
    width: i32,
    height: i32,
    text: TextRenderer,
    last_title: String,
    frame: Frame,
    hover: Option<Action>,
    hover_name: Option<String>,
    drag: Option<Action>,
    scroll: ScrollSteps,
    last_tick: Instant,
    blink: Instant,
    appear: Instant,
    draft: Option<PathBuf>,
    drafts: Option<drafts::Session>,
    ime_preedit: Option<(String, i32, i32)>,
    tab_transition: aurora_ui::widgets::motion::ViewTransition<(bool, usize)>,
    side_transition: aurora_ui::widgets::motion::ViewTransition<bool>,
}
impl App {
    fn new(settings: &Settings, initial: Option<PathBuf>) -> Self {
        let root = initial
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("/"));
        let now = Instant::now();
        let mut app = Self {
            tabs: vec![Tab::blank()],
            active: 0,
            home: true,
            home_top: 0,
            exit: false,
            root,
            expanded: vec![],
            tree: vec![],
            side: true,
            rail_top: 0,
            recent: vec![],
            files: vec![],
            project: None,
            pending: None,
            error: None,
            drop_active: false,
            follow_caret: false,
            search: Default::default(),
            focus: Focus::Body,
            field: TextInput::new(),
            modal: None,
            menu: None,
            index: 0,
            theme: Theme::from(settings),
            scale: settings.text_size.factor(),
            output_scale: 1.,
            trigger_focus: None,
            pressed: None,
            zoom: 100,
            width: 0,
            height: 0,
            text: TextRenderer::new(),
            last_title: String::new(),
            frame: Frame::default(),
            hover: None,
            hover_name: None,
            drag: None,
            scroll: Default::default(),
            last_tick: now,
            blink: now,
            appear: now,
            draft: None,
            drafts: None,
            ime_preedit: None,
            tab_transition: aurora_ui::widgets::motion::ViewTransition::default(),
            side_transition: aurora_ui::widgets::motion::ViewTransition::default(),
        };
        if let Some(p) = initial {
            if p.is_dir() {
                app.root = p;
                app.add(Tab::blank())
            } else if matches!(p.try_exists(), Ok(false)) {
                app.add(Tab {
                    path: Some(p),
                    ..Tab::blank()
                })
            } else {
                app.open(&p);
                app.side = true
            }
        }
        app.refresh_tree();
        app.load_recent();
        app
    }
    fn refresh_tree(&mut self) {
        self.tree = sidebar::rail_rows(&self.root, &self.expanded);
        self.rail_top = self.rail_top.min(self.tree.len().saturating_sub(1))
    }
    fn load_recent(&mut self) {
        self.recent = FilePlaces::load()
            .recent
            .into_iter()
            .map(|r| r.path)
            .filter(|p| p.is_file())
            .take(4)
            .collect()
    }
    fn changed(&mut self) {
        self.tab_mut().outline();
        self.scan();
        self.reveal()
    }
    fn insert(&mut self, s: &str) {
        if self.pending.is_some() || self.menu.is_some() {
            return;
        }
        if let Some(field) = self.input() {
            field.insert_str(s);
            self.update_input()
        } else if self.modal.is_none() && !self.home {
            self.tab_mut().doc.insert(&s.replace("\r\n", "\n"));
            self.changed()
        }
    }
    fn key(&mut self, ctx: &mut AppContext<'_>, e: &KeyInput) {
        use Action as A;
        use Keysym as K;
        if self.pending.is_some() || self.overlay_key(e) {
            return;
        }
        let k = e.keysym;
        let ctrl = e.modifiers.ctrl;
        let shift = e.modifiers.shift;
        if ctrl && k == K::v {
            ctx.request_paste();
            return;
        }
        if ctrl && matches!(k, K::c | K::x) {
            let cut = k == K::x;
            if let Some(input) = self.input() {
                if let Some(s) = input.selected_text() {
                    ctx.copy_text(s, Some(e.serial));
                    if cut {
                        input.delete_forward();
                        self.update_input()
                    }
                }
            } else if !self.home
                && let Some(s) = self.tab().doc.selected()
            {
                ctx.copy_text(s, Some(e.serial));
                if cut {
                    self.tab_mut().doc.key(K::Delete, false, false, 1);
                    self.changed()
                }
            }
            return;
        }
        if self.modal.is_some()
            || self.focus != Focus::Body
                && !(ctrl
                    && matches!(
                        k,
                        K::f | K::h | K::s | K::o | K::p | K::n | K::w | K::q | K::Tab
                    ))
        {
            if let Some(field) = self.input() {
                dialogs::edit_field(field, e);
                self.update_input()
            }
            return;
        }
        if ctrl {
            match k {
                K::o => return self.act(A::Open),
                K::n | K::t => return self.act(A::New),
                K::p => return self.act(A::Quick),
                K::q => return self.close_window(),
                _ => {}
            }
        }
        if self.home {
            return;
        }
        if ctrl {
            match k {
                K::Tab | K::ISO_Left_Tab => {
                    let n = self.tabs.len();
                    return self.switch((self.active + if shift { n - 1 } else { 1 }) % n);
                }
                K::w => return self.close_tab(self.active),
                K::f | K::h => return self.act(A::Find(k == K::h)),
                K::g => return self.act(A::Jump),
                K::s | K::S => return self.act(if shift { A::SaveAs } else { A::Save }),
                K::plus | K::equal | K::KP_Add => return self.act(A::Zoom(self.zoom + 10)),
                K::minus | K::KP_Subtract => return self.act(A::Zoom(self.zoom - 10)),
                K::_0 => return self.act(A::Zoom(100)),
                _ => {}
            }
        }
        if e.modifiers.alt && k == K::z {
            return self.act(A::Wrap);
        }
        let page = self.frame.rows.saturating_sub(1);
        let tab = self.tab_mut();
        let before = tab.doc.revision();
        let code = !matches!(tab.lang(), "Text" | "Markdown");
        let indent = if tab.spaces {
            " ".repeat(tab.indent)
        } else {
            "\t".into()
        };
        match k {
            K::Return | K::KP_Enter => tab.doc.newline(&indent, code),
            K::Tab => tab.doc.insert(&indent),
            K::slash if ctrl && code => tab.doc.comment(syntax::comment(tab.lang())),
            K::Up | K::Down if e.modifiers.alt => tab.doc.move_line(k == K::Up),
            _ => {
                if !tab.doc.key(k, ctrl, shift, page)
                    && !ctrl
                    && !e.modifiers.alt
                    && let Some(s) = &e.utf8
                    && s.chars().all(|c| !c.is_control())
                {
                    tab.doc.type_text(s, code)
                }
            }
        }
        if before != tab.doc.revision() {
            self.changed()
        } else {
            self.reveal()
        }
    }
    fn transition(&mut self, had_modal: bool) {
        if !had_modal && self.modal.is_some() {
            self.index = 0;
            self.appear = Instant::now()
        }
    }
}
impl AuroraApp for App {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        if self.width == 0
            || (self.width > view::metrics::COMPACT) != (ctx.width() > view::metrics::COMPACT)
        {
            self.side = ctx.width() > view::metrics::COMPACT
        }
        self.output_scale = ctx.scale_factor();
        self.width = ctx.width();
        self.height = ctx.height();
        let mut root = self.draw();
        let animator = ctx.animator();
        // UF36: editor-specific Motion v2 animations applied post-layout so
        // `view/` layout bounds stay exact for `just editor-reference`.
        // 1) Tab switch / tab close settle on tab strip + subtle content fade.
        let (tab_gen, _) = self.tab_transition.observe((self.home, self.active), 0);
        if tab_gen > 0
            && let Some(target) = aurora_ui::widgets::motion::find_node_mut(&mut root, "tabs")
        {
            aurora_ui::widgets::motion::apply_view_transition(
                target,
                animator,
                "editor.tabs",
                tab_gen,
                0.0,
                0.0,
                aurora_ui::anim::SpringConfig::SNAPPY,
            );
        }
        // 2) Find & replace bar smooth slide-down reveal.
        if self.search.open
            && let Some(find_node) = aurora_ui::widgets::motion::find_node_mut(&mut root, "find")
        {
            aurora_ui::widgets::motion::apply_panel_reveal(
                find_node,
                animator,
                "editor.find",
                0.0,
                -22.0,
                1.0,
            );
        }
        // 3) Sidebar fold/reveal horizontal spring slide.
        let (side_gen, _) = self.side_transition.observe(self.side, 0);
        if self.side
            && side_gen > 0
            && let Some(tree_node) = aurora_ui::widgets::motion::find_node_mut(&mut root, "tree")
        {
            aurora_ui::widgets::motion::apply_view_transition(
                tree_node,
                animator,
                "editor.side",
                side_gen,
                -18.0,
                0.0,
                aurora_ui::anim::SpringConfig::SMOOTH,
            );
        }
        aurora_ui::widgets::chrome::visit_controls(
            &mut root,
            (self.width, self.height),
            |node, _, _| {
                if node.semantics.as_ref().is_some_and(|s| s.role == "button") {
                    let hovered = node.name == self.hover_name;
                    aurora_ui::widgets::chrome::hover_fill(node, animator, &self.theme, hovered);
                }
            },
        );
        root
    }
    fn after_present(&mut self, ctx: &mut AppContext<'_>) {
        let title = self.title();
        if title != self.last_title {
            ctx.set_title(&title);
            self.last_title = title
        }
        ctx.sync_ime_raw(self.frame.ime.map(|rect| (rect, ImePurpose::Normal)));
    }
    fn tick_timeout(&self, default: Duration) -> Duration {
        if !self.theme.reduce_motion && self.appear.elapsed().as_millis() < 175 {
            Duration::from_millis(16)
        } else {
            default
        }
    }
    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        let had = self.modal.is_some();
        let mut redraw = self.poll_picker();
        self.transition(had);
        if let Some(rx) = &self.project {
            for _ in 0..8 {
                match rx.try_recv() {
                    Ok(paths) => {
                        self.files.extend(paths);
                        redraw = true
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.project = None;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        if self.last_tick.elapsed().as_millis() >= 530 {
            self.last_tick = Instant::now();
            self.check_disk();
            self.save_draft();
            redraw = true
        }
        if redraw || self.appear.elapsed().as_millis() < 260 {
            ctx.request_redraw()
        }
        if self.exit {
            ctx.request_exit()
        }
    }
    fn on_settings_changed(&mut self, ctx: &mut AppContext<'_>, s: &Settings) {
        self.theme = Theme::from(s);
        self.scale = s.text_size.factor();
        ctx.request_redraw()
    }
    fn on_data_changed(&mut self, ctx: &mut AppContext<'_>) {
        self.load_recent();
        ctx.request_redraw()
    }
    fn on_focus_gained(&mut self, ctx: &mut AppContext<'_>) {
        self.check_disk();
        self.refresh_tree();
        ctx.request_redraw()
    }
    fn on_focus_lost(&mut self, ctx: &mut AppContext<'_>) {
        self.menu = None;
        self.pressed = None;
        self.hover_name = None;
        self.hover = None;
        self.trigger_focus = None;
        self.drag = None;
        self.ime_preedit = None;
        ctx.request_redraw()
    }
    fn on_paste(&mut self, ctx: &mut AppContext<'_>, text: String) {
        self.insert(&text);
        ctx.request_redraw()
    }
    fn on_ime_ready(&mut self, ctx: &mut AppContext<'_>, ime: &mut TextInputSession) {
        let (commit, preedit_changed) = ime.take_raw();
        let mut redraw = preedit_changed;
        self.ime_preedit = ime
            .preedit()
            .map(|(text, begin, end)| (text.to_owned(), begin, end));
        if let Some(s) = commit {
            self.insert(&s);
            redraw = true;
        }
        if redraw {
            self.blink = Instant::now();
            ctx.request_redraw()
        }
    }
    fn on_drop_hover(&mut self, ctx: &mut AppContext<'_>, _: f64, _: f64, active: bool) {
        self.drop_active = active;
        ctx.request_redraw()
    }
    fn on_drop(&mut self, ctx: &mut AppContext<'_>, payload: DropPayload) {
        self.drop_active = false;
        if self.pending.is_none() && self.modal.is_none() {
            self.apply_drop(payload)
        }
        ctx.request_redraw()
    }
    fn on_close_requested(&mut self, ctx: &mut AppContext<'_>) -> bool {
        self.close_window();
        self.index = 0;
        ctx.request_redraw();
        self.exit
    }
    fn repeat_space(&self) -> bool {
        true
    }
    fn on_key(&mut self, ctx: &mut AppContext<'_>, e: KeyInput) {
        if !e.pressed {
            return;
        }
        let had = self.modal.is_some();
        self.blink = Instant::now();
        self.key(ctx, &e);
        self.transition(had);
        if self.exit {
            ctx.request_exit()
        } else {
            ctx.request_redraw()
        }
    }
    fn cursor_hint_at(&self, _hit: Option<&HitInfo>, x: f64, y: f64) -> CursorHint {
        match self.frame.hit(x, y) {
            Some(Action::Input(_) | Action::Select) => CursorHint::Text,
            None | Some(Action::Block) => CursorHint::Default,
            _ => CursorHint::Pointer,
        }
    }
    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        if self.pending.is_some() {
            return;
        }
        let hover_name = if matches!(event.kind, AppPointerKind::Leave { .. }) {
            None
        } else {
            event.hit.as_ref().and_then(|h| h.name.clone())
        };
        if self.hover_name == hover_name
            && matches!(event.kind, AppPointerKind::Motion { .. })
            && self.drag.is_none()
            && self.frame.hit(event.x, event.y) == self.hover
        {
            return;
        }
        self.hover_name = hover_name;
        let had = self.modal.is_some();
        self.pointer(event);
        self.transition(had);
        if self.exit {
            ctx.request_exit()
        } else {
            ctx.request_redraw()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::i18n::Language;
    use std::sync::Mutex;

    /// Serializes the tests that change the process language or XDG_CONFIG_HOME;
    /// the catalogue's `t()` reads process-global state.
    pub(super) static CHROME_LOCK: Mutex<()> = Mutex::new(());
    use super::sidebar::rail_heading;
    #[test]
    fn external_same_name_and_close_whole_window() {
        let _lock = CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let paths = ["a", "b"].map(|name| {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            let p = folder.join("same.rs");
            std::fs::write(&p, name).unwrap();
            p
        });
        let mut app = App::new(&Settings::default(), Some(paths[0].clone()));
        app.insert("edit");
        app.open(&paths[1]);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.root, paths[0].parent().unwrap());
        app.open(&paths[0]);
        assert_eq!(app.active, 0);
        app.open(&dir.path().join("missing"));
        assert_eq!(app.active, 0);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tab().doc.body(), "edita");
        app.switch(1);
        app.close_window();
        assert!(!app.exit);
        assert_eq!(app.active, 0);
        app.act(Action::Cancel);
        assert!(app.tab().dirty());
        app.close_window();
        app.act(Action::Accept);
        assert!(app.exit);
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "edita");
        assert_eq!(std::fs::read_to_string(&paths[1]).unwrap(), "b");
    }
    #[test]
    fn same_trigger_closes_encoding_submenus() {
        let _lock = CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new(&Settings::default(), None);
        app.act(Action::New);
        for sub in [Menu::Reopen, Menu::Convert] {
            app.act(Action::Menu(Menu::Encoding));
            app.act(Action::Menu(sub));
            assert_eq!(app.menu, Some(sub));
            app.act(Action::Menu(Menu::Encoding));
            assert_eq!(app.menu, None)
        }
        app.act(Action::Menu(Menu::Encoding));
        app.act(Action::Menu(Menu::Indent));
        assert_eq!(app.menu, Some(Menu::Indent));
        app.act(Action::Menu(Menu::Indent));
        assert!(app.menu.is_none())
    }
    #[test]
    fn studio_client_at_reference_size() {
        use aurora_scene::{Rect as R, raster::RasterTarget};
        let _guard = CHROME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let settings = Settings {
            text_size: aurora_common::settings::TextSize::Normal,
            dark: true,
            reduce_motion: true,
            ..Settings::default()
        };
        i18n::set_language(Language::ZhCn);
        let mut app = App::new(&settings, None);
        app.width = 1182;
        app.height = 716;
        app.recent.clear();
        let tmp = tempfile::tempdir().unwrap();
        app.root = tmp.path().to_path_buf();
        app.refresh_tree();
        for scene in ["blank", "split", "encoding", "goto", "quick", "replace"] {
            app.output_scale = 1.;
            match scene {
                "split" => {
                    app.act(Action::New);
                    app.act(Action::Lang("Markdown"));
                    app.act(Action::Preview);
                    app.tab_mut().doc = document::Document::from_text("\n\n\n\n\n\n");
                    app.tab_mut().doc.set(6, false);
                }
                "encoding" => {
                    app.act(Action::Preview);
                    app.act(Action::Lang("Text"));
                    app.tab_mut().encoding = codec::Encoding::Gb18030;
                    app.tab_mut().crlf = true;
                    app.tab_mut().wrap = false;
                    app.tab_mut().doc = document::Document::from_text("\n\n");
                    app.tab_mut().doc.set(2, false);
                    app.act(Action::Menu(Menu::Encoding))
                }
                "goto" => {
                    app.menu = None;
                    app.act(Action::Jump);
                }
                "quick" => {
                    app.modal = Some(Modal::Quick);
                    app.field.clear();
                    app.files = (0..8)
                        .map(|i| app.root.join(format!("note-{i}.md")))
                        .collect();
                }
                "replace" => {
                    app.modal = None;
                    app.act(Action::Find(true));
                    app.search.query.set_text("窗口");
                    app.search.replacement.set_text("应用窗口");
                    app.tab_mut().doc = document::Document::from_text(&"窗口 ".repeat(9));
                    app.scan();
                    app.find_next(1);
                }
                _ => {}
            }
            let snap = app.draw().snapshot(&app.theme);
            assert_eq!(snap.find_by_name("bar"), Some(R::xywh(0, 0, 1182, 46)));
            if scene == "blank" {
                let new = app
                    .frame
                    .hits
                    .iter()
                    .find(|(r, a)| *a == Action::New && r.y > 46)
                    .unwrap()
                    .0;
                assert_eq!(new, Rect::new(251, 386, 275, 40));
            } else {
                assert_eq!(snap.find_by_name("status"), Some(R::xywh(0, 680, 1182, 36)));
                assert_eq!(
                    app.frame.source,
                    if scene == "replace" {
                        Rect::new(224, 184, 958, 496)
                    } else {
                        Rect::new(224, 82, if scene == "split" { 479 } else { 958 }, 598)
                    }
                );
                assert_eq!(app.gutter(), 50);
            }
            if scene == "encoding" {
                let anchor = app
                    .frame
                    .hits
                    .iter()
                    .find(|(_, a)| *a == Action::Menu(Menu::Encoding))
                    .unwrap()
                    .0;
                let r = app.frame.menu;
                assert_eq!((r.width, r.height), (212, 110));
                // A font-dependent x is checked with the packaged fonts by
                // editor-reference. All hosts must preserve the title gap and anchor.
                assert!((r.y as f32 - 570.5).abs() <= 0.5);
                assert_eq!(snap.find_by_name("editor.card"), Some(view::bounds(r)));
                assert_eq!(r.y + r.height + 6, anchor.y);
                assert_eq!(r.x + r.width, anchor.x + anchor.width)
            }
            let Some(out) = env::var_os("AURORA_EDITOR_REFERENCE").map(PathBuf::from) else {
                continue;
            };
            std::fs::create_dir_all(&out).unwrap();
            for scale_120 in [120u32, 150, 180, 240] {
                app.output_scale = scale_120 as f32 / 120.;
                let snap = app.draw().snapshot(&app.theme);
                std::fs::write(
                    out.join(format!("{scene}-scene-{scale_120}.json")),
                    snap.layout_json().unwrap(),
                )
                .unwrap();
                let width = (1182 * scale_120).div_ceil(120);
                let height = (716 * scale_120).div_ceil(120);
                let mut pixels = vec![0u8; (width * height * 4) as usize];
                RasterTarget {
                    pixels: &mut pixels,
                    width: width as i32,
                    height: height as i32,
                    stride: width as usize * 4,
                    scale_120,
                }
                .paint_with_text(&snap, None, Some(&app.text))
                .unwrap();
                for px in pixels.as_chunks_mut::<4>().0 {
                    px.swap(0, 2)
                }
                image::save_buffer(
                    out.join(format!("{scene}-native-{scale_120}.png")),
                    &pixels,
                    width,
                    height,
                    image::ColorType::Rgba8,
                )
                .unwrap()
            }
        }
    }
    #[test]
    fn the_rail_heading_follows_the_delivery_uppercase() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pseudo = i18n::pseudo_locale();
        i18n::set_pseudo_locale(false);

        i18n::set_language(Language::En);
        assert_eq!(rail_heading(), "EXPLORER");
        i18n::set_language(Language::Fr);
        assert_eq!(rail_heading(), "EXPLORATEUR");
        i18n::set_language(Language::It);
        assert_eq!(rail_heading(), "ESPLORA RISORSE");
        i18n::set_language(Language::Ja);
        assert_eq!(
            rail_heading(),
            "エクスプローラー",
            "CJK has no case and must stay unchanged"
        );

        i18n::set_language(Language::ZhCn);
        i18n::set_pseudo_locale(pseudo);
    }

    #[test]
    fn every_editor_key_has_nine_languages() {
        let mut seen = std::collections::HashSet::new();
        for key in editor::ALL {
            assert!(seen.insert(*key), "{key:?} is listed twice in ALL");
            for language in Language::ALL {
                assert!(
                    !editor::text(language, *key).trim().is_empty(),
                    "{key:?} has no text in {language:?}"
                );
            }
        }
    }

    #[test]
    fn every_editor_key_keeps_its_placeholder_count() {
        for key in editor::ALL {
            let expected = editor::text(Language::En, *key).matches("$arg").count();
            for language in Language::ALL {
                let actual = editor::text(language, *key).matches("$arg").count();
                assert_eq!(
                    actual, expected,
                    "{key:?} has {actual} placeholders in {language:?}, English has {expected}"
                );
            }
        }
    }

    #[test]
    fn the_chrome_templates_fill_in_order() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pseudo = i18n::pseudo_locale();
        i18n::set_pseudo_locale(false);

        i18n::set_language(Language::En);
        assert_eq!(
            editor::three(editor::Key::StatusLine, 18, 24, 5),
            "Ln 18, Col 24   lines: 5"
        );
        assert_eq!(
            editor::two(editor::Key::OpenFailed, "a.txt", "denied"),
            "Could not open a.txt: denied"
        );
        assert_eq!(
            editor::one(editor::Key::SavedPath, "/tmp/a.txt"),
            "Saved /tmp/a.txt"
        );

        i18n::set_language(Language::De);
        assert_eq!(
            editor::one(editor::Key::SavedPath, "/tmp/a.txt"),
            "/tmp/a.txt gespeichert"
        );

        i18n::set_language(Language::ZhCn);
        i18n::set_pseudo_locale(pseudo);
    }

    #[test]
    fn the_language_is_read_from_the_shared_settings_file() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = env::temp_dir().join(format!("aurora-editor-language-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("aurora")).unwrap();
        std::fs::write(
            root.join("aurora").join("settings.json"),
            r#"{"language": "ru"}"#,
        )
        .unwrap();

        let previous = env::var_os("XDG_CONFIG_HOME");
        // Settings::path resolves the env var lazily; the lock keeps this test
        // from racing the other tests that render chrome.
        unsafe { env::set_var("XDG_CONFIG_HOME", &root) };
        let settings = Settings::load();
        i18n::set_language(settings.language);
        let active = i18n::language();
        match previous {
            Some(value) => unsafe { env::set_var("XDG_CONFIG_HOME", value) },
            None => unsafe { env::remove_var("XDG_CONFIG_HOME") },
        }
        i18n::set_language(Language::ZhCn);
        let _ = std::fs::remove_dir_all(root);

        assert_eq!(settings.language, Language::Ru);
        assert_eq!(active, Language::Ru);
    }
}

#[cfg(test)]
mod component_tests;
