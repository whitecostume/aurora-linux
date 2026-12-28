//! Aurora's session lock client.
//!
//! `ext-session-lock-v1` puts the lock surface above everything the compositor
//! renders and routes all input to it, so this process is the only thing a
//! person can reach while the session is locked. The compositor additionally
//! hides every window, refuses screen capture and blocks its own shortcuts.
//!
//! Unlocking authenticates the current user through PAM (the `login` service by
//! default, overridable with `AURORA_LOCK_SERVICE`). A development build also
//! accepts `AURORA_LOCK_DEV_PASSWORD` so the integration test can unlock
//! deterministically; release builds ignore it.
//!
//! With `--boot`, the session launcher runs this before the desktop exists:
//! the machine shows the lock screen first, and only a successful unlock lets
//! the launcher start the shell and (on a fresh install) the first-run wizard.
//! The exit status is the launcher's signal: 0 means authenticated, anything
//! else means the session must not be handed to the desktop.

mod chooser;
#[cfg(debug_assertions)]
mod greeter_fixture;
mod layout;
mod login;
mod media;
mod power;
use zeroize::Zeroize;

use std::{
    env,
    process::ExitCode,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use aurora_common::i18n;

mod l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_lock.rs"));
}
use aurora_common::settings::Settings;
use aurora_common::{theme::Theme, wallpaper};
use aurora_mpris::{Control as MediaControl, MediaSnapshot, PlaybackStatus};
use aurora_text::{
    Palette, RasterSurface, TextColor, TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL,
    WEIGHT_STRONG, WEIGHT_THIN,
};
use aurora_ui::{
    cursor::CursorShapeClient,
    scene::{CursorHint, ScaleGlobals, SceneSurface},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_session_lock, delegate_shm,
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
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
        SessionLockSurfaceConfigure,
    },
    shm::{Shm, ShmHandler},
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

fn main() -> Result<ExitCode> {
    let boot = env::args().any(|argument| argument == "--boot");
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&connection)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<Lock> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(connection.clone(), event_queue).insert(loop_handle)?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    let scale_globals = ScaleGlobals::bind(&globals, &qh);
    let cursor_shape = CursorShapeClient::bind(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let session_lock_state = SessionLockState::new(&globals, &qh);
    let session_lock = session_lock_state
        .lock(&qh)
        .context("requesting ext-session-lock-v1 (is aurora-lock a trusted component?)")?;
    if boot {
        println!("boot lock requested");
    }

    let mut settings_mtime = Settings::mtime();
    let mut settings = Settings::load();
    let chooser = chooser::Chooser::new(&settings);
    if chooser.greeter || chooser.switch {
        settings.lock_wallpaper_sync = false;
        settings.lock.media = false;
        settings.lock.notifications = false;
    }
    // The lock screen paints before the session's other surfaces, so it has
    // to pick up the same saved language on its own.
    i18n::set_language(settings.language);
    let mut lock = Lock {
        chooser,
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        seat_state,
        shm,
        scale_globals,
        cursor_shape,
        session_lock_state,
        session_lock: Some(session_lock),
        surfaces: Vec::new(),
        text: TextRenderer::new(),
        settings,
        password: String::new(),
        caret_epoch: Instant::now(),
        error: String::new(),
        clock: clock_string(),
        last_clock: Instant::now(),
        key_repeat: Default::default(),
        keyboard: None,
        pointer: None,
        media: media::MediaState::default(),
        media_icons: media::MediaIcons::default(),
        power: power::Power::new(aurora_common::power::can_suspend()),
        focus: Focus::Password,
        modifiers: Modifiers::default(),
        connection,
        unlocked: false,
        exit: false,
        caps: false,
        shake_at: None,
        unlocking_at: None,
        exit_anim_ms: 0,
    };

    // MPRIS is polled on its own thread: the lock's PAM submission and its
    // 250 ms idle loop must not wait for a player that stopped answering.
    let (media_tx, media_channel) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let _media_source =
        event_loop
            .handle()
            .insert_source(media_channel, |event, _, lock: &mut Lock| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(snapshot) =
                    event
                {
                    lock.handle_media(snapshot);
                }
            });
    if !lock.chooser.greeter && !lock.chooser.switch {
        match media::spawn(media_tx) {
            Ok(handle) => lock.media.set_handle(handle),
            Err(err) => eprintln!("MPRIS poller not started: {err:#}"),
        }
    }
    if lock.chooser.greeter {
        #[cfg(debug_assertions)]
        let real_greeter = !lock.chooser.fixture;
        #[cfg(not(debug_assertions))]
        let real_greeter = true;
        if real_greeter {
            use smithay_client_toolkit::reexports::calloop::channel::{Event, channel};
            let (inventory_tx, inventory_rx) = channel();
            event_loop
                .handle()
                .insert_source(inventory_rx, |event, _, lock: &mut Lock| {
                    if let Event::Msg(update) = event {
                        lock.update_greeter(update);
                    }
                })
                .map_err(|err| err.error)
                .context("registering login account updates")?;
            login::watch_inventory(inventory_tx)?;
        }
    }
    let mut choice = wallpaper::Selection::new(&lock.settings, true);
    let mut stamp = choice.stamp();
    let mut last_probe = Instant::now();
    while !lock.exit {
        lock.poll_handoff()?;
        if lock.exit {
            break;
        }
        // A shake needs 60 Hz frames while it runs; otherwise this idles at the
        // clock's cadence. Motion Spec v2 Shake is 360 ms, so it must finish
        // before the timeout would let it settle to its last offset.
        let shaking = lock
            .shake_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(365));
        // The unlock exit animation runs at 60 Hz: it is 420 ms of a moving,
        // fading card, and a 50 ms cadence would show it as five jumps.
        let unlock_duration = layout::unlock_duration(lock.settings.reduce_motion);
        let unlocking = lock
            .unlocking_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(u64::from(unlock_duration)));
        let timeout = if lock.chooser.pending.is_some()
            || shaking
            || unlocking
            || lock
                .surfaces
                .iter()
                .any(|s| s.feedback.animating() || s.wallpaper_job.is_some())
        {
            16
        } else if lock.password.is_empty() {
            250
        } else {
            50
        };
        // Losing the connection (compositor shutdown, protocol error) is a
        // failed lock, not a crash: fall through to the failure exit status so
        // the boot-time launcher refuses to start the desktop.
        let caret_before = lock.password_caret();
        if let Err(err) = event_loop.dispatch(
            lock.key_repeat.timeout(Duration::from_millis(timeout)),
            &mut lock,
        ) {
            eprintln!("lock lost: {err}");
            lock.exit = true;
            break;
        }
        if let Some((_, event)) = lock.key_repeat.due() {
            if lock.focus == Focus::Password && !lock.power.confirming() {
                lock.handle_key(event);
            } else {
                lock.key_repeat.cancel();
            }
        }
        let mut background_changed = false;
        if !lock.chooser.greeter
            && !lock.chooser.switch
            && last_probe.elapsed() >= Duration::from_millis(250)
        {
            last_probe = Instant::now();
            let mtime = Settings::mtime();
            if mtime != settings_mtime
                && let Ok(disk) = Settings::try_load()
            {
                settings_mtime = mtime;
                // Keep authentication and lock privacy policy fixed while locked.
                lock.settings.wallpaper = disk.wallpaper;
                lock.settings.custom_wallpaper = disk.custom_wallpaper;
                lock.settings.wallpaper_fit = disk.wallpaper_fit;
                lock.settings.lock_wallpaper_sync = disk.lock_wallpaper_sync;
                lock.settings.dark = disk.dark;
            }
            let next = wallpaper::Selection::new(&lock.settings, true);
            let next_stamp = next.stamp();
            if choice != next || stamp != next_stamp {
                choice = next;
                stamp = next_stamp;
                for surface in &mut lock.surfaces {
                    surface.request_wallpaper(&lock.settings);
                }
            }
        }
        for surface in &mut lock.surfaces {
            background_changed |= surface.poll_wallpaper(&lock.settings);
        }
        if !lock.unlocked
            && (background_changed
                || caret_before != lock.password_caret()
                || lock.surfaces.iter().any(|s| s.feedback.animating()))
        {
            lock.redraw_all()?;
        }
        if lock.power.poll() {
            let _ = lock.redraw_all();
        }
        if lock.unlocked {
            // Round-trip outside dispatch so the queued unlock_and_destroy is
            // actually processed by the compositor before we exit.
            let _ = lock.connection.roundtrip();
            // The exit animation is reported so the test can prove it ran. The
            // duration is only a lower bound: the loop's deadline can push a
            // short animation's last frame later, so a lock that skipped the
            // animation entirely reports zero.
            println!("unlocked after {} ms of exit animation", lock.exit_anim_ms);
            break;
        }
        if unlocking {
            lock.redraw_all()?;
        } else if lock.unlocking_at.is_some() {
            // The animation finished: one frame at full progress (a fully
            // transparent surface), then release the lock. The compositor
            // takes over from the next frame, which is the "desktop comes back
            // underneath" half of the transition.
            lock.redraw_all()?;
            lock.exit_anim_ms = lock
                .unlocking_at
                .map(|at| at.elapsed().as_millis() as u64)
                .unwrap_or(0);
            lock.unlocking_at = None;
            lock.finish_unlock();
        } else if shaking {
            lock.redraw_all()?;
        } else if lock.shake_at.is_some() {
            // The shake just finished: one final redraw puts the card back at
            // rest, then the marker is cleared so the loop idles again.
            lock.shake_at = None;
            lock.redraw_all()?;
        }
        if lock.last_clock.elapsed() > Duration::from_secs(1) {
            lock.last_clock = Instant::now();
            let clock = clock_string();
            if clock != lock.clock {
                lock.clock = clock;
                lock.redraw_all()?;
            }
        }
    }
    // Only a PAM-authenticated unlock may release the session. A lock that
    // was destroyed from under us (compositor shutdown, protocol error) must
    // never read as success, because the boot-time launcher keys the desktop
    // start on this status.
    Ok(if lock.unlocked || lock.chooser.started {
        ExitCode::SUCCESS
    } else {
        println!("lock exited without authentication");
        ExitCode::from(2)
    })
}

