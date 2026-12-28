//! Aurora Terminal — a small terminal emulator built on `alacritty_terminal`,
//! `portable-pty` and Aurora's text stack.
//!
//! Rendering is CPU-side into a `wl_shm` buffer for now. The VT parser and PTY
//! are the real thing, so shell integration, colours and cursor movement work
//! like a normal terminal; ligatures are disabled to keep the cell grid exact.

use std::{
    io::{Read, Write},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{Term, TermMode, cell::Flags},
    vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Processor, Rgb},
};
use anyhow::{Context, Result};
use aurora_common::{
    i18n,
    settings::{Settings, TextSize},
};

mod term {
    include!(concat!(env!("OUT_DIR"), "/i18n_term.rs"));
}
use aurora_text::{TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_TITLE};
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppKeysym as Keysym, AppPointerKind, AuroraApp, DropPayload,
        KeyInput, PointerInput, run_app,
    },
    flex::{Element, layout_at_scale},
    ime::{ImePurpose, TextInputSession},
    scene::{
        CursorHint, Fill, HitInfo, IdGen, PresentBackend, SceneLabel, SceneNode, SceneRect, Stroke,
    },
};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

const FONT_FAMILY: &str = "JetBrains Mono";
/// The design's `.term-body` is 11.5 px at 1.64 line-height.
const FONT_SIZE: f32 = 11.5;
const LINE_HEIGHT: f32 = 18.86;
const PADDING_X: f32 = 16.0;
const PADDING_Y: f32 = 13.0;
// UF1: right-edge scrollbar and top/bottom continuous auto-scroll edge band.
const SCROLLBAR_WIDTH: i32 = 8;
const SCROLLBAR_MARGIN: i32 = 4;
const SCROLLBAR_MIN_THUMB: i32 = 24;
const EDGE_SCROLL_ZONE: f64 = 12.0;
const EDGE_SCROLL_INTERVAL: Duration = Duration::from_millis(40);
// states.html .terminal-menu: 172 px, three 28 px rows inside the border and inset.
const MENU_WIDTH: i32 = 172;
const MENU_ROW: i32 = 28;
const MENU_INSET: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScrollbarGeometry {
    track_x: i32,
    track_y: i32,
    track_w: i32,
    track_h: i32,
    thumb_y: i32,
    thumb_h: i32,
}

impl ScrollbarGeometry {
    fn compute(
        width: i32,
        height: i32,
        rows: usize,
        history_size: usize,
        display_offset: usize,
    ) -> Option<Self> {
        if history_size == 0 || height < 48 || width < 80 {
            return None;
        }
        let pad_y = PADDING_Y as i32;
        let track_x = width - SCROLLBAR_MARGIN - SCROLLBAR_WIDTH;
        let track_y = pad_y;
        let track_h = (height - 2 * pad_y).max(SCROLLBAR_MIN_THUMB);
        let total = rows.saturating_add(history_size).max(1);
        let thumb_h = ((track_h as f64 * rows as f64 / total as f64).round() as i32)
            .clamp(SCROLLBAR_MIN_THUMB, track_h);
        let travel = (track_h - thumb_h).max(0);
        let clamped_offset = display_offset.min(history_size);
        let ratio = clamped_offset as f64 / history_size as f64;
        let thumb_y = track_y + ((1.0 - ratio) * travel as f64).round() as i32;
        Some(Self {
            track_x,
            track_y,
            track_w: SCROLLBAR_WIDTH,
            track_h,
            thumb_y,
            thumb_h,
        })
    }

    fn contains_track(self, x: f64, y: f64) -> bool {
        let hit_left = f64::from(self.track_x - 4);
        let hit_right = f64::from(self.track_x + self.track_w + SCROLLBAR_MARGIN);
        x >= hit_left
            && x <= hit_right
            && y >= f64::from(self.track_y)
            && y <= f64::from(self.track_y + self.track_h)
    }

    fn contains_thumb(self, x: f64, y: f64) -> bool {
        self.contains_track(x, y)
            && y >= f64::from(self.thumb_y)
            && y <= f64::from(self.thumb_y + self.thumb_h)
    }

    fn offset_for_thumb_top(self, desired_thumb_y: f64, history_size: usize) -> usize {
        if history_size == 0 {
            return 0;
        }
        let travel = (self.track_h - self.thumb_h).max(1) as f64;
        let rel = ((desired_thumb_y - f64::from(self.track_y)) / travel).clamp(0.0, 1.0);
        ((1.0 - rel) * history_size as f64).round() as usize
    }
}

fn edge_scroll_direction_for(
    pointer: Option<(f64, f64)>,
    width: i32,
    height: i32,
    history_size: usize,
    display_offset: usize,
    selecting: bool,
) -> i32 {
    if history_size == 0 {
        return 0;
    }
    let Some((x, y)) = pointer else {
        return 0;
    };
    if !selecting && x >= f64::from(width - SCROLLBAR_WIDTH - SCROLLBAR_MARGIN - 4) {
        return 0;
    }
    if y <= EDGE_SCROLL_ZONE && display_offset < history_size {
        1
    } else if y >= f64::from(height) - EDGE_SCROLL_ZONE && display_offset > 0 {
        -1
    } else {
        0
    }
}

/// Resolved RGB used while painting the grid.
type Rgba = Rgb;

struct Theme {
    background: Rgba,
    foreground: Rgba,
    cursor: Rgba,
    palette: [Rgba; 16],
    tokens: aurora_common::theme::Theme,
}

impl Theme {
    fn from_settings(settings: &Settings) -> Self {
        let [r, g, b] = settings.accent_rgb(settings.dark);
        // The terminal's own surface, from the shared tokens: `--win` is the
        // window body and `--surface-2` one step deeper, which is what the
        // design's `.term` sits on. The terminal used to pick its own
        // #0F1116, a fourth grey between them; that is what made a terminal
        // and a text editor look like two different desktops.
        let theme = aurora_common::theme::Theme::from(settings);
        // Both themes take the same two tokens; `Theme::from` has already
        // resolved which surface and text those are, so the branch that used
        // to pick a private grey is gone.
        let background = Rgb {
            r: theme.surface_2[0],
            g: theme.surface_2[1],
            b: theme.surface_2[2],
        };
        let foreground = Rgb {
            r: theme.text[0],
            g: theme.text[1],
            b: theme.text[2],
        };
        // A slightly muted, high-contrast ANSI palette that works on both
        // backgrounds; bright variants stay readable without glowing.
        const PALETTE: [Rgba; 16] = [
            Rgb {
                r: 0x1E,
                g: 0x22,
                b: 0x2C,
            },
            Rgb {
                r: 0xE0,
                g: 0x6C,
                b: 0x75,
            },
            Rgb {
                r: 0x8F,
                g: 0xC2,
                b: 0x65,
            },
            Rgb {
                r: 0xE5,
                g: 0xC0,
                b: 0x7B,
            },
            Rgb {
                r: 0x61,
                g: 0xAF,
                b: 0xEF,
            },
            Rgb {
                r: 0xC6,
                g: 0x78,
                b: 0xDD,
            },
            Rgb {
                r: 0x56,
                g: 0xB6,
                b: 0xC2,
            },
            Rgb {
                r: 0xB4,
                g: 0xBC,
                b: 0xC8,
            },
            Rgb {
                r: 0x5C,
                g: 0x63,
                b: 0x70,
            },
            Rgb {
                r: 0xE8,
                g: 0x7A,
                b: 0x82,
            },
            Rgb {
                r: 0xA5,
                g: 0xD6,
                b: 0x7A,
            },
            Rgb {
                r: 0xF0,
                g: 0xD0,
                b: 0x92,
            },
            Rgb {
                r: 0x7C,
                g: 0xC0,
                b: 0xF5,
            },
            Rgb {
                r: 0xD7,
                g: 0x92,
                b: 0xE8,
            },
            Rgb {
                r: 0x6F,
                g: 0xCD,
                b: 0xD8,
            },
            Rgb {
                r: 0xF2,
                g: 0xF4,
                b: 0xF8,
            },
        ];
        Self {
            background,
            foreground,
            cursor: Rgb { r, g, b },
            palette: PALETTE,
            tokens: theme,
        }
    }

