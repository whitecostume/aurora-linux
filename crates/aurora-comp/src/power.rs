//! Session power policy, logind `PrepareForSleep` handling, and sleep
//! inhibitors for the compositor.
//!
//! Keeping power orchestration here avoids blocking the DRM loop on system-bus
//! signals while ensuring two invariants:
//! - Before kernel suspend (`PrepareForSleep(true)`), hold a logind `delay`
//!   inhibitor long enough for `aurora-lock` to present a cleared lock frame
//!   (bounded so a missing or slow lock client never stalls suspend).
//! - On resume (`PrepareForSleep(false)`), re-arm the delay inhibitor, unblank
//!   the display, reset idle timers, and flush/reset DRM scanout buffers so the
//!   session always comes back cleanly.

use std::{
    os::fd::{AsFd, OwnedFd},
    process::{Child, Command},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use aurora_common::power::PowerSettings;
use rustix::event::{EventfdFlags, eventfd};
use tracing::{debug, info, warn};

use crate::{App, Backend};

const LOGIND_DEST: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";
const SLEEP_MATCH_RULE: &str = "type='signal',sender='org.freedesktop.login1',\
    interface='org.freedesktop.login1.Manager',member='PrepareForSleep',\
    path='/org/freedesktop/login1'";
const SLEEP_LOCK_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SleepEvent {
    BeforeSleep,
    AfterSleep,
}

struct SleepMonitor {
    rx: mpsc::Receiver<SleepEvent>,
    wake_fd: OwnedFd,
    delay_fd: Arc<Mutex<Option<OwnedFd>>>,
}

impl SleepMonitor {
    fn start() -> Option<Self> {
        let wake_fd = match eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK) {
            Ok(fd) => fd,
            Err(err) => {
                warn!(%err, "creating sleep monitor eventfd failed");
                return None;
            }
        };
        let thread_wake = match wake_fd.as_fd().try_clone_to_owned() {
            Ok(fd) => fd,
            Err(err) => {
                warn!(%err, "duplicating sleep monitor eventfd failed");
                return None;
            }
        };
        let (tx, rx) = mpsc::channel();
        let delay_fd = Arc::new(Mutex::new(None));
        let thread_delay = Arc::clone(&delay_fd);
        let spawned = thread::Builder::new()
            .name("aurora-sleep-monitor".to_string())
            .spawn(move || run_sleep_monitor(tx, thread_wake, thread_delay));
        if let Err(err) = spawned {
            warn!(%err, "spawning sleep monitor thread failed");
            return None;
        }
        Some(Self {
            rx,
            wake_fd,
            delay_fd,
        })
    }

    fn wake_fd(&self) -> std::io::Result<OwnedFd> {
        self.wake_fd.as_fd().try_clone_to_owned()
    }

    fn drain_wake(&self) {
        let mut buf = [0u8; 8];
        loop {
            match rustix::io::read(&self.wake_fd, &mut buf) {
                Ok(_) => continue,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            }
        }
    }

    fn release_delay_inhibitor(&self) {
        if let Ok(mut guard) = self.delay_fd.lock()
            && guard.take().is_some()
        {
            debug!("released logind sleep delay inhibitor");
        }
    }
}

pub(super) struct PowerRuntime {
    can_suspend: bool,
    last_suspend_at: Option<Instant>,
    sleep_inhibitor: Option<OwnedFd>,
    inhibitor_retry_at: Option<Instant>,
    suspend_requested: bool,
    auto_suspend_client: Option<Child>,
    sleep_monitor: Option<SleepMonitor>,
    sleep_lock_deadline: Option<Instant>,
}

impl PowerRuntime {
    pub(super) fn new(backend: Backend) -> Self {
        let can_suspend = aurora_common::power::can_suspend();
        // Headless tests must not connect to the host's real logind session or
        // hold host sleep inhibitors.
        let sleep_monitor = (!matches!(backend, Backend::Headless))
            .then(SleepMonitor::start)
            .flatten();
        info!(can_suspend, "initialized compositor power runtime");
        Self {
            can_suspend,
            last_suspend_at: None,
            sleep_inhibitor: None,
            inhibitor_retry_at: None,
            suspend_requested: false,
            auto_suspend_client: None,
            sleep_monitor,
            sleep_lock_deadline: None,
        }
    }

    pub(super) fn can_suspend(&self) -> bool {
        self.can_suspend
    }

