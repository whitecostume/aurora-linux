//! Trusted test input method for Aurora.
//!
//! It binds `zwp_input_method_manager_v2` (only visible to the trusted
//! `aurora-ime` executable), grabs the keyboard when a text field activates,
//! renders a candidate popup surface and turns two key presses into a preedit
//! plus a committed string. The real image uses fcitx5; this binary exercises
//! the compositor protocol path deterministically in CI.

use std::{
    fs::File,
    io,
    os::fd::{AsFd, FromRawFd, OwnedFd},
    path::PathBuf,
};

use anyhow::{Context, Result, bail};
use clap::Parser;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::{Event as GrabEvent, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{Event as InputMethodEvent, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};

#[derive(Parser)]
#[command(name = "aurora-ime", about = "Aurora trusted test input method")]
struct Args {
    /// Hold the keyboard grab without answering (watchdog test).
    #[arg(long)]
    stall: bool,
    /// Write protocol milestones here for tests.
    #[arg(long)]
    log: Option<PathBuf>,
}

const POPUP_WIDTH: u32 = 220;
const POPUP_HEIGHT: u32 = 52;

fn main() -> Result<()> {
    let args = Args::parse();
    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init(&conn).context("reading globals")?;
    let qh = queue.handle();

    // This fails with `NoGlobal` for any binary that is not trusted by the
    // compositor, which is exactly what the negative trust test checks.
    let manager: ZwpInputMethodManagerV2 = match globals.bind(&qh, 1..=1, ()) {
        Ok(manager) => manager,
        Err(err) => {
            bail!("input method manager unavailable ({err}); refusing to run");
        }
    };
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).context("wl_seat")?;
    let compositor: wl_compositor::WlCompositor =
        globals.bind(&qh, 4..=6, ()).context("wl_compositor")?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).context("wl_shm")?;

    let input_method = manager.get_input_method(&seat, &qh, ());
    let popup_surface = compositor.create_surface(&qh, ());
    let popup = input_method.get_input_popup_surface(&popup_surface, &qh, ());
    let buffer = popup_buffer(&shm, &qh)?;
    popup_surface.attach(Some(&buffer), 0, 0);
    popup_surface.damage(0, 0, POPUP_WIDTH as i32, POPUP_HEIGHT as i32);
    popup_surface.commit();

    let mut app = App {
        input_method,
        keyboard: None,
        _popup: popup,
        _popup_surface: popup_surface,
        _popup_buffer: buffer,
        presses: 0,
        stall: args.stall,
        serial: 0,
        log: args.log,
    };
    app.note("ready");
    loop {
        queue
            .blocking_dispatch(&mut app)
            .context("dispatching Wayland events")?;
    }
}

struct App {
    input_method: ZwpInputMethodV2,
    keyboard: Option<ZwpInputMethodKeyboardGrabV2>,
    _popup: ZwpInputPopupSurfaceV2,
    _popup_surface: wl_surface::WlSurface,
    _popup_buffer: wl_buffer::WlBuffer,
    presses: u32,
    stall: bool,
    serial: u32,
    log: Option<PathBuf>,
}

impl App {
    fn note(&self, message: &str) {
        eprintln!("aurora-ime: {message}");
        if let Some(path) = &self.log {
            use std::io::Write as _;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(file, "{message}");
            }
        }
    }
}

fn popup_buffer(shm: &wl_shm::WlShm, qh: &QueueHandle<App>) -> Result<wl_buffer::WlBuffer> {
    let stride = POPUP_WIDTH * 4;
    let size = (stride * POPUP_HEIGHT) as usize;
    let fd = memfd(size)?;
    let mut bytes = Vec::with_capacity(size);
    for y in 0..POPUP_HEIGHT {
        for x in 0..POPUP_WIDTH {
            let border = x < 2 || y < 2 || x + 2 >= POPUP_WIDTH || y + 2 >= POPUP_HEIGHT;
            let pixel: u32 = if border { 0xFF20C060 } else { 0xFF00E676 };
            bytes.extend_from_slice(&pixel.to_ne_bytes());
        }
    }
    let mut file = File::from(fd);
    {
        use std::io::Write as _;
        file.write_all(&bytes)?;
        file.sync_all().ok();
    }
    let fd: OwnedFd = file.into();
    let pool = shm.create_pool(fd.as_fd(), size as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        POPUP_WIDTH as i32,
        POPUP_HEIGHT as i32,
        stride as i32,
        wl_shm::Format::Argb8888,
        qh,
        (),
    );
    pool.destroy();
    Ok(buffer)
}

fn memfd(size: usize) -> Result<OwnedFd> {
    let name = b"aurora-ime-popup\0";
    let fd = unsafe { libc::memfd_create(name.as_ptr().cast(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error()).context("memfd_create");
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    File::from(fd.try_clone()?)
        .set_len(size as u64)
        .context("sizing popup buffer")?;
    Ok(fd)
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        _state: &mut App,
        _proxy: &wl_registry::WlRegistry,
        _event: <wl_registry::WlRegistry as Proxy>::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<App>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for App {
    fn event(
        state: &mut App,
        proxy: &ZwpInputMethodV2,
        event: InputMethodEvent,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<App>,
    ) {
        match event {
            InputMethodEvent::Activate => {
                state.note("activate");
                if state.keyboard.is_none() {
                    state.keyboard = Some(proxy.grab_keyboard(qh, ()));
                }
            }
            InputMethodEvent::Deactivate => state.note("deactivate"),
            InputMethodEvent::Done => state.serial = state.serial.wrapping_add(1),
            InputMethodEvent::Unavailable => state.note("unavailable"),
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for App {
    fn event(
        state: &mut App,
        _proxy: &ZwpInputMethodKeyboardGrabV2,
        event: GrabEvent,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<App>,
    ) {
        if let GrabEvent::Key {
            key,
            state: wayland_client::WEnum::Value(key_state),
            ..
        } = event
            && key_state == wl_keyboard::KeyState::Pressed
        {
            if state.stall {
                state.note("stalled");
                return;
            }
            let index = state.presses;
            state.presses += 1;
            if index == 0 {
                state.note(&format!("key {key}: preedit"));
                state.input_method.set_preedit_string("ni".into(), 2, 2);
                let serial = state.serial;
                state.input_method.commit(serial);
            } else if index == 1 {
                state.note("key: commit");
                state.input_method.commit_string("你好".into());
                state.input_method.set_preedit_string(String::new(), -1, -1);
                let serial = state.serial;
                state.input_method.commit(serial);
            } else {
                state.input_method.set_preedit_string(String::new(), -1, -1);
                state.input_method.commit(state.serial);
            }
        }
    }
}

macro_rules! ignore_events {
    ($iface:ty) => {
        impl Dispatch<$iface, ()> for App {
            fn event(
                _state: &mut App,
                _proxy: &$iface,
                _event: <$iface as Proxy>::Event,
                _data: &(),
                _conn: &Connection,
                _qh: &QueueHandle<App>,
            ) {
            }
        }
    };
}

ignore_events!(ZwpInputMethodManagerV2);
ignore_events!(ZwpInputPopupSurfaceV2);
ignore_events!(wl_seat::WlSeat);
ignore_events!(wl_compositor::WlCompositor);
ignore_events!(wl_shm::WlShm);
ignore_events!(wl_shm_pool::WlShmPool);
ignore_events!(wl_buffer::WlBuffer);
ignore_events!(wl_surface::WlSurface);