fn clock_string() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

fn weekday_string(chooser: &chooser::Chooser) -> String {
    use chrono::Datelike;
    let now = chrono::Local::now();
    let weekday = now.weekday().number_from_monday() as usize - 1;
    if chooser.greeter || chooser.switch {
        return aurora_i18n::greeter_date(now.month(), now.day(), weekday, chooser.switch);
    }
    aurora_i18n::lock_date(now.year(), now.month(), now.day(), weekday)
}

fn username() -> String {
    env::var("USER")
        .or_else(|_| env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".to_string())
}

/// Authenticate the current user. `AURORA_LOCK_DEV_PASSWORD` is a test hook and
/// only honoured in development builds.
fn authenticate(password: &str) -> Result<(), String> {
    if cfg!(debug_assertions)
        && let Ok(expected) = env::var("AURORA_LOCK_DEV_PASSWORD")
        && !expected.is_empty()
    {
        return if password == expected {
            Ok(())
        } else {
            Err(l10n::t(l10n::Key::LockWrongPassword))
        };
    }

    let service = env::var("AURORA_LOCK_SERVICE").unwrap_or_else(|_| "login".to_string());
    let mut client = pam::Client::with_password(&service)
        .map_err(|err| format!("PAM ({service}) unavailable: {err}"))?;
    client
        .conversation_mut()
        .set_credentials(username(), password);
    client
        .authenticate()
        .map_err(|_| l10n::t(l10n::Key::LockWrongPassword))
}

struct LockSurfaceState {
    output: wl_output::WlOutput,
    feedback: aurora_ui::Feedback,
    surface: SessionLockSurface,
    scene: SceneSurface,
    frame: Option<RasterSurface>,
    size: (u32, u32),
    background: Option<RasterSurface>,
    wallpaper_job: Option<std::thread::JoinHandle<Option<image::RgbaImage>>>,
    wallpaper_pending: bool,
}

impl LockSurfaceState {
    // At most one decode per output. A burst of configure events coalesces
    // into the latest dimensions without delaying the first opaque frame.
    fn request_wallpaper(&mut self, settings: &Settings) {
        let (w, h) = self.size;
        self.wallpaper_pending = self.wallpaper_job.is_some();
        if w == 0 || h == 0 || self.wallpaper_pending {
            return;
        }
        let selection = wallpaper::Selection::new(settings, true);
        self.wallpaper_job = std::thread::Builder::new()
            .spawn(move || {
                // prototype.html .lock-wp: 104% cover crop and a 1px Gaussian blur.
                let decoded = selection.render(w as i32, h as i32, 1.04)?;
                let image = image::RgbaImage::from_raw(w, h, decoded.pixels)?;
                Some(image::imageops::blur(&image, 1.0))
            })
            .ok();
    }

    fn poll_wallpaper(&mut self, settings: &Settings) -> bool {
        if !self
            .wallpaper_job
            .as_ref()
            .is_some_and(|job| job.is_finished())
        {
            return false;
        }
        let image = self
            .wallpaper_job
            .take()
            .and_then(|job| job.join().ok().flatten());
        if self.wallpaper_pending
            || image
                .as_ref()
                .is_some_and(|img| img.dimensions() != self.size)
        {
            self.request_wallpaper(settings);
            return false;
        }
        let (w, h) = self.size;
        if w == 0 || h == 0 {
            return false;
        }
        self.background = Some(lock_background(
            settings,
            w as i32,
            h as i32,
            image.as_ref(),
        ));
        true
    }
}

fn lock_background(
    settings: &Settings,
    width: i32,
    height: i32,
    image: Option<&image::RgbaImage>,
) -> RasterSurface {
    let theme = Theme::from(settings);
    let mut canvas = RasterSurface::new(
        width,
        height,
        Palette {
            background_top: TextColor::rgb(theme.ink[0], theme.ink[1], theme.ink[2]),
            background_bottom: TextColor::rgb(theme.surface[0], theme.surface[1], theme.surface[2]),
            ..Palette::DARK
        },
    );
    if let Some(image) = image {
        canvas.blend_rgba(image.as_raw(), width as u32, height as u32, 0, 0);
    }

    // prototype.html .lock-veil: composite the theme-specific stops over the
    // wallpaper once per configure instead of blending them on each keypress.
    let (top, bottom) = if settings.dark {
        (TextColor::rgba(3, 6, 8, 56), TextColor::rgba(3, 6, 8, 148))
    } else {
        (
            TextColor::rgba(240, 246, 243, 66),
            TextColor::rgba(232, 240, 236, 158),
        )
    };
    canvas.fill_linear_gradient(
        aurora_text::Rect::new(0., 0., width as f32, height as f32),
        0.,
        0.,
        [(0., top), (1., bottom)],
    );
    canvas
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Password,
    Submit,
    Power(usize),
    Media(MediaControl),
    Account(usize),
    Handoff,
    Previous,
    Next,
}

const MEDIA_BUTTONS: [MediaControl; 3] = [
    MediaControl::Previous,
    MediaControl::PlayPause,
    MediaControl::Next,
];

fn focusable(media: Option<&MediaSnapshot>, power_count: usize) -> Vec<Focus> {
    let mut order = vec![Focus::Password, Focus::Submit];
    order.extend((0..power_count).map(Focus::Power));
    if let Some(snapshot) = media {
        order.extend(
            MEDIA_BUTTONS
                .into_iter()
                .filter(|action| snapshot.allows(*action))
                .map(Focus::Media),
        );
    }
    order
}

struct Lock {
    chooser: chooser::Chooser,
    registry_state: RegistryState,
    /// Kept alive for the compositor's surfaces.
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    scale_globals: ScaleGlobals,
    cursor_shape: CursorShapeClient,
    #[allow(dead_code)]
    session_lock_state: SessionLockState,
    session_lock: Option<SessionLock>,
    surfaces: Vec<LockSurfaceState>,
    text: TextRenderer,
    settings: Settings,
    password: String,
    caret_epoch: Instant,
    error: String,
    clock: String,
    last_clock: Instant,
    key_repeat: aurora_ui::app::KeyRepeat,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    /// The seat's pointer. The lock surface takes all input while the session
    /// is locked, including the media card's three buttons.
    pointer: Option<wl_pointer::WlPointer>,
    /// The player on the media card, polled off the main thread.
    media: media::MediaState,
    /// Decoded transport glyphs, loaded once from the installed theme.
    media_icons: media::MediaIcons,
    power: power::Power,
    focus: Focus,
    modifiers: Modifiers,
    connection: Connection,
    /// Set after successful authentication; the main loop round-trips and
    /// exits.
    unlocked: bool,
    exit: bool,
    /// Caps Lock, from the seat's modifier state. The design shows an amber
    /// banner because a wrong password with Caps on is the most common
    /// self-inflicted lockout.
    caps: bool,
    /// When a wrong-password shake started, so `shake_offset` can be sampled
    /// each frame. `None` once the 350 ms are up.
    shake_at: Option<Instant>,
    /// When a successful unlock started its exit animation. The lock is only
    /// released once the design's 420 ms are over, so the card can rise and
    /// fade first.
    unlocking_at: Option<Instant>,
    /// How long that animation actually ran, for the test's log.
    exit_anim_ms: u64,
}

impl Lock {
    fn add_output(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let Some(session_lock) = self.session_lock.as_ref().filter(|lock| lock.is_locked()) else {
            return;
        };
        if self.surfaces.iter().any(|state| state.output == output) {
            return;
        }
        let surface = self.compositor_state.create_surface(qh);
        let scene = match SceneSurface::from_scale_globals(
            &self.scale_globals,
            qh,
            &self.shm,
            &surface,
            1920 * 1080 * 4,
        ) {
            Ok(scene) => scene,
            Err(err) => {
                eprintln!("lock scene surface failed: {err:?}");
                self.exit = true;
                return;
            }
        };
        let surface = session_lock.create_lock_surface(surface, &output, qh);
        self.surfaces.push(LockSurfaceState {
            output,
            feedback: aurora_ui::Feedback::default(),
            surface,
            scene,
            frame: None,
            size: (0, 0),
            background: None,
            wallpaper_job: None,
            wallpaper_pending: false,
        });
    }

    fn password_caret(&self) -> Option<bool> {
        (!self.chooser.empty()
            && (self.chooser.interacted || !(self.chooser.greeter || self.chooser.switch))
            && self.chooser.pending.is_none()
            && self.focus == Focus::Password
            && !self.power.confirming()
            && self.unlocking_at.is_none())
        .then(|| self.settings.reduce_motion || self.caret_epoch.elapsed().as_millis() % 1100 < 550)
    }

    fn focus(&mut self, focus: Focus) {
        self.focus = focus;
        if aurora_text::LayoutDump::from_env().enabled() {
            eprintln!("lock focus {focus:?}");
        }
    }

    fn focus_order(&self) -> Vec<Focus> {
        if self.chooser.greeter || self.chooser.switch {
            return self.chooser.order();
        }
        focusable(
            self.media
                .snapshot
                .as_ref()
                .filter(|_| self.settings.lock.media),
            self.power.actions().len(),
        )
    }

    fn move_focus(&mut self, step: isize) {
        let order = self.focus_order();
        if order.is_empty() {
            return;
        }
        let index = order
            .iter()
            .position(|focus| {
                *focus == self.focus
                    || matches!((focus, self.focus), (Focus::Account(_), Focus::Account(_)))
            })
            .unwrap_or(0);
        self.focus(order[(index as isize + step).rem_euclid(order.len() as isize) as usize]);
    }

    fn activate(&mut self) {
        match self.focus {
            focus @ (Focus::Handoff | Focus::Account(_) | Focus::Previous | Focus::Next) => {
                self.choose(focus)
            }
            Focus::Password | Focus::Submit => {
                self.focus(Focus::Password);
                self.submit_password();
            }
            Focus::Power(index) => {
                if self.power.activate(index)
                    == Some(aurora_common::power::SessionPowerAction::Sleep)
                {
                    self.focus(Focus::Password);
                }
            }
            Focus::Media(action) => {
                if let Err(error) = self.media.control(action) {
                    eprintln!("lock media control {} failed: {error:#}", action.label());
                }
            }
        }
    }

    fn redraw_all(&mut self) -> Result<()> {
        let shake_ms = self
            .shake_at
            .map(|at| at.elapsed().as_millis() as u32)
            .filter(|ms| *ms <= 350);
        let unlock_ms = self.unlocking_at.map(|at| at.elapsed().as_millis() as u32);
        let caret = self.password_caret();
        for surface in &mut self.surfaces {
            if surface.background.is_some() {
                draw_surface(
                    &mut self.text,
                    &self.settings,
                    surface,
                    &self.clock,
                    &self.password,
                    caret,
                    &self.error,
                    self.caps,
                    shake_ms,
                    unlock_ms,
                    &self.chooser,
                    self.media.snapshot.as_ref(),
                    &mut self.media_icons,
                    &self.power,
                    self.focus,
                )?;
            }
        }
        Ok(())
    }

    /// Take the poller's latest answer, log it and repaint.
    ///
    /// This runs on the event loop between input events, so PAM and typing are
    /// never behind a D-Bus call. A change is the only reason to repaint: the
    /// idle lock screen otherwise runs at the clock's cadence.
    fn handle_media(&mut self, snapshot: Option<MediaSnapshot>) {
        let changed = self.media.snapshot != snapshot || !self.media.reported;
        self.media.reported = true;
        self.media.snapshot = snapshot;
        if matches!(self.focus, Focus::Media(_)) && !self.focus_order().contains(&self.focus) {
            self.focus(Focus::Password);
        }
        if !changed {
            return;
        }
        match &self.media.snapshot {
            Some(snapshot) => eprintln!(
                "media card: player={} status={} title={:?} artist={:?} album={:?}",
                snapshot.player,
                snapshot.status.as_str(),
                snapshot.title,
                snapshot.artists.join(", "),
                snapshot.album.as_deref().unwrap_or("")
            ),
            None => eprintln!("media card: none"),
        }
        if let Err(err) = self.redraw_all() {
            eprintln!("lock media draw failed: {err:?}");
        }
    }

    fn submit_password(&mut self) {
        // A blank submission must not reach PAM: some accounts have an empty
        // password prompt, and the design's field shows a placeholder rather
        // than accepting Enter on nothing.
        if self.unlocking_at.is_some() || layout::submission_is_empty(&self.password) {
            return;
        }
        if self.chooser.greeter {
            self.login();
            return;
        }
        let result = authenticate(&self.password);
        self.password.zeroize();
        match result {
            Ok(()) => {
                // The design's exit animation runs for 420 ms: the card rises
                // 22 px and fades while the desktop comes back underneath. The
                // lock object is released at the end of it, not now — releasing
                // it first would hand the compositor an empty lock surface
                // tree and the card would vanish mid-rise.
                self.unlocking_at = Some(Instant::now());
                let _ = self.redraw_all();
            }
            Err(message) => {
                self.error = message;
                self.password.zeroize();
                // The design shakes the card for 350 ms on a rejection. The
                // main loop samples `shake_at` and redraws while it runs.
                self.shake_at = (!self.settings.reduce_motion).then(Instant::now);
                aurora_common::ipc::emit_sound_event(aurora_common::ipc::SoundEvent::Error, None);
                let _ = self.redraw_all();
            }
        }
    }

    /// Finish a successful unlock once the exit animation is over.
    ///
    /// Called from the main loop, outside event dispatch: `unlock_unlock` is
    /// only a queued request and the round-trip that actually delivers it has
    /// to happen after dispatch returns.
    fn finish_unlock(&mut self) {
        if env::var("AURORA_MULTI_USER").as_deref() == Ok("1") {
            let _ = login::clear_hint();
        }
        if let Some(lock) = self.session_lock.as_ref() {
            lock.unlock();
        }
        // `unlock_and_destroy` is only a queued request. The main loop
        // performs a round-trip outside event dispatch and then exits, so the
        // request is on the wire before this process vanishes.
        self.unlocked = true;
    }
}

/// Rasterize `text` into a generously wide box, then blend it centered on
/// `center_x`. `TextBitmap` is always as wide as the requested box and the
/// glyphs start at its left edge, so centering the bitmap would be wrong;
/// centering its ink bounding box is not.
#[allow(clippy::too_many_arguments)]
fn draw_centered(
    text: &mut TextRenderer,
    canvas: &mut RasterSurface,
    content: &str,
    center_x: i32,
    y: i32,
    style: TextStyle,
    color: TextColor,
    max_width: f32,
) {
    let bitmap = text.rasterize_styled(content, style, color.as_rgba(), max_width);
    let mut min_x = bitmap.width;
    let mut max_x = 0u32;
    for (index, pixel) in bitmap.pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] > 8 {
            let x = index as u32 % bitmap.width.max(1);
            min_x = min_x.min(x);
            max_x = max_x.max(x + 1);
        }
    }
    if max_x <= min_x {
        return;
    }
    let ink_width = (max_x - min_x) as i32;
    let origin = center_x - ink_width / 2;
    canvas.blend_bitmap(&bitmap, origin - min_x as i32, y);
}

