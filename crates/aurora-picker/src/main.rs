//! Aurora file picker.
//!
//! A small deterministic file chooser used by the portal backend. It lists one
//! directory at a time, supports keyboard navigation and pointer clicks, and
//! writes the chosen absolute path to `--out`.

mod font;
mod picker_l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_picker.rs"));
}

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use aurora_common::{i18n, settings::Settings, theme::Theme};
use picker_l10n::Key as PickerKey;
use aurora_text::{
    Canvas, TextColor, TextRenderer, TextStyle, TextWeight, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE,
};
use clap::Parser;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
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

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;
// desktop-followup.html `.picker-content`, `.location`, `.file-columns`,
// `.row`, `.filename` and `.actions`.
const INSET: i32 = 20;
const GAP: i32 = 10;
const HEADING_H: i32 = 26;
const CONTROL_H: i32 = 34;
const ROW_HEIGHT: i32 = 34;
const HEADER_H: i32 = 28;
const LIST_TOP: i32 = INSET + HEADING_H + GAP + CONTROL_H + GAP;
const BUTTON_W: i32 = 96;
const BUTTON_GAP: i32 = 8;
const CONFIRM_BUTTON_W: i32 = 150;
const CONFIRM_BUTTON_H: i32 = 40;
// network-permission.html .network-consent and .network-actions.
const NETWORK_WIDTH: u32 = 448;
const NETWORK_HEIGHT: u32 = 194;
const NETWORK_INSET: i32 = 24;
const NETWORK_TITLE_Y: i32 = 22;
const NETWORK_REQUEST_Y: i32 = 55;
const NETWORK_HINT_Y: i32 = 82;
const NETWORK_BUTTON_X: i32 = 120;
const NETWORK_BUTTON_Y: i32 = 142;
const NETWORK_BUTTON_W: i32 = 96;
const NETWORK_BUTTON_H: i32 = 32;
const NETWORK_BUTTON_GAP: i32 = 8;
const NETWORK_RESULTS: [i32; 3] = [11, 0, 10];

fn permission_button_x(index: usize, count: usize) -> i32 {
    NETWORK_BUTTON_X + (3 + index - count) as i32 * (NETWORK_BUTTON_W + NETWORK_BUTTON_GAP)
}

fn confirm_button_x(index: usize) -> i32 {
    28 + index as i32 * (CONFIRM_BUTTON_W + 18)
}

fn confirm_button_y(height: i32) -> i32 {
    height - 64
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmMode {
    Remote,
    ScreenCast,
    Network,
    Camera,
}

impl ConfirmMode {
    fn title(self) -> &'static str {
        match self {
            Self::Remote => "Remote control request",
            Self::ScreenCast => "Screen sharing request",
            Self::Network => network_labels()[0],
            Self::Camera => camera_labels()[0],
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Remote => "wants to control your keyboard and pointer.",
            Self::ScreenCast => "wants to share your screen.",
            Self::Network | Self::Camera => "",
        }
    }

    fn permission_actions(self) -> Option<&'static [i32]> {
        match self {
            Self::Network => Some(&NETWORK_RESULTS),
            Self::Camera => Some(&[11, 0]),
            _ => None,
        }
    }
}

fn network_labels() -> [&'static str; 7] {
    if i18n::language() == i18n::Language::ZhCn {
        [
            "Aurora 权限",
            "允许应用联网？",
            "正在请求访问网络。",
            "未授权前，应用保持离线。",
            "不允许",
            "仅本次",
            "始终允许",
        ]
    } else {
        [
            "Aurora permissions",
            "Allow network access?",
            "is requesting network access.",
            "The app stays offline until you allow it.",
            "Don't allow",
            "Just once",
            "Always allow",
        ]
    }
}

fn camera_labels() -> [&'static str; 7] {
    if i18n::language() == i18n::Language::ZhCn {
        [
            "Aurora 权限",
            "允许应用使用摄像头？",
            "正在请求使用摄像头。",
            "系统会记住你对该应用的决定。",
            "",
            "不允许",
            "允许",
        ]
    } else {
        [
            "Aurora permissions",
            "Allow camera access?",
            "is requesting camera access.",
            "The system remembers your decision for this app.",
            "",
            "Don't allow",
            "Allow",
        ]
    }
}