    pub(super) fn wake_fd(&self) -> Option<OwnedFd> {
        self.sleep_monitor
            .as_ref()
            .and_then(|monitor| monitor.wake_fd().ok())
    }

    pub(super) fn next_deadline(
        &self,
        last_input_at: Instant,
        display_blanked: bool,
        settings: &PowerSettings,
    ) -> Option<Instant> {
        let mut deadline = self.inhibitor_retry_at;
        let mut push = |at: Instant| deadline = Some(deadline.map_or(at, |d| d.min(at)));
        if let Some(at) = self.sleep_lock_deadline {
            push(at);
        }
        if !self.suspend_requested {
            if !display_blanked && settings.blank_minutes() != 0 {
                push(last_input_at + Duration::from_secs(u64::from(settings.blank_minutes()) * 60));
            }
            if self.can_suspend && !settings.inhibit && settings.suspend_minutes() != 0 {
                push(
                    last_input_at + Duration::from_secs(u64::from(settings.suspend_minutes()) * 60),
                );
            }
        }
        deadline
    }
}

fn signal_eventfd(fd: &OwnedFd) {
    let bytes = 1u64.to_ne_bytes();
    let _ = rustix::io::write(fd, &bytes);
}

fn run_sleep_monitor(
    tx: mpsc::Sender<SleepEvent>,
    wake_fd: OwnedFd,
    delay_fd: Arc<Mutex<Option<OwnedFd>>>,
) {
    let Ok(connection) = zbus::blocking::Connection::system() else {
        debug!("system bus unavailable; PrepareForSleep monitor disabled");
        return;
    };
    if let Ok(fd) = take_sleep_delay_inhibitor(&connection)
        && let Ok(mut guard) = delay_fd.lock()
    {
        *guard = Some(fd);
    }
    if let Err(err) = connection.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "AddMatch",
        &(SLEEP_MATCH_RULE,),
    ) {
        debug!(%err, "could not subscribe to logind PrepareForSleep");
        return;
    }
    for message in zbus::blocking::MessageIterator::from(&connection) {
        let Ok(message) = message else {
            break;
        };
        if message.message_type() != zbus::message::Type::Signal {
            continue;
        }
        let header = message.header();
        if header.interface().map(|i| i.as_str()) != Some(LOGIND_MANAGER)
            || header.member().map(|m| m.as_str()) != Some("PrepareForSleep")
        {
            continue;
        }
        let Ok(going_to_sleep) = message.body().deserialize::<bool>() else {
            continue;
        };
        let event = if going_to_sleep {
            SleepEvent::BeforeSleep
        } else {
            if let Ok(fd) = take_sleep_delay_inhibitor(&connection)
                && let Ok(mut guard) = delay_fd.lock()
            {
                *guard = Some(fd);
            }
            SleepEvent::AfterSleep
        };
        if tx.send(event).is_err() {
            break;
        }
        signal_eventfd(&wake_fd);
    }
}

fn take_sleep_delay_inhibitor(connection: &zbus::blocking::Connection) -> Result<OwnedFd> {
    let reply = connection
        .call_method(
            Some(LOGIND_DEST),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "Inhibit",
            &("sleep", "Aurora", "Lock the session before sleep", "delay"),
        )
        .context("calling logind sleep delay Inhibit")?;
    let body = reply.body();
    let fd: zbus::zvariant::Fd<'_> = body.deserialize().context("decoding sleep delay fd")?;
    OwnedFd::try_from(fd).context("taking ownership of sleep delay fd")
}

/// Take a logind "idle" inhibitor.
///
/// `org.freedesktop.login1.Manager.Inhibit` returns a pipe fd; the inhibit is
/// held for as long as the fd is open, so the compositor keeps the returned
/// stream and dropping it releases the inhibit.
fn take_sleep_inhibitor() -> Result<OwnedFd> {
    let connection = zbus::blocking::Connection::system()
        .context("connecting to the system bus for the sleep inhibitor")?;
    let reply = connection
        .call_method(
            Some(LOGIND_DEST),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "Inhibit",
            &(
                "idle",
                "Aurora",
                "Prevent sleep was turned on in Settings",
                "block",
            ),
        )
        .context("calling logind Inhibit")?;
    let body = reply.body();
    let fd: zbus::zvariant::Fd<'_> = body.deserialize().context("decoding the inhibitor fd")?;
    OwnedFd::try_from(fd).context("taking ownership of the inhibitor fd")
}

