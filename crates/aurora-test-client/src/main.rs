//! Deterministic Wayland test client for Aurora's compositor tests.
//!
//! It draws a solid, repeatable pattern (no fonts, no timestamps), requests
//! server-side decorations, and prints the negotiated decoration mode. Run it
//! under `aurora-comp --backend headless` and compare the resulting PNG.

use std::{env, fs::OpenOptions, io::Write, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use aurora_common::ipc::{CONTROL_SOCKET_NAME, ControlRequest, control_call};
use clap::Parser;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        DataDeviceManagerState,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{DataSourceHandler, DragSource},
    },
    delegate_compositor, delegate_data_device, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, delegate_xdg_popup, delegate_xdg_shell,
    delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
            globals::{GlobalListContents, registry_queue_init},
            protocol::{
                wl_compositor, wl_data_device, wl_data_device_manager::DndAction,
                wl_data_source::WlDataSource, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm,
                wl_subcompositor, wl_subsurface, wl_surface,
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell, XdgSurface,
            popup::{Popup, PopupConfigure, PopupHandler},
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::{
    Event as SessionLockManagerEvent, ExtSessionLockManagerV1 as SessionLockManagerV1,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape as CursorShapeV1, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{Event as FractionalScaleEvent, WpFractionalScaleV1},
};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_hold_v1::{Event as HoldEvent, ZwpPointerGestureHoldV1},
    zwp_pointer_gesture_pinch_v1::{Event as PinchEvent, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{Event as SwipeEvent, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use wayland_protocols::xdg::shell::client::xdg_positioner;
use wayland_protocols_wlr::{
    data_control::v1::client::zwlr_data_control_manager_v1::{
        Event as DataControlManagerEvent, ZwlrDataControlManagerV1,
    },
    screencopy::v1::client::zwlr_screencopy_manager_v1::{
        Event as ScreencopyManagerEvent, ZwlrScreencopyManagerV1,
    },
};

/// Aurora's private acrylic protocol, used here only to prove that an
/// ordinary client cannot bind it.
mod acrylic_protocol {
    #[allow(unused_imports, clippy::single_component_path_imports)]
    use wayland_client;
    #[allow(unused_imports)]
    use wayland_client::protocol::*;

    pub mod __interfaces {
        #[allow(unused_imports, clippy::single_component_path_imports)]
        use wayland_backend;
        #[allow(unused_imports)]
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-acrylic-v1.xml");
    }
    #[allow(unused_imports)]
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../../resources/protocols/aurora-acrylic-v1.xml");
}

use acrylic_protocol::org_aurora_acrylic_manager_v1::{
    Event as AcrylicManagerEvent, OrgAuroraAcrylicManagerV1,
};

/// Aurora's private surface animation protocol, used here only to prove that an
/// ordinary client cannot bind it.
mod anim_protocol {
    #[allow(unused_imports, clippy::single_component_path_imports)]
    use wayland_client;
    #[allow(unused_imports)]
    use wayland_client::protocol::*;

    pub mod __interfaces {
        #[allow(unused_imports, clippy::single_component_path_imports)]
        use wayland_backend;
        #[allow(unused_imports)]
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-anim-v1.xml");
    }
    #[allow(unused_imports)]
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../../resources/protocols/aurora-anim-v1.xml");
}

use anim_protocol::org_aurora_anim_manager_v1::{
    Event as AnimManagerEvent, OrgAuroraAnimManagerV1,
};

#[derive(Debug, Parser)]
#[command(name = "aurora-test-client")]
struct Args {
    /// Model a single-instance browser that consumes a forwarded activation token.
    #[arg(long)]
    activation_file: Option<PathBuf>,
    /// Base color as RRGGBB.
    #[arg(long, default_value = "3B82F6")]
    color: String,

    /// Initial width.
    #[arg(long, default_value_t = 800)]
    width: u32,

    /// Initial height.
    #[arg(long, default_value_t = 520)]
    height: u32,

    /// Request client-side decorations instead.
    #[arg(long)]
    csd: bool,
    /// Add a conspicuous outer margin outside the reported window geometry.
    #[arg(long, requires = "csd")]
    csd_shadow: bool,

    /// Open a grabbed xdg popup on press, extending past the parent frame.
    #[arg(long)]
    popup: bool,

    /// Draw an opaque child over the parent surface.
    #[arg(long)]
    subsurface: bool,

    /// Put the entire CSD window in an offset child of a transparent 1px root.
    #[arg(long, requires = "csd")]
    child_window: bool,

    /// Unmap the root once its first frame has been presented.
    #[arg(long)]
    detach: bool,

    /// Advertise asymmetric resize limits, including an unlimited height.
    #[arg(long)]
    resize_limits: bool,

    /// Ask for fullscreen. The compositor must cover the whole output with no
    /// titlebar or border, and the client must receive `fullscreen` in its
    /// configure.
    #[arg(long)]
    fullscreen: bool,

    /// Try to bind trusted-only capabilities and report whether the
    /// compositor rejected them.
    #[arg(long)]
    try_trusted: bool,

    /// Report which scaling-related globals the compositor advertises and the
    /// fractional scale it assigns to a fresh surface.
    #[arg(long)]
    probe_protocols: bool,
    /// Require a timed presentation and a second commit released by FIFO.
    #[arg(long)]
    probe_timing: bool,

    /// Probe Round 5 (A6) third-party Wayland protocols and verify that
    /// trusted-only clipboard/layer globals remain hidden.
    #[arg(long)]
    probe_compat: bool,

    /// UF4 third-party cursor regression client: maps x zones to arrow,
    /// pointing hand, text I-beam, custom magenta wl_surface (hotspot 6,6),
    /// and hidden cursor.
    #[arg(long)]
    uf4_cursor_zones: bool,

    /// Bind pointer-gestures-v1 and log the gesture events the compositor
    /// forwards (pinch and hold; multi-finger swipes belong to the desktop).
    #[arg(long)]
    gestures: bool,

    /// Send an input-injection request to the compositor's control socket as
    /// an ordinary client. The portal-only gate must reject it.
    #[arg(long)]
    inject_key: bool,

    /// Wayland app id. `aurora-comp --test-dnd` identifies the drag source and
    /// the drop target by app id, so the Files drop test runs this client as
    /// `org.aurora.Files` while the real file manager takes the target id.
    #[arg(long, default_value = "org.aurora.TestClient")]
    app_id: String,

    /// Offer this local path as the drag payload of the next pointer press.
    /// Repeat for several files; `AURORA_TEST_DRAG_URI` is the colon-separated
    /// fallback. The source advertises `text/uri-list` and `text/plain`, the
    /// same pair the file manager offers.
    #[arg(long = "drag-uri", value_name = "PATH")]
    drag_uri: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if args.try_trusted {
        return probe_trusted_capabilities();
    }
    if args.probe_protocols {
        return probe_scaling_protocols();
    }
    if args.probe_compat {
        return probe_compat_protocols();
    }
    if args.inject_key {
        return probe_control_injection();
    }
    let base = parse_color(&args.color)?;

    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<Client> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle.clone())?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    // The drag-source entry point needs a data device; binding the manager
    // unconditionally keeps the ordinary pattern/gesture scenes unchanged
    // because every Aurora session advertises it.
    let data_device_manager =
        DataDeviceManagerState::bind(&globals, &qh).context("wl_data_device_manager")?;

    let surface = compositor.create_surface(&qh);
    let decorations = if args.csd {
        WindowDecorations::RequestClient
    } else {
        WindowDecorations::RequestServer
    };
    let window = xdg_shell.create_window(surface, decorations, &qh);
    window.set_title("Aurora Test Client");
    window.set_app_id(&args.app_id);
    if args.resize_limits {
        window.set_min_size(Some((410, 280)));
        window.set_max_size(Some((920, 0)));
    } else {
        window.set_min_size(Some((320, 240)));
    }
    if args.fullscreen {
        window.set_fullscreen(None);
    }
    window.commit();

    let mut drag_uri = args.drag_uri.clone();
    if drag_uri.is_empty()
        && let Some(value) = env::var_os("AURORA_TEST_DRAG_URI")
    {
        // `split_paths` gives the colon-separated form the other test hooks
        // use; `--drag-uri` stays the exact, repeatable form.
        drag_uri = env::split_paths(&value).collect();
    }
    let drag_log = env::var_os("AURORA_TEST_DRAG_LOG").map(PathBuf::from);

    let mut pool = SlotPool::new(1920 * 1080 * 4, &shm).context("creating shm pool")?;
    let subsurface = if args.subsurface || args.child_window {
        let subcompositor: wl_subcompositor::WlSubcompositor = globals.bind(&qh, 1..=1, ())?;
        let child = compositor.create_surface(&qh);
        let subsurface = subcompositor.get_subsurface(&child, window.wl_surface(), &qh, ());
        subsurface.set_position(100, 80);
        let (w, h) = if args.child_window {
            (640, 420)
        } else {
            (60, 60)
        };
        let (buffer, pixels) = pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)?;
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[255, 255, 0, 255]);
        }
        buffer.attach_to(&child)?;
        child.damage_buffer(0, 0, w, h);
        child.commit();
        Some((child, subsurface, buffer))
    } else {
        None
    };
    let subsurface_surface = subsurface.as_ref().map(|(child, _, _)| child.clone());
    let _subsurface = subsurface;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let gestures = if args.gestures {
        Some(
            globals
                .bind::<ZwpPointerGesturesV1, _, _>(&qh, 1..=3, ())
                .context("pointer-gestures-v1")?,
        )
    } else {
        None
    };
    let timing = if args.probe_timing {
        let presentation = globals.bind::<WpPresentation, _, _>(&qh, 1..=1, ())?;
        let fifo = globals
            .bind::<WpFifoManagerV1, _, _>(&qh, 1..=1, ())?
            .get_fifo(window.wl_surface(), &qh, ());
        let timer = globals
            .bind::<WpCommitTimingManagerV1, _, _>(&qh, 1..=1, ())?
            .get_timer(window.wl_surface(), &qh, ());
        Some(TimingProbe {
            qh: qh.clone(),
            presentation,
            fifo,
            timer,
            deadline: 0,
            first: false,
        })
    } else {
        None
    };
    let cursor_shape_manager = if args.uf4_cursor_zones {
        globals
            .bind::<WpCursorShapeManagerV1, _, _>(&qh, 1..=1, ())
            .ok()
    } else {
        None
    };
    let custom_cursor = if args.uf4_cursor_zones {
        let cur_surface = compositor.create_surface(&qh);
        let (buf, pixels) = pool.create_buffer(16, 16, 64, wl_shm::Format::Argb8888)?;
        for pixel in pixels.as_chunks_mut::<4>().0 {
            // Solid bright magenta (BGRA = 255, 0, 255, 255) for unambiguous pixel verification.
            pixel.copy_from_slice(&[255, 0, 255, 255]);
        }
        buf.attach_to(&cur_surface)?;
        cur_surface.damage_buffer(0, 0, 16, 16);
        cur_surface.commit();
        Some((cur_surface, buf))
    } else {
        None
    };
    let activation = args
        .activation_file
        .as_ref()
        .map(|_| globals.bind::<XdgActivationV1, _, _>(&qh, 1..=1, ()))
        .transpose()?;
    let mut client = Client {
        timing,
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        seat_state,
        shm,
        window,
        xdg_shell,
        popup_test: args.popup,
        popup: None,
        popup_buffer: None,
        subsurface_surface,
        seat: None,
        pool,
        data_device_manager,
        data_device: None,
        drag_source: None,
        drag_paths: drag_uri,
        drag_press: None,
        drag_log,
        width: args.width,
        height: args.height,
        csd_shadow: args.csd_shadow,
        child_window: args.child_window,
        detach: args.detach,
        detached: false,
        buffer: None,
        base,
        pressed: false,
        pointer: None,
        uf4_cursor_zones: args.uf4_cursor_zones,
        cursor_shape_manager,
        cursor_shape_device: None,
        custom_cursor,
        enter_serial: 0,
        last_cursor_zone: None,
        gestures,
        swipe: None,
        pinch: None,
        hold: None,
        exit: false,
    };

    let mut minimized = false;
    let mut consumed = false;
    while !client.exit {
        event_loop.dispatch(Duration::from_millis(16), &mut client)?;
        if let (Some(path), Some(activation)) = (&args.activation_file, &activation) {
            if !minimized && client.buffer.is_some() {
                client.window.set_minimized();
                minimized = true;
            }
            if !consumed
                && let Ok(token) = std::fs::read_to_string(path)
                && !token.trim().is_empty()
            {
                activation.activate(token.trim().to_owned(), client.window.wl_surface());
                consumed = true;
            }
        }
    }
    Ok(())
}