    fn indexed(&self, index: u8) -> Rgba {
        match index {
            0..=15 => self.palette[index as usize],
            16..=231 => {
                let value = index - 16;
                let steps = [0, 95, 135, 175, 215, 255];
                Rgb {
                    r: steps[(value / 36) as usize],
                    g: steps[((value % 36) / 6) as usize],
                    b: steps[(value % 6) as usize],
                }
            }
            _ => {
                let level = 8 + (index - 232) * 10;
                Rgb {
                    r: level,
                    g: level,
                    b: level,
                }
            }
        }
    }

    fn resolve(&self, color: AnsiColor) -> Rgba {
        match color {
            AnsiColor::Spec(rgb) => rgb,
            AnsiColor::Indexed(index) => self.indexed(index),
            AnsiColor::Named(named) => match named {
                NamedColor::Foreground => self.foreground,
                NamedColor::Background => self.background,
                NamedColor::Cursor => self.cursor,
                NamedColor::DimForeground => Rgb {
                    r: 0x80,
                    g: 0x86,
                    b: 0x94,
                },
                NamedColor::BrightForeground => Rgb {
                    r: 0xFF,
                    g: 0xFF,
                    b: 0xFF,
                },
                other => self.indexed((other as usize & 0x0F) as u8),
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TermDims {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermDims {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Collects terminal events: window title changes and DA/DSR replies that the
/// terminal must write back to the PTY.
struct TermEvents {
    title: Arc<Mutex<Option<String>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
}

impl EventListener for TermEvents {
    fn send_event(&self, event: Event) {
        match event {
            Event::Title(title) => {
                if let Ok(mut current) = self.title.lock() {
                    *current = Some(title);
                }
            }
            Event::ResetTitle => {
                if let Ok(mut current) = self.title.lock() {
                    *current = None;
                }
            }
            Event::PtyWrite(text) => {
                if let Ok(mut writer) = self.writer.lock() {
                    let _ = writer.write_all(text.as_bytes());
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
struct CellView {
    character: char,
    foreground: Rgba,
    background: Rgba,
    flags: Flags,
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some(std::ffi::OsStr::new("--working-directory")) {
        let directory = args.next().context("missing terminal working directory")?;
        std::env::set_current_dir(directory).context("opening terminal working directory")?;
    }
    let app_log = (aurora_common::DEVELOPMENT_IMAGE
        && first.as_deref() == Some(std::ffi::OsStr::new("--app-log")))
    .then(|| args.next())
    .flatten()
    .map(|s| s.to_string_lossy().into_owned());
    let watching_log = app_log.is_some();
    let settings = Settings::load();
    // The window title is app chrome, so it follows the interface language.
    // The shell's own output (including an OSC title) is user data.
    i18n::set_language(settings.language);
    let theme = Theme::from_settings(&settings);

    let (pty_size, dims) = (
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
        TermDims { cols: 80, rows: 24 },
    );

    let (master, mut child, mut reader, output) = if watching_log {
        let reader: Box<dyn Read + Send> = Box::new(std::io::stdin());
        let writer: Box<dyn Write + Send> = Box::new(std::io::sink());
        (None, None, reader, writer)
    } else {
        let pair = native_pty_system()
            .openpty(pty_size)
            .context("opening pty")?;
        let reader = pair
            .master
            .try_clone_reader()
            .context("cloning pty reader")?;
        let writer = pair.master.take_writer().context("taking pty writer")?;
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
        let mut command = CommandBuilder::new(&shell);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "aurora-term");
        let child = pair
            .slave
            .spawn_command(command)
            .context("spawning login shell")?;
        (Some(pair.master), Some(child), reader, writer)
    };
    let writer = Arc::new(Mutex::new(output));
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(64);
    thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let bytes = if watching_log {
                        log_bytes(&buffer[..read])
                    } else {
                        buffer[..read].to_vec()
                    };
                    if tx.send(bytes).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let initial_title = app_log.map(|name| format!("{} · {name}", term::t(term::Key::WindowTitle)));
    let title = Arc::new(Mutex::new(initial_title));
    let term = Term::new(
        Default::default(),
        &dims,
        TermEvents {
            title: title.clone(),
            writer: writer.clone(),
        },
    );
    let processor = Processor::new();

    let default_title = term::t(term::Key::WindowTitle);
    trace_title(&default_title);

    let mut config = AppConfig::new("org.aurora.Terminal", &default_title, 900, 600);
    config.min_size = Some((400, 240));
    config.backend = PresentBackend::Auto;
    config.tick_interval = Duration::from_millis(16);
    config.watch_settings = true;
    config.enable_clipboard = true;
    config.enable_drop = true;
    config.enable_ime = true;
    config.settings = Some(settings.clone());

    let mut app = App {
        selecting: false,
        pointer_pos: None,
        scroll_steps: Default::default(),
        scrollbar_drag: None,
        scrollbar_hover: false,
        last_edge_scroll: Instant::now() - EDGE_SCROLL_INTERVAL,
        menu: None,
        drop_active: false,
        ime_preedit: None,
        width: 900,
        height: 600,
        exit: false,
        text: TextRenderer::new(),
        theme,
        term,
        processor,
        dims,
        master,
        watching_log,
        writer,
        rx,
        dirty: true,
        title,
        last_title: default_title,
        text_size: settings.text_size,
        output_scale: 1.0,
        cell_width: FONT_SIZE * 0.6,
        cell_height: LINE_HEIGHT,
        ime_cursor: None,
        pending_layout_dump: None,
    };
    app.recompute_cell_metrics();
    app.resize_terminal();

    let res = run_app(config, app);
    if let Some(child) = child.as_mut() {
        let _ = child.kill();
    }
    res?;
    Ok(())
}

struct App {
    width: u32,
    height: u32,
    exit: bool,
    text: TextRenderer,
    theme: Theme,
    term: Term<TermEvents>,
    processor: Processor,
    dims: TermDims,
    master: Option<Box<dyn MasterPty + Send>>,
    watching_log: bool,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    rx: mpsc::Receiver<Vec<u8>>,
    selecting: bool,
    pointer_pos: Option<(f64, f64)>,
    scroll_steps: aurora_ui::app::ScrollSteps,
    scrollbar_drag: Option<f64>,
    scrollbar_hover: bool,
    last_edge_scroll: Instant,
    menu: Option<(i32, i32, Option<usize>)>,
    /// A drag is hovering the terminal; the body is outlined in the accent.
    drop_active: bool,
    ime_preedit: Option<(String, i32, i32)>,
    dirty: bool,
    title: Arc<Mutex<Option<String>>>,
    last_title: String,
    text_size: TextSize,
    output_scale: f32,
    cell_width: f32,
    cell_height: f32,
    ime_cursor: Option<[i32; 4]>,
    pending_layout_dump: Option<(i32, i32, usize, usize)>,
}

fn select_all(term: &mut Term<TermEvents>) {
    let grid = term.grid();
    let mut selection = Selection::new(
        SelectionType::Simple,
        Point::new(grid.topmost_line(), Column(0)),
        Side::Left,
    );
    selection.update(
        Point::new(grid.bottommost_line(), grid.last_column()),
        Side::Right,
    );
    term.selection = Some(selection);
}

impl App {
    /// Apply updated settings after `settings.json` changes on disk.
    fn apply_settings(&mut self, settings: &Settings) {
        self.theme = Theme::from_settings(settings);
        if self.text_size != settings.text_size {
            self.text_size = settings.text_size;
            self.ime_cursor = None;
            self.menu = None;
            self.recompute_cell_metrics();
            self.resize_terminal();
        }
        self.dirty = true;
    }

    fn term_style(&self, bold: bool) -> TextStyle {
        let factor = self.text_size.factor();
        TextStyle::new(FONT_SIZE * factor, LINE_HEIGHT * factor, FONT_FAMILY)
            .weight(if bold { WEIGHT_TITLE } else { WEIGHT_BODY })
            .no_ligatures()
    }

    fn recompute_cell_metrics(&mut self) {
        // prototype.html .win-term[data-text-size] .term-body. Measure with the
        // exact SkParagraph hinting and output scale used by SceneLabel so the
        // cell grid, cursor, selection and IME stay aligned with painted glyphs.
        let factor = self.text_size.factor();
        self.cell_width = self
            .text
            .monospace_advance_at_scale(self.term_style(false), self.output_scale)
            .max(1.0);
        self.cell_height = LINE_HEIGHT * factor;
    }

    fn grid_columns(&self) -> usize {
        (((self.width as f32 - 2.0 * PADDING_X) / self.cell_width).floor() as usize).max(1)
    }

    fn grid_rows(&self) -> usize {
        (((self.height as f32 - 2.0 * PADDING_Y) / self.cell_height).floor() as usize).max(1)
    }

    fn resize_terminal(&mut self) {
        let cols = self.grid_columns();
        let rows = self.grid_rows();
        if cols == self.dims.cols && rows == self.dims.rows {
            return;
        }
        self.dims = TermDims { cols, rows };
        self.term.resize(self.dims);
        if let Some(master) = &self.master {
            let _ = master.resize(PtySize {
                rows: rows as u16,
                cols: cols as u16,
                pixel_width: self.width as u16,
                pixel_height: self.height as u16,
            });
        }
        self.dirty = true;
    }

    fn pump_pty(&mut self, ctx: &mut AppContext<'_>) {
        loop {
            match self.rx.try_recv() {
                Ok(bytes) => {
                    self.processor.advance(&mut self.term, &bytes);
                    self.dirty = true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.exit = !self.watching_log;
                    break;
                }
            }
        }

        let title = display_title(self.title.lock().ok().and_then(|title| title.clone()));
        if title != self.last_title {
            ctx.set_title(&title);
            trace_title(&title);
            self.last_title = title;
            self.dirty = true;
        }
        self.sync_ime(ctx);
    }

    /// Return whether the PTY foreground line discipline currently has `ECHO`
    /// enabled. When a program disables `ECHO` (password prompts), the terminal
    /// must disable `zwp_text_input_v3` so keystrokes bypass any IME engine.
    fn pty_allows_ime(&self) -> bool {
        self.master
            .as_ref()
            .and_then(|master| master.as_raw_fd())
            .is_none_or(pty_echo_enabled)
    }

    fn sync_ime(&mut self, ctx: &mut AppContext<'_>) {
        if self.pty_allows_ime() {
            let rect = self
                .ime_cursor
                .unwrap_or([PADDING_X as i32, PADDING_Y as i32, 2, 16]);
            ctx.sync_ime_raw(Some((rect, ImePurpose::Terminal)));
        } else {
            ctx.sync_ime_raw(None);
        }
    }

    fn write_input(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    fn scrollbar_geometry(&self) -> Option<ScrollbarGeometry> {
        ScrollbarGeometry::compute(
            self.width.max(1) as i32,
            self.height.max(1) as i32,
            self.dims.rows.max(1),
            self.term.grid().history_size(),
            self.term.grid().display_offset(),
        )
    }

    fn scroll_to_offset(&mut self, target: usize) {
        let history = self.term.grid().history_size();
        let clamped = target.min(history);
        let current = self.term.grid().display_offset();
        let delta = clamped as i32 - current as i32;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
            self.dirty = true;
        }
    }

    fn edge_scroll_direction(&self) -> i32 {
        if self.menu.is_some() || self.scrollbar_drag.is_some() {
            return 0;
        }
        edge_scroll_direction_for(
            self.pointer_pos,
            self.width.max(1) as i32,
            self.height.max(1) as i32,
            self.term.grid().history_size(),
            self.term.grid().display_offset(),
            self.selecting,
        )
    }

    fn step_edge_scroll(&mut self) {
        let dir = self.edge_scroll_direction();
        if dir == 0 || self.last_edge_scroll.elapsed() < EDGE_SCROLL_INTERVAL {
            return;
        }
        self.last_edge_scroll = Instant::now();
        self.term.scroll_display(Scroll::Delta(dir));
        if self.selecting
            && let Some((px, py)) = self.pointer_pos
        {
            let (point, side) = if dir > 0 {
                let line = Line(-(self.term.grid().display_offset() as i32));
                (Point::new(line, Column(0)), Side::Left)
            } else if dir < 0 {
                let line = Line(
                    (self.dims.rows.saturating_sub(1)) as i32
                        - self.term.grid().display_offset() as i32,
                );
                (
                    Point::new(line, Column(self.dims.cols.saturating_sub(1))),
                    Side::Right,
                )
            } else {
                self.selection_point(px, py)
            };
            if let Some(selection) = &mut self.term.selection {
                selection.update(point, side);
            }
        }
        self.dirty = true;
    }

    fn cursor_hint_at(&self, x: f64, y: f64) -> aurora_ui::CursorHint {
        if let Some((menu_x, menu_y, _)) = self.menu {
            let (menu_width, menu_row, menu_inset) = self.menu_metrics();
            let row = (y as i32 - menu_y - menu_inset).div_euclid(menu_row);
            let inside = (menu_x + menu_inset..menu_x + menu_width - menu_inset)
                .contains(&(x as i32))
                && (0..3).contains(&row);
            let copy_enabled = self.term.selection_to_string().is_some();
            if inside && (row != 0 || copy_enabled) {
                return aurora_ui::CursorHint::Pointer;
            }
            return aurora_ui::CursorHint::Default;
        }
        if self.scrollbar_drag.is_some()
            || self
                .scrollbar_geometry()
                .is_some_and(|sb| sb.contains_track(x, y))
        {
            return aurora_ui::CursorHint::Pointer;
        }
        aurora_ui::CursorHint::Text
    }

    fn selection_point(&self, x: f64, y: f64) -> (Point, Side) {
        let column = ((x - f64::from(PADDING_X)) / f64::from(self.cell_width))
            .clamp(0.0, self.dims.cols as f64 - 0.001);
        let row = ((y - f64::from(PADDING_Y)) / f64::from(self.cell_height))
            .clamp(0.0, (self.dims.rows - 1) as f64) as i32;
        let side = if column.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        let line = Line(row - self.term.grid().display_offset() as i32);
        (Point::new(line, Column(column as usize)), side)
    }

    fn copy_selection(&mut self, ctx: &mut AppContext<'_>, serial: u32) {
        if let Some(text) = self.term.selection_to_string() {
            ctx.copy_text(text, Some(serial));
        }
    }

    fn menu_node(
        &self,
        ids: &mut aurora_ui::scene::IdGen,
        x: i32,
        y: i32,
        hover: Option<usize>,
    ) -> SceneNode {
        use aurora_ui::flex::{Element, LayoutAlignItems, layout_with_ids};
        let (w, h, inset) = self.menu_metrics();
        let factor = self.text_size.factor();
        let tokens = self.theme.tokens;
        let mut menu = Element::column()
            .w(w as f32)
            .p(inset as f32)
            .bg(tokens.surface)
            .border(tokens.glass_border, 1.0)
            .radius(10.0)
            .name("term.menu");
        for (i, (action, key, shortcut)) in [
            ("copy", term::Key::Copy, "Ctrl+Shift+C"),
            ("paste", term::Key::Paste, "Ctrl+Shift+V"),
            ("select-all", term::Key::SelectAll, "Ctrl+Shift+A"),
        ]
        .into_iter()
        .enumerate()
        {
            let enabled = i != 0 || self.term.selection_to_string().is_some();
            let mut row = Element::row()
                .align_items(LayoutAlignItems::CENTER)
                .h(h as f32)
                .px(8.0 * factor)
                .gap(5.0 * factor)
                .radius(6.0)
                .semantics(aurora_scene::Semantics::new("menuitem", action).disabled(!enabled))
                .child(
                    Element::text(
                        term::t(key),
                        TextStyle::new(11.0 * factor, 16.0 * factor, "Inter"),
                    )
                    .single_line()
                    .flex_1()
                    .min_w(0.)
                    .text_color(if enabled {
                        tokens.text
                    } else {
                        tokens.text_3
                    }),
                )
                .child(
                    Element::text(
                        shortcut,
                        TextStyle::new(9.0 * factor, 16.0 * factor, FONT_FAMILY),
                    )
                    .single_line()
                    .flex_shrink(0.)
                    .text_color(tokens.text_3),
                );
            if enabled {
                row = row.interactive().cursor(CursorHint::Pointer);
                if hover == Some(i) {
                    row = row.bg(tokens.accent_soft);
                }
            }
            menu = menu.child(row);
        }
        let height = 2 * inset + 3 * h;
        let mut node =
            layout_with_ids(menu.h(height as f32), w, height, Some(&self.text), ids).root;
        node.bounds = aurora_scene::Rect::xywh(x, y, w, height);
        node
    }

    fn menu_metrics(&self) -> (i32, i32, i32) {
        let scale = |px| (px as f32 * self.text_size.factor()).round() as i32;
        (scale(MENU_WIDTH), scale(MENU_ROW), scale(MENU_INSET))
    }

    /// Insert a dropped payload at the prompt, without executing it.
    ///
    /// `text/uri-list` is the standard form and wins over `text/plain`; each
    /// path is single-quoted, so a space or apostrophe in a name cannot split
    /// the command. No newline is written: the user reviews the line and
    /// presses Return, which is what a terminal drop should do.
    fn apply_drop(&mut self, payload: DropPayload) {
        let paths = if payload.uri_list {
            parse_uri_list(&payload.text)
        } else {
            payload
                .text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(std::path::PathBuf::from)
                .collect()
        };
        let mut line = String::new();
        for path in paths {
            if path.is_file() {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(&shell_quote(&path.display().to_string()));
            }
        }
        if line.is_empty() {
            return;
        }
        self.write_input(line.as_bytes());
        self.drop_log(&line);
        self.dirty = true;
    }

    /// Test-only: append the exact bytes inserted into the PTY to
    /// `$AURORA_TERM_DROP_LOG`, so the integration script can check the
    /// quoting without OCR.
    fn drop_log(&self, line: &str) {
        let Some(log) = std::env::var_os("AURORA_TERM_DROP_LOG") else {
            return;
        };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            let _ = writeln!(file, "{line}");
        }
    }

    fn key_bytes(&self, event: &KeyInput) -> Vec<u8> {
        let modifiers = event.modifiers;
        let keysym = event.keysym;

        // Ctrl+letter and the Ctrl+punctuation range map to C0 controls.
        if modifiers.ctrl {
            let raw = keysym.raw();
            let control = match raw {
                0x40..=0x5F => Some(raw as u8 - 0x40),
                0x61..=0x7A => Some(raw as u8 - 0x60),
                _ if keysym == Keysym::space => Some(0),
                _ => None,
            };
            if let Some(control) = control {
                return vec![control];
            }
        }

        let sequence: Option<&[u8]> = if keysym == Keysym::Return || keysym == Keysym::KP_Enter {
            Some(b"\r")
        } else if keysym == Keysym::BackSpace {
            Some(b"\x7f")
        } else if keysym == Keysym::Tab {
            Some(b"\t")
        } else if keysym == Keysym::ISO_Left_Tab {
            Some(b"\x1b[Z")
        } else if keysym == Keysym::Escape {
            Some(b"\x1b")
        } else if keysym == Keysym::Up {
            Some(b"\x1b[A")
        } else if keysym == Keysym::Down {
            Some(b"\x1b[B")
        } else if keysym == Keysym::Right {
            Some(b"\x1b[C")
        } else if keysym == Keysym::Left {
            Some(b"\x1b[D")
        } else if keysym == Keysym::Home {
            Some(b"\x1b[H")
        } else if keysym == Keysym::End {
            Some(b"\x1b[F")
        } else if keysym == Keysym::Page_Up {
            Some(b"\x1b[5~")
        } else if keysym == Keysym::Page_Down {
            Some(b"\x1b[6~")
        } else if keysym == Keysym::Insert {
            Some(b"\x1b[2~")
        } else if keysym == Keysym::Delete {
            Some(b"\x1b[3~")
        } else {
            None
        };
        if let Some(sequence) = sequence {
            return sequence.to_vec();
        }

        let Some(text) = event.utf8.as_deref() else {
            return Vec::new();
        };
        if modifiers.alt {
            let mut bytes = Vec::with_capacity(text.len() + 1);
            bytes.push(0x1b);
            bytes.extend_from_slice(text.as_bytes());
            bytes
        } else {
            text.as_bytes().to_vec()
        }
    }

    fn draw(&mut self, output_scale: f32) -> SceneNode {
        aurora_common::profile_scope!("term.draw");
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let cols = self.dims.cols.max(1);
        let rows = self.dims.rows.max(1);
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            self.pending_layout_dump = Some((width, height, rows, cols));
        }

        let blank = CellView {
            character: ' ',
            foreground: self.theme.foreground,
            background: self.theme.background,
            flags: Flags::empty(),
        };
        let mut cells = vec![vec![blank; cols]; rows];

        let (cursor, cursor_shape, selection) = {
            let content = self.term.renderable_content();
            let offset = content.display_offset as i32;
            for indexed in content.display_iter {
                let line = indexed.point.line.0 + offset;
                let column = indexed.point.column.0;
                if line < 0 || line as usize >= rows || column >= cols {
                    continue;
                }
                let cell = indexed.cell;
                let (mut foreground, mut background) =
                    (self.theme.resolve(cell.fg), self.theme.resolve(cell.bg));
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut foreground, &mut background);
                }
                if cell.flags.contains(Flags::DIM) {
                    foreground = dim(foreground);
                }
                cells[line as usize][column] = CellView {
                    character: cell.c,
                    foreground,
                    background,
                    flags: cell.flags,
                };
            }
            (
                content.cursor.point,
                content.cursor.shape,
                content.selection,
            )
        };

        let bg_rgba = [
            self.theme.background.r,
            self.theme.background.g,
            self.theme.background.b,
            255,
        ];
        let cursor_rgba = [
            self.theme.cursor.r,
            self.theme.cursor.g,
            self.theme.cursor.b,
            255,
        ];
        let pad_x = PADDING_X;
        let pad_y = PADDING_Y;
        let cell_w = self.cell_width;
        let cell_h = self.cell_height;
        let cell_w_px = cell_w.ceil() as i32;
        let cell_h_px = cell_h.ceil() as i32;
        let regular_style = self.term_style(false);
        let bold_style = self.term_style(true);
        let display_offset = self.term.grid().display_offset() as i32;

        let cursor_row = cursor.line.0 + display_offset;
        let cursor_column = cursor.column.0;
        let ime_x = (pad_x + cursor_column.min(cols - 1) as f32 * cell_w).round() as i32;
        let ime_y = (pad_y + cursor_row.clamp(0, rows as i32 - 1) as f32 * cell_h).round() as i32;
        self.ime_cursor = Some([ime_x, ime_y, 2, cell_h_px]);
        let cursor_visible = cursor_shape != CursorShape::Hidden
            && (0..rows as i32).contains(&cursor_row)
            && cursor_column < cols;

        let accent_soft = self.theme.tokens.accent_soft;
        let fg_rgba = self.theme.tokens.text;
        let term_bg = self.theme.background;
        let drop_active = self.drop_active;
        let inline_preedit = self
            .ime_preedit
            .as_ref()
            .filter(|(text, _, _)| !text.is_empty() && self.pty_allows_ime())
            .map(|(text, begin, end)| {
                let pre_style = regular_style;
                let pre_metrics = self
                    .text
                    .measure_input_at_scale(text, pre_style, output_scale);
                let pre_w = pre_metrics.width.ceil().max(cell_w) as i32;
                let pre_caret_dx = if *begin >= 0 && *end >= 0 {
                    let mut clamped = (*begin as usize).min(text.len());
                    while clamped > 0 && !text.is_char_boundary(clamped) {
                        clamped -= 1;
                    }
                    let ch_idx = text[..clamped].chars().count();
                    Some(
                        pre_metrics
                            .caret_x
                            .get(ch_idx)
                            .copied()
                            .unwrap_or(pre_metrics.width)
                            .round() as i32,
                    )
                } else {
                    None
                };
                (text.clone(), pre_style, pre_w, pre_caret_dx)
            });

        // Specialized drawing inside a Flex viewport: cell backgrounds,
        // selection spans, cursor, and glyph runs compiled directly into pure
        // GPU `aurora_scene::Node`s (zero CPU RasterSurface / canvas_node).
        let grid_el = Element::custom(move |ids, bounds, _fonts| {
            let mut container = SceneNode::new(ids.next_id(), bounds)
                .with_name("term.canvas")
                .with_interactive(true)
                .with_cursor(CursorHint::Text);
            let mut children = Vec::new();

            // 1. Cell backgrounds and selection spans (merged horizontally per row).
            for (row, row_cells) in cells.iter().enumerate() {
                let y = (pad_y + row as f32 * cell_h).round() as i32;
                let mut col = 0;
                while col < cols {
                    let cell_bg = row_cells[col].background;
                    if cell_bg != term_bg {
                        let start = col;
                        while col < cols && row_cells[col].background == cell_bg {
                            col += 1;
                        }
                        let x0 = (pad_x + start as f32 * cell_w).round() as i32;
                        let x1 = (pad_x + col as f32 * cell_w).round() as i32;
                        let mut n = SceneNode::new(
                            ids.next_id(),
                            SceneRect::xywh(x0, y, (x1 - x0).max(cell_w_px), cell_h_px),
                        );
                        n.fill = Some(Fill::Solid([cell_bg.r, cell_bg.g, cell_bg.b, 255]));
                        children.push(n);
                    } else {
                        col += 1;
                    }
                }
                if let Some(range) = selection {
                    let mut col = 0;
                    while col < cols {
                        let is_sel = |c: usize| {
                            let point = Point::new(Line(row as i32 - display_offset), Column(c));
                            range.contains(point)
                                || (row_cells[c].flags.contains(Flags::WIDE_CHAR_SPACER)
                                    && c > 0
                                    && range.contains(Point::new(point.line, Column(c - 1))))
                        };
                        if is_sel(col) {
                            let start = col;
                            while col < cols && is_sel(col) {
                                col += 1;
                            }
                            let x0 = (pad_x + start as f32 * cell_w).round() as i32;
                            let x1 = (pad_x + col as f32 * cell_w).round() as i32;
                            let mut n = SceneNode::new(
                                ids.next_id(),
                                SceneRect::xywh(x0, y, (x1 - x0).max(cell_w_px), cell_h_px),
                            );
                            n.fill = Some(Fill::Solid(accent_soft));
                            children.push(n);
                        } else {
                            col += 1;
                        }
                    }
                }
            }

            // 2. Block / hollow-block cursor underneath glyphs.
            if cursor_visible
                && matches!(cursor_shape, CursorShape::Block | CursorShape::HollowBlock)
            {
                let x = (pad_x + cursor_column as f32 * cell_w).round() as i32;
                let x1 = (pad_x + (cursor_column + 1) as f32 * cell_w).round() as i32;
                let y = (pad_y + cursor_row as f32 * cell_h).round() as i32;
                let mut n = SceneNode::new(
                    ids.next_id(),
                    SceneRect::xywh(x, y, (x1 - x).max(1), cell_h_px),
                );
                if cursor_shape == CursorShape::Block {
                    n.fill = Some(Fill::Solid([
                        cursor_rgba[0],
                        cursor_rgba[1],
                        cursor_rgba[2],
                        150,
                    ]));
                } else {
                    n.stroke = Some(Stroke::new(cursor_rgba, 1.0));
                }
                children.push(n);
            }

            // 3. Contiguous glyph runs + underline/strikeout bars.
            for (row, row_cells) in cells.iter().enumerate() {
                let y = (pad_y + row as f32 * cell_h).round() as i32;
                let mut column = 0;
                while column < cols {
                    let cell = &row_cells[column];
                    if cell.flags.contains(Flags::WIDE_CHAR_SPACER)
                        || cell.flags.contains(Flags::HIDDEN)
                    {
                        column += 1;
                        continue;
                    }
                    if cell.flags.contains(Flags::WIDE_CHAR) {
                        if cell.character != ' ' && cell.character != '\0' {
                            let x = (pad_x + column as f32 * cell_w).round() as i32;
                            let bold = cell.flags.intersects(Flags::BOLD | Flags::BOLD_ITALIC);
                            let style = if bold { bold_style } else { regular_style };
                            let mut n = SceneNode::new(
                                ids.next_id(),
                                SceneRect::xywh(x, y, (width - x).max(cell_w_px * 2), cell_h_px),
                            );
                            n.label = Some(
                                SceneLabel::new(cell.character.to_string(), style)
                                    .color([
                                        cell.foreground.r,
                                        cell.foreground.g,
                                        cell.foreground.b,
                                        255,
                                    ])
                                    .single_line(),
                            );
                            children.push(n);
                        }
                        column += 2;
                        continue;
                    }

                    let start = column;
                    let foreground = cell.foreground;
                    let bold = cell.flags.intersects(Flags::BOLD | Flags::BOLD_ITALIC);
                    let mut text = String::new();
                    while column < cols {
                        let cell = &row_cells[column];
                        if cell.flags.contains(Flags::WIDE_CHAR)
                            || cell.flags.contains(Flags::WIDE_CHAR_SPACER)
                            || cell.flags.contains(Flags::HIDDEN)
                            || cell.foreground != foreground
                            || cell.flags.intersects(Flags::BOLD | Flags::BOLD_ITALIC) != bold
                        {
                            break;
                        }
                        text.push(if cell.character == '\0' {
                            ' '
                        } else {
                            cell.character
                        });
                        column += 1;
                    }
                    if text.chars().any(|c| c != ' ') {
                        let x = (pad_x + start as f32 * cell_w).round() as i32;
                        let style = if bold { bold_style } else { regular_style };
                        let mut n = SceneNode::new(
                            ids.next_id(),
                            SceneRect::xywh(x, y, (width - x).max(cell_w_px), cell_h_px),
                        );
                        n.label = Some(
                            SceneLabel::new(text, style)
                                .color([foreground.r, foreground.g, foreground.b, 255])
                                .single_line(),
                        );
                        children.push(n);
                    }
                }

                for (column, cell) in row_cells.iter().enumerate() {
                    let x = (pad_x + column as f32 * cell_w).round() as i32;
                    let x1 = (pad_x + (column + 1) as f32 * cell_w).round() as i32;
                    let w = (x1 - x).max(1);
                    let fg = [cell.foreground.r, cell.foreground.g, cell.foreground.b, 255];
                    if cell.flags.contains(Flags::UNDERLINE) {
                        let mut n = SceneNode::new(
                            ids.next_id(),
                            SceneRect::xywh(x, y + cell_h_px - 2, w, 1),
                        );
                        n.fill = Some(Fill::Solid(fg));
                        children.push(n);
                    }
                    if cell.flags.contains(Flags::STRIKEOUT) {
                        let mut n = SceneNode::new(
                            ids.next_id(),
                            SceneRect::xywh(x, y + cell_h_px / 2, w, 1),
                        );
                        n.fill = Some(Fill::Solid(fg));
                        children.push(n);
                    }
                }
            }

            // 4. Beam / underline cursor on top of glyphs.
            if cursor_visible
                && !matches!(
                    cursor_shape,
                    CursorShape::Block | CursorShape::Hidden | CursorShape::HollowBlock
                )
            {
                let x = (pad_x + cursor_column as f32 * cell_w).round() as i32;
                let x1 = (pad_x + (cursor_column + 1) as f32 * cell_w).round() as i32;
                let y = (pad_y + cursor_row as f32 * cell_h).round() as i32;
                let rect = match cursor_shape {
                    CursorShape::Beam => Some(SceneRect::xywh(x, y, 2, cell_h_px)),
                    CursorShape::Underline => {
                        Some(SceneRect::xywh(x, y + cell_h_px - 2, (x1 - x).max(1), 2))
                    }
                    _ => None,
                };
                if let Some(r) = rect {
                    let mut n = SceneNode::new(ids.next_id(), r);
                    n.fill = Some(Fill::Solid(cursor_rgba));
                    children.push(n);
                }
            }

            // 5. Inline IME preedit overlay with underline at the terminal cursor.
            if let Some((pre_text, pre_style, pre_w, pre_caret_dx)) = inline_preedit.as_ref() {
                let px = ime_x.min((width - 8).max(0));
                let py = ime_y;
                let draw_w = (*pre_w).min((width - px).max(cell_w_px));
                let mut bg_node = SceneNode::new(
                    ids.next_id(),
                    SceneRect::xywh(px, py, draw_w + 4, cell_h_px),
                );
                bg_node.fill = Some(Fill::Solid(bg_rgba));
                children.push(bg_node);

                let mut txt_node = SceneNode::new(
                    ids.next_id(),
                    SceneRect::xywh(px, py, draw_w + 4, cell_h_px),
                );
                txt_node.label = Some(
                    SceneLabel::new(pre_text.as_str(), *pre_style)
                        .color(fg_rgba)
                        .single_line(),
                );
                children.push(txt_node);

                let mut under = SceneNode::new(
                    ids.next_id(),
                    SceneRect::xywh(px, py + cell_h_px - 2, draw_w.max(2), 2),
                );
                under.fill = Some(Fill::Solid(cursor_rgba));
                children.push(under);

                if let Some(caret_dx) = pre_caret_dx {
                    let mut caret = SceneNode::new(
                        ids.next_id(),
                        SceneRect::xywh(px + *caret_dx, py + 1, 2, (cell_h_px - 2).max(1)),
                    );
                    caret.fill = Some(Fill::Solid(cursor_rgba));
                    children.push(caret);
                }
            }

            container.children = children;
            container
        })
        .w_full()
        .h_full();

        let mut root_el = Element::box_()
            .size(width as f32, height as f32)
            .bg(bg_rgba)
            .relative()
            .child(grid_el);
        if drop_active {
            root_el = root_el.border(cursor_rgba, 2.0);
        }

        let mut ids = IdGen::new(1);
        let mut root = layout_at_scale(
            root_el,
            width,
            height,
            Some(&self.text),
            &mut ids,
            output_scale,
        )
        .root;

        if let Some(sb) = self.scrollbar_geometry() {
            if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                let sel_lines = self
                    .term
                    .selection_to_string()
                    .map_or(0, |s| s.lines().count());
                eprintln!(
                    "layout name=term.scrollbar.track x={} y={} w={} h={}",
                    sb.track_x, sb.track_y, sb.track_w, sb.track_h
                );
                eprintln!(
                    "layout name=term.scrollbar.thumb x={} y={} w={} h={}",
                    sb.track_x, sb.thumb_y, sb.track_w, sb.thumb_h
                );
                eprintln!(
                    "term-scroll offset={} history={} thumb_y={} thumb_h={} selection_lines={}",
                    self.term.grid().display_offset(),
                    self.term.grid().history_size(),
                    sb.thumb_y,
                    sb.thumb_h,
                    sel_lines
                );
            }
            let track_color = if self.theme.tokens.dark {
                [255, 255, 255, 18]
            } else {
                [0, 0, 0, 18]
            };
            let thumb_color = if self.scrollbar_drag.is_some() {
                self.theme.tokens.accent
            } else if self.scrollbar_hover {
                let [r, g, b, _] = self.theme.tokens.text;
                [r, g, b, 150]
            } else {
                let [r, g, b, _] = self.theme.tokens.text;
                [r, g, b, 88]
            };
            root.children.push(aurora_ui::scene::scrollbar_nodes(
                &mut ids,
                SceneRect::xywh(sb.track_x, sb.track_y, sb.track_w, sb.track_h),
                SceneRect::xywh(sb.track_x, sb.thumb_y, sb.track_w, sb.thumb_h),
                track_color,
                thumb_color,
                Some("term.scrollbar"),
            ));
        }

        if let Some((mx, my, hover)) = self.menu {
            root.children.push(self.menu_node(&mut ids, mx, my, hover));
        }

        self.dirty = false;
        root
    }
}

fn dim(color: Rgba) -> Rgba {
    Rgb {
        r: (color.r as u16 * 2 / 3) as u8,
        g: (color.g as u16 * 2 / 3) as u8,
        b: (color.b as u16 * 2 / 3) as u8,
    }
}

/// The titlebar text: the shell's OSC title when it set one, otherwise the
/// localized app title. A shell title is program output (`vim README.md`,
/// `user@host: ~`) and must reach the titlebar verbatim.
fn paste_bytes(text: &str, bracketed: bool) -> String {
    // Controls from the clipboard must not escape a bracketed paste or act as
    // shortcuts. Keep the line breaks and tabs that belong to normal text.
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let text: String = normalized
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .collect();
    if bracketed && !text.is_empty() {
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        text.replace('\n', "\r")
    }
}

fn display_title(shell_title: Option<String>) -> String {
    shell_title.unwrap_or_else(|| term::t(term::Key::WindowTitle))
}

/// App output is diagnostic text, so an escape sequence in a log must not
/// clear the display or issue terminal commands.
fn log_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        match byte {
            b'\n' => result.extend_from_slice(b"\r\n"),
            b'\t' | 32..=126 | 128..=255 => result.push(byte),
            _ => {}
        }
    }
    result
}

/// Test hook: a screenshot cannot be read back as text, so the integration
/// test asks the app to mirror title updates to stderr. User output and the
/// terminal grid are untouched; nothing prints unless the variable is set.
fn trace_title(title: &str) {
    if std::env::var_os("AURORA_TERM_TITLE_LOG").is_some() {
        eprintln!("window title: {title}");
    }
}

/// Parse a `text/uri-list` payload into local paths.
///
/// RFC 2483: one URI per line, `#` starts a comment, and the line ending may
/// be CRLF. Only `file://` URIs with no remote host are accepted; percent
/// escapes are decoded so the path can be quoted for the shell.
fn parse_uri_list(payload: &str) -> Vec<std::path::PathBuf> {
    payload
        .lines()
        .map(|line| line.trim_end_matches('\r').trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(file_uri_to_path)
        .collect()
}

fn file_uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let source = rest.as_bytes();
    let mut bytes = Vec::with_capacity(source.len());
    let mut index = 0;
    while index < source.len() {
        if source[index] == b'%' {
            let hex = source.get(index + 1..index + 3)?;
            let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            bytes.push(value);
            index += 3;
        } else {
            bytes.push(source[index]);
            index += 1;
        }
    }
    String::from_utf8(bytes).ok().map(std::path::PathBuf::from)
}

/// Quote one argument for the shell.
///
/// Single quotes protect everything except a single quote itself, which is
/// closed, escaped and reopened (`'\''`). Always quoting is what makes a
/// dropped name with spaces insert as one argument.
fn shell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::i18n::Language;

    /// These tests change the process-wide interface language; Rust runs the
    /// binary's tests in parallel in one process.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn use_language(language: Language) {
        let settings = Settings {
            language,
            ..Settings::default()
        };
        i18n::set_language(settings.language);
    }

    #[test]
    fn the_terminal_title_follows_the_settings_language() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for language in Language::ALL {
            use_language(language);
            assert_eq!(
                display_title(None),
                term::text(language, term::Key::WindowTitle)
            );
            assert!(!display_title(None).trim().is_empty(), "{language:?}");
        }
        i18n::set_language(Language::ZhCn);
    }