#[derive(Parser)]
#[command(name = "aurora-picker", about = "Choose a file for an application")]
struct Args {
    /// Inspect a TrueType file and offer to install it for this user.
    #[arg(long, conflicts_with_all = ["out", "save", "directory", "confirm_remote", "confirm_screencast", "confirm_network", "confirm_camera"])]
    install_font: Option<PathBuf>,
    /// Directory to show first.
    #[arg(long, default_value = ".")]
    start: PathBuf,
    /// File to write the chosen absolute path into (required unless confirming).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Save mode: choose a destination name instead of an existing file.
    #[arg(long)]
    save: bool,
    /// Choose the currently displayed folder.
    #[arg(long, conflicts_with = "save")]
    directory: bool,
    /// Initial destination name in save mode.
    #[arg(long, default_value = "untitled")]
    name: String,
    /// Show a consent card for a remote-control session instead of files.
    /// Exits 0 when allowed and 1 when denied.
    #[arg(long)]
    confirm_remote: bool,
    /// Show a consent card for a screen-sharing session instead of files.
    #[arg(long)]
    confirm_screencast: bool,
    /// Show the network consent card after an application attempts to connect.
    #[arg(long)]
    confirm_network: bool,
    /// Show the camera permission card for a portal request.
    #[arg(long, conflicts_with = "confirm_network")]
    confirm_camera: bool,
    /// Application id shown on the consent card.
    #[arg(long, default_value = "An application")]
    app: String,
}

struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: Option<u64>,
}

fn chooser_title(save: bool, directory: bool) -> String {
    if save {
        picker_l10n::t(PickerKey::PickerSave)
    } else if directory {
        aurora_i18n::common::files_open_folder()
    } else {
        picker_l10n::t(PickerKey::PickerOpen)
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let confirm_mode = if args.confirm_network {
        Some(ConfirmMode::Network)
    } else if args.confirm_camera {
        Some(ConfirmMode::Camera)
    } else if args.confirm_remote {
        Some(ConfirmMode::Remote)
    } else if args.confirm_screencast {
        Some(ConfirmMode::ScreenCast)
    } else {
        None
    };
    let confirming = confirm_mode.is_some();
    let permission_card = confirm_mode
        .and_then(ConfirmMode::permission_actions)
        .is_some();
    let font_installer = args.install_font.as_deref().map(font::Installer::inspect);
    let installing_font = font_installer.is_some();
    if !confirming && !installing_font && args.out.is_none() {
        bail!("--out is required for the file picker");
    }
    let out = args.out.clone().unwrap_or_default();
    let current_dir = args
        .start
        .canonicalize()
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));
    let entries = if confirming || installing_font {
        Vec::new()
    } else {
        picker_entries(&current_dir, args.directory)
    };

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(if installing_font {
        font::Installer::title()
    } else if let Some(mode) = confirm_mode {
        mode.title().to_string()
    } else {
        chooser_title(args.save, args.directory)
    });
    window.set_app_id(if installing_font {
        "org.aurora.FontInstaller"
    } else {
        "org.aurora.Picker"
    });
    if installing_font {
        window.set_min_size(Some((font::WIDTH, font::HEIGHT)));
        window.set_max_size(Some((font::WIDTH, font::HEIGHT)));
    } else if permission_card {
        window.set_min_size(Some((NETWORK_WIDTH, NETWORK_HEIGHT)));
        window.set_max_size(Some((NETWORK_WIDTH, NETWORK_HEIGHT)));
    } else if confirming {
        window.set_min_size(Some((420, 240)));
    } else {
        window.set_min_size(Some((420, 320)));
        window.set_max_size(Some((WIDTH, HEIGHT)));
    }
    window.commit();

    let pool = SlotPool::new((WIDTH * HEIGHT * 4) as usize, &shm).context("creating pool")?;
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
        width: WIDTH,
        height: HEIGHT,
        configured: false,
        exit: false,
        font_installer,
        text: TextRenderer::new(),
        current_dir,
        entries,
        selected: 0,
        offset: 0,
        last_click: None,
        out,
        save: args.save,
        directory: args.directory,
        name: args.name,
        confirm: confirm_mode.map(|mode| (mode, args.app.clone())),
        confirm_allowed: false,
        network_result: 1,
        network_focus: 0,
        network_keyboard_focus: false,
        network_theme: Theme::from(&settings),
        pointer: None,
        keyboard: None,
    };

    while !app.exit {
        event_loop.dispatch(app.feedback.timeout(Duration::from_millis(100)), &mut app)?;
        if !app.exit && app.feedback.animating() {
            app.draw(&qh)?;
        }
    }
    if permission_card {
        std::process::exit(app.network_result);
    }
    if confirming && !app.confirm_allowed {
        // The portal reads the exit status; a closed window is a denial.
        std::process::exit(1);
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
    font_installer: Option<font::Installer>,
    text: TextRenderer,
    current_dir: PathBuf,
    entries: Vec<Entry>,
    selected: usize,
    offset: usize,
    last_click: Option<(usize, Instant)>,
    out: PathBuf,
    save: bool,
    directory: bool,
    name: String,
    /// `Some(app_id)` in consent-card mode.
    confirm: Option<(ConfirmMode, String)>,
    confirm_allowed: bool,
    network_result: i32,
    network_focus: usize,
    network_keyboard_focus: bool,
    network_theme: Theme,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
}

