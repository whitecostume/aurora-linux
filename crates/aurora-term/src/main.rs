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
    time::{Duration, SystemTime},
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
use aurora_text::{
    RasterSurface, RowSpan, TextColor, TextRenderer, TextStyle, TextWeight, WaylandClipboard,
};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        data_device::DataDeviceHandler,
        data_offer::{DataOfferHandler, DragOffer},
        data_source::DataSourceHandler,
    },
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_output,
    delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell,
    delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, QueueHandle,
            globals::registry_queue_init,
            protocol::{
                wl_data_device, wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
                wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::delegate_noop;
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentHint, ContentPurpose, Event as TextInputEvent, ZwpTextInputV3},
};

const FONT_FAMILY: &str = "JetBrains Mono";
/// The design's `.term-body` is 11.5 px at 1.64 line-height.
const FONT_SIZE: f32 = 11.5;
const LINE_HEIGHT: f32 = 18.86;
const PADDING_X: f32 = 16.0;
const PADDING_Y: f32 = 13.0;
// states.html .terminal-menu: 172 px, two 28 px rows inside the border and inset.
const MENU_WIDTH: i32 = 172;
const MENU_ROW: i32 = 28;
const MENU_INSET: i32 = 5;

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
    let mut args = std::env::args().skip(1);
    let app_log = (aurora_common::DEVELOPMENT_IMAGE && args.next().as_deref() == Some("--app-log"))
        .then(|| args.next())
        .flatten();
    let watching_log = app_log.is_some();
    let settings = Settings::load();
    // The window title is app chrome, so it follows the interface language.
    // The shell's own output (including an OSC title) is user data.
    i18n::set_language(settings.language);
    let theme = Theme::from_settings(&settings);
    let settings_mtime = Settings::mtime();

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

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    // The terminal is a drop target: a dropped file's path is inserted at the
    // prompt, quoted for the shell but never executed.
    let clipboard = WaylandClipboard::bind(&globals, &qh).context("wl_data_device_manager")?;

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(term::t(term::Key::WindowTitle));
    trace_title(&term::t(term::Key::WindowTitle));
    window.set_app_id("org.aurora.Terminal");
    window.set_min_size(Some((400, 240)));
    window.commit();

    let pool = SlotPool::new(900 * 600 * 4, &shm).context("creating shm pool")?;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let mut app = App {
        feedback: aurora_ui::Feedback::default(),
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        seat_state,
        shm,
        window,
        pool,
        clipboard,
        selecting: false,
        menu: None,
        drop_active: false,
        drop_rx: None,
        width: 900,
        height: 600,
        configured: false,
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
        last_title: term::t(term::Key::WindowTitle),
        text_size: settings.text_size,
        cell_width: FONT_SIZE * 0.6,
        cell_height: LINE_HEIGHT,
        pointer: None,
        keyboard: None,
        text_input_manager: globals.bind(&qh, 1..=1, ()).ok(),
        text_input: None,
        ime_entered: false,
        ime_commit: None,
        ime_cursor: None,
        modifiers: Modifiers::default(),
        settings_mtime,
    };
    app.recompute_cell_metrics();
    app.resize_terminal();

    while !app.exit {
        if Settings::mtime() != app.settings_mtime {
            app.reload_settings();
        }
        event_loop.dispatch(app.feedback.timeout(Duration::from_millis(16)), &mut app)?;
        app.dirty |= app.feedback.animating();
        app.pump_pty();
        app.poll_drop();
        if let Some(text) = app.clipboard.take_paste() {
            let bracketed = app.term.mode().contains(TermMode::BRACKETED_PASTE);
            app.write_input(paste_bytes(&text, bracketed).as_bytes());
        }
        if app.dirty
            && let Err(err) = app.draw(&qh)
        {
            eprintln!("terminal draw failed: {err:?}");
            app.exit = true;
        }
        if app.exit {
            if let Some(child) = child.as_mut() {
                let _ = child.kill();
            }
            break;
        }
    }
    Ok(())
}