/// Paint the design's `.album` placeholder: the 135° gradient, its inset top
/// highlight and the `::after` radial sheen.
///
/// The lock card has no real cover in the delivery, so this is the only album
/// artwork it paints.
fn paint_album_placeholder(canvas: &mut RasterSurface, album: layout::Rect, radius: f32) {
    let rect = album.rect();
    paint_studio_gradient(canvas, rect, radius);
    // .album::after fades to transparent at 70% of the 60% ellipse.
    canvas.fill_radial_gradient(
        rect,
        radius,
        (0.30, 0.20),
        (0.42, 0.42),
        [
            TextColor::rgba(255, 255, 255, 102),
            TextColor::rgba(255, 255, 255, 0),
        ],
    );
    canvas.with_rounded_clip(rect, radius, |c| {
        c.fill_rect(
            album.x as i32,
            album.y as i32,
            album.width as i32,
            1,
            TextColor::rgba(255, 255, 255, 64),
        )
    });
}

fn paint_studio_gradient(canvas: &mut RasterSurface, rect: aurora_text::Rect, radius: f32) {
    canvas.fill_linear_gradient(
        rect,
        radius,
        rect.width / (rect.width + rect.height),
        [
            (0., TextColor::rgb(64, 110, 255)),
            (0.55, TextColor::rgb(139, 92, 246)),
            (1., TextColor::rgb(34, 197, 138)),
        ],
    );
}