struct Client {
    registry_state: RegistryState,
    /// Kept alive for the surface's lifetime.
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    window: Window,
    timing: Option<TimingProbe>,
    xdg_shell: XdgShell,
    popup_test: bool,
    popup: Option<Popup>,
    popup_buffer: Option<Buffer>,
    subsurface_surface: Option<wl_surface::WlSurface>,
    seat: Option<wl_seat::WlSeat>,
    pool: SlotPool,
    data_device_manager: DataDeviceManagerState,
    data_device: Option<DataDevice>,
    /// The source of an external drag, alive from `start_drag` until the
    /// compositor reports `dnd_finished` or `cancelled`.
    drag_source: Option<DragSource>,
    /// Paths offered by the test drag source; empty in the ordinary scenes.
    drag_paths: Vec<PathBuf>,
    /// The press that can turn into a drag: origin and its serial, which
    /// `wl_data_device.start_drag` must quote.
    drag_press: Option<(f64, f64, u32)>,
    /// `AURORA_TEST_DRAG_LOG`: the protocol events the script asserts on.
    drag_log: Option<PathBuf>,
    width: u32,
    height: u32,
    csd_shadow: bool,
    child_window: bool,
    detach: bool,
    detached: bool,
    buffer: Option<Buffer>,
    base: [u8; 3],
    pressed: bool,
    pointer: Option<wl_pointer::WlPointer>,
    uf4_cursor_zones: bool,
    cursor_shape_manager: Option<WpCursorShapeManagerV1>,
    cursor_shape_device: Option<WpCursorShapeDeviceV1>,
    custom_cursor: Option<(wl_surface::WlSurface, Buffer)>,
    enter_serial: u32,
    last_cursor_zone: Option<u8>,
    gestures: Option<ZwpPointerGesturesV1>,
    swipe: Option<ZwpPointerGestureSwipeV1>,
    pinch: Option<ZwpPointerGesturePinchV1>,
    hold: Option<ZwpPointerGestureHoldV1>,
    exit: bool,
}