    /// A shell title is output, not chrome: switching the interface language
    /// must not rewrite it.
    #[test]
    fn a_shell_title_is_never_translated() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        use_language(Language::De);
        let shell_title = "vim README.md".to_string();
        assert_eq!(display_title(Some(shell_title.clone())), shell_title);
        i18n::set_language(Language::ZhCn);
    }

    /// Settings::load is the startup path; a language field in the file must
    /// become the process language without a restart hook.
    #[test]
    fn the_settings_language_is_applied() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for language in [Language::Ja, Language::Ru, Language::PtBr] {
            use_language(language);
            assert_eq!(i18n::language(), language);
        }
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn shell_quote_keeps_one_argument() {
        assert_eq!(shell_quote("/tmp/a b/c.txt"), "'/tmp/a b/c.txt'");
        // An apostrophe closes the quote, escapes, and reopens it.
        assert_eq!(shell_quote("/tmp/it's"), "'/tmp/it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn a_bracketed_paste_preserves_lines_and_drops_embedded_controls() {
        assert_eq!(
            paste_bytes("你好\r\nsecond\tline\x1b[201~\x03", true),
            "\x1b[200~你好\nsecond\tline[201~\x1b[201~",
        );
        assert_eq!(paste_bytes("你好\nsecond", false), "你好\rsecond");
    }

    #[test]
    fn uri_list_decodes_local_files_only() {
        let payload = "file:///tmp/a%20b.txt\r\n\
                       file://localhost/tmp/c.txt\r\n\
                       file://host/share/d.txt\r\n\
                       # comment\r\n";
        assert_eq!(
            parse_uri_list(payload),
            [
                std::path::PathBuf::from("/tmp/a b.txt"),
                std::path::PathBuf::from("/tmp/c.txt")
            ]
        );
    }

    #[test]
    fn cursor_column_matches_rendered_prompt_width_across_sizes_and_scales() {
        let text = TextRenderer::new();
        let prompt = "[aurora@fedora ~]$ flsdkf";
        let cols = prompt.chars().count() as f32;
        for text_size in TextSize::ALL {
            let factor = text_size.factor();
            let style = TextStyle::new(FONT_SIZE * factor, LINE_HEIGHT * factor, FONT_FAMILY)
                .weight(WEIGHT_BODY)
                .no_ligatures();
            for scale in [1.0_f32, 1.25, 1.5, 2.0] {
                let cell_w = text.monospace_advance_at_scale(style, scale);
                let rendered_w = text.measure_styled_at_scale(prompt, style, scale);
                let cursor_x = PADDING_X + cols * cell_w;
                let text_end_x = PADDING_X + rendered_w;
                assert!(
                    (cursor_x - text_end_x).abs() <= 0.5,
                    "cursor drifted from prompt end at text_size={text_size:?} scale={scale}: cursor_x={cursor_x} text_end_x={text_end_x}"
                );
            }
        }
    }
}