fn paint_avatar(
    canvas: &mut RasterSurface,
    rect: aurora_text::Rect,
    fill: Option<TextColor>,
    end: TextColor,
) {
    let radius = rect.width * 0.5;
    if let Some(color) = fill {
        canvas.fill_rounded_rect(rect.x, rect.y, rect.width, rect.height, radius, color);
    } else {
        canvas.fill_linear_gradient(
            rect,
            radius,
            0.5,
            [(0., TextColor::rgb(74, 123, 255)), (1., end)],
        );
    }
}

fn dump_rect(name: &str, rect: layout::Rect) {
    aurora_text::LayoutDump::from_env().rect(
        name,
        aurora_text::layout::Rect::new(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
        ),
    );
}

fn paint_focus(canvas: &mut RasterSurface, rect: layout::Rect, radius: f32, color: TextColor) {
    for inset in [0.0, 1.0] {
        canvas.stroke_rounded_rect(
            rect.x as f32 + inset,
            rect.y as f32 + inset,
            rect.width as f32 - 2.0 * inset,
            rect.height as f32 - 2.0 * inset,
            (radius - inset).max(1.0),
            color,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_surface(
    text: &mut TextRenderer,
    settings: &Settings,
    surface: &mut LockSurfaceState,
    clock: &str,
    password: &str,
    caret: Option<bool>,
    error: &str,
    caps: bool,
    shake_ms: Option<u32>,
    unlock_ms: Option<u32>,
    chooser: &chooser::Chooser,
    media: Option<&MediaSnapshot>,
    icons: &mut media::MediaIcons,
    power: &power::Power,
    focus: Focus,
) -> Result<()> {
    let (width, height) = surface.size;
    // The compositor clears the locked output before drawing this surface.
    // Its backdrop comes from the cached image, independent of any window.
    let Some(background) = surface.background.as_ref() else {
        return Ok(());
    };
    let (width, height) = (width as i32, height as i32);
    let mut canvas = surface
        .frame
        .take()
        .unwrap_or_else(|| RasterSurface::new_transparent(width, height));
    canvas.draw_surface(background, 0, 0);
    let dark = settings.dark;
    let scale = settings.text_size.factor();
    let px = |value| layout::scaled(value, scale);
    let style = |font, line| TextStyle::new(font * scale, line * scale, "Inter");
    // P0: the lock screen paints from the same tokens as the session it is
    // covering, so unlocking does not change the meaning of the accent colour.
    let theme = aurora_common::theme::Theme::from(settings);
    let text_color = TextColor::rgba(theme.text[0], theme.text[1], theme.text[2], 0xFF);
    let secondary = TextColor::rgba(
        theme.text_2[0],
        theme.text_2[1],
        theme.text_2[2],
        theme.text_2[3],
    );
    let [r, g, b, a] = if settings.high_contrast {
        theme.text
    } else {
        theme.focus
    };
    let ring = TextColor::rgba(r, g, b, a);
    let [r, g, b, a] = theme.glass_border;
    let border = TextColor::rgba(r, g, b, a);
    let [r, g, b, a] = theme.surface;
    let solid_panel = TextColor::rgba(r, g, b, a);
    // The design's error red and Caps amber are the same in both themes: they
    // are status colours, not accents, and must not follow the palette.
    let danger = if !dark && (scale > 1.0 || chooser.greeter || chooser.switch) {
        TextColor::rgb(0xA1, 0x28, 0x28)
    } else {
        TextColor::rgb(0xFF, 0x8A, 0x8A)
    };
    let warning = if !dark && scale > 1.0 {
        TextColor::rgb(0x75, 0x50, 0x00)
    } else {
        TextColor::rgb(0xF5, 0xB9, 0x4C)
    };
    let layout = layout::layout(
        width,
        height,
        usize::from(settings.lock.users && !chooser.greeter && !chooser.switch),
        settings.lock.media,
        settings.lock.notifications,
        scale,
        chooser.greeter || chooser.switch,
    );
    dump_rect("lock.card", layout.card);
    if !chooser.empty() {
        dump_rect("lock.password", layout.field);
    }
    dump_rect(
        "lock.clock",
        layout::Rect::new(0, layout.clock_baseline_y, width, layout.clock_line),
    );

    // The top-left mark: the gradient orb, then AURORA STUDIO in tracked caps.
    paint_studio_gradient(&mut canvas, layout.mark.rect(), 7.);
    // The mark's glyph: a four-point star, the same shape the ribbon's orb
    // uses, drawn as two crossed diamonds so it needs no icon theme here.
    let (cx, cy) = (
        layout.mark.x + layout.mark.width / 2.0,
        layout.mark.y + layout.mark.height / 2.0,
    );
    canvas.fill_rect(
        (cx - 4.0) as i32,
        (cy - 0.5) as i32,
        8,
        1,
        TextColor::rgba(255, 255, 255, 230),
    );
    canvas.fill_rect(
        (cx - 0.5) as i32,
        (cy - 4.0) as i32,
        1,
        8,
        TextColor::rgba(255, 255, 255, 230),
    );
    let wordmark = text.rasterize_styled(
        "AURORA STUDIO",
        style(10.0, 14.0).tracking(0.18),
        if settings.high_contrast {
            text_color
        } else if dark {
            TextColor::rgba(232, 241, 238, 178)
        } else {
            TextColor::rgba(11, 26, 22, 153)
        }
        .as_rgba(),
        220.0,
    );
    canvas.blend_bitmap(
        &wordmark,
        (layout.mark.x + layout.mark.width + 8.0) as i32,
        (layout.mark.y + (layout.mark.height - f64::from(wordmark.height)) / 2.0) as i32,
    );

    // The design's 112 px clock is weight 250 with -.04em tracking and
    // tabular numerals. The image ships static Inter faces, so 250 resolves to
    // ExtraLight/Light rather than the previous implicit Regular.
    draw_centered(
        text,
        &mut canvas,
        clock,
        width / 2,
        layout.clock_baseline_y,
        TextStyle::new(
            if scale > 1.0 {
                layout.clock_line as f32
            } else {
                layout::CLOCK_FONT
            },
            layout.clock_line as f32,
            "Inter",
        )
        .weight(WEIGHT_THIN)
        .tracking(-0.04)
        .tabular(true),
        text_color,
        (width as f32 - 120.0).max(200.0),
    );
    draw_centered(
        text,
        &mut canvas,
        &weekday_string(chooser),
        width / 2,
        layout.clock_baseline_y + layout.clock_line + layout::DATE_GAP,
        style(layout::DATE_FONT, layout::DATE_LINE as f32).tracking(0.02),
        if chooser.greeter || chooser.switch {
            text_color
        } else {
            secondary
        },
        (width as f32 - 120.0).max(200.0),
    );

    // The account card shakes on a wrong password. `shake_offset` is the
    // design's -5/+5/-3/+3 keyframes; the whole card moves, not just its
    // border, so the field moves under the finger that just typed into it.
    // greeter.css [data-state="failure"] animates just .greeter-field.
    let field_shake = shake_ms.map(layout::shake_offset).unwrap_or(0.0);
    let shake = if chooser.greeter || chooser.switch {
        0.0
    } else {
        field_shake
    };
    // The unlock animation moves the whole card up and fades it. It shares the
    // card rectangle with the shake, so a shake and an unlock can never both
    // be running (the shake only starts on a rejection, the unlock only on a
    // success).
    let (rise, unlock_alpha) = unlock_ms
        .map(|ms| layout::unlock_progress(ms, settings.reduce_motion))
        .unwrap_or((0, 1.0));
    let card = layout::Rect {
        x: layout.card.x + shake,
        y: layout.card.y + f64::from(rise),
        width: layout.card.width,
        height: layout.card.height,
    };
    canvas.fill_rounded_rect(
        card.x as f32,
        card.y as f32,
        card.width as f32,
        card.height as f32,
        layout::CARD_RADIUS,
        if settings.opaque_panels() {
            solid_panel
        } else if dark {
            TextColor::rgba(14, 21, 24, 158)
        } else {
            TextColor::rgba(255, 255, 255, 184)
        },
    );
    // The card's border carries the error: red while shaking, a hairline
    // otherwise. `Argb8888` premultiplication happens on submit, so a
    // translucent border is fine here.
    // The border stays red while the error stands, not only during the 350 ms
    // shake: the shake is the "wrong" signal, the red is the "still wrong"
    // state, and a user who looks up after the wobble needs the second one. It
    // clears when the next keystroke clears `error`.
    canvas.stroke_rounded_rect(
        card.x as f32,
        card.y as f32,
        card.width as f32,
        card.height as f32,
        layout::CARD_RADIUS,
        if !error.is_empty() && !chooser.greeter {
            danger
        } else if settings.high_contrast {
            border
        } else if dark {
            TextColor::rgba(255, 255, 255, 31)
        } else {
            TextColor::rgba(11, 26, 22, 26)
        },
    );

    // .greeter-avatar keeps its 54px disc and 19px initial. Explicit choices
    // use the .account-avatar[data-avatar] palette from Settings.
    let account = chooser.current().or_else(|| {
        if chooser.greeter {
            return None;
        }
        let user = username();
        chooser.accounts.iter().find(|u| u.username == user)
    });
    let palette = account.and_then(|u| chooser::avatar_colors(u.avatar));
    let avatar = layout::Rect {
        x: layout.avatar.x + shake,
        y: layout.avatar.y,
        width: layout.avatar.width,
        height: layout.avatar.height,
    };
    let fill = if chooser.empty() {
        Some(border)
    } else {
        palette.map(|p| p.0)
    };
    paint_avatar(
        &mut canvas,
        avatar.rect(),
        fill,
        TextColor::rgb(34, 197, 138),
    );
    let (name, sub) = if let Some(user) = account {
        let subtitle = if chooser.greeter || chooser.switch {
            user.username.clone()
        } else {
            l10n::t(l10n::Key::LockLocalAccount)
        };
        (user.display_name.clone(), subtitle)
    } else if chooser.empty() {
        (l10n::t(l10n::Key::LockAccounts), String::new())
    } else {
        (username(), l10n::t(l10n::Key::LockLocalAccount))
    };
    let initial = if chooser.empty() { "—" } else { &name }
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "A".to_string());
    draw_centered(
        text,
        &mut canvas,
        &initial,
        (avatar.x + avatar.width / 2.0) as i32,
        (avatar.y + (avatar.height - f64::from(px(24))) / 2.0) as i32,
        style(19.0, 24.0).weight(WEIGHT_STRONG),
        palette.map_or(TextColor::rgb(0xFF, 0xFF, 0xFF), |(_, ink)| ink),
        avatar.width as f32,
    );

    draw_centered(
        text,
        &mut canvas,
        &name,
        (card.x + card.width / 2.0) as i32,
        layout.name_y + (shake as i32),
        style(11.5, 16.0).weight(WEIGHT_LABEL),
        text_color,
        (card.width - 48.0) as f32,
    );
    draw_centered(
        text,
        &mut canvas,
        &sub,
        (card.x + card.width / 2.0) as i32,
        layout.sub_y + (shake as i32),
        style(8.5, 12.0).weight(WEIGHT_BODY),
        secondary,
        (card.width - 48.0) as f32,
    );

    // The password field follows the prototype's lock glyph and submit arrow.
    let field = layout::Rect {
        x: layout.field.x + field_shake,
        y: layout.field.y,
        width: layout.field.width,
        height: layout.field.height,
    };
    let submit = layout::submit_button(field, scale);
    if !chooser.empty() {
        canvas.fill_rounded_rect(
            field.x as f32,
            field.y as f32,
            field.width as f32,
            field.height as f32,
            layout::FIELD_RADIUS,
            if dark {
                TextColor::rgba(255, 255, 255, 20)
            } else {
                TextColor::rgba(11, 26, 22, 13)
            },
        );
        // prototype.html .lock-input:focus-within: 1 px accent border and
        // 3 px accent-soft halo. The native password input uses currentColor.
        if !chooser.greeter
            && !chooser.switch
            && caret.is_some()
            && scale == 1.0
            && !settings.high_contrast
        {
            for inset in 1..=3 {
                canvas.stroke_rounded_rect(
                    field.x as f32 - inset as f32,
                    field.y as f32 - inset as f32,
                    field.width as f32 + 2.0 * inset as f32,
                    field.height as f32 + 2.0 * inset as f32,
                    layout::FIELD_RADIUS + inset as f32,
                    TextColor::rgba(
                        theme.accent_soft[0],
                        theme.accent_soft[1],
                        theme.accent_soft[2],
                        theme.accent_soft[3],
                    ),
                );
            }
        }
        canvas.stroke_rounded_rect(
            field.x as f32,
            field.y as f32,
            field.width as f32,
            field.height as f32,
            layout::FIELD_RADIUS,
            if !error.is_empty() {
                TextColor::rgba(theme.danger[0], theme.danger[1], theme.danger[2], 255)
            } else if caret.is_some() && scale == 1.0 && !settings.high_contrast {
                TextColor::rgba(theme.accent[0], theme.accent[1], theme.accent[2], 255)
            } else if settings.high_contrast {
                border
            } else if dark {
                TextColor::rgba(255, 255, 255, 36)
            } else {
                TextColor::rgba(11, 26, 22, 31)
            },
        );
        if caret.is_some()
            && error.is_empty()
            && (scale > 1.0 || settings.high_contrast || chooser.greeter || chooser.switch)
        {
            paint_focus(&mut canvas, field, layout::FIELD_RADIUS, ring);
        }
        let glyph_color = if settings.high_contrast {
            secondary
        } else if dark {
            TextColor::rgba(232, 241, 238, 115)
        } else {
            TextColor::rgba(11, 26, 22, 115)
        };
        dump_rect("lock.submit", submit);
        if focus == Focus::Submit && !power.confirming() {
            paint_focus(&mut canvas, submit, 6.0, ring);
        }
        for (name, center_x) in [
            (
                "lock",
                field.x
                    + f64::from(px(layout::FIELD_PAD))
                    + f64::from(px(layout::FIELD_ICON)) / 2.0,
            ),
            ("arrow-right", submit.x + submit.width / 2.0),
        ] {
            if let Some(glyph) = icons.glyph(name, px(layout::FIELD_ICON)) {
                media::paint_glyph(
                    &mut canvas,
                    &glyph,
                    center_x,
                    field.y + field.height / 2.0,
                    glyph_color,
                );
            }
        }
        let text_x = field.x as i32 + px(layout::FIELD_PAD) + px(layout::FIELD_ICON) + 8;
        let text_width = (submit.x as i32 - 8 - text_x).max(1) as f32;
        let field_style = style(11.0, 16.0);
        let field_text_y = (field.y + (field.height - f64::from(px(16))) / 2.0) as i32;
        let mut caret_x = text_x;
        if password.is_empty() {
            let prompt = l10n::t(l10n::Key::LockPasswordPrompt);
            let placeholder = text.rasterize(
                &prompt,
                field_style.font_size,
                field_style.line_height,
                "Inter",
                if settings.high_contrast || scale > 1.0 || chooser.greeter || chooser.switch {
                    secondary
                } else if dark {
                    TextColor::rgba(232, 241, 238, 102)
                } else {
                    TextColor::rgba(11, 26, 22, 102)
                }
                .as_rgba(),
                text_width,
            );
            canvas.blend_bitmap(&placeholder, text_x, field_text_y);
        } else {
            // One bullet per character, capped: a 400-character paste must not
            // spend a frame rasterizing a bitmap wider than the field.
            let dots = "•".repeat(password.chars().count().min(40));
            caret_x += text.measure_styled(&dots, field_style).ceil() as i32;
            let dots_bitmap =
                text.rasterize_styled(&dots, field_style, text_color.as_rgba(), text_width);
            canvas.blend_bitmap(&dots_bitmap, text_x, field_text_y);
        }

        if caret == Some(true) {
            canvas.fill_rect(
                caret_x.min(text_x + text_width as i32 - 1),
                field_text_y,
                1,
                px(16),
                text_color,
            );
        }
    }
    // The error line, then the Caps Lock banner. Both live inside the card so
    // they cannot overlap the field, and both are centred: the card is the
    // only thing the user is looking at.
    let error_y = if chooser.empty() {
        layout.field.y as i32
    } else {
        layout.error_y + shake as i32
    };
    if !error.is_empty() {
        draw_centered(
            text,
            &mut canvas,
            error,
            (card.x + card.width / 2.0) as i32,
            error_y,
            style(8.0, 14.0),
            danger,
            card.width as f32,
        );
    }
    if error.is_empty() || layout.help_y != layout.error_y {
        let hint = if chooser.empty() {
            l10n::t(l10n::Key::LockNoAccounts)
        } else if chooser.greeter || chooser.switch {
            chooser.status.clone()
        } else {
            l10n::t(l10n::Key::LockEnterToUnlock)
        };
        draw_centered(
            text,
            &mut canvas,
            &hint,
            (card.x + card.width / 2.0) as i32,
            if chooser.empty() {
                error_y
            } else {
                layout.help_y
            },
            style(8.0, 14.0),
            secondary,
            card.width as f32,
        );
    }
    if caps && let Some(banner) = layout.caps {
        dump_rect("lock.caps", banner);
        let caps_text = l10n::t(l10n::Key::LockCapsOn);
        draw_centered(
            text,
            &mut canvas,
            &caps_text,
            (card.x + card.width / 2.0) as i32,
            banner.y as i32 + shake as i32,
            style(8.0, 12.0).weight(WEIGHT_LABEL),
            warning,
            card.width as f32,
        );
    }

    // The media card at the bottom left. `.lock-media` is 280×54 with a 12 px
    // radius, `padding:0 10px`, a 32 px gradient `.album` and the same `.mctrl`
    // strip as the quick-settings card. MPRIS supplies the track; with no
    // player the design's empty copy stays and the controls are disabled.
    let mut feedback = Vec::new();
    if !chooser.empty() {
        feedback.push(submit.rounded(submit.height as f32 / 2.));
    }
    if let Some(card) = layout.media {
        dump_rect("lock.media", card);
        canvas.fill_rounded_rect(
            card.x as f32,
            card.y as f32,
            card.width as f32,
            card.height as f32,
            layout::MEDIA_RADIUS,
            if settings.opaque_panels() {
                solid_panel
            } else if dark {
                TextColor::rgba(14, 21, 24, 140)
            } else {
                TextColor::rgba(255, 255, 255, 166)
            },
        );
        // `.lock-media{border:1px solid rgba(255,255,255,.1)}`; the light
        // theme lowers it to `rgba(11,26,22,.08)`.
        canvas.stroke_rounded_rect(
            card.x as f32,
            card.y as f32,
            card.width as f32,
            card.height as f32,
            layout::MEDIA_RADIUS,
            if settings.high_contrast {
                border
            } else if dark {
                TextColor::rgba(255, 255, 255, 26)
            } else {
                TextColor::rgba(11, 26, 22, 20)
            },
        );
        let album = layout::media_album(card, scale);
        if media.is_some() {
            paint_album_placeholder(&mut canvas, album, layout::MEDIA_ALBUM_RADIUS);
        } else {
            canvas.fill_rounded_rect(
                album.x as f32,
                album.y as f32,
                album.width as f32,
                album.height as f32,
                layout::MEDIA_ALBUM_RADIUS,
                TextColor::rgba(theme.hairline[0], theme.hairline[1], theme.hairline[2], 40),
            );
        }

        let controls = layout::media_controls(card, scale);
        let title_text = media
            .map(|snapshot| snapshot.title.clone())
            .unwrap_or_else(|| l10n::t(l10n::Key::LockNoMedia));
        let subtitle = media
            .map(MediaSnapshot::subtitle)
            .unwrap_or_else(aurora_i18n::common::lock_no_player);
        // `.lock-media span{color:rgba(232,241,238,.55)}` (light:
        // `rgba(11,26,22,.5)`), and `.lock-media .mctrl button` at 70/60 %.
        let (sub_color, control_color, disabled_color) = if settings.high_contrast {
            (secondary, text_color, secondary)
        } else if dark {
            (
                TextColor::rgba(232, 241, 238, 140),
                TextColor::rgba(232, 241, 238, 179),
                TextColor::rgba(232, 241, 238, 60),
            )
        } else {
            (
                TextColor::rgba(11, 26, 22, 128),
                TextColor::rgba(11, 26, 22, 153),
                TextColor::rgba(11, 26, 22, 60),
            )
        };
        // `border 1 + padding 10 + album 32 + gap 9`.
        let text_x = card.x as i32
            + layout::MEDIA_BORDER
            + layout::MEDIA_PAD
            + album.width as i32
            + layout::MEDIA_PAD;
        let text_width = (controls.previous.x - f64::from(text_x) - 4.0).max(40.0) as f32;
        let title = text.rasterize_styled(
            &title_text,
            style(9.0, 12.0).weight(WEIGHT_LABEL),
            text_color.as_rgba(),
            text_width,
        );
        canvas.blend_bitmap(&title, text_x, card.y as i32 + px(16));
        let sub =
            text.rasterize_styled(&subtitle, style(7.5, 10.0), sub_color.as_rgba(), text_width);
        canvas.blend_bitmap(&sub, text_x, card.y as i32 + px(29));

        // `.mctrl .play` in the lock card is always the light disc with the
        // near-black glyph; the regular buttons use the tint above.
        let actions = [
            (MediaControl::Previous, "prev", controls.previous),
            (MediaControl::PlayPause, "", controls.play),
            (MediaControl::Next, "next", controls.next),
        ];
        let playing = media.is_some_and(|snapshot| snapshot.status == PlaybackStatus::Playing);
        for (action, glyph, button) in actions {
            let allowed = media.is_some_and(|snapshot| snapshot.allows(action));
            if allowed {
                feedback.push(button.rounded(button.height as f32 / 2.));
            }
            let center_x = button.x + button.width * 0.5;
            let center_y = button.y + button.height * 0.5;
            if action == MediaControl::PlayPause {
                canvas.fill_rounded_rect(
                    button.x as f32,
                    button.y as f32,
                    button.width as f32,
                    button.height as f32,
                    button.width as f32 * 0.5,
                    if allowed {
                        TextColor::rgba(232, 241, 238, 255)
                    } else {
                        TextColor::rgba(232, 241, 238, 90)
                    },
                );
                let name = if playing { "pause" } else { "play" };
                if let Some(glyph) = icons.glyph(name, px(9)) {
                    media::paint_glyph(
                        &mut canvas,
                        &glyph,
                        center_x,
                        center_y,
                        if allowed {
                            TextColor::rgba(11, 16, 20, 255)
                        } else {
                            TextColor::rgba(11, 16, 20, 130)
                        },
                    );
                }
            } else if let Some(glyph) = icons.glyph(glyph, px(11)) {
                media::paint_glyph(
                    &mut canvas,
                    &glyph,
                    center_x,
                    center_y,
                    if allowed {
                        control_color
                    } else {
                        disabled_color
                    },
                );
            }
            if allowed && focus == Focus::Media(action) && !power.confirming() {
                let (radius, color) = if action == MediaControl::PlayPause {
                    (button.width as f32 / 2.0, TextColor::rgb(11, 16, 20))
                } else {
                    (5.0, ring)
                };
                paint_focus(&mut canvas, button, radius, color);
                dump_rect("lock.focus.media", button);
            }
        }
    }

    // The notification summary and the user dots at the bottom right.
    if let Some(note) = layout.note {
        let note_text = l10n::t(l10n::Key::LockNotificationsAfterUnlock);
        draw_centered(
            text,
            &mut canvas,
            &note_text,
            (note.x + note.width / 2.0) as i32,
            note.y as i32,
            style(9.0, 14.0),
            secondary,
            note.width as f32,
        );
    }
    for (index, dot) in layout.users.iter().enumerate() {
        if index == 0 {
            // The current user is the gradient disc, like the avatar.
            paint_avatar(
                &mut canvas,
                dot.rect(),
                palette.map(|p| p.0),
                TextColor::rgb(123, 197, 138),
            );
        } else {
            canvas.fill_rounded_rect(
                dot.x as f32,
                dot.y as f32,
                dot.width as f32,
                dot.height as f32,
                dot.width as f32 * 0.5,
                TextColor::rgba(255, 255, 255, 40),
            );
        }
    }

    if scale > 1.0
        && let Focus::Power(index) = focus
        && !power.confirming()
        && let Some(&rect) = power.button_rects(width, scale).get(index)
    {
        dump_rect("lock.focus.power", rect);
    }
    let power_focus = if let Focus::Power(index) = focus {
        Some(index)
    } else {
        None
    };
    if chooser.greeter || chooser.switch {
        let controls = chooser.controls(width, height, scale, text);
        chooser.paint(
            &mut canvas,
            text,
            &controls,
            focus,
            scale,
            theme,
            settings.opaque_panels(),
        );
        feedback.extend(controls.iter().map(|(key, r)| {
            r.rounded(if matches!(key, Focus::Account(_)) {
                20.
            } else {
                9.
            })
        }));
        if chooser.pending.is_some() {
            feedback.clear();
        }
    } else {
        power.draw(&mut canvas, text, theme, icons, width, scale, power_focus);
        if power.confirming() {
            feedback.clear();
            feedback.extend(power::confirmation(width, scale).1.map(|r| r.rounded(8.)));
        } else {
            feedback.extend(
                power
                    .button_rects(width, scale)
                    .into_iter()
                    .map(|r| r.rounded(r.height as f32 / 2.)),
            );
        }
    }
    surface.feedback.paint(&mut canvas, &theme, feedback);
    surface
        .scene
        .present_canvas_with_opacity(
            surface.surface.wl_surface(),
            &canvas,
            &theme,
            Some(text),
            width,
            height,
            unlock_alpha,
            Vec::new(),
        )
        .context("presenting lock frame")?;
    surface.frame = Some(canvas);
    Ok(())
}

impl SessionLockHandler for Lock {
    fn locked(&mut self, _: &Connection, qh: &QueueHandle<Self>, session_lock: SessionLock) {
        self.session_lock = Some(session_lock);
        let outputs = self.output_state.outputs().collect::<Vec<_>>();
        for output in outputs {
            self.add_output(qh, output);
        }
        println!("locked outputs={}", self.surfaces.len());
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _session_lock: SessionLock) {
        println!("lock finished");
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _serial: u32,
    ) {
        let caret = self.password_caret();
        let Some(state) = self
            .surfaces
            .iter_mut()
            .find(|state| state.surface.wl_surface() == surface.wl_surface())
        else {
            return;
        };
        let (width, height) = configure.new_size;
        if state.size != (width, height) {
            println!("lock output configured {width}x{height}");
            state.size = (width, height);
            state.scene.invalidate();
            state.frame = None;
            state.background = (width > 0 && height > 0)
                .then(|| lock_background(&self.settings, width as i32, height as i32, None));
            state.request_wallpaper(&self.settings);
        }
        let shake_ms = self
            .shake_at
            .map(|at| at.elapsed().as_millis() as u32)
            .filter(|ms| *ms <= 350);
        let unlock_ms = self.unlocking_at.map(|at| at.elapsed().as_millis() as u32);
        if let Err(err) = draw_surface(
            &mut self.text,
            &self.settings,
            state,
            &self.clock,
            &self.password,
            caret,
            &self.error,
            self.caps,
            shake_ms,
            unlock_ms,
            &self.chooser,
            self.media.snapshot.as_ref(),
            &mut self.media_icons,
            &self.power,
            self.focus,
        ) {
            eprintln!("lock draw failed: {err:?}");
            self.exit = true;
        }
    }
}

impl KeyboardHandler for Lock {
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
        self.key_repeat.cancel();
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        info: smithay_client_toolkit::seat::keyboard::RepeatInfo,
    ) {
        self.key_repeat.update(info);
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if self.focus == Focus::Password && !self.power.confirming() {
            self.key_repeat.press(0, &event, self.modifiers, true);
        }
        self.handle_key(event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key_repeat.release(event.raw_code);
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
        self.key_repeat.cancel();
        self.modifiers = modifiers;
        // The Caps Lock banner updates the moment the key changes, not on the
        // next keystroke: a user who presses Caps and then types sees the
        // banner before the password fails.
        if modifiers.caps_lock != self.caps {
            self.caps = modifiers.caps_lock;
            let _ = self.redraw_all();
        }
    }
}

impl CompositorHandler for Lock {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(state) = self
            .surfaces
            .iter_mut()
            .find(|s| s.surface.wl_surface() == surface)
            && state.scene.set_integer_scale(new_factor)
        {
            let _ = self.redraw_all();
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

impl OutputHandler for Lock {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_output(qh, output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let previous = self.surfaces.len();
        self.surfaces.retain(|state| state.output != output);
        if self.surfaces.len() != previous {
            println!("lock output removed, {} remaining", self.surfaces.len());
        }
    }
}

impl SeatHandler for Lock {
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
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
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
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            self.key_repeat = Default::default();
            keyboard.release();
        }
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            self.cursor_shape.detach_pointer();
            pointer.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Lock {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        if self.chooser.pending.is_some() || self.unlocking_at.is_some() || self.unlocked {
            return;
        }
        for event in events {
            if self.chooser.pending.is_some() || self.unlocking_at.is_some() {
                break;
            }
            if let Some(output) = self
                .surfaces
                .iter_mut()
                .find(|s| s.surface.wl_surface() == &event.surface)
            {
                output.feedback.pointer(&event.kind, event.position);
            }
            let hint = if let Some((width, height)) = self
                .surfaces
                .iter()
                .find(|surface| {
                    surface.background.is_some() && surface.surface.wl_surface() == &event.surface
                })
                .map(|surface| surface.size)
            {
                let scale = self.settings.text_size.factor();
                let (x, y) = event.position;
                if self.power.confirming() {
                    if power::confirmation(width as i32, scale)
                        .1
                        .iter()
                        .any(|r| r.contains(x, y))
                    {
                        CursorHint::Pointer
                    } else {
                        CursorHint::Default
                    }
                } else if self
                    .chooser
                    .controls(width as i32, height as i32, scale, &mut self.text)
                    .iter()
                    .any(|(_, r)| r.contains(x, y))
                {
                    CursorHint::Pointer
                } else if self.chooser.empty() {
                    CursorHint::Default
                } else if !self.chooser.greeter
                    && !self.chooser.switch
                    && self
                        .power
                        .button_rects(width as i32, scale)
                        .iter()
                        .any(|r| r.contains(x, y))
                {
                    CursorHint::Pointer
                } else {
                    let layout = layout::layout(
                        width as i32,
                        height as i32,
                        0,
                        self.settings.lock.media,
                        false,
                        scale,
                        self.chooser.greeter || self.chooser.switch,
                    );
                    let mut field = layout.field;
                    if let Some(start) = self.shake_at {
                        field.x += layout::shake_offset(start.elapsed().as_millis() as u32);
                    }
                    if layout::submit_button(field, scale).contains(x, y) {
                        CursorHint::Pointer
                    } else if field.contains(x, y) {
                        CursorHint::Text
                    } else if let Some(media) = layout.media {
                        let controls = layout::media_controls(media, scale);
                        if controls.previous.contains(x, y)
                            || controls.play.contains(x, y)
                            || controls.next.contains(x, y)
                        {
                            CursorHint::Pointer
                        } else {
                            CursorHint::Default
                        }
                    } else {
                        CursorHint::Default
                    }
                }
            } else {
                CursorHint::Default
            };
            self.cursor_shape.sync_pointer(&event.kind, hint);
            if let PointerEventKind::Press { button: 0x110, .. } = event.kind {
                // Layout uses the size of the output receiving the press.
                let size = self
                    .surfaces
                    .iter()
                    .find(|surface| {
                        surface.background.is_some()
                            && surface.surface.wl_surface() == &event.surface
                    })
                    .map(|surface| surface.size);
                let Some((width, height)) = size else {
                    continue;
                };
                let scale = self.settings.text_size.factor();
                let layout = layout::layout(
                    width as i32,
                    height as i32,
                    0,
                    self.settings.lock.media,
                    false,
                    scale,
                    self.chooser.greeter || self.chooser.switch,
                );
                let (x, y) = event.position;
                self.caret_epoch = Instant::now();
                self.chooser.interacted = true;
                if self.power.confirming() {
                    self.power.click_confirmation(width as i32, scale, x, y);
                    let _ = self.redraw_all();
                    continue;
                }
                if let Some((key, _)) = self
                    .chooser
                    .controls(width as i32, height as i32, scale, &mut self.text)
                    .into_iter()
                    .find(|(_, r)| r.contains(x, y))
                {
                    self.choose(key);
                    let _ = self.redraw_all();
                    continue;
                }
                if self.chooser.empty() {
                    continue;
                }
                if !self.chooser.greeter
                    && !self.chooser.switch
                    && let Some(index) = self
                        .power
                        .button_rects(width as i32, scale)
                        .iter()
                        .position(|rect| rect.contains(x, y))
                {
                    self.focus(Focus::Power(index));
                    self.activate();
                    let _ = self.redraw_all();
                    continue;
                }
                let mut field = layout.field;
                if let Some(start) = self.shake_at {
                    field.x += layout::shake_offset(start.elapsed().as_millis() as u32);
                }
                if layout::submit_button(field, scale).contains(x, y) {
                    self.focus(Focus::Submit);
                    self.activate();
                    let _ = self.redraw_all();
                    continue;
                }
                if field.contains(x, y) {
                    self.focus(Focus::Password);
                    let _ = self.redraw_all();
                    continue;
                }
                let Some(media) = layout.media else {
                    continue;
                };
                let controls = layout::media_controls(media, scale);
                let action = if controls.previous.contains(x, y) {
                    Some(MediaControl::Previous)
                } else if controls.play.contains(x, y) {
                    Some(MediaControl::PlayPause)
                } else if controls.next.contains(x, y) {
                    Some(MediaControl::Next)
                } else {
                    None
                };
                if let Some(action) = action
                    && self.focus_order().contains(&Focus::Media(action))
                {
                    self.focus(Focus::Media(action));
                    self.activate();
                    let _ = self.redraw_all();
                }
            }
        }
    }
}

impl ShmHandler for Lock {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Lock {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

impl Dispatch<WpFractionalScaleV1, ()> for Lock {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let mut changed = false;
            for output in &mut state.surfaces {
                changed |= output.scene.set_preferred_scale(scale);
            }
            if changed {
                let _ = state.redraw_all();
            }
        }
    }
}

delegate_noop!(Lock: ignore WpFractionalScaleManagerV1);
delegate_noop!(Lock: ignore WpViewporter);
delegate_noop!(Lock: ignore WpViewport);
delegate_noop!(Lock: ignore WpCursorShapeManagerV1);
delegate_noop!(Lock: ignore WpCursorShapeDeviceV1);

delegate_compositor!(Lock);
delegate_output!(Lock);
delegate_seat!(Lock);
delegate_keyboard!(Lock);
delegate_pointer!(Lock);
delegate_shm!(Lock);
delegate_session_lock!(Lock);
delegate_registry!(Lock);

impl Lock {
    fn handle_key(&mut self, event: KeyEvent) {
        if self.chooser.pending.is_some() || self.unlocking_at.is_some() || self.unlocked {
            return;
        }
        self.caret_epoch = Instant::now();
        self.chooser.interacted = true;
        let key = event.keysym;
        if self.chooser.empty() {
            if self.chooser.back
                && matches!(key, Keysym::Escape | Keysym::Return | Keysym::KP_Enter)
            {
                self.choose(Focus::Handoff);
                let _ = self.redraw_all();
            }
            return;
        }
        if let Focus::Account(i) = self.focus
            && matches!(
                key,
                Keysym::Home | Keysym::End | Keysym::Left | Keysym::Right
            )
        {
            self.focus(Focus::Account(self.chooser.navigate(i, key)));
            let _ = self.redraw_all();
            return;
        }
        if key == Keysym::Escape && self.chooser.back {
            self.focus(Focus::Handoff);
            self.activate();
            let _ = self.redraw_all();
            return;
        }
        if self.power.confirming() {
            match key {
                Keysym::Tab
                | Keysym::ISO_Left_Tab
                | Keysym::Left
                | Keysym::Right
                | Keysym::Up
                | Keysym::Down => self.power.toggle_focus(),
                Keysym::Home => self.power.focus_target(false),
                Keysym::End => self.power.focus_target(true),
                Keysym::Escape => {
                    self.power.cancel();
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => self.power.confirm(),
                _ => return,
            }
        } else {
            match key {
                Keysym::Return | Keysym::KP_Enter => self.activate(),
                Keysym::space if self.focus != Focus::Password => self.activate(),
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let backwards = self.modifiers.shift || key == Keysym::ISO_Left_Tab;
                    self.move_focus(if backwards { -1 } else { 1 });
                }
                Keysym::Left | Keysym::Up | Keysym::Right | Keysym::Down
                    if self.focus != Focus::Password =>
                {
                    self.move_focus(if matches!(key, Keysym::Left | Keysym::Up) {
                        -1
                    } else {
                        1
                    });
                }
                Keysym::Home | Keysym::End if self.focus != Focus::Password => {
                    let order = self.focus_order();
                    self.focus(if key == Keysym::Home {
                        order[0]
                    } else {
                        order[order.len() - 1]
                    });
                }
                Keysym::BackSpace if self.focus == Focus::Password => {
                    if self.password.pop().is_none() {
                        return;
                    }
                    self.error.clear();
                }
                Keysym::Escape => {
                    self.power.cancel();
                    if self.focus == Focus::Password {
                        self.password.zeroize();
                        self.error.clear();
                    }
                    self.focus(Focus::Password);
                }
                _ if self.focus == Focus::Password => {
                    let Some(text) = event
                        .utf8
                        .filter(|text| !text.is_empty() && text.chars().all(|c| !c.is_control()))
                    else {
                        return;
                    };
                    self.password.push_str(&text);
                    self.error.clear();
                }
                _ => return,
            }
        }
        let _ = self.redraw_all();
    }
}