impl Client {
    fn apply_uf4_cursor_zone(&mut self, x: f64) {
        let zone: u8 = if x < 80.0 {
            0 // blank -> arrow
        } else if x < 160.0 {
            1 // link -> hand pointer
        } else if x < 240.0 {
            2 // text input -> I-beam
        } else if x < 320.0 {
            3 // custom magenta wl_surface with hotspot (6, 6)
        } else {
            4 // hidden cursor
        };
        if self.last_cursor_zone == Some(zone) {
            return;
        }
        self.last_cursor_zone = Some(zone);
        let serial = self.enter_serial;
        match zone {
            0 => {
                if let Some(dev) = &self.cursor_shape_device {
                    dev.set_shape(serial, CursorShapeV1::Default);
                }
            }
            1 => {
                if let Some(dev) = &self.cursor_shape_device {
                    dev.set_shape(serial, CursorShapeV1::Pointer);
                }
            }
            2 => {
                if let Some(dev) = &self.cursor_shape_device {
                    dev.set_shape(serial, CursorShapeV1::Text);
                }
            }
            3 => {
                if let (Some(pointer), Some((surface, _))) = (&self.pointer, &self.custom_cursor) {
                    pointer.set_cursor(serial, Some(surface), 6, 6);
                }
            }
            _ => {
                if let Some(pointer) = &self.pointer {
                    pointer.set_cursor(serial, None, 0, 0);
                }
            }
        }
    }

    fn open_popup(&mut self, qh: &QueueHandle<Self>, serial: u32) -> Result<()> {
        if self.popup.is_some() {
            return Ok(());
        }
        let positioner = self.xdg_shell.xdg_wm_base().create_positioner(qh, ());
        positioner.set_size(180, 120);
        positioner.set_anchor_rect(760, 40, 1, 1);
        positioner.set_anchor(xdg_positioner::Anchor::BottomRight);
        positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
        let surface = self.compositor_state.create_surface(qh);
        let popup = Popup::from_surface(
            Some(self.window.xdg_surface()),
            &positioner,
            qh,
            surface,
            &self.xdg_shell,
        )?;
        if let Some(seat) = self.seat.as_ref() {
            popup.xdg_popup().grab(seat, serial);
        }
        popup.wl_surface().commit();
        positioner.destroy();
        self.popup = Some(popup);
        Ok(())
    }

    /// Turn the held press into a real drag source.
    ///
    /// The compositor accepts `start_drag` only while its implicit pointer grab
    /// for `serial` is alive, which is why the test harness presses inside this
    /// window and then moves; the source starts on the first motion past the
    /// threshold, exactly like the file manager does.
    fn start_external_drag(&mut self, qh: &QueueHandle<Self>, serial: u32) {
        if self.drag_source.is_some() || self.drag_paths.is_empty() {
            return;
        }
        let Some(device) = self.data_device.as_ref() else {
            self.log_drag("no-data-device");
            return;
        };
        let source = self.data_device_manager.create_drag_and_drop_source(
            qh,
            ["text/uri-list", "text/plain"],
            DndAction::Copy,
        );
        source.start_drag(device, self.window.wl_surface(), None, serial);
        self.drag_source = Some(source);
        // The press has been consumed by the drag; a second motion must not
        // try to start another source with the same (now stale) serial.
        self.drag_press = None;
        self.log_drag("source-start");
    }