struct App {
    feedback: aurora_ui::Feedback,
    registry_state: RegistryState,
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    window: Window,
    pool: SlotPool,
    width: u32,
    height: u32,
    configured: bool,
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
    /// `wl_data_device_manager` and this window's data device, created when
    /// the seat appears.
    clipboard: WaylandClipboard,
    selecting: bool,
    menu: Option<(i32, i32, Option<usize>)>,
    /// A drag is hovering the terminal; the body is outlined in the accent.
    drop_active: bool,
    /// The background reader for a dropped payload; the event loop applies it
    /// so a slow source cannot stall the terminal.
    drop_rx: Option<mpsc::Receiver<DropPayload>>,
    dirty: bool,
    title: Arc<Mutex<Option<String>>>,
    last_title: String,
    text_size: TextSize,
    cell_width: f32,
    cell_height: f32,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    text_input_manager: Option<ZwpTextInputManagerV3>,
    text_input: Option<ZwpTextInputV3>,
    ime_entered: bool,
    ime_commit: Option<String>,
    ime_cursor: Option<(i32, i32, i32)>,
    modifiers: Modifiers,
    /// The shared settings file's mtime, polled so a language or theme switch
    /// applies to an open terminal instead of waiting for a restart.
    settings_mtime: Option<SystemTime>,
}

/// One completed drop read off the wayland pipe.
struct DropPayload {
    /// True for `text/uri-list`, false for `text/plain`.
    uri_list: bool,
    text: String,
}

impl App {
    /// Re-read the shared settings after the file changed. The compositor and
    /// shell poll the same mtime; this is the Terminal's copy of that path.
    fn reload_settings(&mut self) {
        let settings = Settings::load();
        self.settings_mtime = Settings::mtime();
        i18n::set_language(settings.language);
        self.theme = Theme::from_settings(&settings);
        if self.text_size != settings.text_size {
            self.text_size = settings.text_size;
            self.ime_cursor = None;
            self.menu = None;
            self.recompute_cell_metrics();
            self.resize_terminal();
        }
        // The next `pump_pty` notices the localized default title differs
        // from `last_title` and updates the window.
        self.dirty = true;
    }

    fn recompute_cell_metrics(&mut self) {
        // prototype.html .win-term[data-text-size] .term-body. Keep the same
        // measurements for the PTY, the renderer and pointer/IME coordinates.
        let factor = self.text_size.factor();
        self.cell_width = self.text.monospace_advance(FONT_SIZE * factor, FONT_FAMILY);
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

    fn pump_pty(&mut self) {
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
            self.window.set_title(&title);
            trace_title(&title);
            self.last_title = title;
            self.dirty = true;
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

    fn copy_selection(&mut self, qh: &QueueHandle<Self>, serial: u32) {
        if let Some(text) = self.term.selection_to_string() {
            self.clipboard.set_serial(serial);
            self.clipboard.copy(qh, &text);
        }
    }

    fn draw_menu(&mut self, canvas: &mut RasterSurface) {
        let Some((x, y, hover)) = self.menu else {
            return;
        };
        let tokens = self.theme.tokens;
        let factor = self.text_size.factor();
        let (width, row_height, inset) = self.menu_metrics();
        let height = 2 * (inset + row_height);
        let padding = (8.0 * factor).round() as i32;
        let baseline = (6.0 * factor).round() as i32;
        let colour = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        canvas.fill_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            10.0,
            colour(tokens.surface),
        );
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            10.0,
            colour(tokens.glass_border),
        );
        let font = TextStyle::new(11.0 * factor, 16.0 * factor, "Inter");
        let shortcut_style = TextStyle::new(9.0 * factor, 16.0 * factor, FONT_FAMILY);
        for (row, (label, shortcut)) in [
            (term::Key::Copy, "Ctrl+Shift+C"),
            (term::Key::Paste, "Ctrl+Shift+V"),
        ]
        .into_iter()
        .enumerate()
        {
            let row_y = y + inset + row as i32 * row_height;
            let available = row != 0 || self.term.selection_to_string().is_some();
            if available && hover == Some(row) {
                canvas.fill_rounded_rect(
                    (x + inset) as f32,
                    row_y as f32,
                    (width - 2 * inset) as f32,
                    row_height as f32,
                    6.0,
                    colour(tokens.accent_soft),
                );
            }
            let label_colour = if available {
                tokens.text
            } else {
                tokens.text_3
            };
            let shortcut_width = self.text.measure_styled(shortcut, shortcut_style).ceil() as i32;
            self.text.draw_styled(
                canvas,
                &term::t(label),
                x + inset + padding,
                row_y + baseline,
                (width - 2 * (inset + padding) - shortcut_width - 5).max(1) as f32,
                font,
                colour(label_colour),
            );
            self.text.draw_styled(
                canvas,
                shortcut,
                x + width - inset - padding - shortcut_width,
                row_y + baseline,
                (shortcut_width + 2) as f32,
                shortcut_style,
                colour(tokens.text_3),
            );
        }
    }