/// Effective idle policy once machine suspend capability is applied.
///
/// When suspend is unavailable (for example in a VirtualBox guest with
/// `AllowSuspend=no`), idle suspend is suppressed while display blanking keeps
/// working normally.
fn effective_power_policy(settings: &PowerSettings, can_suspend: bool) -> PowerSettings {
    let mut effective = settings.clone();
    if !can_suspend {
        effective.suspend_minutes = 0;
    }
    effective
}

impl App {
    pub(super) fn can_suspend(&self) -> bool {
        self.power.can_suspend()
    }

    pub(super) fn sleep_wake_fd(&self) -> Option<OwnedFd> {
        self.power.wake_fd()
    }

    pub(super) fn poll_sleep_events(&mut self) {
        let mut events = Vec::new();
        if let Some(monitor) = self.power.sleep_monitor.as_ref() {
            monitor.drain_wake();
            while let Ok(event) = monitor.rx.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            self.handle_sleep_event(event);
        }
        self.advance_sleep_lock();
        if let Some(result) = self.power.auto_suspend_client.as_mut().map(Child::try_wait) {
            match result {
                Ok(None) => {}
                Ok(Some(status)) => {
                    self.power.auto_suspend_client = None;
                    if !status.success() {
                        warn!(?status, "automatic suspend helper exited with an error");
                    }
                }
                Err(err) => {
                    self.power.auto_suspend_client = None;
                    warn!(%err, "waiting for automatic suspend helper failed");
                }
            }
        }
    }

    pub(super) fn handle_sleep_event(&mut self, event: SleepEvent) {
        match event {
            SleepEvent::BeforeSleep => {
                info!("logind PrepareForSleep(true): preparing session for sleep");
                let greeter = self
                    .drm
                    .try_borrow()
                    .is_ok_and(|drm| drm.as_ref().is_some_and(|r| r.is_greeter()));
                if !self.locked && !self.installer_kiosk && !greeter {
                    self.request_session_lock();
                    if self.locked || self.lock_client.is_some() {
                        self.power.sleep_lock_deadline = Some(Instant::now() + SLEEP_LOCK_TIMEOUT);
                        self.advance_sleep_lock();
                        return;
                    }
                }
                self.release_sleep_delay_inhibitor();
            }
            SleepEvent::AfterSleep => {
                info!("logind PrepareForSleep(false): waking session after sleep");
                self.power.sleep_lock_deadline = None;
                self.last_tick = Instant::now();
                self.power.last_suspend_at = Some(Instant::now());
                self.unblank_display();
                self.note_scene_change();
                let active = self
                    .drm
                    .borrow_mut()
                    .as_mut()
                    .is_some_and(|r| r.resume_from_sleep());
                if active {
                    self.drm_try_render("after sleep resume");
                }
            }
        }
    }

    fn advance_sleep_lock(&mut self) {
        let Some(deadline) = self.power.sleep_lock_deadline else {
            return;
        };
        let lock_confirmed = self.locked && self.pending_lock_confirmation.is_none();
        let lock_aborted = !self.locked && self.lock_client.is_none();
        let timed_out = Instant::now() >= deadline;
        if lock_confirmed || lock_aborted || timed_out {
            if timed_out && !lock_confirmed {
                warn!("session lock did not confirm before sleep timeout; releasing inhibitor");
            }
            self.power.sleep_lock_deadline = None;
            self.release_sleep_delay_inhibitor();
        }
    }

    fn release_sleep_delay_inhibitor(&mut self) {
        if let Some(monitor) = self.power.sleep_monitor.as_ref() {
            monitor.release_delay_inhibitor();
        }
    }

    /// Evaluate the idle policy and act on it.
    ///
    /// Runs from the animation tick, which every backend drives at least once
    /// per frame. Blanking clears the display to black; the wake path is an
    /// input event or `PrepareForSleep(false)`, which resets `last_input_at`
    /// and clears the flag.
    pub(super) fn tick_power(&mut self, now: Instant) {
        self.poll_sleep_events();
        if self.compat.has_active_idle_inhibitor() {
            self.last_input_at = now;
            return;
        }
        let idle = now
            .saturating_duration_since(self.last_input_at)
            .as_secs_f64();
        let settings = effective_power_policy(&self.settings.power, self.power.can_suspend);
        self.sync_sleep_inhibitor(settings.inhibit && self.power.can_suspend);
        match aurora_common::power::idle_action(idle, &settings) {
            aurora_common::power::IdleAction::Nothing => {}
            aurora_common::power::IdleAction::Blank => {
                if !self.display_blanked {
                    info!(idle_seconds = idle, "blanking the display after idling");
                    self.display_blanked = true;
                    self.pointer_visible = false;
                    self.note_session_change();
                }
            }
            aurora_common::power::IdleAction::Suspend => {
                if !self.power.suspend_requested {
                    self.power.suspend_requested = true;
                    info!(idle_seconds = idle, "requesting suspend after idling");
                    self.request_auto_suspend();
                }
            }
        }
    }