    /// The payload a destination may request.
    ///
    /// `text/uri-list` is one `file://` URI per line, CRLF-terminated as RFC
    /// 2483 says; `text/plain` is a path per line, the fallback that plain text
    /// consumers use.
    fn drag_payload(&self, mime: &str) -> Option<String> {
        if self.drag_paths.is_empty() {
            return None;
        }
        match mime {
            "text/uri-list" => {
                let mut payload = String::new();
                for path in &self.drag_paths {
                    payload.push_str(&uri_for_path(path));
                    payload.push_str("\r\n");
                }
                Some(payload)
            }
            "text/plain" => Some(
                self.drag_paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        }
    }

    /// Append a protocol event to `$AURORA_TEST_DRAG_LOG`. The script reads
    /// the lines the code that actually sends or receives data writes, so the
    /// assertions do not depend on parsing the compositor's log format.
    fn log_drag(&self, line: &str) {
        let Some(path) = self.drag_log.as_ref() else {
            return;
        };
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }

    fn draw(&mut self) -> Result<()> {
        aurora_common::profile_scope!("test-client.draw");
        let margin = if self.csd_shadow { 32 } else { 0 };
        let width = if self.child_window {
            1
        } else {
            self.width + 2 * margin
        };
        let height = if self.child_window {
            1
        } else {
            self.height + 2 * margin
        };
        let stride = width as i32 * 4;

        let buffer = self.buffer.get_or_insert_with(|| {
            self.pool
                .create_buffer(
                    width as i32,
                    height as i32,
                    stride,
                    wl_shm::Format::Argb8888,
                )
                .expect("create buffer")
                .0
        });

        let canvas = match self.pool.canvas(buffer) {
            Some(canvas) => canvas,
            None => {
                let (second, canvas) = self
                    .pool
                    .create_buffer(
                        width as i32,
                        height as i32,
                        stride,
                        wl_shm::Format::Argb8888,
                    )
                    .context("creating second buffer")?;
                *buffer = second;
                canvas
            }
        };

        let w = width as usize;
        let h = height as usize;
        let base = if self.pressed {
            [245, 158, 11]
        } else {
            self.base
        };
        for y in 0..h {
            for x in 0..w {
                let fy = y as f32 / h.max(1) as f32;
                let mut r = (base[0] as f32 * (0.55 + 0.35 * fy)) as u32;
                let mut g = (base[1] as f32 * (0.55 + 0.35 * fy)) as u32;
                let mut b = (base[2] as f32 * (0.55 + 0.35 * fy)) as u32;

                // Deterministic checkerboard.
                if ((x / 32) + (y / 32)) % 2 == 0 {
                    r = (r + 10).min(255);
                    g = (g + 10).min(255);
                    b = (b + 10).min(255);
                }

                // Header strip.
                if y < 48 {
                    r = 22;
                    g = 24;
                    b = 32;
                }

                // Center card.
                let card_x = (w as f32 * 0.28) as usize;
                let card_y = (h as f32 * 0.32) as usize;
                let card_w = (w as f32 * 0.44) as usize;
                let card_h = (h as f32 * 0.32) as usize;
                if x >= card_x && x < card_x + card_w && y >= card_y && y < card_y + card_h {
                    r = (r * 2 + 235) / 3;
                    g = (g * 2 + 240) / 3;
                    b = (b * 2 + 255) / 3;
                }

                // Accent marker, useful for orientation checks.
                if x < 8 {
                    r = 250;
                    g = 200;
                    b = 60;
                }

                if self.csd_shadow
                    && (x < margin as usize
                        || y < margin as usize
                        || x >= w - margin as usize
                        || y >= h - margin as usize)
                {
                    (r, g, b) = (255, 0, 255);
                }
                let index = (y * w + x) * 4;
                canvas[index] = b as u8;
                canvas[index + 1] = g as u8;
                canvas[index + 2] = r as u8;
                canvas[index + 3] = 0xFF;
            }
        }
        if self.child_window {
            canvas.fill(0);
            self.window.set_window_geometry(100, 80, 640, 420);
        } else if self.csd_shadow {
            self.window
                .set_window_geometry(margin, margin, self.width, self.height);
        }
        self.window
            .wl_surface()
            .damage_buffer(0, 0, width as i32, height as i32);
        buffer
            .attach_to(self.window.wl_surface())
            .context("attaching buffer")?;
        if let Some(timing) = self.timing.as_mut()
            && timing.deadline == 0
        {
            let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
            timing.deadline = now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64 + 120_000_000;
            let sec = timing.deadline / 1_000_000_000;
            timing.timer.set_timestamp(
                (sec >> 32) as u32,
                sec as u32,
                (timing.deadline % 1_000_000_000) as u32,
            );
            timing.fifo.set_barrier();
            timing
                .presentation
                .feedback(self.window.wl_surface(), &timing.qh, 1u8);
            self.window.commit();
            timing.fifo.wait_barrier();
            timing
                .presentation
                .feedback(self.window.wl_surface(), &timing.qh, 2u8);
        }
        self.window.commit();
        Ok(())
    }
}

impl WindowHandler for Client {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        println!(
            "configure new_size={:?} decoration={:?}",
            configure.new_size, configure.decoration_mode
        );
        println!("wm capabilities={:?}", configure.capabilities);
        println!(
            "resizing={} size={:?}",
            configure.is_resizing(),
            configure.new_size
        );
        if self.detached {
            return;
        }
        if self.detach {
            self.window
                .wl_surface()
                .frame(_qh, self.window.wl_surface().clone());
        }
        if let (Some(w), Some(h)) = (configure.new_size.0, configure.new_size.1) {
            self.width = w.get();
            self.height = h.get();
        }
        self.buffer = None;
        if let Err(err) = self.draw() {
            eprintln!("draw failed: {err:?}");
            self.exit = true;
        }
    }
}

