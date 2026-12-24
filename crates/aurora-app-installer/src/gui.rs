//! Shared native window for the application installer.
mod view;

use super::{
    appimage::install,
    backend::{Control, ICON_SIZE, Launch, Package, Progress, Stage},
    strings,
};
use anyhow::Result;
use aurora_apps::{PackageInstaller, Risk};
use aurora_common::{i18n, settings::Settings, theme::Theme};
use aurora_text::{
    RasterSurface, TextColor, TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE,
};
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppKeysym, AppPointerKind, AuroraApp, KeyInput, PointerInput,
        run_app,
    },
    scene::{CursorHint, HitInfo, PresentBackend, SceneNode, canvas_node},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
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

mod blocked;
enum Event {
    Blocked(Option<Package>, Vec<aurora_apps::compatibility::Issue>),
    Checked(std::result::Result<(Package, bool, Option<image::RgbaImage>), String>),
    Progress(Progress),
    Finished(Result<(Option<Launch>, Option<image::RgbaImage>)>),
}
struct App {
    issues: Vec<aurora_apps::compatibility::Issue>,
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
    scroll_steps: aurora_ui::app::ScrollSteps,
    permission_offset: usize,
    replace: bool,
    preview: bool,
    preview_reference: Option<aurora_apps::FlatpakRef>,
    hover: Option<usize>,
    focus: Option<usize>,
    dirty: bool,
    exit: bool,
    layout_dumped: bool,
}

