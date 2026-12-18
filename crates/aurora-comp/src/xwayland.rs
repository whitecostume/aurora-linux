//! XWayland integration.
//!
//! X11 applications all live inside one XWayland server. Smithay splits the
//! job in two:
//!
//! * [`XWayland::spawn`] starts the server and yields a privileged X11
//!   connection once it is ready.
//! * [`X11Wm::start_wm`] acts as the X11 window manager. It needs a running
//!   calloop event loop and turns X11 windows into Wayland surfaces.
//!
//! Aurora's compositor drives frames from three hand-written backend loops
//! rather than one calloop loop, so this module owns a *separate* calloop
//! `EventLoop<App>` that the frame loop pumps once per frame
//! ([`X11State::dispatch`]). That keeps X11 window state on the compositor
//! thread — `xwayland-shell` surface association happens through the
//! compositor's own Wayland dispatch — while X11 protocol events are serviced
//! by the nested loop.
//!
//! `App` implements [`XwmHandler`] and [`XWaylandShellHandler`]; those impls
//! live in `main.rs` next to the other protocol handlers.

use std::{process::Stdio, time::Duration};

use anyhow::{Context, Result};
use smithay::{
    reexports::{calloop::EventLoop, wayland_server::DisplayHandle},
    xwayland::{XWayland, XWaylandEvent},
};
use tracing::warn;

use crate::App;

/// The compositor's X11 side: a dedicated calloop loop plus the X11 WM.
pub struct X11State {
    event_loop: EventLoop<'static, App>,
    display: u32,
    started: std::time::Instant,
    ready: bool,
    /// The nested loop's handle, installed into `App` so `start_wm` can run
    /// from the Ready callback.
    loop_handle: smithay::reexports::calloop::LoopHandle<'static, App>,
    /// XWayland's Wayland client, handed to `start_wm`.
    client: smithay::reexports::wayland_server::Client,
}

impl X11State {
    pub fn wake_fd(&self) -> std::io::Result<std::os::fd::OwnedFd> {
        use std::os::fd::AsFd;
        self.event_loop.as_fd().try_clone_to_owned()
    }

    /// Spawn XWayland and prepare the X11 WM.
    ///
    /// The `xwayland-shell` global must already be registered on
    /// `display_handle` (see `setup_session`) and `wayland_socket` must be the
    /// compositor's listening socket name so XWayland can connect back.
    pub fn start(
        display_handle: &DisplayHandle,
        wayland_socket: &str,
        display: Option<u32>,
    ) -> Result<Self> {
        let event_loop: EventLoop<'static, App> =
            EventLoop::try_new().context("creating the X11 event loop")?;
        let loop_handle = event_loop.handle();

        // XWayland connects back to the compositor as a normal Wayland client.
        let (xwayland, client) = XWayland::spawn(
            display_handle,
            display,
            [("WAYLAND_DISPLAY", wayland_socket)],
            false,
            Stdio::null(),
            Stdio::null(),
            |_| {},
        )
        .context("spawning XWayland (is `Xwayland` on PATH?)")?;

        // Forward XWayland lifecycle events into the loop.
        let (tx, rx) = calloop::channel::channel::<XWaylandEvent>();
        loop_handle
            .insert_source(xwayland, move |event, _, _state| {
                let _ = tx.send(event);
            })
            .map_err(|err| anyhow::anyhow!("registering the XWayland source: {err}"))?;
        loop_handle
            .insert_source(rx, |event, _, state| {
                let calloop::channel::Event::Msg(event) = event else {
                    return;
                };
                state.handle_x11_event(event);
            })
            .map_err(|err| anyhow::anyhow!("registering the XWayland event channel: {err}"))?;

        Ok(Self {
            event_loop,
            ready: false,
            display: display.unwrap_or(0),
            started: std::time::Instant::now(),
            loop_handle,
            client,
        })
    }

    /// Pump X11 protocol events. Called once per frame from every backend.
    pub fn dispatch(&mut self, state: &mut App) {
        if let Err(err) = self.event_loop.dispatch(Duration::ZERO, state) {
            warn!(%err, "dispatching the X11 event loop failed");
        }
        if !self.ready && state.x11_wm_ready() {
            // The WM lives on `App`; mirror readiness so the timeout below
            // stops firing.
            self.ready = true;
        }
        if !self.ready && self.started.elapsed() > Duration::from_secs(10) {
            warn!("XWayland has not become ready yet");
            self.started = std::time::Instant::now();
        }
    }

    /// Install the loop handle and XWayland client into the compositor so the
    /// Ready callback can start the X11 WM.
    pub fn install(&self, state: &mut App) {
        state.set_x11_loop(self.loop_handle.clone(), self.client.clone());
    }

    /// The X display number, for launching X11 clients.
    #[allow(dead_code)]
    pub fn display(&self) -> u32 {
        self.display
    }

    /// True once the X11 WM is running.
    #[allow(dead_code)]
    pub fn is_ready(&self) -> bool {
        self.ready
    }
}

/// The system desktop launcher opts in explicitly. Nested and headless
/// compositor runs must not replace the host desktop's activation environment.
pub fn publish_session_display(display: u32) {
    let Some(path) = std::env::var_os("AURORA_XWAYLAND_DISPLAY_FILE").map(std::path::PathBuf::from)
    else {
        return;
    };
    std::thread::spawn(move || {
        let display = format!(":{display}");
        let status = std::process::Command::new("dbus-update-activation-environment")
            .args(["--systemd", "DISPLAY"])
            .env("DISPLAY", &display)
            .status();
        if !matches!(status, Ok(status) if status.success()) {
            warn!(
                ?status,
                "publishing XWayland DISPLAY to the user session failed"
            );
        }
        let temporary = path.with_extension("new");
        if let Err(error) =
            std::fs::write(&temporary, display).and_then(|()| std::fs::rename(&temporary, &path))
        {
            warn!(%error, "writing the XWayland display marker failed");
        }
    });
}