impl App {
    fn reload(&mut self) {
        self.entries = picker_entries(&self.current_dir, self.directory);
        self.selected = 0;
        self.offset = 0;
        self.last_click = None;
    }

    fn action_y(&self) -> i32 {
        self.height as i32 - INSET - CONTROL_H
    }

    fn list_bottom(&self) -> i32 {
        self.action_y() - GAP - if self.save { CONTROL_H + GAP } else { 0 }
    }

    fn visible_rows(&self) -> usize {
        ((self.list_bottom() - LIST_TOP - HEADER_H) / ROW_HEIGHT).max(1) as usize
    }

    fn up(&mut self) {
        if let Some(parent) = self.current_dir.parent() {
            self.current_dir = parent.to_path_buf();
            self.reload();
        }
    }

    fn choose(&mut self, index: usize) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        if entry.is_dir {
            self.current_dir = entry.path.clone();
            self.reload();
            return;
        }
        if self.save {
            self.name = entry.name.clone();
            return;
        }
        if let Some(parent) = self.out.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(&self.out, entry.path.as_os_str().as_encoded_bytes()).is_ok() {
            self.exit = true;
        }
    }

    fn confirm(&mut self) {
        let name = self.name.as_str();
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return;
        }
        let target = self.current_dir.join(name);
        if let Some(parent) = self.out.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(&self.out, target.as_os_str().as_encoded_bytes()).is_ok() {
            self.exit = true;
        }
    }

    fn confirm_directory(&mut self) {
        if fs::write(&self.out, self.current_dir.as_os_str().as_encoded_bytes()).is_ok() {
            self.exit = true;
        }
    }

    fn submit(&mut self) {
        if self.save {
            self.confirm();
        } else if self.directory {
            self.confirm_directory();
        } else {
            self.choose(self.selected);
        }
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        if let Some((mode, app)) = self.confirm.clone() {
            return self.draw_confirm(mode, &app);
        }
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        if let Some(mut installer) = self.font_installer.take() {
            let mut canvas = Canvas::new_transparent(width, height);
            canvas.fill_rect(0, 0, width, height, colour(self.network_theme.surface));
            installer.draw(self, &mut canvas);
            self.font_installer = Some(installer);
            return self.commit_canvas(canvas, width, height);
        }
        let theme = self.network_theme;
        let area = width - 2 * INSET;
        let dump = aurora_text::layout::LayoutDump::from_env();
        dump.rect(
            "picker.list",
            aurora_text::layout::Rect::new(
                INSET as f32,
                LIST_TOP as f32,
                area as f32,
                (self.list_bottom() - LIST_TOP) as f32,
            ),
        );
        let mut canvas = Canvas::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, colour(theme.surface));

        let label = |size, line, weight| TextStyle::new(size, line, "Inter").weight(weight);
        let heading = chooser_title(self.save, self.directory);
        self.text.draw_styled(
            &mut canvas,
            &heading,
            INSET,
            INSET,
            area as f32,
            label(20.0, 26.0, WEIGHT_TITLE),
            colour(theme.text),
        );

        let control_y = INSET + HEADING_H + GAP;
        let mut controls = Vec::new();
        if self.current_dir.parent().is_some() {
            controls
                .push(aurora_ui::Region::new(INSET, control_y, CONTROL_H, CONTROL_H).rounded(6.));
        }
        let path_x = INSET + CONTROL_H + BUTTON_GAP;
        self.button(
            &mut canvas,
            INSET,
            control_y,
            CONTROL_H,
            "↑",
            false,
            self.current_dir.parent().is_some(),
        );
        self.panel(
            &mut canvas,
            path_x,
            control_y,
            width - INSET - path_x,
            CONTROL_H,
        );
        self.text.draw_styled(
            &mut canvas,
            &self.current_dir.to_string_lossy(),
            path_x + 10,
            control_y + 8,
            (width - INSET - path_x - 20) as f32,
            TextStyle::new(12.0, 16.0, "JetBrains Mono"),
            colour(theme.text_2),
        );

        self.panel(
            &mut canvas,
            INSET,
            LIST_TOP,
            area,
            self.list_bottom() - LIST_TOP,
        );
        let name_x = INSET + 12;
        let size_right = width - INSET - 12;
        let name_w = (size_right - name_x - 88) as f32;
        let column = label(11.0, 16.0, WEIGHT_LABEL);
        self.text.draw_styled(
            &mut canvas,
            &aurora_i18n::common::files_column_name(),
            name_x,
            LIST_TOP + 6,
            name_w,
            column,
            colour(theme.text_2),
        );
        self.right_label(
            &mut canvas,
            &aurora_i18n::common::files_column_size(),
            size_right,
            LIST_TOP + 6,
            column,
            colour(theme.text_2),
        );
        canvas.fill_rect(
            INSET + 1,
            LIST_TOP + HEADER_H - 1,
            area - 2,
            1,
            colour(theme.hairline),
        );

        if self.entries.is_empty() {
            self.text.draw_styled(
                &mut canvas,
                &picker_l10n::t(PickerKey::PickerEmpty),
                INSET + 16,
                LIST_TOP + HEADER_H + 16,
                (area - 32) as f32,
                label(13.0, 18.0, WEIGHT_BODY),
                colour(theme.text_2),
            );
        }

        for index in self.offset..(self.offset + self.visible_rows()).min(self.entries.len()) {
            let y = LIST_TOP + HEADER_H + (index - self.offset) as i32 * ROW_HEIGHT;
            controls.push(aurora_ui::Region::new(INSET, y, area, ROW_HEIGHT).rounded(6.));
            let entry = &self.entries[index];
            let selected = index == self.selected;
            if selected {
                canvas.fill_rounded_rect(
                    (INSET + 1) as f32,
                    y as f32,
                    (area - 2) as f32,
                    ROW_HEIGHT as f32,
                    5.0,
                    colour(theme.accent_soft),
                );
            }
            let glyph = if entry.is_dir { "▸" } else { "▪" };
            let name = format!("{glyph}  {}", entry.name);
            let size = entry.size.map(file_size).unwrap_or_else(|| "—".into());
            self.text.draw_styled(
                &mut canvas,
                &name,
                name_x,
                y + 8,
                name_w,
                label(
                    13.0,
                    18.0,
                    if selected { WEIGHT_LABEL } else { WEIGHT_BODY },
                ),
                colour(theme.text),
            );
            self.right_label(
                &mut canvas,
                &size,
                size_right,
                y + 9,
                column,
                colour(theme.text_2),
            );
        }

        if self.save {
            let y = self.action_y() - CONTROL_H - GAP;
            let name_label = picker_l10n::t(PickerKey::PickerFileName);
            let style = label(13.0, 18.0, WEIGHT_BODY);
            let input_x = INSET + self.text.measure_styled(&name_label, style).ceil() as i32 + GAP;
            self.text.draw_styled(
                &mut canvas,
                &name_label,
                INSET,
                y + 8,
                (input_x - INSET) as f32,
                style,
                colour(theme.text),
            );
            self.panel(&mut canvas, input_x, y, width - INSET - input_x, CONTROL_H);
            self.text.draw_styled(
                &mut canvas,
                &self.name,
                input_x + 10,
                y + 8,
                (width - INSET - input_x - 20) as f32,
                style,
                colour(theme.text),
            );
        }

        let (cancel_x, primary_x, cancel_w, primary_w) = self.actions();
        let action_y = self.action_y();
        dump.rect(
            "picker.primary",
            aurora_text::layout::Rect::new(
                primary_x as f32,
                action_y as f32,
                primary_w as f32,
                CONTROL_H as f32,
            ),
        );
        self.button(
            &mut canvas,
            cancel_x,
            action_y,
            cancel_w,
            &aurora_i18n::common::files_cancel(),
            false,
            true,
        );
        let primary_label = self.primary_label();
        self.button(
            &mut canvas,
            primary_x,
            action_y,
            primary_w,
            &primary_label,
            true,
            self.can_submit(),
        );

        controls.push(aurora_ui::Region::new(cancel_x, action_y, cancel_w, CONTROL_H).rounded(6.));
        if self.can_submit() {
            controls.push(
                aurora_ui::Region::new(primary_x, action_y, primary_w, CONTROL_H).rounded(6.),
            );
        }
        self.feedback.paint(&mut canvas, &theme, controls);
        self.commit_canvas(canvas, width, height)
    }

    fn commit_canvas(&mut self, canvas: Canvas, width: i32, height: i32) -> Result<()> {
        let pixels = canvas.into_pixels();
        let stride = width * 4;
        let (buffer, shm_canvas) = self
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating picker buffer")?;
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
            .context("attaching picker buffer")?;
        self.window.commit();
        Ok(())
    }

    fn primary_label(&self) -> String {
        if self.save {
            picker_l10n::t(PickerKey::PickerSaveAction)
        } else if self.directory {
            picker_l10n::t(PickerKey::PickerSelect)
        } else {
            aurora_i18n::common::files_open()
        }
    }

    fn can_submit(&self) -> bool {
        if self.save {
            !self.name.is_empty()
                && self.name != "."
                && self.name != ".."
                && !self.name.contains('/')
        } else {
            self.directory || self.entries.get(self.selected).is_some()
        }
    }

    fn actions(&mut self) -> (i32, i32, i32, i32) {
        let style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        let cancel_label = aurora_i18n::common::files_cancel();
        let primary_label = self.primary_label();
        let cancel = (self
            .text
            .measure_styled(&cancel_label, style)
            .ceil() as i32
            + 24)
            .max(BUTTON_W);
        let primary = (self.text.measure_styled(&primary_label, style).ceil() as i32 + 24)
            .max(BUTTON_W);
        let bounds = aurora_ui::PixelRect::new(
            INSET,
            self.action_y(),
            self.width as i32 - 2 * INSET,
            CONTROL_H,
        );
        let [cancel, primary] = aurora_ui::action_row(bounds, [cancel, primary], BUTTON_GAP);
        (cancel.x, primary.x, cancel.width, primary.width)
    }

    fn panel(&self, canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
        let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
        canvas.fill_rounded_rect(x, y, w, h, 8.0, colour(self.network_theme.card()));
        canvas.stroke_rounded_rect(x, y, w, h, 8.0, colour(self.network_theme.glass_border));
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &mut self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        w: i32,
        label: &str,
        primary: bool,
        enabled: bool,
    ) {
        let theme = self.network_theme;
        if primary && enabled {
            canvas.fill_rounded_rect(
                x as f32,
                y as f32,
                w as f32,
                CONTROL_H as f32,
                8.0,
                colour(theme.accent),
            );
        } else {
            self.panel(canvas, x, y, w, CONTROL_H);
        }
        let style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        let span = self.text.measure_styled(label, style).round() as i32;
        let ink = if !enabled {
            theme.text_3
        } else if primary {
            theme.on_accent
        } else {
            theme.text
        };
        self.text.draw_styled(
            canvas,
            label,
            x + (w - span) / 2,
            y + 8,
            w as f32,
            style,
            colour(ink),
        );
    }

    fn right_label(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        right: i32,
        y: i32,
        style: TextStyle,
        colour: TextColor,
    ) {
        let width = self.text.measure_styled(text, style).ceil() as i32;
        self.text.draw_styled(
            canvas,
            text,
            right - width,
            y,
            width as f32 + 2.0,
            style,
            colour,
        );
    }

    fn draw_confirm(&mut self, mode: ConfirmMode, app: &str) -> Result<()> {
        if let Some(actions) = mode.permission_actions() {
            return self.draw_permission(app, mode, actions.len());
        }
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let mut canvas = Canvas::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, TextColor::rgb(0x0F, 0x11, 0x16));
        canvas.fill_rect(0, 0, width, 2, TextColor::rgb(0x40, 0x6E, 0xFF));
        self.text.draw(
            &mut canvas,
            mode.title(),
            28,
            20,
            width as f32 - 56.0,
            17.0,
            23.0,
            "Inter",
            TextWeight::BOLD,
            TextColor::rgb(0xF0, 0xF2, 0xF8),
        );
        self.text.draw(
            &mut canvas,
            app,
            28,
            56,
            width as f32 - 56.0,
            12.0,
            17.0,
            "Inter",
            TextWeight::MEDIUM,
            TextColor::rgb(0x40, 0x8E, 0xFF),
        );
        self.text.draw(
            &mut canvas,
            mode.detail(),
            28,
            82,
            width as f32 - 56.0,
            11.0,
            16.0,
            "Inter",
            TextWeight::NORMAL,
            TextColor::rgb(0x8A, 0x92, 0xA4),
        );
        let button_y = confirm_button_y(height);
        for (index, (label, background)) in [
            ("Allow", TextColor::rgb(0x40, 0x6E, 0xFF)),
            ("Deny", TextColor::rgb(0x2A, 0x2F, 0x3A)),
        ]
        .iter()
        .enumerate()
        {
            let x = confirm_button_x(index);
            canvas.fill_rounded_rect(
                x as f32,
                button_y as f32,
                CONFIRM_BUTTON_W as f32,
                CONFIRM_BUTTON_H as f32,
                10.0,
                *background,
            );
            self.text.draw(
                &mut canvas,
                label,
                x + 16,
                button_y + 11,
                (CONFIRM_BUTTON_W - 24) as f32,
                12.0,
                17.0,
                "Inter",
                TextWeight::MEDIUM,
                TextColor::rgb(0xF0, 0xF2, 0xF8),
            );
        }

        self.present_consent(canvas, width, height)
    }

    fn draw_permission(&mut self, app: &str, mode: ConfirmMode, count: usize) -> Result<()> {
        let width = NETWORK_WIDTH as i32;
        let height = NETWORK_HEIGHT as i32;
        let mut canvas = Canvas::new_transparent(width, height);
        let theme = self.network_theme;
        let color = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
        let labels = if mode == ConfirmMode::Camera {
            camera_labels()
        } else {
            network_labels()
        };
        let text_width = (width - 2 * NETWORK_INSET) as f32;
        canvas.fill_rect(0, 0, width, height, color(theme.surface));
        self.text.draw_styled(
            &mut canvas,
            labels[1],
            NETWORK_INSET,
            NETWORK_TITLE_Y,
            text_width,
            TextStyle::new(18.0, 24.0, "Inter").weight(WEIGHT_TITLE),
            color(theme.text),
        );
        let body = TextStyle::new(12.0, 18.0, "Inter");
        let app_style = body.weight(WEIGHT_LABEL);
        let request = format!(" {}", labels[2]);
        let request_width = self.text.measure_styled(&request, body).ceil();
        let app_width = self
            .text
            .measure_styled(app, app_style)
            .ceil()
            .min(text_width - request_width);
        self.text.draw_styled(
            &mut canvas,
            app,
            NETWORK_INSET,
            NETWORK_REQUEST_Y,
            app_width,
            app_style,
            color(theme.text),
        );
        self.text.draw_styled(
            &mut canvas,
            &request,
            NETWORK_INSET + app_width as i32,
            NETWORK_REQUEST_Y,
            request_width,
            body,
            color(theme.text_2),
        );
        self.text.draw_styled(
            &mut canvas,
            labels[3],
            NETWORK_INSET,
            NETWORK_HINT_Y,
            text_width,
            body,
            color(theme.text_2),
        );
        let style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        for (index, label) in labels[labels.len() - count..].iter().enumerate() {
            let x = permission_button_x(index, count);
            let (fill, foreground) = if index + 1 == count {
                (theme.accent, theme.on_accent)
            } else {
                (theme.card(), theme.text)
            };
            canvas.fill_rounded_rect(
                x as f32,
                NETWORK_BUTTON_Y as f32,
                NETWORK_BUTTON_W as f32,
                NETWORK_BUTTON_H as f32,
                8.0,
                color(fill),
            );
            if self.network_keyboard_focus && self.network_focus == index {
                canvas.stroke_rounded_rect(
                    (x - 2) as f32,
                    (NETWORK_BUTTON_Y - 2) as f32,
                    (NETWORK_BUTTON_W + 4) as f32,
                    (NETWORK_BUTTON_H + 4) as f32,
                    10.0,
                    color(theme.accent),
                );
            }
            let label_x = x
                + ((NETWORK_BUTTON_W as f32 - self.text.measure_styled(label, style)) / 2.0).round()
                    as i32;
            self.text.draw_styled(
                &mut canvas,
                label,
                label_x,
                NETWORK_BUTTON_Y + 7,
                NETWORK_BUTTON_W as f32,
                style,
                color(foreground),
            );
        }
        self.present_consent(canvas, width, height)
    }

    fn present_consent(&mut self, mut canvas: Canvas, width: i32, height: i32) -> Result<()> {
        let options = self
            .confirm
            .as_ref()
            .and_then(|(mode, _)| mode.permission_actions());
        let count = options.map_or(2, |actions| actions.len());
        self.feedback.paint(
            &mut canvas,
            &self.network_theme,
            (0..count).map(|i| {
                if options.is_some() {
                    aurora_ui::Region::new(
                        permission_button_x(i, count),
                        NETWORK_BUTTON_Y,
                        NETWORK_BUTTON_W,
                        NETWORK_BUTTON_H,
                    )
                    .rounded(8.)
                } else {
                    aurora_ui::Region::new(
                        confirm_button_x(i),
                        confirm_button_y(height),
                        CONFIRM_BUTTON_W,
                        CONFIRM_BUTTON_H,
                    )
                    .rounded(10.)
                }
            }),
        );
        let pixels = canvas.into_pixels();
        let stride = width * 4;
        let (buffer, shm_canvas) = self
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating consent buffer")?;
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
            .context("attaching consent buffer")?;
        self.window.commit();
        Ok(())
    }

    fn move_selection(&mut self, delta: i32) {
        if self.entries.is_empty() {
            return;
        }
        let next = (self.selected as i32 + delta).clamp(0, self.entries.len() as i32 - 1) as usize;
        self.selected = next;
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + self.visible_rows() {
            self.offset = self.selected + 1 - self.visible_rows();
        }
    }
}

