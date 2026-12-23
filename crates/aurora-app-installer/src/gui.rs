//! Shared native window for the application installer.
mod view;

use super::{
    appimage::install,
    backend::{Control, ICON_SIZE, Launch, Package, Progress, Stage},
    strings,
};
use anyhow::{Context, Result};
use aurora_apps::{PackageInstaller, Risk};
use aurora_common::{i18n, settings::Settings, theme::Theme};
use aurora_text::{
    RasterSurface, TextColor, TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE,
};
use aurora_ui::{
    cursor::CursorShapeClient,
    scene::{CursorHint, SceneSurface},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, QueueHandle, delegate_noop,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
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
    shm::{Shm, ShmHandler},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

// appimage-installer.html .appimage-content: 560x406; the 34 px titlebar
// and 1 px frame are compositor-owned. See docs/appimage-installer.md.
const WIDTH: i32 = 560;
const HEIGHT: i32 = 406;
const INSET: i32 = 24;
const BODY_W: i32 = 512;
const BUTTON_W: i32 = 128;
const BUTTON_Y: i32 = 350;
const BUTTON_H: i32 = 32;
// .appimage-actions, aligned to the content right inset.
fn buttons() -> [aurora_ui::PixelRect; 2] {
    aurora_ui::action_row(
        aurora_ui::PixelRect::new(INSET, BUTTON_Y, BODY_W, BUTTON_H),
        [BUTTON_W; 2],
        8,
    )
}
// appimage-installer.html .package-permissions, four 18 px rows.
const PERMISSION_Y: i32 = 258;
const PERMISSION_HEIGHT: i32 = 72;
const PERMISSION_ROWS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Checking,
    Confirm,
    Replace,
    Installing,
    Success,
    Error,
    Cancelled,
    CancelConfirm,
}

impl State {
    #[cfg(debug_assertions)]
    const ALL: [Self; 8] = [
        Self::Checking,
        Self::Confirm,
        Self::Replace,
        Self::Installing,
        Self::Success,
        Self::Error,
        Self::Cancelled,
        Self::CancelConfirm,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Confirm => "confirm",
            Self::Replace => "replace",
            Self::Installing => "installing",
            Self::Success => "success",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
            Self::CancelConfirm => "cancel-confirm",
        }
    }
}

enum Event {
    Checked(std::result::Result<(Package, bool, Option<image::RgbaImage>), String>),
    Progress(Progress),
    Finished(Result<(Option<Launch>, Option<image::RgbaImage>)>),
}
struct App {
    feedback: aurora_ui::Feedback,
    registry_state: RegistryState,
    _compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    window: Window,
    scene: SceneSurface,
    cursor_shape: CursorShapeClient,
    text: TextRenderer,
    theme: Theme,
    path: PathBuf,
    format: PackageInstaller,
    source: Option<Package>,
    package_icon: Option<image::RgbaImage>,
    installed: Option<Launch>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    control: Arc<Control>,
    worker: Option<std::thread::JoinHandle<()>>,
    state: State,
    progress: f32,
    stage: Stage,
    progress_target: Option<String>,
    error: Option<String>,
    permission_offset: usize,
    replace: bool,
    preview: bool,
    preview_reference: Option<aurora_apps::FlatpakRef>,
    hover: Option<usize>,
    focus: Option<usize>,
    configured: bool,
    dirty: bool,
    exit: bool,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
}

