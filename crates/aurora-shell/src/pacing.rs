//! The mapped ribbon clocks shell animations. Keep a bounded fallback for
//! compositors that withhold callbacks on an occluded or detached surface.
use super::*;
use aurora_common::wake;
use smithay_client_toolkit::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};
use std::os::fd::OwnedFd;

pub(super) struct Pacing {
    pub peers: wake::Peers,
    pub pending: Option<(wl_surface::WlSurface, Instant)>,
    pub data: aurora_common::settings::data::Watch,
    settings: Option<OwnedFd>,
    settings_dirty: bool,
    ime_runtime: Option<OwnedFd>,
    ime_dirty: bool,
    apps: Option<OwnedFd>,
    pub apps_dirty: bool,
    retry: Instant,
}

const FALLBACK: Duration = Duration::from_millis(100);

impl Pacing {
    pub fn new(event_loop: &EventLoop<Shell>) -> Result<Self> {
        let peers = wake::Peers::new()?;
        event_loop
            .handle()
            .insert_source(
                Generic::new(peers.source()?, Interest::READ, Mode::Level),
                |_, _, _| Ok(PostAction::Continue),
            )
            .map_err(|err| anyhow::anyhow!("watching shell fds: {err}"))?;
        let settings = wake::settings()
            .ok()
            .filter(|fd| peers.register(fd).is_ok());
        let data = aurora_common::settings::data::Watch::new(&["calendar.json", "launches.json"]);
        if let Some(fd) = data.source() {
            peers.register(fd)?;
        }
        let ime_runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .and_then(|dir| wake::directories([std::path::PathBuf::from(dir)]).ok())
            .filter(|fd| peers.register(fd).is_ok());
        let apps = watch_apps(&peers);
        Ok(Self {
            data,
            peers,
            pending: None,
            settings,
            settings_dirty: true,
            ime_runtime,
            ime_dirty: true,
            apps,
            apps_dirty: true,
            retry: Instant::now(),
        })
    }
    pub fn drain(&mut self) -> Result<()> {
        self.peers.drain()?;
        if let Some(fd) = &self.settings {
            self.settings_dirty |= wake::drain_changes(fd)?;
        }
        if let Some(fd) = &self.ime_runtime {
            self.ime_dirty |= wake::drain_changes(fd)?;
        }
        let retry = Instant::now() >= self.retry && self.apps.is_none();
        if retry
            || self
                .apps
                .as_ref()
                .is_some_and(|fd| wake::drain_changes(fd).unwrap_or(true))
        {
            // Replace the watch set after installation creates a previously
            // missing XDG directory, including nested menu directories.
            self.apps = watch_apps(&self.peers);
            self.apps_dirty = true;
            self.retry = Instant::now() + Duration::from_secs(2);
        }
        Ok(())
    }
    pub fn settings_changed(&mut self) -> bool {
        self.settings.is_none() || std::mem::take(&mut self.settings_dirty)
    }
    pub fn ime_status_changed(&mut self) -> bool {
        self.ime_runtime.is_none() || std::mem::take(&mut self.ime_dirty)
    }
    pub fn waiting(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, time)| time.elapsed() < FALLBACK)
    }
}

fn watch_apps(peers: &wake::Peers) -> Option<OwnedFd> {
    let mut paths = aurora_apps::application_dirs();
    let mut index = 0;
    while index < paths.len() {
        if let Ok(children) = std::fs::read_dir(&paths[index]) {
            paths.extend(
                children
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|ty| ty.is_dir()))
                    .map(|entry| entry.path()),
            );
        }
        index += 1;
    }
    paths.extend(aurora_apps::appimage_dir());
    // Desktop shortcuts are only scanned one directory deep.
    paths.extend(aurora_apps::steam::watch_paths());
    let fd = wake::directories(paths).ok()?;
    peers.register(&fd).ok()?;
    Some(fd)
}

impl Shell {
    pub(super) fn next_dispatch(&mut self, animating: bool, qh: &QueueHandle<Self>) -> Duration {
        if animating && let Some(ribbon) = self.ribbons.first() {
            let surface = ribbon.surface.wl_surface();
            if !self.pacing.waiting()
                || !self
                    .pacing
                    .pending
                    .as_ref()
                    .is_some_and(|(s, _)| s == surface)
            {
                surface.frame(qh, surface.clone());
                surface.commit();
                self.pacing.pending = Some((surface.clone(), Instant::now()));
            }
        }
        if self.ai.run.as_ref().is_some_and(|r| !r.background)
            || (animating && self.ribbons.is_empty())
        {
            return Duration::from_millis(16);
        }
        if animating
            || self.socket.is_none()
            || !self.socket_tx.is_empty()
            || self.pacing.settings.is_none()
            || self.pacing.apps.is_none()
            || !self.toasts.is_empty()
            || self.osd.is_some()
            || self.session_menu.is_some()
            || self
                .fullscreen_outputs
                .values()
                .any(|output| output.chip.as_ref().is_some_and(|chip| chip.summoned))
            || self
                .docks
                .iter()
                .any(|dock| dock.reveal_at.is_some_and(|at| at > Instant::now()))
            || self
                .ribbons
                .iter()
                .any(|ribbon| ribbon.reveal_at.is_some_and(|at| at > Instant::now()))
        {
            return FALLBACK;
        }
        // %H:%M in the ribbon only changes at the next minute boundary.
        Duration::from_millis(
            60_000 - chrono::Local::now().timestamp_millis().rem_euclid(60_000) as u64,
        )
    }
}