impl AuroraApp for App {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        let w = ctx.width().max(1) as u32;
        let h = ctx.height().max(1) as u32;
        let scale = ctx.scale_factor().max(0.1);
        if self.width != w || self.height != h || (self.output_scale - scale).abs() > 1e-4 {
            self.width = w;
            self.height = h;
            self.output_scale = scale;
            self.recompute_cell_metrics();
            self.resize_terminal();
        }
        let mut root = self.draw(scale);
        // UF36: smooth anchor-scaled reveal for the terminal context menu popover.
        if self.menu.is_some()
            && let Some(menu_node) =
                aurora_ui::widgets::motion::find_node_mut(&mut root, "term.menu")
        {
            aurora_ui::widgets::motion::apply_panel_reveal(
                menu_node,
                ctx.animator(),
                "term.menu",
                0.0,
                -4.0,
                0.94,
            );
        }
        root
    }

    fn after_present(&mut self, ctx: &mut AppContext<'_>) {
        if let Some((width, height, rows, cols)) = self.pending_layout_dump.take() {
            eprintln!(
                "terminal-layout width={width} height={height} text_size={} rows={rows} cols={cols} cell_height={:.3}",
                u16::from(self.text_size),
                self.cell_height
            );
            let pad_x = PADDING_X as i32;
            let pad_y = PADDING_Y as i32;
            eprintln!(
                "layout name=term.canvas x={pad_x} y={pad_y} w={} h={}",
                (width - 2 * pad_x).max(1),
                (height - 2 * pad_y).max(1)
            );
        }
        self.sync_ime(ctx);
    }

    fn tick_timeout(&self, default: Duration) -> Duration {
        if self.edge_scroll_direction() != 0 {
            default.min(EDGE_SCROLL_INTERVAL)
        } else {
            default
        }
    }

    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        self.pump_pty(ctx);
        self.step_edge_scroll();
        if self.exit {
            ctx.request_exit();
        } else if self.dirty {
            ctx.request_redraw();
        }
    }

    fn on_settings_changed(&mut self, ctx: &mut AppContext<'_>, settings: &Settings) {
        self.apply_settings(settings);
        ctx.request_redraw();
    }

    fn on_paste(&mut self, ctx: &mut AppContext<'_>, text: String) {
        let bracketed = self.term.mode().contains(TermMode::BRACKETED_PASTE);
        self.write_input(paste_bytes(&text, bracketed).as_bytes());
        ctx.request_redraw();
    }

    fn on_drop_hover(&mut self, ctx: &mut AppContext<'_>, _x: f64, _y: f64, active: bool) {
        if self.drop_active != active {
            self.drop_active = active;
            self.dirty = true;
            ctx.request_redraw();
        }
    }

    fn on_drop(&mut self, ctx: &mut AppContext<'_>, payload: DropPayload) {
        self.drop_active = false;
        self.apply_drop(payload);
        ctx.request_redraw();
    }

    fn on_ime_ready(&mut self, ctx: &mut AppContext<'_>, ime: &mut TextInputSession) {
        let (commit, preedit_changed) = ime.take_raw();
        let mut redraw = preedit_changed;
        self.ime_preedit = if self.pty_allows_ime() {
            ime.preedit()
                .map(|(text, begin, end)| (text.to_owned(), begin, end))
        } else {
            None
        };
        if let Some(text) = commit
            && self.pty_allows_ime()
        {
            self.write_input(text.as_bytes());
            redraw = true;
        }
        if redraw {
            self.dirty = true;
            ctx.request_redraw();
        }
    }

    fn on_focus_lost(&mut self, ctx: &mut AppContext<'_>) {
        if self.ime_preedit.take().is_some() {
            self.dirty = true;
            ctx.request_redraw();
        }
        if self.menu.take().is_some() {
            self.dirty = true;
            ctx.request_redraw();
        }
        self.selecting = false;
    }

    fn cursor_hint_at(&self, _hit: Option<&HitInfo>, x: f64, y: f64) -> CursorHint {
        self.cursor_hint_at(x, y)
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        let (x, y) = (event.x, event.y);
        match &event.kind {
            AppPointerKind::Enter { .. } => {
                self.pointer_pos = Some((x, y));
            }
            AppPointerKind::Motion { .. } => {
                self.pointer_pos = Some((x, y));
                let sb_hover = self
                    .scrollbar_geometry()
                    .is_some_and(|sb| sb.contains_track(x, y));
                if sb_hover != self.scrollbar_hover {
                    self.scrollbar_hover = sb_hover;
                    self.dirty = true;
                }
            }
            AppPointerKind::Leave { .. } => {
                self.pointer_pos = None;
                if self.scrollbar_hover {
                    self.scrollbar_hover = false;
                    self.dirty = true;
                }
            }
            _ => {}
        }
        let (menu_width, menu_row, menu_inset) = self.menu_metrics();
        if let Some((menu_x, menu_y, _)) = self.menu {
            let row = (y as i32 - menu_y - menu_inset).div_euclid(menu_row);
            let hit = ((menu_x + menu_inset..menu_x + menu_width - menu_inset)
                .contains(&(x as i32))
                && (0..3).contains(&row))
            .then_some(row as usize);
            match event.kind {
                AppPointerKind::Motion { .. } => {
                    self.menu = Some((menu_x, menu_y, hit));
                    self.dirty = true;
                }
                AppPointerKind::Leave { .. } => {
                    self.menu = Some((menu_x, menu_y, None));
                    self.dirty = true;
                }
                AppPointerKind::Press { button, serial, .. } => {
                    self.menu = None;
                    if button == 0x110 {
                        match hit {
                            Some(0) => self.copy_selection(ctx, serial),
                            Some(1) => ctx.request_paste(),
                            Some(2) => select_all(&mut self.term),
                            _ => {}
                        }
                    }
                    self.dirty = true;
                }
                _ => {}
            }
            if self.dirty {
                ctx.request_redraw();
            }
            return;
        }
        match event.kind {
            AppPointerKind::Press { button: 0x110, .. } => {
                if let Some(sb) = self.scrollbar_geometry()
                    && sb.contains_track(x, y)
                {
                    self.selecting = false;
                    if sb.contains_thumb(x, y) {
                        self.scrollbar_drag = Some(y - f64::from(sb.thumb_y));
                    } else {
                        let desired_top = y - f64::from(sb.thumb_h) * 0.5;
                        let target =
                            sb.offset_for_thumb_top(desired_top, self.term.grid().history_size());
                        self.scroll_to_offset(target);
                        self.scrollbar_drag = Some(f64::from(sb.thumb_h) * 0.5);
                    }
                    self.dirty = true;
                    ctx.request_redraw();
                    return;
                }
                let (point, side) = self.selection_point(x, y);
                self.term.selection = Some(Selection::new(SelectionType::Simple, point, side));
                self.selecting = true;
                self.dirty = true;
            }
            AppPointerKind::Press { button: 0x111, .. } => {
                let x = (x as i32).clamp(0, (self.width as i32 - menu_width).max(0));
                let y = (y as i32).clamp(
                    0,
                    (self.height as i32 - 2 * menu_inset - 3 * menu_row).max(0),
                );
                self.selecting = false;
                self.scrollbar_drag = None;
                self.menu = Some((x, y, None));
                self.dirty = true;
            }
            AppPointerKind::Release { button: 0x110, .. } => {
                self.selecting = false;
                if self.scrollbar_drag.take().is_some() {
                    self.dirty = true;
                }
            }
            AppPointerKind::Leave { .. } => {
                self.selecting = false;
                if self.scrollbar_drag.take().is_some() {
                    self.dirty = true;
                }
            }
            AppPointerKind::Axis { vertical, .. } => {
                let rows = self.scroll_steps.rows(vertical, 3);
                if rows != 0 {
                    self.term
                        .scroll_display(Scroll::Delta(rows.saturating_neg()));
                    self.dirty = true;
                }
            }
            _ => {}
        }
        if let Some(grab_offset) = self.scrollbar_drag {
            if let Some(sb) = self.scrollbar_geometry() {
                let target =
                    sb.offset_for_thumb_top(y - grab_offset, self.term.grid().history_size());
                self.scroll_to_offset(target);
            }
            if self.dirty {
                ctx.request_redraw();
            }
            return;
        }
        if self.selecting {
            let (point, side) = self.selection_point(x, y);
            if let Some(selection) = &mut self.term.selection {
                selection.update(point, side);
                self.dirty = true;
            }
        }
        if self.dirty {
            ctx.request_redraw();
        }
    }

    fn repeat_space(&self) -> bool {
        true
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        if self.menu.take().is_some() {
            self.dirty = true;
            ctx.request_redraw();
            if event.keysym == Keysym::Escape {
                return;
            }
        }
        if event.modifiers.ctrl && event.modifiers.shift {
            match event.keysym {
                Keysym::a | Keysym::A => {
                    select_all(&mut self.term);
                    self.dirty = true;
                    ctx.request_redraw();
                    return;
                }
                Keysym::c | Keysym::C => {
                    self.copy_selection(ctx, event.serial);
                    return;
                }
                Keysym::v | Keysym::V => {
                    ctx.request_paste();
                    return;
                }
                _ => {}
            }
        }
        let bytes = self.key_bytes(&event);
        self.write_input(&bytes);
        if self.dirty {
            ctx.request_redraw();
        }
    }
}