fn colour([r, g, b, a]: [u8; 4]) -> TextColor {
    TextColor::rgba(r, g, b, a)
}

fn file_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

fn picker_entries(directory: &Path, folders_only: bool) -> Vec<Entry> {
    let mut entries = read_entries(directory);
    if folders_only {
        entries.retain(|entry| entry.is_dir);
    }
    entries
}

fn read_entries(directory: &Path) -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Ok(read_dir) = fs::read_dir(directory) {
        let mut children = read_dir
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let metadata = entry.metadata().ok();
                let is_dir = metadata.as_ref().is_some_and(|file| file.is_dir()) || path.is_dir();
                let size = metadata
                    .filter(|file| file.is_file())
                    .map(|file| file.len());
                Some(Entry {
                    name,
                    path,
                    is_dir,
                    size,
                })
            })
            .collect::<Vec<_>>();
        children.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        entries.extend(children);
    }
    entries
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
        if self.font_installer.is_some() {
            (self.width, self.height) = (font::WIDTH, font::HEIGHT);
        } else if self
            .confirm
            .as_ref()
            .and_then(|(mode, _)| mode.permission_actions())
            .is_some()
        {
            (self.width, self.height) = (NETWORK_WIDTH, NETWORK_HEIGHT);
        } else if let (Some(width), Some(height)) = (configure.new_size.0, configure.new_size.1) {
            (self.width, self.height) = if self.confirm.is_some() {
                (width.get(), height.get())
            } else {
                // The generic map suggestion can exceed the chooser's cap.
                (width.get().min(WIDTH), height.get().min(HEIGHT))
            };
        }
        self.configured = true;
        if let Err(err) = self.draw(qh) {
            eprintln!("picker draw failed: {err:?}");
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
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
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
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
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
            if let Some(installer) = self.font_installer.as_mut() {
                if let PointerEventKind::Press { button: 0x110, .. } = event.kind {
                    self.exit = installer.click(event.position.0 as i32, event.position.1 as i32);
                    if !self.exit
                        && let Err(error) = self.draw(qh)
                    {
                        eprintln!("font installer redraw failed: {error:#}");
                        self.exit = true;
                    }
                }
                continue;
            }
            if self.confirm.is_some() {
                let PointerEventKind::Press { button, .. } = event.kind else {
                    continue;
                };
                if button != 0x110 {
                    continue;
                }
                let (x, y) = event.position;
                if let Some(actions) = self
                    .confirm
                    .as_ref()
                    .and_then(|(mode, _)| mode.permission_actions())
                {
                    if (f64::from(NETWORK_BUTTON_Y)..f64::from(NETWORK_BUTTON_Y + NETWORK_BUTTON_H))
                        .contains(&y)
                    {
                        for (index, result) in actions.iter().enumerate() {
                            let left = permission_button_x(index, actions.len());
                            if (f64::from(left)..f64::from(left + NETWORK_BUTTON_W)).contains(&x) {
                                self.network_result = *result;
                                self.exit = true;
                                break;
                            }
                        }
                    }
                    continue;
                }
                let top = confirm_button_y(self.height as i32) as f64;
                let bottom = top + CONFIRM_BUTTON_H as f64;
                if y >= top && y < bottom {
                    let allow_x = confirm_button_x(0) as f64;
                    if x >= allow_x && x < allow_x + CONFIRM_BUTTON_W as f64 {
                        self.confirm_allowed = true;
                    }
                    self.exit = true;
                    if let Err(err) = self.draw(qh) {
                        eprintln!("picker redraw failed: {err:?}");
                    }
                }
                continue;
            }
            let (x, y) = (event.position.0 as i32, event.position.1 as i32);
            if let PointerEventKind::Axis { vertical, .. } = &event.kind
                && (LIST_TOP..self.list_bottom()).contains(&y)
            {
                let delta = if vertical.discrete != 0 {
                    vertical.discrete
                } else {
                    vertical.absolute.signum() as i32
                };
                let max = self.entries.len().saturating_sub(self.visible_rows());
                self.offset = self.offset.saturating_add_signed(delta as isize).min(max);
            } else if let PointerEventKind::Press { button: 0x110, .. } = event.kind {
                let up_y = INSET + HEADING_H + GAP;
                if (up_y..up_y + CONTROL_H).contains(&y) && (INSET..INSET + CONTROL_H).contains(&x)
                {
                    self.up();
                } else if (self.action_y()..self.action_y() + CONTROL_H).contains(&y) {
                    let (cancel_x, primary_x, cancel_w, primary_w) = self.actions();
                    if (cancel_x..cancel_x + cancel_w).contains(&x) {
                        self.exit = true;
                    } else if (primary_x..primary_x + primary_w).contains(&x) && self.can_submit() {
                        self.submit();
                    }
                } else if (INSET..self.width as i32 - INSET).contains(&x)
                    && (LIST_TOP + HEADER_H..self.list_bottom()).contains(&y)
                {
                    let row = ((y - LIST_TOP - HEADER_H) / ROW_HEIGHT) as usize;
                    let index = self.offset + row;
                    if row < self.visible_rows() && index < self.entries.len() {
                        self.selected = index;
                        if self.last_click.is_some_and(|(last, at)| {
                            last == index && at.elapsed() < Duration::from_millis(450)
                        }) {
                            self.last_click = None;
                            self.choose(index);
                        } else {
                            self.last_click = Some((index, Instant::now()));
                            if self.save && !self.entries[index].is_dir {
                                self.name.clone_from(&self.entries[index].name);
                            }
                        }
                    }
                }
            } else {
                continue;
            }
            if !self.exit
                && let Err(err) = self.draw(qh)
            {
                eprintln!("picker redraw failed: {err:?}");
                self.exit = true;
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
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if let Some(installer) = self.font_installer.as_mut() {
            match event.keysym {
                Keysym::Escape => self.exit = true,
                Keysym::Tab | Keysym::ISO_Left_Tab => installer.toggle_focus(),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.exit = installer.activate(true)
                }
                _ => return,
            }
            if !self.exit
                && let Err(error) = self.draw(qh)
            {
                eprintln!("font installer redraw failed: {error:#}");
                self.exit = true;
            }
            return;
        }
        if self.confirm.is_some() {
            if let Some(actions) = self
                .confirm
                .as_ref()
                .and_then(|(mode, _)| mode.permission_actions())
            {
                match event.keysym {
                    Keysym::Tab | Keysym::Right => {
                        if self.network_keyboard_focus {
                            self.network_focus = (self.network_focus + 1) % actions.len();
                        }
                        self.network_keyboard_focus = true;
                    }
                    Keysym::ISO_Left_Tab | Keysym::Left => {
                        self.network_focus =
                            (self.network_focus + actions.len() - 1) % actions.len();
                        self.network_keyboard_focus = true;
                    }
                    Keysym::Return | Keysym::KP_Enter | Keysym::space
                        if self.network_keyboard_focus =>
                    {
                        self.network_result = actions[self.network_focus];
                        self.exit = true;
                    }
                    Keysym::Escape => self.exit = true,
                    _ => return,
                }
                let _ = self.draw(qh);
                return;
            }
            match event.keysym {
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.confirm_allowed = true;
                    self.exit = true;
                }
                Keysym::Escape => self.exit = true,
                _ => return,
            }
            if let Err(err) = self.draw(qh) {
                eprintln!("picker redraw failed: {err:?}");
            }
            return;
        }
        if self.save {
            match event.keysym {
                Keysym::Escape => self.exit = true,
                Keysym::Down => self.move_selection(1),
                Keysym::Up => self.move_selection(-1),
                Keysym::Return | Keysym::KP_Enter => self.submit(),
                Keysym::Left => self.up(),
                Keysym::Right => {
                    if self
                        .entries
                        .get(self.selected)
                        .is_some_and(|entry| entry.is_dir)
                    {
                        self.choose(self.selected);
                    }
                }
                Keysym::BackSpace => {
                    self.name.pop();
                }
                _ => {
                    if let Some(text) = event.utf8 {
                        for character in text.chars() {
                            if !character.is_control() && character != '/' {
                                self.name.push(character);
                            }
                        }
                    }
                }
            }
        } else {
            match event.keysym {
                Keysym::Escape => self.exit = true,
                Keysym::Down => self.move_selection(1),
                Keysym::Up => self.move_selection(-1),
                Keysym::Return | Keysym::KP_Enter => self.submit(),
                Keysym::Right => {
                    if self
                        .entries
                        .get(self.selected)
                        .is_some_and(|entry| entry.is_dir)
                    {
                        self.choose(self.selected);
                    }
                }
                Keysym::BackSpace | Keysym::Left => self.up(),
                _ => return,
            }
        }
        if !self.exit
            && let Err(err) = self.draw(qh)
        {
            eprintln!("picker redraw failed: {err:?}");
            self.exit = true;
        }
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
        _: Modifiers,
        _: u32,
    ) {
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

delegate_compositor!(App);
delegate_output!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
