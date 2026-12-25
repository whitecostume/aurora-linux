//! Aurora Editor — the native text editor.
//!
//! A single window: a status/toolbar strip, the text area with a line-number
//! gutter, and a find bar. Editing lives in `aurora_text::Document` (pure
//! state, unit-tested). This entry point wires the editor to AppRunner.
//!
//! Keys follow the usual desktop conventions:
//!
//! | Keys | Action |
//! |---|---|
//! | arrows / Home / End / PageUp / PageDown | move (Shift extends) |
//! | Ctrl+Left/Right | word movement |
//! | Ctrl+A / C / X / V | select all, copy, cut, paste |
//! | Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y | undo, redo |
//! | Ctrl+S / Ctrl+Shift+S / Ctrl+O | save, save as, open |
//! | Ctrl+F / F3 / Shift+F3 | find, next, previous |
//! | Escape | close the find bar, else the window |

use std::{
    env,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::Result;
use aurora_common::{
    i18n,
    settings::{Settings, TextSize},
};

mod editor {
    include!(concat!(env!("OUT_DIR"), "/i18n_editor.rs"));
}
use aurora_text::{Document, Position, TextRenderer};
use aurora_ui::PixelRect as Rect;
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppKeysym as Keysym, AppPointerKind, AuroraApp, DropPayload,
        KeyInput, PointerInput, run_app,
    },
    ime::{ImePurpose, TextInputSession},
    scene::{CursorHint, HitInfo, PresentBackend, SceneNode},
};

mod dialogs;
mod document;
mod io;
mod search;
mod sidebar;
mod syntax;
mod tabs;
mod view;

use dialogs::{Prompt, PromptKind};
use sidebar::RailRow;
use tabs::EditorTab;
use view::{GUTTER, PADDING, Palette, RAIL, TOOLBAR, TabHit};

fn main() -> Result<()> {
    let initial: Option<PathBuf> = env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-'))
        .map(PathBuf::from);
    let settings = Settings::load();
    i18n::set_language(settings.language);

    let mut document = match &initial {
        Some(path) => match Document::open(path) {
            Ok(document) => document,
            Err(err) => {
                eprintln!("could not open {}: {err}", path.display());
                Document::empty()
            }
        },
        None => Document::empty(),
    };
    // A path given on the command line is remembered even when the file did
    // not exist yet, so Ctrl+S creates it.
    if document.path().is_none()
        && let Some(path) = &initial
    {
        document.set_path(path);
    }
    let title = initial
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| editor::t(editor::Key::Untitled).to_string());
    let initial_window_title = editor::one(editor::Key::WindowTitle, &title);

    // The rail's root: the open document's directory, else the working
    // directory. A file given on the command line that does not exist yet has
    // a path but no directory on disk; its parent is still the right root, and
    // `rail_entries` returns nothing for a directory that is not there.
    let rail_root = initial
        .as_ref()
        .and_then(|path| path.parent())
        .filter(|parent| parent.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| env::current_dir().ok())
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"));

    let mut config = AppConfig::new("org.aurora.Editor", &initial_window_title, 900, 620);
    config.min_size = Some((560, 360));
    config.backend = PresentBackend::Auto;
    config.tick_interval = Duration::from_millis(120);
    config.watch_settings = true;
    config.enable_clipboard = true;
    config.enable_drop = true;
    config.enable_ime = true;
    config.settings = Some(settings.clone());

    let mut app = App {
        drop_active: false,
        picker_rx: None,
        width: 900,
        height: 620,
        exit: false,
        text: TextRenderer::new(),
        tabs: vec![EditorTab::new(document)],
        active_tab: 0,
        prompt: None,
        status: None,
        cell_width: 0.0,
        caret_visible: true,
        last_blink: Instant::now(),
        ime_cursor: None,
        needs_redraw: true,
        palette: Palette::from_settings(&settings),
        text_size: settings.text_size,
        scroll_steps: Default::default(),
        rail_scroll: 0,
        rail_root,
        rail_expanded: Vec::new(),
        rail_hits: Vec::new(),
        hovered_rail: None,
        tab_close: None,
        tab_hits: Vec::new(),
        menu_open_btn: None,
        menu_new_btn: None,
        add_tab_btn: None,
        last_title: initial_window_title,
    };
    app.update_text_metrics();

    run_app(config, app)?;
    Ok(())
}

/// A status-bar message, kept as data rather than a rendered string.
///
/// The status bar is one of the few places that keeps text between frames. If
/// it stored the formatted sentence, a language switch would leave the old
/// language there until the next action; re-rendering from these variants on
/// every paint makes the mtime poll sufficient.
enum Status {
    Opened(String),
    OpenFailed { path: String, error: String },
    Saved(String),
    SaveFailed(String),
    SaveAsFailed { path: String, error: String },
    NoMatches(String),
    MatchCount(usize),
    UnsavedChanges,
}