    /// Turn the display back on. Called from the input paths and resume hooks.
    pub(super) fn unblank_display(&mut self) {
        if self.display_blanked {
            info!("waking the display");
            self.display_blanked = false;
            self.pointer_visible = true;
            self.note_session_change();
        }
        self.last_input_at = Instant::now();
        self.power.suspend_requested = false;
    }

    pub(super) fn note_waking_input(&mut self) {
        self.note_input();
        self.unblank_display();
    }

    /// Ask logind to suspend, as a separate process so a hung bus cannot take
    /// the compositor with it. Rate-limited: a call that fails silently would
    /// otherwise repeat every frame.
    pub(super) fn request_auto_suspend(&mut self) {
        if !self.power.can_suspend
            || self.settings.power.inhibit
            || self.power.auto_suspend_client.is_some()
        {
            return;
        }
        let now = Instant::now();
        if self
            .power
            .last_suspend_at
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(60))
        {
            return;
        }
        self.power.last_suspend_at = Some(now);
        let binary = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-power")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from("aurora-power"));
        match Command::new(binary).arg("sleep").spawn() {
            Ok(child) => self.power.auto_suspend_client = Some(child),
            Err(err) => warn!(%err, "could not start aurora-power sleep"),
        }
    }

    /// Hold or release a logind "idle" inhibitor.
    pub(super) fn sync_sleep_inhibitor(&mut self, wanted: bool) {
        if !wanted {
            self.power.inhibitor_retry_at = None;
        }
        if wanted && self.power.sleep_inhibitor.is_none() {
            // A missing system bus otherwise causes a blocking connection
            // attempt and a warning for every animation tick.
            if self
                .power
                .inhibitor_retry_at
                .is_some_and(|time| Instant::now() < time)
            {
                return;
            }
            match take_sleep_inhibitor() {
                Ok(stream) => {
                    self.power.inhibitor_retry_at = None;
                    info!("holding a sleep inhibitor");
                    self.power.sleep_inhibitor = Some(stream);
                }
                Err(err) => {
                    self.power.inhibitor_retry_at = Some(Instant::now() + Duration::from_secs(5));
                    warn!(%err, "could not take a sleep inhibitor");
                }
            }
        } else if !wanted && self.power.sleep_inhibitor.take().is_some() {
            info!("released the sleep inhibitor");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::power::{IdleAction, idle_action};

    #[test]
    fn disabling_suspend_suppresses_auto_suspend_but_keeps_blanking() {
        let settings = PowerSettings {
            blank_minutes: 10,
            suspend_minutes: 30,
            inhibit: false,
            ..PowerSettings::default()
        };
        let effective = effective_power_policy(&settings, false);
        assert_eq!(idle_action(9.0 * 60.0, &effective), IdleAction::Nothing);
        assert_eq!(idle_action(10.0 * 60.0, &effective), IdleAction::Blank);
        assert_eq!(idle_action(45.0 * 60.0, &effective), IdleAction::Blank);
    }

    #[test]
    fn next_deadline_omits_suspend_when_suspend_is_unavailable() {
        let start = Instant::now();
        let settings = PowerSettings {
            blank_minutes: 10,
            suspend_minutes: 30,
            inhibit: false,
            ..PowerSettings::default()
        };
        let runtime = PowerRuntime {
            can_suspend: false,
            last_suspend_at: None,
            sleep_inhibitor: None,
            inhibitor_retry_at: None,
            suspend_requested: false,
            auto_suspend_client: None,
            sleep_monitor: None,
            sleep_lock_deadline: None,
        };
        assert_eq!(
            runtime.next_deadline(start, false, &settings),
            Some(start + Duration::from_secs(10 * 60))
        );
        assert_eq!(runtime.next_deadline(start, true, &settings), None);
    }
}