#[cfg(test)]
mod uf1_tests {
    use super::*;

    #[test]
    fn scrollbar_geometry_tracks_viewport_and_inverts_drag_offset() {
        assert!(ScrollbarGeometry::compute(900, 600, 24, 0, 0).is_none());
        let bottom = ScrollbarGeometry::compute(900, 600, 24, 100, 0).unwrap();
        assert_eq!(
            bottom.thumb_y + bottom.thumb_h,
            bottom.track_y + bottom.track_h
        );
        let top = ScrollbarGeometry::compute(900, 600, 24, 100, 100).unwrap();
        assert_eq!(top.thumb_y, top.track_y);
        let mid = ScrollbarGeometry::compute(900, 600, 24, 100, 50).unwrap();
        assert!(mid.thumb_y > top.thumb_y && mid.thumb_y < bottom.thumb_y);
        assert_eq!(
            bottom.offset_for_thumb_top(f64::from(top.thumb_y), 100),
            100
        );
        assert_eq!(
            bottom.offset_for_thumb_top(f64::from(bottom.thumb_y), 100),
            0
        );
        assert!((bottom.offset_for_thumb_top(f64::from(mid.thumb_y), 100) as i32 - 50).abs() <= 1);
    }

    #[test]
    fn edge_auto_scroll_triggers_at_top_and_bottom_and_stops_at_extents() {
        assert_eq!(
            edge_scroll_direction_for(Some((200.0, 2.0)), 900, 600, 50, 0, false),
            1
        );
        assert_eq!(
            edge_scroll_direction_for(Some((200.0, 2.0)), 900, 600, 50, 50, false),
            0
        );
        assert_eq!(
            edge_scroll_direction_for(Some((200.0, 596.0)), 900, 600, 50, 20, false),
            -1
        );
        assert_eq!(
            edge_scroll_direction_for(Some((200.0, 596.0)), 900, 600, 50, 0, false),
            0
        );
        assert_eq!(
            edge_scroll_direction_for(Some((200.0, 300.0)), 900, 600, 50, 20, false),
            0
        );
        // Dragging a selection into the top-right / bottom-right corner still auto-scrolls.
        assert_eq!(
            edge_scroll_direction_for(Some((895.0, 2.0)), 900, 600, 50, 0, false),
            0
        );
        assert_eq!(
            edge_scroll_direction_for(Some((895.0, 2.0)), 900, 600, 50, 0, true),
            1
        );
        assert_eq!(edge_scroll_direction_for(None, 900, 600, 50, 20, false), 0);
    }