impl Status {
    fn text(&self) -> String {
        match self {
            Self::Opened(path) => editor::one(editor::Key::Opened, path),
            Self::OpenFailed { path, error } => editor::two(editor::Key::OpenFailed, path, error),
            Self::Saved(path) => editor::one(editor::Key::SavedPath, path),
            Self::SaveFailed(error) => editor::one(editor::Key::SaveFailed, error),
            Self::SaveAsFailed { path, error } => {
                editor::two(editor::Key::SaveAsFailed, path, error)
            }
            Self::NoMatches(query) => editor::one(editor::Key::NoMatches, query),
            Self::MatchCount(count) => editor::one(editor::Key::MatchCount, count),
            Self::UnsavedChanges => editor::t(editor::Key::UnsavedChanges).to_string(),
        }
    }

    /// Failure messages are painted with `theme.danger`; the successful ones
    /// stay on the status bar's text-3 like the delivery's other entries.
    fn is_error(&self) -> bool {
        matches!(
            self,
            Self::OpenFailed { .. } | Self::SaveFailed(_) | Self::SaveAsFailed { .. }
        )
    }
}

struct App {
    /// A drag is hovering the window; the pane is outlined in the accent.
    drop_active: bool,
    /// Asynchronous file picker result for the visible menu "Open" button (UF2).
    picker_rx: Option<mpsc::Receiver<Option<PathBuf>>>,
    width: u32,
    height: u32,
    exit: bool,
    text: TextRenderer,
    tabs: Vec<EditorTab>,
    active_tab: usize,
    prompt: Option<Prompt>,
    /// The last status message, rendered in the language current at paint time.
    status: Option<Status>,
    cell_width: f32,
    caret_visible: bool,
    last_blink: Instant,
    ime_cursor: Option<[i32; 4]>,
    needs_redraw: bool,
    /// The appearance snapshot, re-read when the shared settings file changes.
    palette: Palette,
    text_size: TextSize,
    scroll_steps: aurora_ui::app::ScrollSteps,
    rail_scroll: usize,
    /// The rail's root: the open document's directory, or the working
    /// directory when the buffer has never been saved.
    rail_root: PathBuf,
    /// Subdirectories whose children are shown in the rail.
    rail_expanded: Vec<PathBuf>,
    /// The rail's rows for this frame, with their hit rectangles. Built by
    /// `draw_rail` and read by the pointer handler, so a click opens the row
    /// the user saw rather than a re-listed directory.
    rail_hits: Vec<(Rect, RailRow)>,
    /// The rail row under the pointer, for the design's `.ed-item:hover`.
    hovered_rail: Option<PathBuf>,
    /// The active tab's close × hit region, built by `draw`.
    tab_close: Option<Rect>,
    /// All visible tabs and their close × regions (UF2).
    tab_hits: Vec<TabHit>,
    menu_open_btn: Option<Rect>,
    menu_new_btn: Option<Rect>,
    add_tab_btn: Option<Rect>,
    last_title: String,
}