    fn menu_metrics(&self) -> (i32, i32, i32) {
        let scale = |px| (px as f32 * self.text_size.factor()).round() as i32;
        (scale(MENU_WIDTH), scale(MENU_ROW), scale(MENU_INSET))
    }

    /// Apply one finished drop, if the background reader produced it.
    fn poll_drop(&mut self) {
        let Some(rx) = self.drop_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(payload) => self.apply_drop(payload),
            Err(mpsc::TryRecvError::Empty) => self.drop_rx = Some(rx),
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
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

    fn key_bytes(&self, event: &KeyEvent) -> Vec<u8> {
        let modifiers = self.modifiers;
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

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        aurora_common::profile_scope!("term.draw");
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let cols = self.dims.cols.max(1);
        let rows = self.dims.rows.max(1);
        if std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
            eprintln!(
                "terminal-layout width={width} height={height} text_size={} rows={rows} cols={cols} cell_height={:.3}",
                u16::from(self.text_size),
                self.cell_height
            );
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

        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(
            0,
            0,
            width,
            height,
            TextColor::rgb(
                self.theme.background.r,
                self.theme.background.g,
                self.theme.background.b,
            ),
        );

        let pad_x = PADDING_X;
        let pad_y = PADDING_Y;
        let cell_w = self.cell_width;
        let cell_h = self.cell_height;
        let cell_w_px = cell_w.ceil() as i32;
        let cell_h_px = cell_h.ceil() as i32;

        // Cell backgrounds, the selection and a cursor block sit below the glyphs.
        let display_offset = self.term.grid().display_offset() as i32;
        for (row, cells) in cells.iter().enumerate() {
            let y = (pad_y + row as f32 * cell_h).round() as i32;
            for (column, cell) in cells.iter().enumerate() {
                let x = (pad_x + column as f32 * cell_w).round() as i32;
                if cell.background != self.theme.background {
                    canvas.fill_rect(
                        x,
                        y,
                        cell_w_px,
                        cell_h_px,
                        TextColor::rgb(cell.background.r, cell.background.g, cell.background.b),
                    );
                }
                let point = Point::new(Line(row as i32 - display_offset), Column(column));
                if selection.is_some_and(|range| {
                    range.contains(point)
                        || (cell.flags.contains(Flags::WIDE_CHAR_SPACER)
                            && column > 0
                            && range.contains(Point::new(point.line, Column(column - 1))))
                }) {
                    let [r, g, b, a] = self.theme.tokens.accent_soft;
                    canvas.fill_rect(x, y, cell_w_px, cell_h_px, TextColor::rgba(r, g, b, a));
                }
            }
        }

        let cursor_row = cursor.line.0 + self.term.grid().display_offset() as i32;
        let cursor_column = cursor.column.0;
        if self.ime_entered
            && let Some(input) = &self.text_input
        {
            let x = (pad_x + cursor_column.min(cols - 1) as f32 * cell_w).round() as i32;
            let y = (pad_y + cursor_row.clamp(0, rows as i32 - 1) as f32 * cell_h).round() as i32;
            let rect = (x, y, cell_h_px);
            if self.ime_cursor != Some(rect) {
                self.ime_cursor = Some(rect);
                input.set_cursor_rectangle(x, y, 2, cell_h_px);
                input.commit();
            }
        }
        let cursor_visible = cursor_shape != CursorShape::Hidden
            && (0..rows as i32).contains(&cursor_row)
            && cursor_column < cols;
        if cursor_visible && matches!(cursor_shape, CursorShape::Block | CursorShape::HollowBlock) {
            let x = (pad_x + cursor_column as f32 * cell_w).round() as i32;
            let y = (pad_y + cursor_row as f32 * cell_h).round() as i32;
            let [r, g, b] = [
                self.theme.cursor.r,
                self.theme.cursor.g,
                self.theme.cursor.b,
            ];
            if cursor_shape == CursorShape::Block {
                canvas.fill_rect(x, y, cell_w_px, cell_h_px, TextColor::rgba(r, g, b, 150));
            } else {
                canvas.stroke_rect(x, y, cell_w_px, cell_h_px, TextColor::rgb(r, g, b));
            }
        }

        // Glyph runs: contiguous cells with the same colour and weight are
        // shaped together, but each run starts at its exact grid column.
        for (row, cells) in cells.iter().enumerate() {
            let y = (pad_y + row as f32 * cell_h).round() as i32;
            let mut column = 0;
            while column < cols {
                let cell = &cells[column];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER)
                    || cell.flags.contains(Flags::HIDDEN)
                {
                    column += 1;
                    continue;
                }
                if cell.flags.contains(Flags::WIDE_CHAR) {
                    if cell.character != ' ' && cell.character != '\0' {
                        let x = (pad_x + column as f32 * cell_w).round() as i32;
                        let mut glyph = String::new();
                        glyph.push(cell.character);
                        self.draw_run(&mut canvas, &glyph, x, y, cell.foreground, cell.flags);
                    }
                    column += 2;
                    continue;
                }

                let start = column;
                let foreground = cell.foreground;
                let bold = cell.flags.intersects(Flags::BOLD | Flags::BOLD_ITALIC);
                let mut text = String::new();
                while column < cols {
                    let cell = &cells[column];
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
                if text.chars().any(|character| character != ' ') {
                    let x = (pad_x + start as f32 * cell_w).round() as i32;
                    let mut flags = Flags::empty();
                    if bold {
                        flags |= Flags::BOLD;
                    }
                    self.draw_run(&mut canvas, &text, x, y, foreground, flags);
                }
            }

            // Underline and strikeout are drawn per cell so they respect the
            // exact grid width.
            for (column, cell) in cells.iter().enumerate() {
                let x = (pad_x + column as f32 * cell_w).round() as i32;
                let color = TextColor::rgb(cell.foreground.r, cell.foreground.g, cell.foreground.b);
                if cell.flags.contains(Flags::UNDERLINE) {
                    canvas.fill_rect(x, y + cell_h_px - 2, cell_w_px, 1, color);
                }
                if cell.flags.contains(Flags::STRIKEOUT) {
                    canvas.fill_rect(x, y + cell_h_px / 2, cell_w_px, 1, color);
                }
            }
        }

        if cursor_visible && !matches!(cursor_shape, CursorShape::Block | CursorShape::Hidden) {
            let x = (pad_x + cursor_column as f32 * cell_w).round() as i32;
            let y = (pad_y + cursor_row as f32 * cell_h).round() as i32;
            let [r, g, b] = [
                self.theme.cursor.r,
                self.theme.cursor.g,
                self.theme.cursor.b,
            ];
            match cursor_shape {
                CursorShape::Beam => {
                    canvas.fill_rect(x, y, 2, cell_h_px, TextColor::rgb(r, g, b));
                }
                CursorShape::Underline => {
                    canvas.fill_rect(x, y + cell_h_px - 2, cell_w_px, 2, TextColor::rgb(r, g, b));
                }
                CursorShape::HollowBlock => {}
                _ => {}
            }
        }

        // A drag hovering the terminal: a two-pixel accent frame inside the
        // body. The delivery has no screen for a cross-application drag, so
        // this reuses the cursor/accent token rather than adding one.
        if self.drop_active {
            let colour = TextColor::rgb(
                self.theme.cursor.r,
                self.theme.cursor.g,
                self.theme.cursor.b,
            );
            canvas.stroke_rect(0, 0, width, height, colour);
            canvas.stroke_rect(1, 1, width - 2, height - 2, colour);
        }

        self.draw_menu(&mut canvas);
        let (menu_width, row_height, inset) = self.menu_metrics();
        let copy_enabled = self.menu.is_some() && self.term.selection_to_string().is_some();
        let controls = self.menu.into_iter().flat_map(|(x, y, _)| {
            (i32::from(!copy_enabled)..2).map(move |row| {
                aurora_ui::Region::new(
                    x + inset,
                    y + inset + row * row_height,
                    menu_width - 2 * inset,
                    row_height,
                )
                .custom()
            })
        });
        self.feedback
            .paint(&mut canvas, &self.theme.tokens, controls);
        let pixels = canvas.into_pixels();
        let stride = width * 4;
        let (buffer, shm_canvas) = self
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating terminal buffer")?;
        let dst_pixels = shm_canvas.as_chunks_mut::<4>().0;
        let src_pixels = pixels.as_chunks::<4>().0;
        for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
            let alpha = src[3] as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = src[3];
        }

        self.window.wl_surface().damage_buffer(0, 0, width, height);
        buffer
            .attach_to(self.window.wl_surface())
            .context("attaching terminal buffer")?;
        self.window.commit();
        self.dirty = false;
        Ok(())
    }

