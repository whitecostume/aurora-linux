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
use aurora_text::{TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE};
use aurora_ui::{
    app::{
        AppConfig, AppContext, AppKeysym, AppPointerKind, AuroraApp, KeyInput, PointerInput,
        run_app,
    },
    flex::{Element, LayoutAlignItems, LayoutJustify, layout_at_scale},
    scene::{
        CursorHint, HitInfo, IdGen, PresentBackend, SceneImage, SceneLabel, SceneNode, TextAlign,
    },
    widgets::progress_bar,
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
    stage_transition: aurora_ui::widgets::motion::ViewTransition<&'static str>,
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
        stage_transition: aurora_ui::widgets::motion::ViewTransition::default(),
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
    fn draw(&mut self, output_scale: f32) -> SceneNode {
        if !self.issues.is_empty() {
            return self.draw_blocked();
        }
        let t = self.theme;
        let view = view::Presentation::for_app(self);
        let rows = view.rows;
        let label = |s: String, size, line, weight, ink| {
            Element::text(s, TextStyle::new(size, line, "Inter").weight(weight))
                .h(line)
                .single_line()
                .text_color(ink)
        };
        let center = || {
            Element::row()
                .align_items(LayoutAlignItems::CENTER)
                .justify_content(LayoutJustify::CENTER)
        };

        let icon_el = if let Some(icon) = &self.package_icon {
            let img = SceneImage::Rgba {
                width: icon.width(),
                height: icon.height(),
                pixels: icon.as_raw().clone().into(),
            };
            center()
                .size(ICON_SIZE as f32, ICON_SIZE as f32)
                .child(Element::image(img).size(icon.width() as f32, icon.height() as f32))
        } else {
            center()
                .size(ICON_SIZE as f32, ICON_SIZE as f32)
                .bg(t.accent_soft)
                .radius(11.0)
                .child(label(view.glyph.into(), 20.0, 28.0, WEIGHT_TITLE, t.accent))
        };

        let filename = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let file_style = TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_LABEL);
        let filename = ellipsize(&mut self.text, &filename, file_style, 430.0);
        let meta_style = TextStyle::new(11.0, 16.0, "Inter");
        let metadata = ellipsize(&mut self.text, &view.metadata, meta_style, 430.0);
        let extra = view
            .extra_metadata
            .as_deref()
            .map(|s| ellipsize(&mut self.text, s, meta_style, 430.0));

        // appimage-installer.html .appimage-file: 512x84 at y=130.
        let file_card = Element::row()
            .name("file")
            .w_full()
            .h(84.0)
            .bg(t.sidebar)
            .border(t.hairline, 1.0)
            .radius(10.0)
            .padding(18.0, 15.0, 0.0, 14.0)
            .gap(12.0)
            .child(icon_el.margin(3.0, 0.0, 0.0, 0.0))
            .child(
                Element::column()
                    .w(430.0)
                    .gap(if extra.is_some() { 2.0 } else { 6.0 })
                    .child(label(filename, 12.0, 18.0, WEIGHT_LABEL, t.text))
                    .child(label(metadata, 11.0, 16.0, WEIGHT_BODY, t.text_2))
                    .maybe_child(extra.map(|s| label(s, 11.0, 16.0, WEIGHT_BODY, t.text_2))),
            );

        let status_heading = if self.state == State::Installing {
            view.progress.0.clone()
        } else {
            rows[2].clone()
        };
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

        let permissions = view.permissions;
        let scrollable = permissions.len() > PERMISSION_ROWS;
        let mut perm_col = Element::column().flex_1().min_w(0.0);
        for permission in permissions
            .iter()
            .skip(self.permission_offset)
            .take(PERMISSION_ROWS)
        {
            let text = ellipsize(
                &mut self.text,
                &format!("• {}", permission.label),
                detail_style,
                502.0,
            );
            let ink = if permission.risk == Risk::High {
                t.danger
            } else {
                t.text_2
            };
            perm_col = perm_col.child(label(text, 11.0, 18.0, WEIGHT_BODY, ink));
        }

        let detail_area = if !permissions.is_empty() {
            let mut row = Element::row()
                .w_full()
                .h(PERMISSION_HEIGHT as f32)
                .child(perm_col);
            if scrollable {
                let thumb = 72.0 * PERMISSION_ROWS as f32 / permissions.len() as f32;
                let offset = 72.0 * self.permission_offset as f32 / permissions.len() as f32;
                row = row.child(
                    Element::column()
                        .w(4.0)
                        .h(72.0)
                        .padding(offset, 0.0, 0.0, 0.0)
                        .child(Element::box_().w(4.0).h(thumb).radius(2.0).bg(t.hairline)),
                );
            }
            row
        } else {
            let mut col = Element::column()
                .w_full()
                .h(PERMISSION_HEIGHT as f32)
                .child(
                    Element::text(detail, detail_style)
                        .text_color(t.text_2)
                        .max_lines(2),
                );
            if matches!(self.state, State::Installing | State::CancelConfirm) {
                col = col.child(
                    progress_bar(&t, self.progress, 6.0, Some("installer.progress".into()))
                        .margin(30.0, 0.0, 0.0, 0.0),
                );
            }
            col
        };

        let mut action_row = Element::row()
            .w_full()
            .justify_content(LayoutJustify::END)
            .align_items(LayoutAlignItems::CENTER)
            .gap(4.0);
        for index in 0..2 {
            if index < self.first_action() {
                continue;
            }
            let enabled = self.enabled(index);
            let danger = index == 1 && self.state == State::CancelConfirm;
            let mut fill = if danger {
                t.danger
            } else if index == 1 {
                t.accent
            } else {
                t.sidebar
            };
            let mut ink = if danger {
                t.surface
            } else if index == 1 {
                t.on_accent
            } else {
                t.text
            };
            if !enabled {
                fill = blend(fill, t.surface, 0.5);
                ink = blend(ink, t.surface, 0.5);
            } else if self.hover == Some(index) {
                for channel in &mut fill[..3] {
                    *channel = (*channel as f32 * 1.12).min(255.0) as u8;
                }
            }
            let mut btn = center()
                .name(if index == 0 { "cancel" } else { "install" })
                .size(BUTTON_W as f32, BUTTON_H as f32)
                .radius(8.0)
                .bg(fill)
                .cursor(if enabled {
                    CursorHint::Pointer
                } else {
                    CursorHint::Default
                })
                .child(
                    Element::label(
                        SceneLabel::new(
                            rows[index + 4].clone(),
                            TextStyle::new(11.0, 16.0, "Inter").weight(WEIGHT_LABEL),
                        )
                        .color(ink)
                        .align(TextAlign::Center)
                        .single_line()
                        .vertical_center(),
                    )
                    .h_full(),
                );
            if enabled {
                btn = btn.interactive();
            }
            let mut wrap = center().size(136.0, 40.0).radius(12.0);
            if enabled && self.focus == Some(index) {
                wrap = wrap.border(t.accent, 2.0);
            }
            action_row = action_row.child(wrap.child(btn));
        }

        let root = Element::column()
            .size(WIDTH as f32, HEIGHT as f32)
            .bg(t.surface)
            .padding(20.0, INSET as f32, 20.0, INSET as f32)
            .child(label(view.eyebrow, 9.5, 14.0, WEIGHT_BODY, t.text_2))
            .child(
                label(rows[0].clone(), 18.0, 26.0, WEIGHT_TITLE, t.text).margin(8.0, 0.0, 0.0, 0.0),
            )
            .child(
                Element::text(rows[1].clone(), TextStyle::new(12.0, 18.0, "Inter"))
                    .text_color(t.text_2)
                    .max_lines(2)
                    .h(36.0)
                    .margin(10.0, 0.0, 16.0, 0.0),
            )
            .child(file_card)
            .child(
                label(
                    status_heading,
                    11.5,
                    16.0,
                    WEIGHT_LABEL,
                    if self.state == State::Error {
                        t.danger
                    } else {
                        t.text
                    },
                )
                .margin(20.0, 0.0, 8.0, 0.0),
            )
            .child(detail_area)
            .child(action_row.margin(16.0, 0.0, 0.0, 0.0));

        let output = layout_at_scale(
            root,
            WIDTH,
            HEIGHT,
            Some(&self.text),
            &mut IdGen::new(1),
            output_scale,
        );
        self.dirty = false;
        output.root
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
        let mut root = self.draw(ctx.scale_factor());
        // UF36: in-place stage cross-fade (opaque background, zero vertical jump).
        let stage_key = self.state.name();
        let (stage_gen, _) = self.stage_transition.observe(stage_key, 0);
        aurora_ui::widgets::motion::apply_content_crossfade(
            &mut root,
            ctx.animator(),
            "appinst.stage",
            stage_gen,
            aurora_ui::scene::SceneRect::xywh(0, 0, WIDTH, HEIGHT),
            self.theme.surface,
        );
        root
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