pub fn run(path: PathBuf, format: PackageInstaller) -> Result<()> {
    let conn = Connection::connect_to_env().context("connecting installer to Wayland")?;
    let (globals, queue) = registry_queue_init(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let compositor_state = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let window = shell.create_window(
        compositor_state.create_surface(&qh),
        WindowDecorations::RequestServer,
        &qh,
    );
    window.set_title(strings::t(strings::Key::InstallerFlatpakTitle));
    window.set_app_id("org.aurora.AppInstaller");
    window.set_min_size(Some((WIDTH as u32, HEIGHT as u32)));
    window.set_max_size(Some((WIDTH as u32, HEIGHT as u32)));
    window.commit();
    let scene = SceneSurface::new(
        &globals,
        &qh,
        &shm,
        window.wl_surface(),
        (WIDTH * HEIGHT * 4) as usize,
    )?;
    let cursor_shape = CursorShapeClient::bind(&globals, &qh);
    let (tx, rx) = mpsc::channel();
    let mut app = App {
        feedback: aurora_ui::Feedback::default(),
        registry_state: RegistryState::new(&globals),
        _compositor_state: compositor_state,
        output_state: OutputState::new(&globals, &qh),
        seat_state: SeatState::new(&globals, &qh),
        shm,
        window,
        scene,
        cursor_shape,
        text: TextRenderer::new(),
        theme: Theme::from(&settings),
        path,
        format,
        source: None,
        package_icon: None,
        installed: None,
        tx,
        rx,
        control: Arc::new(Control::default()),
        worker: None,
        state: State::Checking,
        progress: 0.0,
        stage: Stage::AppImage(install::Phase::Copy),
        progress_target: None,
        error: None,
        permission_offset: 0,
        replace: false,
        preview: false,
        preview_reference: None,
        hover: None,
        focus: None,
        configured: false,
        dirty: true,
        exit: false,
        keyboard: None,
        pointer: None,
    };
    // Screenshot previews are compiled out of release builds and never write
    // files. Interactive tests use actual clicks and the real worker instead.
    #[cfg(debug_assertions)]
    if let Ok(state) = std::env::var("AURORA_APP_INSTALLER_PREVIEW")
        .or_else(|_| std::env::var("AURORA_APPIMAGE_PREVIEW"))
        && let Some(state) = State::ALL
            .into_iter()
            .find(|candidate| candidate.name() == state)
    {
        app.preview = true;
        app.state = state;
        app.progress = 0.46;
        match std::env::var("AURORA_APPIMAGE_PHASE").as_deref() {
            Ok("metadata") => app.stage = Stage::AppImage(install::Phase::Metadata),
            Ok("register") => app.stage = Stage::AppImage(install::Phase::Register),
            _ => {}
        }
        if std::env::var_os("AURORA_APPIMAGE_FOCUS").is_some() {
            app.focus = Some(1);
        }
        if std::env::var_os("AURORA_APPIMAGE_HOVER").is_some() {
            app.hover = Some(1);
        }
        if matches!(format, PackageInstaller::Flatpak) {
            app.setup_flatpak_preview();
        }
    }
    if !app.preview {
        app.check();
    }
    WaylandSource::new(conn, queue).insert(event_loop.handle())?;
    let mut mtime = Settings::mtime();
    while !app.exit {
        event_loop.dispatch(app.feedback.timeout(Duration::from_millis(30)), &mut app)?;
        app.dirty |= app.feedback.animating();
        app.poll();
        if Settings::mtime() != mtime {
            mtime = Settings::mtime();
            let settings = Settings::load();
            app.theme = Theme::from(&settings);
            i18n::set_language(settings.language);
            app.window
                .set_title(strings::t(strings::Key::InstallerFlatpakTitle));
            app.dirty = true;
        }
        if app.configured && app.dirty {
            app.draw()?;
        }
    }
    Ok(())
}

fn color(value: [u8; 4]) -> TextColor {
    TextColor::rgba(value[0], value[1], value[2], value[3])
}
fn button_at(x: f64, y: f64) -> Option<usize> {
    buttons().iter().position(|r| r.contains(x, y))
}

impl App {
    #[cfg(debug_assertions)]
    fn setup_flatpak_preview(&mut self) {
        use aurora_apps::flatpak::parse_ref;

        let name = self.path.file_stem().unwrap_or_default();
        let runtime = name == "Aurora Platform";
        let reference = self
            .path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("flatpakref"));
        let data = if reference {
            "[Flatpak Ref]\nName=org.aurora.Notes\nBranch=stable\n"
        } else if runtime {
            "[Runtime]\nname=org.aurora.Platform\n"
        } else if self.state == State::Confirm
            && std::env::var_os("AURORA_APP_INSTALLER_LONG").is_some()
        {
            "[Application]\nname=org.aurora.Notes\nruntime=org.freedesktop.Platform/x86_64/25.08\n[Context]\nshared=network;ipc;\nsockets=wayland;x11;pulseaudio;\nfilesystems=home;host:ro;\n"
        } else {
            "[Application]\nname=org.aurora.Notes\nruntime=org.freedesktop.Platform/x86_64/25.08\n[Context]\nshared=network;\nsockets=wayland;\nfilesystems=home;\n"
        };
        if !matches!(self.state, State::Checking | State::Error) {
            self.preview_reference = parse_ref(data).map(|mut value| {
                value.branch = if runtime { "1" } else { "stable" }.into();
                value
            });
        }
        self.stage = match std::env::var("AURORA_APP_INSTALLER_PHASE").as_deref() {
            Ok("resolve") => {
                self.progress = 0.0;
                Stage::Resolve
            }
            Ok("deploy") => {
                self.progress = 0.95;
                Stage::Deploy
            }
            _ => Stage::Download,
        };
        self.progress_target = Some("org.aurora.Notes".into());
    }

    fn transition(&mut self, state: State) {
        self.state = state;
        self.focus = None;
        self.hover = None;
        self.dirty = true;
        println!("app-installer state={}", state.name());
    }
    fn check(&mut self) {
        self.source = None;
        self.package_icon = None;
        self.error = None;
        self.permission_offset = 0;
        self.transition(State::Checking);
        let tx = self.tx.clone();
        let path = self.path.clone();
        let format = self.format;
        std::thread::spawn(move || {
            let _ = tx.send(Event::Checked(
                Package::inspect(format, &path)
                    .map(|(package, replace)| {
                        let icon = package.preview_icon();
                        (package, replace, icon)
                    })
                    .map_err(|e| format!("{e:#}")),
            ));
        });
    }
    fn poll(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Checked(Ok((source, replace, icon))) => {
                    self.replace = replace;
                    self.source = Some(source);
                    self.package_icon = icon;
                    self.transition(if self.replace {
                        State::Replace
                    } else {
                        State::Confirm
                    });
                }
                Event::Checked(Err(error)) => {
                    eprintln!("package check: {error}");
                    self.error = Some(error);
                    self.transition(State::Error);
                }
                Event::Progress(progress) => {
                    self.progress = progress.fraction;
                    self.stage = progress.stage;
                    self.progress_target = progress.target;
                    self.dirty = true;
                }
                Event::Finished(result) => {
                    if let Some(worker) = self.worker.take() {
                        let _ = worker.join();
                    }
                    match result {
                        Ok((installed, icon)) => {
                            self.installed = installed;
                            if icon.is_some() {
                                self.package_icon = icon;
                            }
                            self.transition(State::Success);
                        }
                        Err(error) if self.control.is_cancelled() => {
                            eprintln!("installation cancelled: {error:#}");
                            self.transition(State::Cancelled);
                        }
                        Err(error) => {
                            eprintln!("package install: {error:#}");
                            self.error = Some(format!("{error:#}"));
                            self.transition(State::Error);
                        }
                    }
                }
            }
        }
    }
    fn start(&mut self) {
        if self.preview {
            return;
        }
        let Some(source) = self.source.clone() else {
            self.check();
            return;
        };
        self.control = Arc::new(Control::default());
        self.progress = 0.0;
        self.stage = match self.format {
            PackageInstaller::AppImage => Stage::AppImage(install::Phase::Copy),
            PackageInstaller::Flatpak => Stage::Resolve,
        };
        self.progress_target = None;
        let control = self.control.clone();
        let tx = self.tx.clone();
        let replace = self.replace;
        let refresh_icon = self.package_icon.is_none() && matches!(source, Package::Flatpak(_));
        self.transition(State::Installing);
        self.worker = Some(std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let result = source.install(replace, &control, move |progress| {
                let _ = progress_tx.send(Event::Progress(progress));
            });
            let result = result.map(|launch| {
                let icon = refresh_icon.then(|| source.preview_icon()).flatten();
                (launch, icon)
            });
            let _ = tx.send(Event::Finished(result));
        }));
    }

    fn flatpak(&self) -> Option<&aurora_apps::FlatpakRef> {
        match self.source.as_ref() {
            Some(Package::Flatpak(source)) => Some(&source.reference),
            _ => self.preview_reference.as_ref(),
        }
    }

    fn scroll_permissions(&mut self, delta: isize) {
        if matches!(self.state, State::Confirm | State::Replace)
            && let Some(reference) = self.flatpak()
        {
            let maximum = reference
                .permissions()
                .len()
                .saturating_sub(PERMISSION_ROWS);
            self.permission_offset = self
                .permission_offset
                .saturating_add_signed(delta)
                .min(maximum);
            self.dirty = true;
        }
    }

    fn first_action(&self) -> usize {
        usize::from(
            self.state == State::Success
                && self.flatpak().is_some_and(|reference| reference.is_runtime),
        )
    }

    fn enabled(&self, index: usize) -> bool {
        if self.state == State::CancelConfirm && self.control.is_cancelled() {
            return false;
        }
        index >= self.first_action()
            && !(index == 1 && matches!(self.state, State::Checking | State::Installing))
    }
    fn close(&mut self) {
        match self.state {
            State::Installing => {
                self.control.set_paused(true);
                self.transition(State::CancelConfirm);
            }
            State::CancelConfirm => {
                if self.control.is_cancelled() {
                    return;
                }
                self.control.set_paused(false);
                self.transition(State::Installing);
            }
            _ => self.exit = true,
        }
    }
    fn act(&mut self, index: usize) {
        if !self.enabled(index) {
            return;
        }
        match (self.state, index) {
            (State::Installing, 0) => self.close(),
            (State::CancelConfirm, 0) => self.close(),
            (State::CancelConfirm, 1) => {
                self.control.cancel();
                self.dirty = true;
                if self.preview {
                    self.transition(State::Cancelled);
                }
            }
            (State::Confirm | State::Replace | State::Cancelled, 1) => self.start(),
            (State::Error, 1) => self.check(),
            (State::Success, 1) => {
                if let Some(installed) = &self.installed {
                    match installed.open() {
                        Ok(_) => self.exit = true,
                        Err(error) => eprintln!("could not open installed app: {error}"),
                    }
                } else {
                    self.exit = true;
                }
            }
            _ => self.exit = true,
        }
    }
    fn draw(&mut self) -> Result<()> {
        let mut canvas = RasterSurface::new_transparent(WIDTH, HEIGHT);
        canvas.fill_rect(0, 0, WIDTH, HEIGHT, color(self.theme.surface));
        let view = view::Presentation::for_app(self);
        let rows = view.rows;
        let mut paragraph =
            |value: &str, x: i32, y: i32, width: f32, size: f32, line: f32, weight, ink| {
                self.text.draw_styled(
                    &mut canvas,
                    value,
                    x,
                    y,
                    width,
                    TextStyle::new(size, line, "Inter").weight(weight),
                    color(ink),
                );
            };
        paragraph(
            &view.eyebrow,
            INSET,
            20,
            BODY_W as f32,
            9.5,
            14.0,
            WEIGHT_BODY,
            self.theme.text_2,
        );
        paragraph(
            &rows[0],
            INSET,
            42,
            BODY_W as f32,
            18.0,
            26.0,
            WEIGHT_TITLE,
            self.theme.text,
        );
        paragraph(
            &rows[1],
            INSET,
            78,
            BODY_W as f32,
            12.0,
            18.0,
            WEIGHT_BODY,
            self.theme.text_2,
        );
        canvas.fill_rounded_rect(24.0, 130.0, 512.0, 84.0, 10.0, color(self.theme.sidebar));
        canvas.stroke_rounded_rect(24.0, 130.0, 512.0, 84.0, 10.0, color(self.theme.hairline));
        // appimage-installer.html .appimage-icon sits 14 px from the card's
        // left edge and 21 px below its 1 px border.
        const ICON_X: i32 = INSET + 14;
        const ICON_Y: i32 = 130 + 1 + 21;
        if let Some(icon) = &self.package_icon {
            canvas.blend_rgba(
                icon.as_raw(),
                icon.width(),
                icon.height(),
                ICON_X + ((ICON_SIZE - icon.width()) / 2) as i32,
                ICON_Y + ((ICON_SIZE - icon.height()) / 2) as i32,
            );
        } else {
            let size = ICON_SIZE as f32;
            canvas.fill_rounded_rect(
                ICON_X as f32,
                ICON_Y as f32,
                size,
                size,
                11.0,
                color(self.theme.accent_soft),
            );
            let icon_style = TextStyle::new(20.0, 28.0, "Inter").weight(WEIGHT_TITLE);
            let aw = self.text.measure_styled(view.glyph, icon_style);
            self.text.draw_styled(
                &mut canvas,
                view.glyph,
                ICON_X + (size - aw).round() as i32 / 2,
                ICON_Y + 6,
                size,
                icon_style,
                color(self.theme.accent),
            );
        }
        let filename = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let file_style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        let filename = ellipsize(&mut self.text, &filename, file_style, 430.0);
        self.text.draw_styled(
            &mut canvas,
            &filename,
            90,
            149,
            430.0,
            file_style,
            color(self.theme.text),
        );
        let meta_style = TextStyle::new(11.0, 16.0, "Inter");
        let metadata = ellipsize(&mut self.text, &view.metadata, meta_style, 430.0);
        self.text.draw_styled(
            &mut canvas,
            &metadata,
            90,
            173,
            430.0,
            meta_style,
            color(self.theme.text_2),
        );
        // appimage-installer.html .package-runtime, the third row in the card.
        if let Some(label) = view.extra_metadata {
            let label = ellipsize(&mut self.text, &label, meta_style, 430.0);
            self.text.draw_styled(
                &mut canvas,
                &label,
                90,
                189,
                430.0,
                meta_style,
                color(self.theme.text_2),
            );
        }
        self.text.draw_styled(
            &mut canvas,
            if self.state == State::Installing {
                &view.progress.0
            } else {
                &rows[2]
            },
            24,
            234,
            512.0,
            TextStyle::new(11.5, 16.0, "Inter").weight(WEIGHT_LABEL),
            color(if self.state == State::Error {
                self.theme.danger
            } else {
                self.theme.text
            }),
        );
        let mut detail = if self.state == State::Installing {
            view.progress.1
        } else {
            rows[3].clone()
        };
        let detail_style = TextStyle::new(11.0, 18.0, "Inter");
        if view.show_error
            && self.state == State::Error
            && let Some(error) = &self.error
        {
            detail = ellipsize(&mut self.text, error, detail_style, BODY_W as f32);
        }
        self.text.draw_styled(
            &mut canvas,
            &detail,
            24,
            258,
            512.0,
            detail_style,
            color(self.theme.text_2),
        );
        let permissions = view.permissions;
        let scrollable = permissions.len() > PERMISSION_ROWS;
        for (index, permission) in permissions
            .iter()
            .skip(self.permission_offset)
            .take(PERMISSION_ROWS)
            .enumerate()
        {
            let label = &permission.label;
            let label = ellipsize(&mut self.text, &format!("• {label}"), detail_style, 502.0);
            let ink = if permission.risk == Risk::High {
                self.theme.danger
            } else {
                self.theme.text_2
            };
            self.text.draw_styled(
                &mut canvas,
                &label,
                INSET,
                PERMISSION_Y + index as i32 * 18,
                502.0,
                detail_style,
                color(ink),
            );
        }
        if scrollable {
            let thumb = 72.0 * PERMISSION_ROWS as f32 / permissions.len() as f32;
            let offset = 72.0 * self.permission_offset as f32 / permissions.len() as f32;
            canvas.fill_rounded_rect(
                532.0,
                PERMISSION_Y as f32 + offset,
                4.0,
                thumb,
                2.0,
                color(self.theme.hairline),
            );
        }
        if matches!(self.state, State::Installing | State::CancelConfirm) {
            canvas.fill_rounded_rect(24.0, 306.0, 512.0, 6.0, 3.0, color(self.theme.sidebar));
            canvas.fill_rounded_rect(
                24.0,
                306.0,
                512.0 * self.progress.clamp(0.0, 1.0),
                6.0,
                3.0,
                color(self.theme.accent),
            );
        }
        self.feedback.sample(self.theme.reduce_motion);
        let mut controls = Vec::with_capacity(2);
        for (index, button) in buttons().into_iter().enumerate() {
            if index < self.first_action() {
                continue;
            }
            let enabled = self.enabled(index);
            if enabled {
                controls.push(aurora_ui::Region::from(button).background());
            }
            let danger = index == 1 && self.state == State::CancelConfirm;
            let mut fill = if danger {
                self.theme.danger
            } else if index == 1 {
                self.theme.accent
            } else {
                self.theme.sidebar
            };
            let mut ink = if danger {
                self.theme.surface
            } else if index == 1 {
                self.theme.on_accent
            } else {
                self.theme.text
            };
            if !enabled {
                fill = blend(fill, self.theme.surface, 0.5);
                ink = blend(ink, self.theme.surface, 0.5);
            } else {
                let amount = self
                    .feedback
                    .hover_amount(button.into(), self.hover == Some(index));
                for channel in &mut fill[..3] {
                    *channel = (*channel as f32 * (1.0 + 0.12 * amount)).min(255.0) as u8;
                }
            }
            canvas.fill_rounded_rect(
                button.x as f32,
                button.y as f32,
                button.width as f32,
                button.height as f32,
                8.0,
                color(fill),
            );
            if enabled && self.focus == Some(index) {
                for expand in [3.0, 4.0] {
                    canvas.stroke_rounded_rect(
                        button.x as f32 - expand,
                        button.y as f32 - expand,
                        button.width as f32 + expand * 2.0,
                        button.height as f32 + expand * 2.0,
                        8.0 + expand,
                        color(self.theme.accent),
                    );
                }
            }
            let style = TextStyle::new(11.0, 16.0, "Inter").weight(WEIGHT_LABEL);
            let label = &rows[index + 4];
            let width = self.text.measure_styled(label, style);
            self.text.draw_styled(
                &mut canvas,
                label,
                button.x + ((button.width as f32 - width) / 2.0).round() as i32,
                button.y + 8,
                button.width as f32,
                style,
                color(ink),
            );
        }
        self.feedback.paint(&mut canvas, &self.theme, controls);
        self.scene.present_canvas_with_overlay(
            self.window.wl_surface(),
            &canvas,
            &self.theme,
            Some(&self.text),
            WIDTH,
            HEIGHT,
            Vec::new(),
        )?;
        self.dirty = false;
        Ok(())
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // This also runs on Wayland disconnect and drawing errors, not just
        // the Close button. A detached worker must not finish an unseen job.
        self.control.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn blend(foreground: [u8; 4], background: [u8; 4], alpha: f32) -> [u8; 4] {
    std::array::from_fn(|i| {
        if i == 3 {
            255
        } else {
            (f32::from(foreground[i]) * alpha + f32::from(background[i]) * (1.0 - alpha)).round()
                as u8
        }
    })
}
fn ellipsize(text: &mut TextRenderer, value: &str, style: TextStyle, width: f32) -> String {
    if text.measure_styled(value, style) <= width {
        return value.to_string();
    }
    let mut result = value.to_string();
    while !result.is_empty() {
        result.pop();
        if text.measure_styled(&format!("{result}…"), style) <= width {
            break;
        }
    }
    format!("{result}…")
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.close();
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        _: WindowConfigure,
        _: u32,
    ) {
        self.configured = true;
        self.dirty = true;
        println!(
            "app-installer layout content=560x406 inset=24 file=24,130,512,84 actions=272,350,264,32"
        );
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
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        match event.keysym {
            Keysym::Escape => self.close(),
            Keysym::Up => self.scroll_permissions(-1),
            Keysym::Down => self.scroll_permissions(1),
            Keysym::Page_Up => self.scroll_permissions(-(PERMISSION_ROWS as isize)),
            Keysym::Page_Down => self.scroll_permissions(PERMISSION_ROWS as isize),
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let next = match self.focus {
                    None => self.first_action(),
                    Some(index) => 1 - index,
                };
                self.focus = Some(if self.enabled(next) {
                    next
                } else {
                    self.first_action()
                });
                self.dirty = true;
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                self.act(self.focus.unwrap_or_else(|| self.first_action()));
            }
            _ => {}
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
impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            self.feedback.pointer(&event.kind, event.position);
            let hovered = button_at(event.position.0, event.position.1)
                .filter(|&i| i >= self.first_action() && self.enabled(i));
            if hovered != self.hover {
                self.hover = hovered;
                self.dirty = true;
            }
            self.cursor_shape.sync_pointer(
                &event.kind,
                if hovered.is_some() {
                    CursorHint::Pointer
                } else {
                    CursorHint::Default
                },
            );
            match event.kind {
                PointerEventKind::Press { button: 0x110, .. } => {
                    if let Some(index) = hovered {
                        self.act(index);
                    }
                }
                PointerEventKind::Axis { vertical, .. }
                    if (f64::from(INSET)..f64::from(INSET + BODY_W))
                        .contains(&event.position.0)
                        && (f64::from(PERMISSION_Y)
                            ..f64::from(PERMISSION_Y + PERMISSION_HEIGHT))
                            .contains(&event.position.1)
                        && vertical.absolute != 0.0 =>
                {
                    self.scroll_permissions(if vertical.absolute < 0.0 { -1 } else { 1 });
                }
                PointerEventKind::Leave { .. } => {
                    self.hover = None;
                    self.dirty = true;
                }
                _ => {}
            }
        }
    }
}
impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if self.scene.set_integer_scale(new_factor) {
            self.dirty = true;
        }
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
        cap: Capability,
    ) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let Some(pointer) = self.pointer.as_ref() {
                self.cursor_shape.attach_pointer(pointer, qh);
            }
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
        }
        if cap == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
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
impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && state.scene.set_preferred_scale(scale)
        {
            state.dirty = true;
        }
    }
}

delegate_noop!(App: ignore WpFractionalScaleManagerV1);
delegate_noop!(App: ignore WpViewporter);
delegate_noop!(App: ignore WpViewport);
delegate_noop!(App: ignore WpCursorShapeManagerV1);
delegate_noop!(App: ignore WpCursorShapeDeviceV1);

delegate_compositor!(App);
delegate_output!(App);
delegate_registry!(App);
delegate_seat!(App);
delegate_shm!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