    fn draw_run(
        &mut self,
        canvas: &mut RasterSurface,
        text: &str,
        x: i32,
        y: i32,
        color: Rgba,
        flags: Flags,
    ) {
        if text.is_empty() {
            return;
        }
        let weight = if flags.intersects(Flags::BOLD | Flags::BOLD_ITALIC) {
            TextWeight::BOLD
        } else {
            TextWeight::NORMAL
        };
        self.text.draw_row(
            canvas,
            &[RowSpan {
                text,
                color: TextColor::rgb(color.r, color.g, color.b),
                weight,
            }],
            x,
            y,
            FONT_SIZE * self.text_size.factor(),
            self.cell_height,
            FONT_FAMILY,
        );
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
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        if let (Some(width), Some(height)) = (configure.new_size.0, configure.new_size.1) {
            self.width = width.get();
            self.height = height.get();
        }
        self.configured = true;
        self.recompute_cell_metrics();
        self.resize_terminal();
        if let Err(err) = self.draw(qh) {
            eprintln!("terminal configure draw failed: {err:?}");
            self.exit = true;
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        self.clipboard.attach(qh, &seat);
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
            if let Some(manager) = &self.text_input_manager {
                self.text_input = Some(manager.get_text_input(&seat, qh, ()));
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            pointer.release();
        }
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
            if let Some(input) = self.text_input.take() {
                input.destroy();
            }
            self.ime_entered = false;
            self.ime_commit = None;
            self.ime_cursor = None;
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

delegate_noop!(App: ignore ZwpTextInputManagerV3);

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: TextInputEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            TextInputEvent::Enter { surface } if surface == *state.window.wl_surface() => {
                state.ime_entered = true;
                input.enable();
                input.set_content_type(ContentHint::empty(), ContentPurpose::Terminal);
                input.commit();
                state.dirty = true;
            }
            TextInputEvent::Leave { .. } => {
                state.ime_entered = false;
                state.ime_commit = None;
                state.ime_cursor = None;
            }
            TextInputEvent::CommitString { text } if state.ime_entered => state.ime_commit = text,
            TextInputEvent::Done { .. } if state.ime_entered => {
                if let Some(text) = state.ime_commit.take() {
                    state.write_input(text.as_bytes());
                }
            }
            _ => {}
        }
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            self.feedback.pointer(&event.kind, event.position);
            let (x, y) = event.position;
            let (menu_width, menu_row, menu_inset) = self.menu_metrics();
            if let Some((menu_x, menu_y, _)) = self.menu {
                let row = (y as i32 - menu_y - menu_inset).div_euclid(menu_row);
                let hit = ((menu_x + menu_inset..menu_x + menu_width - menu_inset)
                    .contains(&(x as i32))
                    && (0..2).contains(&row))
                .then_some(row as usize);
                match event.kind {
                    PointerEventKind::Motion { .. } => {
                        self.menu = Some((menu_x, menu_y, hit));
                        self.dirty = true;
                    }
                    PointerEventKind::Leave { .. } => {
                        self.menu = Some((menu_x, menu_y, None));
                        self.dirty = true;
                    }
                    PointerEventKind::Press { button, serial, .. } => {
                        self.menu = None;
                        if button == 0x110 {
                            match hit {
                                Some(0) => self.copy_selection(qh, serial),
                                Some(1) => self.clipboard.request_paste(),
                                _ => {}
                            }
                        }
                        self.dirty = true;
                    }
                    _ => {}
                }
                continue;
            }
            match event.kind {
                PointerEventKind::Press { button: 0x110, .. } => {
                    let (point, side) = self.selection_point(x, y);
                    self.term.selection = Some(Selection::new(SelectionType::Simple, point, side));
                    self.selecting = true;
                    self.dirty = true;
                }
                PointerEventKind::Press { button: 0x111, .. } => {
                    let x = (x as i32).clamp(0, (self.width as i32 - menu_width).max(0));
                    let y = (y as i32)
                        .clamp(0, (self.height as i32 - 2 * (menu_inset + menu_row)).max(0));
                    self.selecting = false;
                    self.menu = Some((x, y, None));
                    self.dirty = true;
                }
                PointerEventKind::Release { button: 0x110, .. }
                | PointerEventKind::Leave { .. } => {
                    self.selecting = false;
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let direction = if vertical.discrete != 0 {
                        vertical.discrete
                    } else {
                        vertical.absolute.signum() as i32
                    };
                    if direction != 0 {
                        self.term
                            .scroll_display(Scroll::Delta(if direction > 0 { -3 } else { 3 }));
                        self.dirty = true;
                    }
                }
                _ => {}
            }
            if self.selecting {
                let (point, side) = self.selection_point(x, y);
                if let Some(selection) = &mut self.term.selection {
                    selection.update(point, side);
                    self.dirty = true;
                }
            }
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.menu.take().is_some() {
            self.dirty = true;
        }
        self.selecting = false;
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        if self.menu.take().is_some() {
            self.dirty = true;
            if event.keysym == Keysym::Escape {
                return;
            }
        }
        if self.modifiers.ctrl && self.modifiers.shift {
            match event.keysym {
                Keysym::c | Keysym::C => return self.copy_selection(qh, serial),
                Keysym::v | Keysym::V => return self.clipboard.request_paste(),
                _ => {}
            }
        }
        let bytes = self.key_bytes(&event);
        self.write_input(&bytes);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

impl DataDeviceHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _x: f64,
        _y: f64,
        surface: &wl_surface::WlSurface,
    ) {
        if surface != self.window.wl_surface() {
            return;
        }
        let Some(offer) = self
            .clipboard
            .data_device()
            .and_then(|device| device.data().drag_offer())
        else {
            return;
        };
        let mime = offer.with_mime_types(offered_mime);
        if let Some(mime) = mime {
            offer.accept_mime_type(offer.serial, Some(mime.to_string()));
            // Copy, because the terminal inserts the path and does not take
            // ownership of the file.
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        } else {
            offer.accept_mime_type(offer.serial, None);
        }
        self.drop_active = mime.is_some();
        self.dirty = true;
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _x: f64,
        _y: f64,
    ) {
        // The whole window is the drop area.
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {
        if self.drop_active {
            self.drop_active = false;
            self.dirty = true;
        }
    }

    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &wl_data_device::WlDataDevice,
    ) {
        self.clipboard.on_selection(device);
    }