pub fn run(path: PathBuf, format: PackageInstaller) -> Result<()> {
    let settings = Settings::load();
    i18n::set_language(settings.language);
    let (tx, rx) = mpsc::channel();
    let mut app = App {
        issues: Vec::new(),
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
        scroll_steps: Default::default(),
        permission_offset: 0,
        replace: false,
        preview: false,
        preview_reference: None,
        hover: None,
        focus: None,
        dirty: true,
        exit: false,
        layout_dumped: false,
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

    let mut config = AppConfig::new(
        "org.aurora.AppInstaller",
        strings::t(strings::Key::InstallerFlatpakTitle),
        WIDTH,
        HEIGHT,
    );
    config.min_size = Some((WIDTH, HEIGHT));
    config.max_size = Some((WIDTH, HEIGHT));
    config.fixed_floating_size = true;
    config.backend = PresentBackend::Auto;
    config.tick_interval = Duration::from_millis(30);
    config.watch_settings = true;
    config.settings = Some(settings);

    run_app(config, app)?;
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
        self.issues.clear();
        self.source = None;
        self.package_icon = None;
        self.error = None;
        self.permission_offset = 0;
        self.transition(State::Checking);
        let tx = self.tx.clone();
        let path = self.path.clone();
        let format = self.format;
        std::thread::spawn(move || {
            use crate::backend::Inspection;
            let _ = tx.send(match Package::inspect(format, &path) {
                Ok(Inspection::Ready(package, replace)) => {
                    let icon = package.preview_icon();
                    Event::Checked(Ok((package, replace, icon)))
                }
                Ok(Inspection::Blocked(package, issues)) => Event::Blocked(package, issues),
                Err(e) => Event::Checked(Err(format!("{e:#}"))),
            });
        });
    }
    fn poll(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Blocked(source, issues) => {
                    self.source = source;
                    self.issues = issues;
                    self.transition(State::Confirm);
                    self.focus = Some(0);
                    println!(
                        "app-installer state=blocked reasons={} install=false",
                        self.issues.len()
                    );
                }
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
        (index == 0 || self.issues.is_empty())
            && index >= self.first_action()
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
    fn draw(&mut self, feedback: &mut aurora_ui::Feedback) -> SceneNode {
        if !self.issues.is_empty() {
            return self.draw_blocked();
        }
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
        feedback.sample(self.theme.reduce_motion);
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
                let amount = feedback.hover_amount(button.into(), self.hover == Some(index));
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
        feedback.paint(&mut canvas, &self.theme, controls);
        self.dirty = false;
        canvas_node(1, WIDTH, HEIGHT, &canvas, Vec::new())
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

impl AuroraApp for App {
    fn build(&mut self, ctx: &mut AppContext<'_>) -> SceneNode {
        self.draw(ctx.feedback_mut())
    }

    fn after_present(&mut self, _ctx: &mut AppContext<'_>) {
        if !self.layout_dumped {
            self.layout_dumped = true;
            println!(
                "app-installer layout content=560x406 inset=24 file=24,130,512,84 actions=272,350,264,32"
            );
        }
    }

    fn on_tick(&mut self, ctx: &mut AppContext<'_>) {
        self.poll();
        if self.dirty {
            self.dirty = false;
            ctx.request_redraw();
        }
        if self.exit {
            ctx.request_exit();
        }
    }

    fn on_settings_changed(&mut self, ctx: &mut AppContext<'_>, settings: &Settings) {
        self.theme = Theme::from(settings);
        ctx.set_title(strings::t(strings::Key::InstallerFlatpakTitle));
        ctx.request_redraw();
    }

    fn on_close_requested(&mut self, ctx: &mut AppContext<'_>) -> bool {
        self.close();
        if self.dirty {
            self.dirty = false;
            ctx.request_redraw();
        }
        self.exit
    }

    fn on_key(&mut self, ctx: &mut AppContext<'_>, event: KeyInput) {
        if !event.pressed {
            return;
        }
        match event.keysym {
            AppKeysym::Escape => self.close(),
            AppKeysym::Up => self.scroll_permissions(-1),
            AppKeysym::Down => self.scroll_permissions(1),
            AppKeysym::Page_Up => self.scroll_permissions(-(PERMISSION_ROWS as isize)),
            AppKeysym::Page_Down => self.scroll_permissions(PERMISSION_ROWS as isize),
            AppKeysym::Tab | AppKeysym::ISO_Left_Tab => {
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
            AppKeysym::Return | AppKeysym::KP_Enter | AppKeysym::space => {
                self.act(self.focus.unwrap_or_else(|| self.first_action()));
            }
            _ => {}
        }
        if self.exit {
            ctx.request_exit();
        } else if self.dirty {
            self.dirty = false;
            ctx.request_redraw();
        }
    }

    fn on_pointer(&mut self, ctx: &mut AppContext<'_>, event: PointerInput) {
        let hovered =
            button_at(event.x, event.y).filter(|&i| i >= self.first_action() && self.enabled(i));
        if hovered != self.hover {
            self.hover = hovered;
            self.dirty = true;
        }
        match event.kind {
            AppPointerKind::Press { button: 0x110, .. } => {
                if let Some(index) = hovered {
                    self.act(index);
                }
            }
            AppPointerKind::Axis { vertical, .. }
                if (f64::from(INSET)..f64::from(INSET + BODY_W)).contains(&event.x)
                    && (f64::from(PERMISSION_Y)..f64::from(PERMISSION_Y + PERMISSION_HEIGHT))
                        .contains(&event.y) =>
            {
                let rows = self.scroll_steps.rows(vertical, 1);
                self.scroll_permissions(rows as isize);
            }
            AppPointerKind::Leave { .. } => {
                self.hover = None;
                self.dirty = true;
            }
            _ => {}
        }
        if self.exit {
            ctx.request_exit();
        } else if self.dirty {
            self.dirty = false;
            ctx.request_redraw();
        }
    }

    fn cursor_hint_at(&self, _hit: Option<&HitInfo>, x: f64, y: f64) -> CursorHint {
        if button_at(x, y)
            .filter(|&i| i >= self.first_action() && self.enabled(i))
            .is_some()
        {
            CursorHint::Pointer
        } else {
            CursorHint::Default
        }
    }
}