    #[test]
    fn cross_screen_drag_selection_extends_with_scroll_and_copies_complete_text() {
        let dims = TermDims { cols: 40, rows: 10 };
        let events = TermEvents {
            title: Arc::new(Mutex::new(None)),
            writer: Arc::new(Mutex::new(Box::new(std::io::sink()))),
        };
        let mut term = Term::new(Default::default(), &dims, events);
        let mut proc: Processor = Processor::new();
        for i in 1..=35 {
            let line = format!("LINE-{i:02}\r\n");
            proc.advance(&mut term, line.as_bytes());
        }
        assert!(term.grid().history_size() >= 20);
        select_all(&mut term);
        let all = term.selection_to_string().unwrap();
        assert!(all.starts_with("LINE-01\n"));
        assert_eq!(all.trim_end().lines().count(), 35);
        assert!(all.trim_end().ends_with("LINE-35"));
        // Start selection on bottom screen row 8 (LINE-34), then auto-scroll up 15 lines
        // and extend selection to top row 0 so the selection spans multiple screens.
        let start_offset = term.grid().display_offset() as i32;
        let start = Point::new(Line(8 - start_offset), Column(0));
        term.selection = Some(Selection::new(SelectionType::Simple, start, Side::Left));
        for _ in 0..15 {
            term.scroll_display(Scroll::Delta(1));
            let off = term.grid().display_offset() as i32;
            let end = Point::new(Line(-off), Column(0));
            term.selection.as_mut().unwrap().update(end, Side::Left);
        }
        let copied = term
            .selection_to_string()
            .expect("selection must produce text");
        let lines: Vec<&str> = copied.lines().collect();
        assert!(
            lines.len() >= 18,
            "expected cross-screen selection >= 18 lines, got {}",
            lines.len()
        );
        assert!(
            copied.contains("LINE-15"),
            "missing earlier scrolled line in: {copied}"
        );
        assert!(
            copied.contains("LINE-32"),
            "missing bottom line in: {copied}"
        );
    }