    fn drop_performed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
        self.drop_active = false;
        self.dirty = true;
        let Some(offer) = self
            .clipboard
            .data_device()
            .and_then(|device| device.data().drag_offer())
        else {
            return;
        };
        let Some(mime) = offer.with_mime_types(offered_mime) else {
            return;
        };
        let Ok(mut pipe) = offer.receive(mime.to_string()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.drop_rx = Some(rx);
        // The source's pipe may block; read it off the UI thread and finish
        // the offer once the payload is in hand.
        thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            offer.finish();
            let _ = tx.send(DropPayload {
                uri_list: mime == "text/uri-list",
                text,
            });
        });
    }
}

/// The mime type this terminal prefers from an offer: the standard URI list
/// first, then the plain-text path fallback.
fn offered_mime(types: &[String]) -> Option<&'static str> {
    if types.iter().any(|mime| mime == "text/uri-list") {
        Some("text/uri-list")
    } else if types.iter().any(|mime| mime == "text/plain") {
        Some("text/plain")
    } else {
        None
    }
}

impl DataOfferHandler for App {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _: DndAction,
    ) {
        if let Some(mime) = offer.with_mime_types(offered_mime) {
            offer.accept_mime_type(offer.serial, Some(mime.to_string()));
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for App {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        mut pipe: smithay_client_toolkit::data_device_manager::WritePipe,
    ) {
        self.clipboard.on_send(source, &mime, &mut pipe);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.clipboard.on_cancelled(source);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

delegate_compositor!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_data_device!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