impl AuroraApp for App {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        let w = ctx.width().max(1) as u32;
        let h = ctx.height().max(1) as u32;
        if self.width != w || self.height != h {
            self.width = w;
            self.height = h;
            if self.text_size != TextSize::Normal {
                self.ensure_caret_visible();
            }
        }
        self.needs_redraw = false;
        self.draw(ctx.feedback_mut())
    }

    fn after_present(&mut self, ctx: &mut AppContext<'_>) {
        let title = self.title();
        if title != self.last_title {
            ctx.set_title(&title);
            self.last_title = title;
        }
        if let Some(rect) = self.ime_cursor {
            ctx.sync_ime_raw(Some((rect, ImePurpose::Normal)));
        }
    }

    fn tick_timeout(&self, default: Duration) -> Duration {
        if self.caret_visible || self.tabs[self.active_tab].document.has_selection() {
            Duration::from_millis(16)
        } else {
            default
        }
    }

    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        self.poll_picker();
        if self.last_blink.elapsed() >= Duration::from_millis(530) {
            self.last_blink = Instant::now();
            self.caret_visible = !self.caret_visible;
            self.needs_redraw = true;
        }
        if self.exit {
            ctx.request_exit();
        } else if self.needs_redraw {
            ctx.request_redraw();
        }
    }

    fn on_settings_changed(&mut self, ctx: &mut AppContext<'_>, settings: &Settings) {
        self.palette = Palette::from_settings(settings);
        if self.text_size != settings.text_size {
            self.text_size = settings.text_size;
            self.update_text_metrics();
            self.ime_cursor = None;
            self.ensure_caret_visible();
        }
        self.refresh_title();
        ctx.request_redraw();
    }

    fn on_paste(&mut self, ctx: &mut AppContext<'_>, text: String) {
        if self.tabs[self.active_tab].document.insert_text(&text) {
            self.tabs[self.active_tab].document.refresh_find();
            self.ensure_caret_visible();
            self.needs_redraw = true;
            ctx.request_redraw();
        }
    }

    fn on_drop_hover(&mut self, ctx: &mut AppContext<'_>, _x: f64, _y: f64, active: bool) {
        if self.drop_active != active {
            self.drop_active = active;
            self.needs_redraw = true;
            ctx.request_redraw();
        }
    }

    fn on_drop(&mut self, ctx: &mut AppContext<'_>, payload: DropPayload) {
        self.drop_active = false;
        self.apply_drop(payload);
        self.needs_redraw = true;
        ctx.request_redraw();
    }

    fn on_ime_ready(&mut self, ctx: &mut AppContext<'_>, ime: &mut TextInputSession) {
        if let Some(text) = ime.take_commit()
            && !text.is_empty()
        {
            if let Some(prompt) = self.prompt.as_mut() {
                prompt.input.insert_str(&text);
            } else {
                self.tabs[self.active_tab].document.insert_text(&text);
                self.tabs[self.active_tab].document.refresh_find();
                self.ensure_caret_visible();
                self.refresh_title();
            }
            self.caret_visible = true;
            self.last_blink = Instant::now();
            self.needs_redraw = true;
            ctx.request_redraw();
        }
    }

    fn on_close_requested(&mut self, ctx: &mut AppContext<'_>) -> bool {
        self.try_close();
        if self.needs_redraw {
            ctx.request_redraw();
        }
        self.exit
    }

    fn cursor_hint_at(&self, _hit: Option<&HitInfo>, x: f64, y: f64) -> CursorHint {
        self.cursor_hint_at(x, y)
    }

    fn repeat_space(&self) -> bool {
        true
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        self.caret_visible = true;
        self.last_blink = Instant::now();

        let ctrl = event.modifiers.ctrl;
        let shift = event.modifiers.shift;
        if self.prompt.is_some() {
            self.prompt_key(&event);
            self.needs_redraw = true;
            ctx.request_redraw();
            return;
        }

        let mut handled = true;
        match event.keysym {
            Keysym::Escape => self.exit = true,
            Keysym::c | Keysym::x if ctrl => {
                if let Some(text) = self.tabs[self.active_tab].document.selected_text() {
                    ctx.copy_text(text, Some(event.serial));
                    if event.keysym == Keysym::x {
                        self.tabs[self.active_tab].document.delete_forward();
                        self.tabs[self.active_tab].document.refresh_find();
                        self.ensure_caret_visible();
                    }
                }
            }
            Keysym::v if ctrl => ctx.request_paste(),
            Keysym::F3 => {
                self.tabs[self.active_tab].document.find_next(!shift);
                self.ensure_caret_visible();
            }
            Keysym::Return | Keysym::KP_Enter => {
                self.tabs[self.active_tab].document.newline();
                self.tabs[self.active_tab].document.refresh_find();
            }
            Keysym::s | Keysym::S if ctrl && shift => {
                let directory = self.default_directory();
                self.open_prompt(PromptKind::SaveAs, &format!("{}/", directory.display()));
            }
            Keysym::s if ctrl => {
                self.save();
            }
            Keysym::o if ctrl => {
                let directory = self.default_directory();
                self.open_prompt(PromptKind::Open, &format!("{}/", directory.display()));
            }
            Keysym::n | Keysym::t if ctrl => {
                self.new_tab();
            }
            Keysym::w if ctrl => {
                self.close_tab(self.active_tab);
            }
            Keysym::f if ctrl => self.open_find(),
            Keysym::q if ctrl => {
                self.exit = true;
            }
            _ => {
                if self.edit_key(event.keysym, ctrl, shift) {
                    self.ensure_caret_visible();
                } else if let Some(text) = event.utf8.as_deref()
                    && !text.is_empty()
                    && !ctrl
                    && text.chars().all(|character| !character.is_control())
                {
                    self.tabs[self.active_tab].document.insert_text(text);
                    self.tabs[self.active_tab].document.refresh_find();
                    self.ensure_caret_visible();
                } else {
                    handled = false;
                }
            }
        }
        if self.exit {
            ctx.request_exit();
        } else if handled {
            self.needs_redraw = true;
            self.refresh_title();
            ctx.request_redraw();
        }
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        let (x, y) = (event.x, event.y);
        match &event.kind {
            AppPointerKind::Enter { .. } | AppPointerKind::Motion { .. } => {
                self.hover_rail(x, y);
                if self.needs_redraw {
                    ctx.request_redraw();
                }
                return;
            }
            AppPointerKind::Axis { vertical, .. }
                if x < f64::from(RAIL) && self.text_size != TextSize::Normal =>
            {
                let delta = self.scroll_steps.rows(*vertical, 1) as isize;
                self.rail_scroll = self.rail_scroll.saturating_add_signed(delta);
                self.needs_redraw = true;
                ctx.request_redraw();
                return;
            }
            AppPointerKind::Leave { .. } => {
                self.hover_rail(f64::from(RAIL), 0.0);
                if self.needs_redraw {
                    ctx.request_redraw();
                }
                return;
            }
            AppPointerKind::Press { button, .. } if *button == 0x110 && self.prompt.is_none() => {}
            _ => return,
        }
        if self.cell_width <= 0.0 {
            return;
        }
        if self.menu_open_btn.is_some_and(|rect| rect.contains(x, y)) {
            self.launch_file_picker();
            return;
        }
        if self.menu_new_btn.is_some_and(|rect| rect.contains(x, y))
            || self.add_tab_btn.is_some_and(|rect| rect.contains(x, y))
        {
            self.new_tab();
            ctx.request_redraw();
            return;
        }
        if let Some(hit) = self
            .tab_hits
            .iter()
            .find(|t| t.bounds.contains(x, y) || t.close.contains(x, y))
            .copied()
        {
            if hit.close.contains(x, y) {
                self.close_tab(hit.index);
            } else {
                self.switch_to_tab(hit.index);
            }
            self.needs_redraw = true;
            if self.exit {
                ctx.request_exit();
            } else {
                ctx.request_redraw();
            }
            return;
        }
        if x < f64::from(RAIL)
            && let Some((_, row)) = self
                .rail_hits
                .iter()
                .find(|(rect, _)| rect.contains(x, y))
                .cloned()
        {
            if row.is_dir {
                if let Some(index) = self.rail_expanded.iter().position(|path| *path == row.path) {
                    self.rail_expanded.remove(index);
                } else {
                    self.rail_expanded.push(row.path.clone());
                }
            } else if let Some(directory) = row.path.parent() {
                self.rail_root = directory.to_path_buf();
            }
            if !row.is_dir
                && let Err(err) = self.open_file(&row.path)
            {
                self.status = Some(Status::OpenFailed {
                    path: row.name.clone(),
                    error: err.to_string(),
                });
            }
            self.needs_redraw = true;
            ctx.request_redraw();
            return;
        }
        let text_top = f64::from(self.chrome_px(TOOLBAR) + PADDING);
        let text_left = f64::from(RAIL + self.chrome_px(GUTTER) + PADDING);
        if y < text_top {
            return;
        }
        let row = ((y - text_top) / f64::from(self.line_height())).floor() as usize;
        let column = if x < text_left {
            0
        } else {
            ((x - text_left) / self.cell_width as f64).floor() as usize
        };
        let line = self.tabs[self.active_tab].scroll_line + row;
        let column = self.tabs[self.active_tab].scroll_column + column;
        let line = line.min(
            self.tabs[self.active_tab]
                .document
                .line_count()
                .saturating_sub(1),
        );
        self.tabs[self.active_tab]
            .document
            .set_caret(Position::new(line, column), event.modifiers.shift);
        self.needs_redraw = true;
        ctx.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::i18n::Language;
    use std::sync::Mutex;

    /// Serializes the tests that change the process language or XDG_CONFIG_HOME;
    /// the catalogue's `t()` reads process-global state.
    static CHROME_LOCK: Mutex<()> = Mutex::new(());
    use super::sidebar::rail_heading;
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
    fn failure_status_lines_are_painted_with_danger() {
        assert!(
            Status::OpenFailed {
                path: "a.txt".to_string(),
                error: "denied".to_string(),
            }
            .is_error()
        );
        assert!(Status::SaveFailed("disk full".to_string()).is_error());
        assert!(
            Status::SaveAsFailed {
                path: "a.txt".to_string(),
                error: "denied".to_string(),
            }
            .is_error()
        );
        assert!(!Status::Opened("/tmp/a.txt".to_string()).is_error());
        assert!(!Status::Saved("/tmp/a.txt".to_string()).is_error());
        assert!(!Status::NoMatches("needle".to_string()).is_error());
        assert!(!Status::MatchCount(2).is_error());
        assert!(!Status::UnsavedChanges.is_error());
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
    fn a_status_message_follows_a_language_change() {
        let _guard = CHROME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let pseudo = i18n::pseudo_locale();
        i18n::set_pseudo_locale(false);

        let status = Status::Saved("/tmp/a.txt".to_string());
        i18n::set_language(Language::En);
        assert_eq!(status.text(), "Saved /tmp/a.txt");
        i18n::set_language(Language::Ja);
        assert_eq!(status.text(), "/tmp/a.txt を保存しました");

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