    #[test]
    fn pty_echo_guard_detects_password_prompt_echo_off() {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");
        let fd = pair.master.as_raw_fd().expect("master raw fd");
        assert!(pty_echo_enabled(fd), "fresh PTY has ECHO enabled");

        let mut termios: libc::termios = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { libc::tcgetattr(fd, &mut termios) }, 0);
        termios.c_lflag &= !libc::ECHO;
        assert_eq!(unsafe { libc::tcsetattr(fd, libc::TCSANOW, &termios) }, 0);
        assert!(
            !pty_echo_enabled(fd),
            "PTY with ECHO cleared must disable IME text-input"
        );

        termios.c_lflag |= libc::ECHO;
        assert_eq!(unsafe { libc::tcsetattr(fd, libc::TCSANOW, &termios) }, 0);
        assert!(
            pty_echo_enabled(fd),
            "PTY with ECHO restored must re-enable IME text-input"
        );
    }
}

/// Query POSIX termios on the PTY master fd to check whether `ECHO` is active.
/// Returns `true` if `tcgetattr` fails so normal interactive shells keep IME.
fn pty_echo_enabled(fd: std::os::fd::RawFd) -> bool {
    let mut termios: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut termios) } != 0 {
        return true;
    }
    (termios.c_lflag & libc::ECHO) != 0
}