impl PopupHandler for Client {
    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        popup: &Popup,
        config: PopupConfigure,
    ) {
        println!(
            "popup configure position={:?} size={}x{} kind={:?}",
            config.position, config.width, config.height, config.kind
        );
        let (buffer, canvas) = self
            .pool
            .create_buffer(
                config.width,
                config.height,
                config.width * 4,
                wl_shm::Format::Argb8888,
            )
            .expect("popup buffer");
        for pixel in canvas.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[255, 0, 255, 255]);
        }
        popup
            .xdg_surface()
            .set_window_geometry(0, 0, config.width, config.height);
        buffer.attach_to(popup.wl_surface()).expect("attach popup");
        popup
            .wl_surface()
            .damage_buffer(0, 0, config.width, config.height);
        popup.wl_surface().frame(qh, popup.wl_surface().clone());
        popup.wl_surface().commit();
        self.popup_buffer = Some(buffer);
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Popup) {
        println!("popup dismissed");
        self.popup_buffer = None;
        self.popup = None;
    }
}

delegate_xdg_popup!(Client);
delegate_noop!(Client: ignore XdgActivationV1);
delegate_noop!(Client: xdg_positioner::XdgPositioner);
delegate_noop!(Client: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Client: ignore wl_subsurface::WlSubsurface);

impl CompositorHandler for Client {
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

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.detach && surface == self.window.wl_surface() {
            self.detach = false;
            self.detached = true;
            surface.attach(None, 0, 0);
            surface.commit();
            println!("root detached");
        }
        if self
            .popup
            .as_ref()
            .is_some_and(|popup| popup.wl_surface() == surface)
        {
            println!("popup frame callback");
        }
    }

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

impl ShmHandler for Client {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Client {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

impl SeatHandler for Client {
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
        self.seat = Some(seat.clone());
        if self.data_device.is_none() {
            // `start_drag` goes through the seat's data device; create it for
            // whichever capability arrives first, as the file manager does.
            self.data_device = Some(self.data_device_manager.get_data_device(qh, &seat));
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let (Some(pointer), Some(mgr)) = (&self.pointer, &self.cursor_shape_manager) {
                self.cursor_shape_device = Some(mgr.get_pointer(pointer, qh, ()));
            }
            let pointer = self.pointer.clone();
            let gestures = self.gestures.clone();
            if let (Some(pointer), Some(gestures)) = (pointer, gestures) {
                self.swipe = Some(gestures.get_swipe_gesture(&pointer, qh, ()));
                self.pinch = Some(gestures.get_pinch_gesture(&pointer, qh, ()));
                self.hold = Some(gestures.get_hold_gesture(&pointer, qh, ()));
                println!("gesture objects created");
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
            if let Some(dev) = self.cursor_shape_device.take() {
                dev.destroy();
            }
            pointer.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Client {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if self
                .popup
                .as_ref()
                .is_some_and(|popup| popup.wl_surface() == &event.surface)
            {
                if let PointerEventKind::Press { .. } = event.kind {
                    println!("popup clicked");
                    self.popup_buffer = None;
                    self.popup = None;
                }
                continue;
            }
            if self
                .subsurface_surface
                .as_ref()
                .is_some_and(|surface| surface == &event.surface)
            {
                if let PointerEventKind::Press { .. } = event.kind {
                    let (x, y) = event.position;
                    println!("subsurface clicked ({x:.0}, {y:.0})");
                }
                continue;
            }
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            let (x, y) = event.position;
            match event.kind {
                PointerEventKind::Enter { serial } => {
                    println!("pointer enter");
                    self.enter_serial = serial;
                    self.last_cursor_zone = None;
                    if self.uf4_cursor_zones {
                        self.apply_uf4_cursor_zone(x);
                    }
                }
                PointerEventKind::Leave { .. } => {
                    println!("pointer leave");
                    self.last_cursor_zone = None;
                }
                PointerEventKind::Motion { .. } => {
                    if self.uf4_cursor_zones {
                        self.apply_uf4_cursor_zone(x);
                    }
                    // The file manager arms on press and starts its source
                    // once the pointer genuinely moved; the same 8 px
                    // threshold keeps a wobbling hand from starting a drag.
                    if let Some((origin_x, origin_y, serial)) = self.drag_press
                        && self.drag_source.is_none()
                        && (x - origin_x).powi(2) + (y - origin_y).powi(2) >= 64.0
                    {
                        self.start_external_drag(qh, serial);
                    }
                }
                PointerEventKind::Press { button, serial, .. } => {
                    println!("pointer press button={button}");
                    if self.popup_test {
                        self.open_popup(qh, serial).expect("creating popup");
                    }
                    self.pressed = !self.pressed;
                    if button == 0x110 && !self.drag_paths.is_empty() {
                        self.drag_press = Some((x, y, serial));
                    }
                    if let Err(err) = self.draw() {
                        eprintln!("redraw after press failed: {err:?}");
                    }
                }
                PointerEventKind::Release { button, .. } => {
                    println!("pointer release button={button}");
                    self.drag_press = None;
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ZwpPointerGesturesV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpPointerGesturesV1,
        event: <ZwpPointerGesturesV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let _ = event;
    }
}

impl Dispatch<ZwpPointerGestureSwipeV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpPointerGestureSwipeV1,
        event: SwipeEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            SwipeEvent::Begin { fingers, .. } => {
                println!("gesture-swipe-begin fingers={fingers}");
            }
            SwipeEvent::Update { dx, dy, .. } => {
                println!("gesture-swipe-update dx={dx:.2} dy={dy:.2}");
            }
            SwipeEvent::End { cancelled, .. } => {
                println!("gesture-swipe-end cancelled={cancelled}");
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPointerGesturePinchV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpPointerGesturePinchV1,
        event: PinchEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            PinchEvent::Begin { fingers, .. } => {
                println!("gesture-pinch-begin fingers={fingers}");
            }
            PinchEvent::Update {
                dx,
                dy,
                scale,
                rotation,
                ..
            } => {
                println!(
                    "gesture-pinch-update dx={dx:.2} dy={dy:.2} scale={scale:.2} rotation={rotation:.2}"
                );
            }
            PinchEvent::End { cancelled, .. } => {
                println!("gesture-pinch-end cancelled={cancelled}");
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPointerGestureHoldV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZwpPointerGestureHoldV1,
        event: HoldEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            HoldEvent::Begin { fingers, .. } => {
                println!("gesture-hold-begin fingers={fingers}");
            }
            HoldEvent::End { cancelled, .. } => {
                println!("gesture-hold-end cancelled={cancelled}");
            }
            _ => {}
        }
    }
}

impl OutputHandler for Client {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl DataDeviceHandler for Client {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _: f64,
        _: f64,
        surface: &wl_surface::WlSurface,
    ) {
        if surface != self.window.wl_surface() {
            return;
        }
        // A drag that starts inside this window hovers its own surface before
        // the harness moves it over the real target. Accepting the standard
        // type here is enough; it is not the destination under test.
        if let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|device| device.data().drag_offer())
        {
            let preferred = env::var("AURORA_TEST_DROP_MIME").ok();
            let chosen = offer.with_mime_types(|types| {
                if let Some(pref) = &preferred
                    && types.iter().any(|mime| mime == pref)
                {
                    return Some(pref.clone());
                }
                if types.iter().any(|mime| mime == "text/uri-list") {
                    Some("text/uri-list".to_string())
                } else if types.iter().any(|mime| mime == "text/plain") {
                    Some("text/plain".to_string())
                } else {
                    None
                }
            });
            offer.accept_mime_type(offer.serial, chosen.clone());
            if chosen.is_some() {
                offer.set_actions(DndAction::Copy, DndAction::Copy);
            }
            self.log_drag("offer-enter");
            // Security probe: attempt to read drag data during hover before any drop.
            if env::var_os("AURORA_TEST_HOVER_PROBE").is_some()
                && let Some(mime) = chosen
                && let Ok(mut pipe) = offer.receive(mime)
            {
                let log = self.drag_log.clone();
                std::thread::spawn(move || {
                    use std::io::{Read as _, Write as _};
                    let mut buf = Vec::new();
                    let _ = (&mut pipe).take(4096).read_to_end(&mut buf);
                    if let Some(path) = log
                        && let Ok(mut file) = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(path)
                    {
                        let _ = writeln!(file, "hover-probe bytes={}", buf.len());
                    }
                });
            }
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _: f64,
        _: f64,
    ) {
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {
        self.log_drag("offer-leave");
    }

    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
    }

    fn drop_performed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
        if let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|device| device.data().drag_offer())
        {
            if env::var_os("AURORA_TEST_DROP_RECEIVE").is_some() {
                let preferred = env::var("AURORA_TEST_DROP_MIME").ok();
                let mime = offer.with_mime_types(|types| {
                    if let Some(pref) = &preferred
                        && types.iter().any(|m| m == pref)
                    {
                        return Some(pref.clone());
                    }
                    if types.iter().any(|m| m == "text/uri-list") {
                        Some("text/uri-list".to_string())
                    } else if types.iter().any(|m| m == "text/plain") {
                        Some("text/plain".to_string())
                    } else {
                        None
                    }
                });
                if let Some(mime) = mime
                    && let Ok(mut pipe) = offer.receive(mime.clone())
                {
                    let log = self.drag_log.clone();
                    let read_check = env::var_os("AURORA_TEST_DROP_READ_CHECK").is_some();
                    let forbidden = env::var_os("AURORA_TEST_FORBIDDEN_HOST_PATH");
                    std::thread::spawn(move || {
                        use std::io::{Read as _, Write as _};
                        let mut buf = Vec::new();
                        let _ = (&mut pipe).take(64 * 1024).read_to_end(&mut buf);
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        if let Some(path) = &log
                            && let Ok(mut file) = std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(path)
                        {
                            let flat = text.replace('\r', "").replace('\n', "|");
                            let _ = writeln!(file, "drop-data mime={mime} payload={flat}");
                            if read_check {
                                for line in text.lines() {
                                    let line = line.trim();
                                    if let Some(rest) = line.strip_prefix("file://") {
                                        let decoded = percent_decode_simple(rest);
                                        match std::fs::read_to_string(&decoded) {
                                            Ok(contents) => {
                                                let _ = writeln!(
                                                    file,
                                                    "read-ok path={decoded} content={}",
                                                    contents.trim()
                                                );
                                            }
                                            Err(err) => {
                                                let _ = writeln!(
                                                    file,
                                                    "read-err path={decoded} err={err}"
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(forbidden) = forbidden {
                                let status = if std::fs::read_to_string(&forbidden).is_ok() {
                                    "forbidden-leaked"
                                } else {
                                    "forbidden-blocked"
                                };
                                let _ = writeln!(file, "{status}");
                            }
                        }
                        offer.finish();
                    });
                    self.log_drag("offer-drop");
                    return;
                }
            }
            offer.finish();
        }
        self.log_drag("offer-drop");
    }
}

fn percent_decode_simple(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                char::from(bytes[i + 1]).to_digit(16),
                char::from(bytes[i + 2]).to_digit(16),
            )
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl DataOfferHandler for Client {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        actions: DndAction,
    ) {
        let has_uri = offer
            .with_mime_types(|types| types.iter().any(|mime| mime.as_str() == "text/uri-list"));
        offer.accept_mime_type(offer.serial, has_uri.then(|| "text/uri-list".to_string()));
        if has_uri {
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
        self.log_drag(&format!("offer-actions {actions:?}"));
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        actions: DndAction,
    ) {
        self.log_drag(&format!("action {actions:?}"));
    }
}

impl DataSourceHandler for Client {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        mime: Option<String>,
    ) {
        if let Some(mime) = mime {
            self.log_drag(&format!("accept {mime}"));
        }
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        mime: String,
        mut fd: smithay_client_toolkit::data_device_manager::WritePipe,
    ) {
        if let Some(payload) = self.drag_payload(&mime) {
            // Dropping the write end is the destination's EOF.
            let _ = fd.write_all(payload.as_bytes());
            self.log_drag(&format!("send {mime} {}", payload.len()));
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.log_drag("cancelled");
        self.drag_source = None;
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.log_drag("drop-performed");
    }

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.log_drag("finished");
        self.drag_source = None;
    }

    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        action: DndAction,
    ) {
        self.log_drag(&format!("source-action {action:?}"));
    }
}

delegate_compositor!(Client);
delegate_noop!(Client: ignore WpCursorShapeManagerV1);
delegate_noop!(Client: ignore WpCursorShapeDeviceV1);
delegate_output!(Client);
delegate_seat!(Client);
delegate_pointer!(Client);
delegate_data_device!(Client);
delegate_shm!(Client);
delegate_xdg_shell!(Client);
delegate_xdg_window!(Client);
delegate_registry!(Client);

/// State for the scaling-protocol probe: it records the preferred fractional
/// scale pushed for its surface.
#[derive(Default)]
struct ScalingProbe {
    scale: Option<f64>,
}

impl Dispatch<wl_compositor::WlCompositor, ()> for ScalingProbe {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: <wl_compositor::WlCompositor as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for ScalingProbe {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: <wl_surface::WlSurface as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ScalingProbe {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: <wl_registry::WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpFractionalScaleManagerV1, ()> for ScalingProbe {
    fn event(
        _: &mut Self,
        _: &WpFractionalScaleManagerV1,
        _: <WpFractionalScaleManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for ScalingProbe {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: <WpFractionalScaleV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let FractionalScaleEvent::PreferredScale { scale } = event {
            state.scale = Some(f64::from(scale) / 120.0);
        }
    }
}

/// Report the scaling-related globals and the exact scale the compositor
/// assigns to a new surface. `--output-scale 1.5` on the compositor must make
/// this print `fractional-scale=1.5`; without the protocol it prints `none`.
fn probe_compat_protocols() -> Result<()> {
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, _queue) = registry_queue_init::<ScalingProbe>(&connection)?;
    let list: std::collections::BTreeSet<String> = globals
        .contents()
        .clone_list()
        .into_iter()
        .map(|g| g.interface)
        .collect();
    let required = [
        "wp_security_context_manager_v1",
        "zwp_idle_inhibit_manager_v1",
        "xdg_activation_v1",
        "zwp_pointer_constraints_v1",
        "zwp_relative_pointer_manager_v1",
        "zwp_primary_selection_device_manager_v1",
        "zxdg_exporter_v2",
        "zxdg_importer_v2",
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        "zwp_tablet_manager_v2",
        "wp_cursor_shape_manager_v1",
    ];
    for iface in required {
        if !list.contains(iface) {
            anyhow::bail!("missing required Round 5 Wayland global: {iface}");
        }
    }
    for forbidden in [
        "zwlr_data_control_manager_v1",
        "ext_data_control_manager_v1",
    ] {
        if list.contains(forbidden) {
            anyhow::bail!("trusted-only global leaked to ordinary client: {forbidden}");
        }
    }
    println!("compat-globals-ok count={}", required.len());
    Ok(())
}

fn probe_scaling_protocols() -> Result<()> {
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<ScalingProbe>(&connection)?;
    let qh = queue.handle();

    let mut has_dmabuf = false;
    let mut has_viewporter = false;
    for global in globals.contents().clone_list() {
        match global.interface.as_str() {
            "zwp_linux_dmabuf_v1" => has_dmabuf = true,
            "wp_viewporter" => has_viewporter = true,
            _ => {}
        }
    }
    println!(
        "linux-dmabuf={}",
        if has_dmabuf { "present" } else { "missing" }
    );
    println!(
        "viewporter={}",
        if has_viewporter { "present" } else { "missing" }
    );

    let manager = globals
        .bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ())
        .context("wp_fractional_scale_manager_v1")?;
    let compositor = globals
        .bind::<wl_compositor::WlCompositor, _, _>(&qh, 4..=4, ())
        .context("wl_compositor")?;
    let surface = compositor.create_surface(&qh, ());
    let _fractional = manager.get_fractional_scale(&surface, &qh, ());

    let mut state = ScalingProbe::default();
    // One roundtrip delivers the preferred_scale the compositor sends on
    // creation; a second lets any output bookkeeping settle.
    queue.roundtrip(&mut state)?;
    if state.scale.is_none() {
        queue.roundtrip(&mut state)?;
    }
    match state.scale {
        Some(scale) => println!("fractional-scale={scale}"),
        None => {
            println!("fractional-scale=none");
            anyhow::bail!("no preferred fractional scale was sent");
        }
    }
    if !has_dmabuf {
        anyhow::bail!("linux-dmabuf is not advertised");
    }
    if !has_viewporter {
        anyhow::bail!("wp_viewporter is not advertised");
    }
    Ok(())
}

#[derive(Default)]
struct TrustProbe;

/// Bind one trusted-only manager on a fresh connection. The server rejects the
/// bind with a protocol error, which is fatal to the connection, so every
/// capability needs its own probe connection. A missing global also counts as
/// rejected.
fn probe_bind<I>(version: std::ops::RangeInclusive<u32>) -> Result<bool>
where
    I: Proxy + 'static,
    TrustProbe: Dispatch<I, ()> + 'static,
{
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<TrustProbe>(&connection)?;
    let qh = queue.handle();
    let mut state = TrustProbe;
    match globals.bind::<I, _, _>(&qh, version, ()) {
        Err(_) => Ok(true),
        Ok(_manager) => Ok(queue.roundtrip(&mut state).is_err()),
    }
}

/// Send `input.key` to the compositor as an ordinary client. The portal-only
/// gate must reject it; the printed outcome is what the security test checks.
fn probe_control_injection() -> Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    let path = PathBuf::from(runtime).join(CONTROL_SOCKET_NAME);
    let request = ControlRequest::InputKey {
        keycode: 28,
        pressed: true,
    };
    let reply = control_call(&path, &request, Duration::from_secs(3))
        .with_context(|| format!("calling {}", path.display()))?;
    if reply.ok {
        println!("input=allowed");
    } else {
        println!("input=rejected {}", reply.error);
    }
    Ok(())
}

/// Untrusted-client probe: data-control must be hidden, and screencopy plus
/// acrylic must reject the bind with a protocol error.
fn probe_trusted_capabilities() -> Result<()> {
    let data_control_hidden = {
        let connection = Connection::connect_to_env().context("connecting to Wayland")?;
        let (globals, queue) = registry_queue_init::<TrustProbe>(&connection)?;
        let qh = queue.handle();
        globals
            .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=2, ())
            .is_err()
    };
    println!(
        "data-control={}",
        if data_control_hidden {
            "hidden"
        } else {
            "bound"
        }
    );

    let acrylic_rejected = probe_bind::<OrgAuroraAcrylicManagerV1>(1..=1)?;
    println!(
        "acrylic={}",
        if acrylic_rejected {
            "rejected"
        } else {
            "bound"
        }
    );

    let anim_rejected = probe_bind::<OrgAuroraAnimManagerV1>(1..=1)?;
    println!("anim={}", if anim_rejected { "rejected" } else { "bound" });

    let screencopy_rejected = probe_bind::<ZwlrScreencopyManagerV1>(1..=1)?;
    println!(
        "screencopy={}",
        if screencopy_rejected {
            "rejected"
        } else {
            "bound"
        }
    );

    if !screencopy_rejected || !acrylic_rejected || !anim_rejected || !data_control_hidden {
        anyhow::bail!("trusted capability gate failed");
    }
    // `ext-session-lock-v1` is filtered to the canonical `aurora-lock`, so an
    // ordinary client must not even see the global.
    let session_lock_hidden = {
        let connection = Connection::connect_to_env().context("connecting to Wayland")?;
        let (globals, mut queue) = registry_queue_init::<TrustProbe>(&connection)?;
        let qh = queue.handle();
        let mut state = TrustProbe;
        match globals.bind::<SessionLockManagerV1, _, _>(&qh, 1..=1, ()) {
            Err(_) => true,
            Ok(_manager) => queue.roundtrip(&mut state).is_err(),
        }
    };
    println!(
        "session-lock={}",
        if session_lock_hidden {
            "hidden"
        } else {
            "bound"
        }
    );
    if !session_lock_hidden {
        anyhow::bail!("the session-lock global must be hidden from ordinary clients");
    }
    println!(
        "capability probe: screencopy=rejected acrylic=rejected anim=rejected data-control=hidden session-lock=hidden"
    );
    Ok(())
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for TrustProbe {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for TrustProbe {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrScreencopyManagerV1,
        _event: ScreencopyManagerEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<SessionLockManagerV1, ()> for TrustProbe {
    fn event(
        _state: &mut Self,
        _proxy: &SessionLockManagerV1,
        _event: SessionLockManagerEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for TrustProbe {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrDataControlManagerV1,
        _event: DataControlManagerEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgAuroraAcrylicManagerV1, ()> for TrustProbe {
    fn event(
        _state: &mut Self,
        _proxy: &OrgAuroraAcrylicManagerV1,
        _event: AcrylicManagerEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgAuroraAnimManagerV1, ()> for TrustProbe {
    fn event(
        _state: &mut Self,
        _proxy: &OrgAuroraAnimManagerV1,
        _event: AnimManagerEvent,
        _data: &(),
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

fn parse_color(value: &str) -> Result<[u8; 3]> {
    let value = value.trim_start_matches('#');
    if value.len() != 6 {
        anyhow::bail!("color must be RRGGBB");
    }
    let number = u32::from_str_radix(value, 16).context("invalid color")?;
    Ok([
        ((number >> 16) & 0xFF) as u8,
        ((number >> 8) & 0xFF) as u8,
        (number & 0xFF) as u8,
    ])
}

/// The `file://` URI for a drag payload, byte-for-byte the encoding the file
/// manager's source uses: anything outside the URI unreserved set is
/// percent-encoded, so a space or a non-ASCII name survives the round trip.
fn uri_for_path(path: &std::path::Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|directory| directory.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut uri = String::from("file://");
    for byte in absolute.to_string_lossy().bytes() {
        let unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/');
        if unreserved {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

use wayland_protocols::wp::{
    commit_timing::v1::client::{
        wp_commit_timer_v1::WpCommitTimerV1, wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
    },
    fifo::v1::client::{wp_fifo_manager_v1::WpFifoManagerV1, wp_fifo_v1::WpFifoV1},
    presentation_time::client::{
        wp_presentation::WpPresentation,
        wp_presentation_feedback::{self, WpPresentationFeedback},
    },
};

struct TimingProbe {
    qh: QueueHandle<Client>,
    presentation: WpPresentation,
    fifo: WpFifoV1,
    timer: WpCommitTimerV1,
    deadline: u64,
    first: bool,
}
delegate_noop!(Client: ignore WpPresentation);
delegate_noop!(Client: WpFifoManagerV1);
delegate_noop!(Client: WpFifoV1);
delegate_noop!(Client: WpCommitTimingManagerV1);
delegate_noop!(Client: WpCommitTimerV1);
impl Dispatch<WpPresentationFeedback, u8> for Client {
    fn event(
        state: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        stage: &u8,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                ..
            } => {
                let probe = state.timing.as_mut().unwrap();
                let time = ((u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo)) * 1_000_000_000
                    + u64::from(tv_nsec);
                assert!(time >= probe.deadline, "early presentation");
                assert!(refresh > 0);
                assert_eq!(probe.first, *stage == 2, "FIFO order");
                if *stage == 2 {
                    println!("timing probe passed");
                    state.exit = true;
                }
                probe.first = true;
            }
            wp_presentation_feedback::Event::Discarded => panic!("timed commit discarded"),
            _ => (),
        }
    }
}
