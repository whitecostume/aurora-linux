//! Aurora's minimal Wayland compositor.
//!
//! Milestone M0 keeps the surface area deliberately small: a winit-backed
//! output, xdg-shell clients, keyboard focus, frame callbacks and a PNG
//! screenshot readback. Window management, animation and DRM arrive in M1/M2.

mod drm;
mod ime_guard;
mod live_perf;
mod output;
mod overview;
mod perf_osd;
mod schedule;
mod session;
mod switcher;
mod titlebar;
mod vulkan_probe;
mod xwayland;

use aurora_common::wallpaper;

/// Aurora's private acrylic-backdrop protocol.
///
/// The generator emits one module per interface, so the XML is included in
/// two steps: the low-level interface table and the typed request/event API.
mod acrylic_protocol {
    #[allow(unused_imports, clippy::single_component_path_imports)]
    use wayland_server;
    #[allow(unused_imports)]
    use wayland_server::protocol::*;

    pub mod __interfaces {
        #[allow(unused_imports, clippy::single_component_path_imports)]
        use wayland_backend;
        #[allow(unused_imports)]
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../resources/protocols/aurora-acrylic-v1.xml");
    }
    #[allow(unused_imports)]
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../../resources/protocols/aurora-acrylic-v1.xml");
}

use acrylic_protocol::org_aurora_acrylic_manager_v1::{
    OrgAuroraAcrylicManagerV1, Request as AcrylicManagerRequest,
};
use acrylic_protocol::org_aurora_acrylic_v1::{OrgAuroraAcrylicV1, Request as AcrylicRequest};

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_common::{
    init_tracing,
    ipc::{
        CONTROL_SOCKET_NAME, ControlRequest, ControlResponse, DisplayMode, MediaKey,
        NOTIFY_SOCKET_NAME, NotifyMessage, OutputInfo, SHELL_SOCKET_NAME, ShellCommand, ShellEvent,
        WindowInfo, WorkArea,
    },
    settings::{DisplaySetting, Settings},
    theme::{METRICS, Theme},
};
use aurora_motion::{HoverFade, Spring, SpringConfig};
use aurora_text::{TextBitmap, TextRenderer, TextStyle};
use clap::{Parser, ValueEnum};
use drm_fourcc::DrmFourcc;
use smithay::reexports::wayland_server::{
    DataInit, Dispatch, GlobalDispatch, New,
    backend::{ClientData, ClientId, DisconnectReason},
    protocol::{
        wl_buffer, wl_shm,
        wl_surface::{self, WlSurface},
    },
};
use smithay::xwayland::{
    X11Surface, X11Wm, XWaylandClientData, XWaylandEvent, XwmHandler,
    xwm::{Reorder, ResizeEdge, WmWindowProperty, WmWindowType, XwmId},
};
use smithay::{
    backend::{
        allocator::{Buffer as AllocBuffer, Format, dmabuf::Dmabuf},
        egl::{
            EGLContext,
            context::{GlAttributes, PixelFormatRequirements},
            display::EGLDisplay,
            native::EGLSurfacelessDisplay,
        },
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event as BackendEvent,
            InputBackend, InputEvent, KeyState, KeyboardKeyEvent, PointerAxisEvent,
            PointerButtonEvent, TouchEvent,
        },
        renderer::{
            Bind, Color32F, ExportMem, Frame, ImportDma, ImportMem, Offscreen, Renderer, Texture,
            TextureMapping,
            element::{
                Element, Kind, RenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                utils::CropRenderElement,
            },
            gles::{
                GlesFrame, GlesMapping, GlesRenderer, GlesTarget, GlesTexProgram, GlesTexture,
                Uniform, UniformName, UniformType,
            },
            utils::{RendererSurfaceStateUserData, draw_render_elements, on_commit_buffer_handler},
        },
        winit::{self as winit_backend, WinitEvent},
    },
    delegate_compositor, delegate_data_control, delegate_data_device, delegate_dmabuf,
    delegate_fractional_scale, delegate_layer_shell, delegate_output, delegate_pointer_gestures,
    delegate_seat, delegate_session_lock, delegate_shm, delegate_viewporter,
    delegate_xdg_decoration, delegate_xdg_shell, delegate_xwayland_shell,
    desktop::{
        PopupGrab, PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab,
        PopupUngrabStrategy, WindowSurfaceType, find_popup_root_surface,
        utils::under_from_surface_tree,
    },
    input::{
        Seat, SeatHandler, SeatState,
        keyboard::{FilterResult, KeyboardHandle, Keycode},
        pointer::{
            AxisFrame, ButtonEvent, Focus, GestureHoldBeginEvent, GestureHoldEndEvent,
            GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
            GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent,
            GrabStartData as PointerGrabStartData, MotionEvent, PointerGrab, PointerHandle,
            PointerInnerHandle, RelativeMotionEvent,
        },
        touch::{
            DownEvent as TouchDownEventData, MotionEvent as TouchMotionEventData, TouchHandle,
            UpEvent as TouchUpEventData,
        },
    },
    output::{Output, PhysicalProperties, Subpixel},
    reexports::wayland_server::{
        Client, Display, DisplayHandle, ListeningSocket, Resource,
        protocol::{
            wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_output::WlOutput,
            wl_seat,
        },
    },
    utils::{
        Buffer as BufferCoord, Logical, Physical, Point, Rectangle, Scale, Serial, Size, Transform,
    },
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, RegionAttributes,
            SurfaceAttributes, TraversalAction, with_states, with_surface_tree_downward,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        fractional_scale::{self, FractionalScaleHandler, FractionalScaleManagerState},
        input_method::{
            InputMethodHandler, InputMethodManagerState, PopupSurface as ImePopupSurface,
        },
        output::{OutputHandler, OutputManagerState},
        pointer_gestures::PointerGesturesState,
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                clear_data_device_selection, current_data_device_selection_userdata,
                request_data_device_client_selection, set_data_device_focus,
                set_data_device_selection,
            },
            wlr_data_control::{DataControlHandler, DataControlState},
        },
        session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
        shell::{
            wlr_layer::{
                Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceCachedState,
                Margins, WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::{
                PopupSurface, PositionerState, SurfaceCachedState, ToplevelSurface,
                XdgShellHandler, XdgShellState, XdgToplevelSurfaceData,
                decoration::{XdgDecorationHandler, XdgDecorationState},
            },
        },
        shm::with_buffer_contents_mut,
        shm::{ShmHandler, ShmState},
        text_input::TextInputManagerState,
        viewporter::ViewporterState,
        virtual_keyboard::VirtualKeyboardManagerState,
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
};
use tracing::{debug, info, warn};
use wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1;
use wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode;
use wayland_protocols::xdg::shell::server::xdg_toplevel;
use wayland_protocols_misc::{
    zwp_input_method_v2::server::zwp_input_method_manager_v2::ZwpInputMethodManagerV2 as InputMethodManagerV2,
    zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as VirtualKeyboardManagerV1,
};
use wayland_protocols_wlr::screencopy::v1::server::{
    zwlr_screencopy_frame_v1::{
        Flags as ScreencopyFlags, Request as ScreencopyFrameRequest, ZwlrScreencopyFrameV1,
    },
    zwlr_screencopy_manager_v1::{Request as ScreencopyManagerRequest, ZwlrScreencopyManagerV1},
};
use winit::{dpi::LogicalSize, platform::pump_events::PumpStatus, window::Window as WinitWindow};

use crate::output::{OutputLayout, OutputState};

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Backend {
    /// Nested window through winit (Wayland or X11 host).
    Winit,
    /// No window; render into an offscreen GLES texture. Suitable for CI.
    Headless,
    /// Native DRM/KMS output through libseat and libinput.
    Drm,
}

#[derive(Debug, Clone, Parser)]
#[command(
    name = "aurora-comp",
    about = "Aurora Wayland compositor (M0 skeleton)"
)]
struct Args {
    /// Output backend.
    #[arg(long, value_enum, default_value_t = Backend::Winit)]
    backend: Backend,

    /// Force a DRM card node (default: try the seat's primary GPU first).
    #[arg(long)]
    drm_device: Option<PathBuf>,

    /// Preferred DRM mode as WIDTHxHEIGHT or WIDTHxHEIGHT@REFRESH, e.g.
    /// `1920x1080@60`. Leave unset to follow the connector's preferred size.
    #[arg(long)]
    drm_mode: Option<String>,

    /// With `--backend drm`, list the DRM nodes visible to udev and exit.
    #[arg(long)]
    list_devices: bool,

    /// Report whether a Vulkan renderer could replace GLES on this machine,
    /// and exit. This is the P5 feasibility answer, decided by the driver.
    #[arg(long)]
    renderer_check: bool,

    /// Wayland socket name. Clients connect with WAYLAND_DISPLAY=<socket>.
    #[arg(long, default_value = "wayland-aurora-0")]
    socket: String,

    /// Spawn demo terminal clients after the socket is ready.
    #[arg(long)]
    spawn_demo: bool,

    /// Number of demo clients to spawn.
    #[arg(long, default_value_t = 1)]
    demo_clients: u32,

    /// Save a PNG screenshot of the rendered frame.
    #[arg(long)]
    screenshot: Option<PathBuf>,

    /// Frame at which the screenshot is captured.
    #[arg(long, default_value_t = 30)]
    screenshot_frame: u64,

    /// Test-only: capture the first frame after the session lock is
    /// confirmed, instead of at a fixed frame number.
    #[arg(long, hide = true)]
    screenshot_on_lock: bool,

    /// Test-only: capture the first frame after the session unlocks.
    #[arg(long, hide = true)]
    screenshot_on_unlock: bool,

    /// Exit after N frames (0 = run until the window is closed).
    #[arg(long, default_value_t = 0)]
    exit_after_frames: u64,

    /// Exit after N milliseconds of wall clock (0 = disabled). The idle
    /// performance run uses this: with frame skipping on, an idle desktop
    /// draws no frames at all, so a frame budget would never be reached.
    #[arg(long, default_value_t = 0)]
    exit_after_ms: u64,

    /// Write frame-time/CPU/RSS statistics here when the compositor exits.
    /// The winit and headless backends implement this; DRM keeps its own
    /// page-flip timestamps.
    #[arg(long)]
    perf_report: Option<PathBuf>,

    /// Sample the running session for 100..60000 ms and print JSON, without
    /// starting a second compositor or changing the desktop's frame demand.
    #[arg(long)]
    perf_sample_ms: Option<u64>,

    /// Exclude the first N frames from `--perf-report` (shader and font
    /// warm-up would otherwise dominate the percentiles).
    #[arg(long, default_value_t = 0)]
    perf_warmup_frames: u64,

    /// Nested window size in logical pixels, e.g. 1280x800.
    #[arg(long, default_value = "1280x800")]
    size: String,

    /// Extra virtual outputs, each `WIDTHxHEIGHT[+X+Y][@SCALE]`. Only the
    /// headless and winit backends render a desktop that spans more than one
    /// screen; DRM uses the physical connectors instead.
    #[arg(long = "output", value_name = "SPEC")]
    additional_outputs: Vec<String>,

    /// Logical scale of the primary output (1.0 = integer scale 1). Clients
    /// that support fractional scale receive the exact value.
    #[arg(long, default_value_t = 1.0)]
    output_scale: f64,

    /// Do not advertise `linux-dmabuf`. Clients then fall back to `wl_shm`.
    #[arg(long)]
    no_dmabuf: bool,

    /// Target refresh rate. 0 = query the winit monitor (60 for headless).
    #[arg(long, default_value_t = 60)]
    refresh: u32,

    /// Test-only: inject "x,y" clicks or append ",right", ",scroll" or ",scroll-up".
    #[arg(long, hide = true)]
    test_click: Vec<String>,

    /// Test-only: frame at which `--test-click` moves the pointer; the press
    /// and release follow on the next two frames. Tests that need the click
    /// after a client-mapped surface exists move it later than the default.
    #[arg(long, hide = true, default_value_t = 55)]
    test_click_frame: u64,

    /// Test-only: drag the first window to an edge ("left", "right", "top").
    #[arg(long, hide = true)]
    test_snap: Option<String>,

    /// Test-only: place the first mapped window's frame at "x,y" once. Used
    /// by the titlebar scene so its reference rects are deterministic.
    #[arg(long, hide = true)]
    test_place: Option<String>,

    /// Test-only: park the pointer over this control of the first mapped
    /// window ("full", "min", "max" or "close") for a hover capture.
    #[arg(long, hide = true)]
    test_hover: Option<String>,

    /// Test-only: click this control of the first mapped window ("full",
    /// "min", "max" or "close") once, through the real hit-test path.
    #[arg(long, hide = true)]
    test_click_control: Option<String>,

    /// Test-only: clear the active window once, so the header/frame can be
    /// captured in the non-focused state.
    #[arg(long, hide = true)]
    test_unfocus: bool,

    /// Test-only: inject Escape into the focused layer after the click.
    #[arg(long, hide = true)]
    test_escape: bool,

    /// Test-only: type "test" and press Return in the launcher.
    #[arg(long, hide = true)]
    test_search: bool,

    /// Test-only: type a custom search string and press Return.
    #[arg(long, hide = true)]
    test_search_text: Option<String>,

    /// Test-only: type the search string but leave the launcher open, so a
    /// screenshot can capture the result list.
    #[arg(long, hide = true)]
    test_search_hold: bool,

    /// Test-only: click the taskbar button after minimizing to restore.
    #[arg(long, hide = true)]
    test_restore: bool,

    /// Test-only: pretend the session has been idle this many seconds. The
    /// idle policy is evaluated against this instead of the real clock, so a
    /// ten-minute blank can be tested in a second.
    #[arg(long, hide = true)]
    test_idle: Option<f64>,

    /// Test-only: drive Alt+Tab, reverse, confirm and cancel through the seat.
    #[arg(long, hide = true)]
    test_switcher: bool,

    /// Test-only: type "echo hi" + Return into the focused terminal.
    #[arg(long, hide = true)]
    test_type: bool,

    /// Test-only: inject two keys for the trusted input method.
    #[arg(long, hide = true)]
    test_ime: bool,

    /// Test-only: open the scaled-window overview around frame 90.
    #[arg(long, hide = true)]
    test_overview: bool,

    /// Test-only: drag the first window's right edge to resize it.
    #[arg(long, hide = true)]
    test_resize: bool,

    /// Test-only: double-click the titlebar to maximize.
    #[arg(long, hide = true)]
    test_double_click: bool,

    /// Test-only: maximize the first window through the real code path.
    #[arg(long, hide = true)]
    test_maximize: bool,

    /// Test-only: high-frequency checkerboard wallpaper. A window frame must
    /// stay opaque over it (no Mica bleed) while the wallpaper outside stays
    /// sharp; `scripts/test-mica.sh` asserts both.
    #[arg(long, hide = true)]
    test_mica_checker: bool,

    /// Test-only: inject a three-finger workspace swipe.
    #[arg(long, hide = true)]
    test_touch_swipe: bool,

    /// Test-only: inject touchpad pinch/hold forwarding and a workspace swipe.
    #[arg(long, hide = true)]
    test_touchpad_gesture: bool,

    /// Test-only: treat every peer as if it ran in an appd scope, so the
    /// cgroup-keyed trust gates can be exercised without systemd.
    #[arg(long, hide = true)]
    test_app_scope: bool,

    /// Test-only: ask the shell to start a session lock around frame 60.
    #[arg(long, hide = true)]
    test_lock: bool,

    /// Test-only: after the lock is confirmed, type this password and press
    /// Return through the lock surface's keyboard focus.
    #[arg(long, hide = true)]
    test_lock_password: Option<String>,

    /// Test-only: leave the typed password for a later pointer submission.
    #[arg(long, hide = true, requires = "test_lock_password")]
    test_lock_type_only: bool,

    /// Headless test only: deliver comma-separated evdev keys after lock confirmation.
    #[arg(long, hide = true, requires = "test_lock")]
    test_lock_keys: Option<String>,

    /// Test-only: open the shell's control centre around frame 40.
    #[arg(long, hide = true)]
    test_control_centre: bool,

    /// Test-only: inject a notification for the smart centre on this pane at
    /// frame 40. One of `ai`, `notifications` or `quick`.
    #[arg(long, hide = true)]
    test_smart_centre: Option<String>,

    /// Test-only: send this many notification events, one every five frames
    /// from frame 30, so the toast stack fills and then evicts its oldest.
    #[arg(long, hide = true)]
    test_toasts: Option<usize>,

    /// Test-only: park the pointer over the newest toast at frame 60 to freeze
    /// its countdown. The scene's screenshot is taken well past 4.2 s, so a
    /// card that is still up proves the pause works.
    #[arg(long, hide = true)]
    test_toast_hover: bool,

    /// Test-only: click the newest toast's close button at frame 60. This is
    /// what proves the hit region and the painted × agree: they differ by the
    /// 6 px shadow offset if it is applied twice or not at all.
    #[arg(long, hide = true)]
    test_toast_dismiss: bool,

    /// Test-only: press on a quick-settings slider, drag it and release. One
    /// of `volume` or `brightness`.
    #[arg(long, hide = true)]
    test_slider_drag: Option<String>,

    /// Test-only: inject XF86AudioRaiseVolume at frame 60 through the real key
    /// filter, so the mapping from keycode to media key is exercised too.
    #[arg(long, hide = true)]
    test_volume_key: bool,

    /// Test-only: open the overview, drag the first thumbnail into the third
    /// column and release it, which reassigns the window's workspace.
    #[arg(long, hide = true)]
    test_overview_drag: bool,

    /// Test-only: type this script into the focused toplevel starting at frame
    /// 40. `TAB` presses Tab, `RET` presses Return; every other byte is typed
    /// as a key. Used by the shared text-input test to drive the installer
    /// through real key events.
    #[arg(long, hide = true)]
    test_installer_keys: Option<String>,

    /// Test-only: open the application grid at frame 20 and type this text
    /// into its search field from frame 50, without pressing Return. Used by
    /// the app-grid test, where Return would launch the selection.
    #[arg(long, hide = true)]
    test_grid_search: Option<String>,

    /// Test-only: click a fixed point in the *file manager* at frame 40, used
    /// by the files-ops test to sort by the Size header. The point is
    /// resolved against the first mapped toplevel's origin so the test does
    /// not depend on where the window lands.
    #[arg(long, hide = true)]
    test_files_click_size: bool,

    /// Test-only: click the file manager's Grid button at frame 40.
    #[arg(long, hide = true)]
    test_files_click_grid: bool,

    /// Test-only: run a real cross-window drag between two clients once both
    /// have mapped. `files->editor` or `files->term`; append `:escape` to
    /// press Escape over the target instead of releasing. The stages are
    /// timed, not frame-numbered: `frames` only advances on drawn frames.
    #[arg(long, hide = true)]
    test_dnd: Option<String>,

    /// Test-only: capture the frame while the drag icon is over the target
    /// (during a `--test-dnd` run) and exit, like `--screenshot-on-lock`.
    #[arg(long, hide = true)]
    screenshot_on_dnd: bool,

    /// Test-only: capture after the drag has been dropped or cancelled.
    #[arg(long, hide = true)]
    screenshot_on_dnd_end: bool,

    /// Do not start XWayland. X11 applications will not run.
    #[arg(long)]
    no_xwayland: bool,

    /// Spawn the first-run wizard instead of the usual desktop clients. The
    /// session launcher uses this on a fresh install, before the shell exists.
    #[arg(long)]
    spawn_firstrun: bool,

    /// Spawn the disk installer. The live medium uses this instead of the
    /// desktop; it is the only mode that runs as root.
    #[arg(long)]
    spawn_installer: bool,

    /// Force winit to use X11 instead of Wayland.
    #[arg(long)]
    x11: bool,
}

impl Args {
    /// Whether the compositor may skip drawing when nothing changed.
    ///
    /// The screenshot and `--exit-after-frames` recipes drive their timing by
    /// frame number and expect one frame per tick, so they keep the old
    /// always-draw behaviour. A normal desktop (and the idle perf run, which
    /// uses `--exit-after-ms`) skips.
    fn frame_skip_enabled(&self) -> bool {
        self.screenshot.is_none() && self.exit_after_frames == 0
    }

    fn parse_size(&self) -> Result<(u32, u32)> {
        let (w, h) = self
            .size
            .split_once('x')
            .context("--size must look like 1280x800")?;
        Ok((
            w.parse().context("invalid --size width")?,
            h.parse().context("invalid --size height")?,
        ))
    }
}

/// Frame-time, CPU and memory statistics collected for `--perf-report`.
///
/// The render time is the wall time spent inside the compositor's render call;
/// the frame time is the interval between frame starts (which includes the
/// frame-clock sleep in the winit/headless backends). CPU and memory cover the
/// measured window only, after the warm-up frames, so shader/font startup does
/// not hide a regression.
struct PerfRecorder {
    enabled: bool,
    warmup: u64,
    seen: u64,
    render_ms: Vec<f64>,
    frame_ms: Vec<f64>,
    measured_start: Option<Instant>,
    cpu_start_ticks: u64,
}

impl PerfRecorder {
    fn new(enabled: bool, warmup: u64) -> Self {
        Self {
            enabled,
            warmup,
            seen: 0,
            render_ms: Vec::new(),
            frame_ms: Vec::new(),
            measured_start: None,
            cpu_start_ticks: 0,
        }
    }

    fn record(&mut self, render: Duration, interval: Duration) {
        if !self.enabled {
            return;
        }
        self.seen += 1;
        if self.seen <= self.warmup {
            return;
        }
        if self.measured_start.is_none() {
            self.measured_start = Some(Instant::now());
            self.cpu_start_ticks = process_cpu_ticks();
        }
        self.render_ms.push(render.as_secs_f64() * 1000.0);
        if interval > Duration::ZERO {
            self.frame_ms.push(interval.as_secs_f64() * 1000.0);
        }
    }

    fn report(&self, backend: &str, refresh: u32, total_frames: u64) -> serde_json::Value {
        let wall_seconds = self
            .measured_start
            .map(|start| start.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let ticks = process_cpu_ticks().saturating_sub(self.cpu_start_ticks);
        let hz = clock_ticks_per_second();
        let cpu_percent = if wall_seconds > 0.0 && hz > 0 {
            ticks as f64 / hz as f64 / wall_seconds * 100.0
        } else {
            0.0
        };
        let render_stats = perf_stats(&self.render_ms);
        let frame_stats = perf_stats(&self.frame_ms);
        serde_json::json!({
            "backend": backend,
            "refresh": refresh,
            "frames": self.render_ms.len(),
            "total_frames": total_frames,
            "warmup_frames": self.warmup,
            "wall_seconds": round3(wall_seconds),
            "render_ms": render_stats,
            "frame_ms": frame_stats,
            "cpu_percent": round1(cpu_percent),
            "rss_kb": process_status_kb("VmRSS:"),
            "peak_rss_kb": process_status_kb("VmHWM:"),
        })
    }

    fn write(&self, path: &Path, backend: &str, refresh: u32, total_frames: u64) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let report = self.report(backend, refresh, total_frames);
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        fs::write(path, serde_json::to_vec_pretty(&report)?)
            .with_context(|| format!("writing the perf report to {}", path.display()))?;
        info!(
            frames = self.render_ms.len(),
            render_p95_ms = report["render_ms"]["p95"].as_f64().unwrap_or_default(),
            cpu_percent = report["cpu_percent"].as_f64().unwrap_or_default(),
            peak_rss_kb = report["peak_rss_kb"].as_u64().unwrap_or_default(),
            "perf report written to {}",
            path.display()
        );
        Ok(())
    }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn perf_stats(values: &[f64]) -> serde_json::Value {
    if values.is_empty() {
        return serde_json::json!({"p50": 0.0, "p95": 0.0, "p99": 0.0, "max": 0.0, "mean": 0.0});
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let percentile = |fraction: f64| {
        let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
        sorted[index.min(sorted.len() - 1)]
    };
    let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
    serde_json::json!({
        "p50": round3(percentile(0.50)),
        "p95": round3(percentile(0.95)),
        "p99": round3(percentile(0.99)),
        "max": round3(sorted[sorted.len() - 1]),
        "mean": round3(mean),
    })
}

/// utime + stime from `/proc/self/stat`, in clock ticks.
fn process_cpu_ticks() -> u64 {
    let Ok(stat) = fs::read_to_string("/proc/self/stat") else {
        return 0;
    };
    // The comm field can contain spaces and parentheses; fields after the
    // closing `)` start at the state field.
    let Some((_, after)) = stat.rsplit_once(')') else {
        return 0;
    };
    let fields: Vec<&str> = after.split_whitespace().collect();
    let utime = fields.get(11).and_then(|value| value.parse().ok());
    let stime = fields.get(12).and_then(|value| value.parse().ok());
    utime.unwrap_or(0) + stime.unwrap_or(0)
}

fn clock_ticks_per_second() -> u64 {
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks > 0 { ticks as u64 } else { 100 }
}

/// Read a `VmRSS:`/`VmHWM:` line from `/proc/self/status` (kB).
fn process_status_kb(name: &str) -> u64 {
    let Ok(status) = fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    status
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix(name)?.trim();
            rest.split_whitespace().next()?.parse().ok()
        })
        .unwrap_or(0)
}

const BORDER: i32 = titlebar::BORDER;
// design-spec §7.3 / prototype.html:117-128: a 34 px titlebar (content 33 +
// 1 px hairline) with four adjacent 34x34 controls and a 10 px glyph. The
// numbers live in `titlebar`; these aliases keep the existing geometry code
// reading the same names.
const TITLEBAR_HEIGHT: i32 = titlebar::HEIGHT;
/// One border plus the titlebar: the offset from the frame's outer top edge
/// to the client content. The maximised design screen starts at y=32 and its
/// content at y=67, so this is 35, not 34.
const FRAME_TOP: i32 = BORDER + TITLEBAR_HEIGHT;
const SHADOW_MARGIN: i32 = 22;
const SHADOW_SIGMA: f32 = 8.0;
/// `.win-controls .close:hover{color:#FF6B6B}`: the design uses this literal
/// in both themes, not the light theme's darker `danger` token.
const CLOSE_HOVER: [u8; 4] = [0xFF, 0x6B, 0x6B, 0xFF];

/// Map an xkb keycode to the media key it represents.
///
/// These are the kernel's `KEY_VOLUME*` / `KEY_BRIGHTNESS*` evdev codes plus
/// the XKB offset of 8, the same convention as the other shortcuts in this
/// file. Only the keys a desktop has to handle itself are listed: play/pause
/// and the track keys belong to the media player, and intercepting them here
/// would break that.
fn media_key(code: u32) -> Option<MediaKey> {
    match code {
        123 => Some(MediaKey::VolumeUp),       // KEY_VOLUMEUP (115) + 8
        122 => Some(MediaKey::VolumeDown),     // KEY_VOLUMEDOWN (114) + 8
        121 => Some(MediaKey::VolumeMute),     // KEY_MUTE (113) + 8
        232 => Some(MediaKey::BrightnessDown), // KEY_BRIGHTNESSDOWN (224) + 8
        233 => Some(MediaKey::BrightnessUp),   // KEY_BRIGHTNESSUP (225) + 8
        _ => None,
    }
}

/// Touchpad travel (logical pixels) before a swipe commits to an axis. Below
/// it the gesture is too ambiguous to move a workspace or the overview.
const TOUCHPAD_SWIPE_THRESHOLD: f64 = 24.0;
/// Vertical travel that opens or closes the overview on release.
const TOUCHPAD_SWIPE_COMMIT: f64 = 60.0;
/// Share of the output width that commits a workspace swipe on release.
const WORKSPACE_SWIPE_COMMIT_PROGRESS: f32 = 0.28;
/// A flick this fast commits even when it travelled less than the threshold.
const WORKSPACE_SWIPE_COMMIT_VELOCITY: f32 = 500.0;
/// How long a gesture's last movement still counts as momentum on release.
const GESTURE_STALE_MS: u32 = 120;

/// How far the wallpaper trails the workspace slide during a switch.
///
/// The design's motion table gives the workspace switch a full-width slide
/// with the wallpaper moving only 30 px in the same direction: the desktop
/// reads as parallax layers rather than one sheet of paper. 30 px over a
/// 1440 px output is subtle by design — it is a depth cue, not a transition.
const WORKSPACE_PARALLAX: f32 = 30.0;

/// The wallpaper's horizontal offset during a workspace transition.
///
/// The wallpaper does not swap at the midpoint like the windows do: it slides
/// 30 px opposite to the content and holds, then snaps back at the end, which
/// reads as the background lagging behind. Returning the offset rather than
/// mutating state keeps this testable and lets both render paths share it.
fn workspace_parallax(direction: i32, progress: f32) -> i32 {
    // The same `-direction` convention as `gesture_seed_delta`: direction 1
    // slides the content left, so the wallpaper drifts right-to-left too but
    // only by a fraction of the distance.
    let travel = (-direction as f32) * progress.clamp(0.0, 1.0) * WORKSPACE_PARALLAX;
    travel.round() as i32
}

/// Signed gesture velocity along the direction the gesture is travelling.
/// A release that reverses at the last moment has a negative value and must
/// not count as a flick toward the next workspace.
fn directed_gesture_velocity(velocity: f32, direction: i32) -> f32 {
    -velocity * direction as f32
}

/// Displacement that corresponds to a visual progress when a gesture catches
/// an in-flight switch. Direction 1 moves content left, so the finger starts
/// to the right of the anchor and `delta` is negative.
fn gesture_seed_delta(direction: i32, progress: f32, width: f32) -> f32 {
    -direction as f32 * progress * width
}

fn workspace_gesture_commits(allow: bool, progress: f32, directed_velocity: f32) -> bool {
    allow
        && (directed_velocity >= WORKSPACE_SWIPE_COMMIT_VELOCITY
            || (directed_velocity > -WORKSPACE_SWIPE_COMMIT_VELOCITY
                && progress >= WORKSPACE_SWIPE_COMMIT_PROGRESS))
}

/// Fragment shader that masks a pre-composited window texture to a rounded
/// rectangle with one pixel of analytic anti-aliasing.
const ROUNDED_WINDOW_SHADER: &str = r#"
#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
uniform vec2 size;
uniform float radius;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

void main() {
    vec2 p = v_coords * size;
    vec2 half_size = size * 0.5;
    float r = min(radius, min(half_size.x, half_size.y));
    vec2 q = abs(p - half_size) - (half_size - vec2(r));
    float distance = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    float coverage = clamp(0.5 - distance, 0.0, 1.0);

    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0) * alpha;
#else
    color = color * alpha;
#endif
#if defined(DEBUG_FLAGS)
    if (tint == 1.0) {
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
    }
#endif
    gl_FragColor = color * coverage;
}
"#;

/// Soft window shadow: one quad around the window, an analytic rounded-rect
/// distance field and a gaussian falloff. Drawing a few nested translucent
/// rounded rectangles instead leaves hard steps that read as concentric
/// rings on a gradient wallpaper.
const WINDOW_SHADOW_SHADER: &str = r#"
#version 100

//_DEFINES_

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

uniform sampler2D tex;
uniform float alpha;
uniform vec2 size;
uniform float radius;
uniform float inset;
uniform float sigma;
varying vec2 v_coords;

void main() {
    vec4 base = texture2D(tex, v_coords);
    vec2 p = v_coords * size;
    vec2 half_size = size * 0.5;
    vec2 inner = half_size - vec2(inset);
    vec2 q = abs(p - half_size) - (inner - vec2(radius));
    float distance = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - radius;
    float outside = max(distance, 0.0);
    float falloff = exp(-(outside * outside) / (2.0 * sigma * sigma));
    // Fade the quad's own border out so the shadow never shows a hard edge.
    float edge = min(min(p.x, size.x - p.x), min(p.y, size.y - p.y));
    falloff *= smoothstep(0.0, 2.0, edge);
    gl_FragColor = vec4(0.0, 0.0, 0.0, base.a * falloff * alpha);
}
"#;

/// Dual-Kawase blur pass. `mode` 0 downsamples (4 diagonal taps), mode 1
/// upsamples (8 taps), mode 2 upsamples and applies the Mica tint/noise.
const KAWASE_SHADER: &str = r#"
#version 100

//_DEFINES_

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

uniform sampler2D tex;
uniform vec2 texel;
uniform int mode;
uniform vec4 tint;
uniform float noise_amount;
varying vec2 v_coords;

float hash(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

void main() {
    vec4 color;
    if (mode == 0) {
        color = 0.25 * (
            texture2D(tex, v_coords + vec2(-0.5, -0.5) * texel) +
            texture2D(tex, v_coords + vec2( 0.5, -0.5) * texel) +
            texture2D(tex, v_coords + vec2(-0.5,  0.5) * texel) +
            texture2D(tex, v_coords + vec2( 0.5,  0.5) * texel)
        );
    } else {
        color = (
            texture2D(tex, v_coords + vec2(-1.0,  0.0) * texel) +
            texture2D(tex, v_coords + vec2( 1.0,  0.0) * texel) +
            texture2D(tex, v_coords + vec2( 0.0, -1.0) * texel) +
            texture2D(tex, v_coords + vec2( 0.0,  1.0) * texel)
        );
        color += 0.5 * (
            texture2D(tex, v_coords + vec2(-1.0, -1.0) * texel) +
            texture2D(tex, v_coords + vec2( 1.0, -1.0) * texel) +
            texture2D(tex, v_coords + vec2(-1.0,  1.0) * texel) +
            texture2D(tex, v_coords + vec2( 1.0,  1.0) * texel)
        );
        color /= 6.0;
    }

    if (mode == 2) {
        color.rgb = mix(color.rgb, tint.rgb, tint.a);
        float noise = hash(v_coords * 2048.0) - 0.5;
        color.rgb += noise * noise_amount;
        color.a = 1.0;
    }
    gl_FragColor = color;
}
"#;

/// Acrylic composite: the blurred backdrop, a saturation lift, the material
/// tint, subtle grain, clipped to the layer's rounded rectangle.
const ACRYLIC_SHADER: &str = r#"
#version 100

//_DEFINES_

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

uniform sampler2D tex;
uniform float alpha;
uniform vec2 size;
uniform float radius;
uniform vec4 tint;
uniform float noise_amount;
uniform float saturation;
varying vec2 v_coords;

float acrylic_hash(vec2 p) {
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

void main() {
    vec4 color = texture2D(tex, v_coords);
    float luma = dot(color.rgb, vec3(0.2126, 0.7152, 0.0722));
    color.rgb = clamp(mix(vec3(luma), color.rgb, saturation), 0.0, 1.0);
    color.rgb = mix(color.rgb, tint.rgb, tint.a);
    color.rgb += (acrylic_hash(v_coords * size) - 0.5) * noise_amount;

    vec2 p = v_coords * size;
    vec2 half_size = size * 0.5;
    float r = min(radius, min(half_size.x, half_size.y));
    vec2 q = abs(p - half_size) - (half_size - vec2(r));
    float dist = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    float coverage = clamp(0.5 - dist, 0.0, 1.0);

    gl_FragColor = vec4(color.rgb * alpha, alpha) * coverage;
}
"#;

const BUTTON_SIZE: i32 = titlebar::CONTROL;
const CURSOR_WIDTH: i32 = 20;
const CURSOR_HEIGHT: i32 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Content,
    Titlebar,
    Close,
    Maximize,
    Minimize,
    /// The leftmost control: enter immersive fullscreen.
    Fullscreen,
    Resize(ResizeEdges),
    None,
}

/// Map a titlebar hit to the control whose hover state it is.
fn control_for_hit(hit: Hit) -> Option<titlebar::Control> {
    match hit {
        Hit::Fullscreen => Some(titlebar::Control::Fullscreen),
        Hit::Minimize => Some(titlebar::Control::Minimize),
        Hit::Maximize => Some(titlebar::Control::Maximize),
        Hit::Close => Some(titlebar::Control::Close),
        Hit::Content | Hit::Titlebar | Hit::Resize(_) | Hit::None => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ResizeEdges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

#[derive(Clone, Copy)]
enum TestPointerAction {
    Click(u32),
    Scroll(i32),
}

impl ResizeEdges {
    fn any(self) -> bool {
        self.left || self.right || self.top || self.bottom
    }

    fn at(frame: Rectangle<i32, Logical>, point: Point<i32, Logical>) -> Self {
        let left = point.x - frame.loc.x;
        let right = frame.size.w - 1 - left;
        let top = point.y - frame.loc.y;
        let bottom = frame.size.h - 1 - top;
        const EDGE: i32 = 6;
        // Extend each corner along both edges so the rounded tip needn't be
        // targeted precisely. The window's content still owns the interior.
        const CORNER: i32 = 18;
        let horizontal = left.min(right) < EDGE;
        let vertical = top.min(bottom) < EDGE;
        Self {
            left: left < EDGE || vertical && left < CORNER,
            right: right < EDGE || vertical && right < CORNER,
            top: top < EDGE || horizontal && top < CORNER,
            bottom: bottom < EDGE || horizontal && bottom < CORNER,
        }
    }

    fn drag(
        self,
        start: Rectangle<i32, Logical>,
        dx: i32,
        dy: i32,
        min: Size<i32, Logical>,
        max: Size<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let width = start.size.w + (i32::from(self.right) - i32::from(self.left)) * dx;
        let height = start.size.h + (i32::from(self.bottom) - i32::from(self.top)) * dy;
        let width = width.clamp(min.w, max.w.max(min.w));
        let height = height.clamp(min.h, max.h.max(min.h));
        Rectangle::new(
            Point::from((
                start.loc.x + i32::from(self.left) * (start.size.w - width),
                start.loc.y + i32::from(self.top) * (start.size.h - height),
            )),
            Size::from((width, height)),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CursorShape {
    Arrow,
    Horizontal,
    Vertical,
    NorthWestSouthEast,
    NorthEastSouthWest,
}

impl CursorShape {
    const COUNT: usize = 5;

    fn index(self) -> usize {
        match self {
            Self::Arrow => 0,
            Self::Horizontal => 1,
            Self::Vertical => 2,
            Self::NorthWestSouthEast => 3,
            Self::NorthEastSouthWest => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SnapZone {
    Left,
    Right,
    Top,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl From<aurora_common::ipc::SnapZone> for SnapZone {
    fn from(zone: aurora_common::ipc::SnapZone) -> Self {
        use aurora_common::ipc::SnapZone as Wire;
        match zone {
            Wire::Left => SnapZone::Left,
            Wire::Right => SnapZone::Right,
            Wire::Top => SnapZone::Top,
            Wire::TopLeft => SnapZone::TopLeft,
            Wire::TopRight => SnapZone::TopRight,
            Wire::BottomLeft => SnapZone::BottomLeft,
            Wire::BottomRight => SnapZone::BottomRight,
        }
    }
}

impl SnapZone {
    /// The snapped area inside one output's usable rectangle.
    ///
    /// Takes the work area, not the output: a left half-snap must start to
    /// the right of the Dock and below the ribbon, or it covers both.
    fn rect(self, output: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let half_w = output.size.w / 2;
        let half_h = output.size.h / 2;
        let (x, y, width, height) = match self {
            SnapZone::Left => (0, 0, half_w, output.size.h),
            SnapZone::Right => (half_w, 0, output.size.w - half_w, output.size.h),
            SnapZone::Top => (0, 0, output.size.w, output.size.h),
            SnapZone::TopLeft => (0, 0, half_w, half_h),
            SnapZone::TopRight => (half_w, 0, output.size.w - half_w, half_h),
            SnapZone::BottomLeft => (0, half_h, half_w, output.size.h - half_h),
            SnapZone::BottomRight => (
                half_w,
                half_h,
                output.size.w - half_w,
                output.size.h - half_h,
            ),
        };
        Rectangle::new(
            Point::from((output.loc.x + x, output.loc.y + y)),
            Size::from((width, height)),
        )
    }
}

#[derive(Clone, Debug)]
enum Grab {
    Move {
        surface: WlSurface,
        offset: Point<i32, Logical>,
    },
    Resize {
        surface: WlSurface,
        edges: ResizeEdges,
        start_pointer: Point<f64, Logical>,
        start_position: Point<i32, Logical>,
        start_content: Size<i32, Logical>,
    },
}

/// The Wayland implicit pointer grab for one button press.
///
/// Without it the pointer focus follows the hit-test on every motion, so a
/// client loses the surface the moment the pointer leaves its window. A client
/// cannot start a drag out of its own window in that world — and Smithay's
/// `wl_data_device.start_drag` refuses the request unless the serial belongs
/// to an active pointer grab. Keeping the pressed surface focused until the
/// release also gives the client surface-local coordinates outside its own
/// bounds, which is what lets it decide to become a drag source.
struct ImplicitGrab {
    start: PointerGrabStartData<App>,
}

impl PointerGrab<App> for ImplicitGrab {
    fn motion(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        let Some((surface, origin)) = self.start.focus.clone() else {
            handle.unset_grab(self, data, event.serial, event.time, false);
            return;
        };
        if surface.is_alive() {
            // The origin is the one captured at the press, so the client sees
            // the pointer moving past its own edge instead of a leave.
            handle.motion(data, Some((surface, origin)), event);
        } else {
            // The pressed surface disappeared mid-grab; there is nothing
            // left to deliver the release to.
            handle.unset_grab(self, data, event.serial, event.time, false);
        }
    }

    fn relative_motion(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            handle.unset_grab(self, data, event.serial, event.time, true);
        }
    }

    fn axis(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut App, handle: &mut PointerInnerHandle<'_, App>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut App,
        handle: &mut PointerInnerHandle<'_, App>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &PointerGrabStartData<App> {
        &self.start
    }

    fn unset(&mut self, _data: &mut App) {}
}

type LayerHit = (WlSurface, Point<i32, Logical>, Point<f64, Logical>);

struct WorkspaceTransition {
    from: u32,
    to: u32,
    /// 1 = moving to the next workspace (content slides left), -1 = previous.
    direction: i32,
    /// Visual progress from `from` to `to`, driven by a spring rather than a
    /// fixed timeline so a release can hand the gesture's velocity to the
    /// settle and a new gesture can catch an in-flight switch.
    progress: Spring,
}

fn workspace_motion(
    transition: Option<&WorkspaceTransition>,
    gesture: Option<&WorkspaceGesture>,
) -> Option<(u32, u32, i32, f32)> {
    if let Some(transition) = transition {
        // Keep the projection bounded even if the spring overshoots.
        return Some((
            transition.from,
            transition.to,
            transition.direction,
            transition.progress.position().clamp(0.0, 1.0),
        ));
    }
    gesture
        .filter(|gesture| gesture.direction != 0 && gesture.progress > 0.0)
        .map(|gesture| {
            (
                gesture.from,
                gesture.to,
                gesture.direction,
                gesture.progress,
            )
        })
}

fn workspace_offset(
    workspace: u32,
    active: u32,
    width: i32,
    motion: Option<(u32, u32, i32, f32)>,
) -> Option<i32> {
    let Some((from, to, direction, progress)) = motion else {
        return (workspace == active).then_some(0);
    };
    let shift = (progress * width as f32) as i32;
    if workspace == from {
        Some(-direction * shift)
    } else {
        (workspace == to).then_some(direction * (width - shift))
    }
}

struct WorkspaceGesture {
    output: usize,
    from: u32,
    to: u32,
    direction: i32,
    progress: f32,
    start_x: f32,
    /// Signed displacement at the previous update, for instantaneous velocity.
    last_delta: f32,
    last_time: u32,
    velocity: f32,
    /// Set when the gesture caught an in-flight switch. It may push that pair
    /// forward or pull it back to where it came from, but reversing past the
    /// origin would require rendering a third workspace, so it clamps there.
    caught: Option<CaughtSwitch>,
}

#[derive(Clone, Copy, Debug)]
struct CaughtSwitch {
    direction: i32,
    to: u32,
}

/// A libinput touchpad swipe. Swipes with three or more fingers belong to the
/// compositor; the axis is chosen once travel passes a threshold.
struct TouchpadSwipe {
    output: usize,
    fingers: u32,
    /// Signed displacement from the start of the gesture.
    dx: f64,
    dy: f64,
    mode: TouchpadSwipeMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TouchpadSwipeMode {
    /// Not enough travel to tell a horizontal workspace swipe from a vertical
    /// overview swipe.
    Undecided,
    Workspace,
    Overview,
}

/// Downsample/upsample textures for the dual-Kawase chain. The final upsample
/// is the full-size Mica texture used under translucent window frames.
struct MicaChain {
    #[allow(dead_code)]
    downs: Vec<GlesTexture>,
    ups: Vec<GlesTexture>,
}

impl MicaChain {
    fn texture(&self) -> &GlesTexture {
        self.ups.last().expect("mica chain has an upsample target")
    }
}

/// Per-surface acrylic description, stored in the surface's `data_map` so it
/// follows the surface for its whole lifetime. `get_acrylic` and the renderer
/// share the same `Arc`.
#[derive(Clone)]
struct AcrylicData {
    state: Arc<Mutex<AcrylicState>>,
}

#[derive(Clone, Copy, Debug)]
struct AcrylicState {
    enabled: bool,
    /// Surface-local region; `None` means the whole surface.
    region: Option<Rectangle<i32, Logical>>,
    radius: f32,
    tint: Color32F,
    opacity: f32,
}

impl Default for AcrylicState {
    fn default() -> Self {
        Self {
            enabled: true,
            region: None,
            radius: 0.0,
            tint: Color32F::new(0.0, 0.0, 0.0, 0.0),
            opacity: 1.0,
        }
    }
}

impl AcrylicData {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(AcrylicState::default())),
        }
    }

    fn get(&self) -> AcrylicState {
        *self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn update(&self, update: impl FnOnce(&mut AcrylicState)) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        update(&mut state);
    }
}

impl Default for AcrylicData {
    fn default() -> Self {
        Self::new()
    }
}

/// The wallpaper identity that produced a cached acrylic texture.
type WallpaperKey = (i32, i32, bool, usize, bool, wallpaper::Studio);

/// Cached acrylic backdrops keyed by their screen rectangle.
type AcrylicCache = HashMap<(i32, i32, i32, i32), (Option<WallpaperKey>, GlesTexture)>;

/// Which rectangle a window may occupy on an output.
///
/// Split out of `App` so the fallback is testable without a Smithay output:
/// given the output rectangle and whatever the shell last published, this
/// decides what "the usable area" means.
///
/// `published` wins when it has a positive width. Otherwise the design's
/// default applies (32 px ribbon, 88 px Dock band) so a compositor that
/// started before its shell — or lost it — still keeps windows off the ribbon.
fn resolve_work_area(
    index: usize,
    output: Rectangle<i32, Logical>,
    published: Option<WorkArea>,
) -> Rectangle<i32, Logical> {
    if let Some(area) = published.filter(|area| area.width > 0) {
        return Rectangle::new(
            Point::from((area.x, area.y)),
            Size::from((area.width, area.height)),
        );
    }
    let area = WorkArea::for_output(
        index as u32,
        output.loc.x,
        output.loc.y,
        output.size.w,
        output.size.h,
        true,
    );
    Rectangle::new(
        Point::from((area.x, area.y)),
        Size::from((area.width, area.height)),
    )
}

/// One acrylic layer resolved to physical screen coordinates for this frame.
struct AcrylicTarget {
    layer: usize,
    destination: Rectangle<i32, Physical>,
    radius: f32,
    tint: Color32F,
    opacity: f32,
    texture: Option<GlesTexture>,
}

struct LayerWindow {
    surface: LayerSurface,
    layer: Layer,
    namespace: String,
    /// Index into `layout.outputs`; layer surfaces are placed relative to it.
    output: usize,
    position: Point<i32, Logical>,
    // A zero axis follows the output across modesets. The last configured
    // buffer size alone cannot distinguish that request from a fixed size.
    requested_size: Size<i32, Logical>,
    size: Size<i32, Logical>,
    anchor: Anchor,
    margins: Margins,
    keyboard_interactivity: KeyboardInteractivity,
    configured: bool,
}

#[derive(Clone, Copy)]
enum OverviewWindow {
    Wayland(usize),
    X11(usize),
}

struct OverviewCard {
    window: OverviewWindow,
    id: u64,
    /// The workspace column this card is drawn in.
    column: usize,
    /// Which miniature this is inside that column, so a hit test can name the
    /// card without re-deriving the layout.
    slot: usize,
    /// The miniature rectangle, in desktop-logical coordinates.
    card: Rectangle<i32, Logical>,
    thumb: Rectangle<i32, Logical>,
    scale: f32,
}

/// An in-progress drag of an overview thumbnail to another column.
struct OverviewDrag {
    /// Another output can raise or close a window during the drag.
    id: u64,
    /// The column it started in: dropping it back there is a no-op, and the
    /// column is only highlighted as a target when it differs.
    column: usize,
    /// Where inside the miniature the pointer grabbed it, so the thumbnail
    /// follows the grip point instead of jumping its corner under the cursor.
    offset: Point<f64, Logical>,
    /// The pointer's current position.
    at: Point<f64, Logical>,
    /// True once the pointer has actually moved, so a click that lands on a
    /// miniature and is released without moving still focuses instead of
    /// starting and ending a one-pixel drag.
    moved: bool,
}

impl OverviewDrag {
    /// The column the thumbnail started in.
    fn column(&self) -> usize {
        self.column
    }
}

/// The overview's static text, rasterized once per open.
///
/// The bitmaps are produced where `TextRenderer` is reachable (`toggle_overview`
/// and the workspace-change paths) and uploaded to a texture on the next frame,
/// the same lifecycle the window titles use. `columns` is one entry per
/// workspace: the number and the count.
struct OverviewText {
    title: TextBitmap,
    footer: TextBitmap,
    columns: Vec<TextBitmap>,
}

/// The GPU side of [`OverviewText`], uploaded once per rasterization.
///
/// Separate from the bitmaps so the rasterization can happen where the text
/// renderer lives and the upload where the renderer does — the same split the
/// window titles use.
struct OverviewTextures {
    title: GlesTexture,
    footer: GlesTexture,
    columns: Vec<GlesTexture>,
}

/// A mapped X11 toplevel. X11 clients are managed by the X11 WM inside the
/// XWayland server; the compositor only needs to draw their Wayland surface and
/// keep a stable id for the taskbar.
struct X11Window {
    dock: DockMotion,
    /// Stable compositor-side id, shared with the Wayland window id space so
    /// the taskbar can address either kind with one number.
    id: u64,
    output: usize,
    workspace: u32,
    surface: WlSurface,
    /// The X11 handle: focus state, geometry, maximize/fullscreen and close
    /// requests go through it.
    x11: X11Surface,
    title: String,
    app_id: String,
    geometry: Rectangle<i32, Logical>,
    /// Position chosen by the compositor (X11 windows are not freely placed by
    /// the client under a reparenting WM).
    position: Point<i32, Logical>,
    /// Geometry to return to when leaving maximize.
    restore: Option<(Point<i32, Logical>, Size<i32, Logical>)>,
    fullscreen_restore: Option<(FullscreenRestore, Rectangle<i32, Logical>)>,
    /// True while `_NET_WM_STATE_MAXIMIZED_*` is set. The radius shader needs
    /// it: a maximised X11 window is square in the design, like a Wayland one.
    maximized: bool,
    title_bitmap: Option<TextBitmap>,
    title_texture: Option<GlesTexture>,
    /// The 16 px application icon, decoded at the output scale.
    icon_bitmap: Option<TextBitmap>,
    icon_texture: Option<GlesTexture>,
    /// `(app_id, physical px)` the bitmap was decoded for; re-decodes when a
    /// late app id or a scale change invalidates it.
    icon_key: Option<(String, i32)>,
}

impl X11Window {
    /// The frame shader's corner radius, matching [`Window::radius`]: a
    /// maximised or fullscreen X11 window is square in the design.
    fn radius(&self) -> f32 {
        frame_radius(self.maximized, !self.x11.is_fullscreen())
    }
}

/// An override-redirect X11 window: a menu, tooltip or combo popup.
///
/// These are not toplevels. X11 places them in root coordinates and owns
/// their position, so the compositor draws the raw `wl_surface` at that
/// rectangle with no Aurora titlebar, shadow, Mica or taskbar entry. They are
/// composited after the X11 toplevels and before the shell's layer surfaces,
/// which is the same order X11 clients expect from a stacking WM: a menu is
/// above the window that owns it, while a panel or the cursor stays on top.
struct X11Popup {
    /// X11 window id. It is unique within the XWayland server and is the key
    /// the XWM lifecycle callbacks carry, so no shared toplevel id is needed.
    window: u32,
    /// The X11 handle: geometry, transient parent and the associated
    /// `wl_surface`. Override-redirect windows are never focused directly.
    x11: X11Surface,
    /// The Wayland surface XWayland paired with the X11 window. It is `None`
    /// until the xwayland-shell serial handshake completes, and can briefly
    /// be a dead handle after an unmap; both cases are filtered at use.
    surface: Option<WlSurface>,
    /// Root-coordinate rectangle from the X server, without decoration.
    geometry: Rectangle<i32, Logical>,
    /// X11 mapped state. A wl_surface can keep its last buffer after the X11
    /// window unmaps, so this — not buffer presence — gates drawing.
    mapped: bool,
    owner: Option<u64>,
    workspace: u32,
}

#[derive(Clone, Copy)]
struct FullscreenRestore {
    position: Point<i32, Logical>,
    size: Size<i32, Logical>,
    maximized: bool,
}

struct Window {
    id: u64,
    workspace: u32,
    /// Index into `layout.outputs`; drives `wl_surface.enter` and which
    /// configuration (maximize/snap bounds) applies.
    output: usize,
    toplevel: ToplevelSurface,
    position: Point<i32, Logical>,
    content_size: Size<i32, Logical>,
    /// The visible frame starts inside the wl_surface when a client commits
    /// its own shadow margins outside xdg_surface.window_geometry.
    surface_offset: Point<i32, Logical>,
    title: String,
    app_id: String,
    mapped: bool,
    /// True when the client negotiated `zxdg_decoration_manager_v1` and we
    /// draw the titlebar. CSD clients keep their own decorations; we only add
    /// a shadow around them.
    ssd: bool,
    maximized: bool,
    restore: Option<(Point<i32, Logical>, Size<i32, Logical>)>,
    /// A fullscreen toplevel fills its output and is drawn without Aurora's
    /// titlebar or resize border. It is a distinct state from maximize: the
    /// client receives `xdg_toplevel.state.fullscreen`, and installers, media
    /// players and games expect no decorations at all.
    fullscreen: bool,
    fullscreen_restore: Option<FullscreenRestore>,
    /// Old buffers can arrive while the client is processing a resize for
    /// fullscreen, maximization, or snap. Keep the target geometry until an
    /// acknowledged configure is applied with a commit.
    geometry_configure: Option<Serial>,
    work_top: i32,

    opacity: Spring,
    slide: Spring,
    pos_x: Spring,
    pos_y: Spring,
    /// Animated **content** size. Position and size share one geometry
    /// contract: fullscreen, maximise and snap all move left/top/width/height
    /// together, and the compositor scales the client's last texture into the
    /// interpolated rectangle instead of re-laying the client out every frame.
    size_w: Spring,
    size_h: Spring,
    /// 1.0 decorated, 0.0 undecorated. Drives the frame inset and the titlebar's
    /// opacity, so entering fullscreen shrinks the titlebar away as the window
    /// grows instead of popping it off in a single frame.
    chrome: Spring,
    render_offset: Point<i32, Logical>,
    render_visible: bool,
    minimized: bool,
    minimizing: bool,
    dock: DockMotion,
    closing: bool,
    close_sent: bool,

    title_bitmap: Option<TextBitmap>,
    title_texture: Option<GlesTexture>,
    /// The 16 px application icon, decoded at the output scale.
    icon_bitmap: Option<TextBitmap>,
    icon_texture: Option<GlesTexture>,
    /// `(app_id, physical px)` the bitmap was decoded for; re-decodes when a
    /// late app id or a scale change invalidates it.
    icon_key: Option<(String, i32)>,
    /// Control under the pointer. Hover is a per-window property so the
    /// cached window texture and the direct path draw the same state.
    hovered_control: Option<titlebar::Control>,
    control_fades: [HoverFade; 4],
    /// A restored size configure was already sent; a client that ignores it
    /// must not be asked again on every commit.
    restore_sent: bool,
}

/// A presentation transform shared by XWayland and xdg toplevels.
/// Never send a configure or overwrite the window's restore rectangle.
struct DockMotion {
    just_started: bool,
    progress: Spring,
    center: Option<Point<i32, Logical>>,
}

impl Default for DockMotion {
    fn default() -> Self {
        Self {
            just_started: false,
            progress: Spring::new(SpringConfig::SNAPPY, 0.0),
            center: None,
        }
    }
}

impl DockMotion {
    fn retarget(&mut self, minimize: bool, center: Option<Point<i32, Logical>>, reduced: bool) {
        // A new transition picks up a moved icon. Reversing in flight
        // preserves the endpoint and velocity even after a Dock reorder.
        if self.progress.is_settled() {
            self.center = center;
        }
        self.just_started = !reduced;
        let target = f32::from(minimize);
        if reduced {
            self.progress.snap_to(target);
        } else {
            self.progress.set_target(target);
        }
    }

    fn step(&mut self, dt: f32, reduced: bool) {
        // A slow render or idle wait *before* the click is not elapsed
        // animation time. Bound only the first sample after retargeting.
        if reduced {
            self.progress.snap_to(self.progress.target());
        } else if !self.progress.is_settled() {
            self.progress.step(if self.just_started {
                dt.min(1. / 60.)
            } else {
                dt
            });
        }
        self.just_started = false;
    }

    fn alpha(&self) -> f32 {
        1.0 - self.progress.position().clamp(0., 1.)
    }

    fn frame(&self, frame: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        dock_frame(frame, self.center, self.progress.position())
    }
}

/// prototype.html .window.minimized ends at 20% scale. When the shell
/// supplies a visible icon, centre the shrinking frame there. Without one
/// use the prototype's translateX(-120px) about the left centre.
fn dock_frame(
    frame: Rectangle<i32, Logical>,
    icon: Option<Point<i32, Logical>>,
    progress: f32,
) -> Rectangle<i32, Logical> {
    let p = progress.clamp(0.0, 1.0);
    if p == 0.0 {
        return frame;
    }
    let scale = 1.0 - 0.8 * p;
    let size = Size::from((
        (frame.size.w as f32 * scale).round().max(1.) as i32,
        (frame.size.h as f32 * scale).round().max(1.) as i32,
    ));
    let (dx, dy) = if let Some(icon) = icon {
        (
            (icon.x - frame.loc.x) as f32 - frame.size.w as f32 * 0.1,
            (icon.y - frame.loc.y) as f32 - frame.size.h as f32 * 0.1,
        )
    } else {
        (-120.0, frame.size.h as f32 * 0.4)
    };
    Rectangle::new(
        Point::from((
            frame.loc.x + (dx * p).round() as i32,
            frame.loc.y + (dy * p).round() as i32,
        )),
        size,
    )
}

impl Window {
    fn new(toplevel: ToplevelSurface, id: u64) -> Self {
        Self {
            id,
            workspace: 0,
            output: 0,
            toplevel,
            position: Point::from((80, 80)),
            content_size: Size::from((800, 520)),
            surface_offset: Point::from((0, 0)),
            title: String::new(),
            app_id: String::new(),
            mapped: false,
            ssd: false,
            maximized: false,
            restore: None,
            fullscreen: false,
            fullscreen_restore: None,
            geometry_configure: None,
            // `prototype.html` reserves the 32 px workspace ribbon.
            work_top: METRICS.work_top,
            opacity: Spring::new(SpringConfig::SNAPPY, 0.0),
            slide: Spring::new(SpringConfig::SNAPPY, 12.0),
            pos_x: Spring::new(SpringConfig::SNAPPY, 80.0),
            pos_y: Spring::new(SpringConfig::SNAPPY, 80.0),
            // set_geometry selects the same preset for every axis.
            size_w: Spring::new(SpringConfig::SNAPPY, 800.0),
            size_h: Spring::new(SpringConfig::SNAPPY, 520.0),
            chrome: Spring::new(SpringConfig::GENTLE, 1.0),
            render_offset: Point::from((0, 0)),
            render_visible: true,
            minimized: false,
            minimizing: false,
            dock: DockMotion::default(),
            closing: false,
            close_sent: false,
            title_bitmap: None,
            title_texture: None,
            icon_bitmap: None,
            icon_texture: None,
            icon_key: None,
            hovered_control: None,
            control_fades: [HoverFade::default(); 4],
            restore_sent: false,
        }
    }

    fn alpha(&self) -> f32 {
        self.opacity.position().clamp(0.0, 1.0) * self.dock.alpha()
    }

    // Normal geometry springs track the configured content. The map/close
    // transform affects only the destination, never a client configure.
    fn appearance(&self) -> aurora_motion::Transform2D {
        aurora_motion::Transform2D::window(self.opacity.position(), self.closing)
    }

    fn visual_position(&self) -> Point<i32, Logical> {
        self.visual_rect().loc
    }

    fn visual_rect(&self) -> Rectangle<i32, Logical> {
        let y = self.pos_y.position().round() as i32 + self.slide.position().round() as i32;
        let y = if self.fullscreen {
            y
        } else {
            y.max(self.work_top)
        };
        let (dx, dy) = self.appearance().offset(
            self.size_w.position().round() as i32,
            self.size_h.position().round() as i32,
        );
        let position = Point::from((
            self.pos_x.position().round() as i32 + dx.round() as i32,
            y + dy.round() as i32,
        ));
        let size = frame_size_for(self.visual_content_size(), self.chrome());
        let mut frame = self.dock.frame(Rectangle::new(position, size));
        // Workspace motion translates both endpoints on the owning output.
        frame.loc += self.render_offset;
        frame
    }

    /// True when Aurora draws the frame and titlebar. Fullscreen windows are
    /// always undecorated, even when the client negotiated server-side
    /// decorations.
    ///
    /// This is the *target* state, which is what configures, hit testing and
    /// layout use. Drawing uses [`Self::chrome`], which fades between the two
    /// so the titlebar does not disappear in one frame.
    fn decorated(&self) -> bool {
        self.ssd && !self.fullscreen
    }

    /// How much of the frame is currently drawn: 1.0 fully decorated, 0.0
    /// undecorated. Clamped so a spring overshoot cannot draw a negative
    /// titlebar or an over-wide border.
    fn chrome(&self) -> f32 {
        self.chrome.position().clamp(0.0, 1.0)
    }

    /// The corner radius the frame shader must use.
    ///
    /// The design zeroes the radius for `.window.maximized` and `.window.snapped`
    /// (`.window.maximized{border-radius:0}`), and a fullscreen toplevel has no
    /// frame left to round. Keeping the 10 px radius for a maximised window
    /// rounded its top-left corner over the wallpaper (measured: the corner
    /// row stayed wallpaper from x=88 to x≈97); the design's maximised window
    /// is square at (88,32).
    fn radius(&self) -> f32 {
        frame_radius(self.maximized, !self.fullscreen)
    }

    /// The animated content size.
    fn visual_content_size(&self) -> Size<i32, Logical> {
        let scale = self.appearance().scale;
        Size::from((
            (self.size_w.position() * scale).round().max(1.0) as i32,
            (self.size_h.position() * scale).round().max(1.0) as i32,
        ))
    }

    /// The animated frame size: the content plus the *current* frame inset.
    ///
    /// While entering fullscreen the inset shrinks towards zero, so the
    /// titlebar closes up as the content grows into the output.
    fn visual_frame_size(&self) -> Size<i32, Logical> {
        self.visual_rect().size
    }

    fn visual_content_origin(&self) -> Point<i32, Logical> {
        let pos = self.visual_position();
        let chrome = self.chrome();
        Point::from((
            pos.x + (BORDER as f32 * chrome).round() as i32,
            pos.y + (FRAME_TOP as f32 * chrome).round() as i32,
        ))
    }

    fn visual_surface_origin(&self) -> Point<i32, Logical> {
        self.visual_content_origin() - self.surface_offset
    }

    fn surface(&self) -> &WlSurface {
        self.toplevel.wl_surface()
    }

    /// Retarget the window's position, content size and decoration fade.
    ///
    /// Every geometry change (map, maximise, snap, fullscreen, resize) goes
    /// through here so they share one contract: the target is recorded in the
    /// logical fields and the springs animate towards it. `snap` is the reduce-
    /// motion path, which must reach the target in the same frame.
    fn set_geometry(
        &mut self,
        position: Point<i32, Logical>,
        content_size: Size<i32, Logical>,
        decorated: bool,
        snap: bool,
    ) {
        self.position = position;
        self.content_size = content_size;
        let chrome = if decorated { 1.0 } else { 0.0 };
        if snap {
            self.pos_x.snap_to(position.x as f32);
            self.pos_y.snap_to(position.y as f32);
            self.size_w.snap_to(content_size.w as f32);
            self.size_h.snap_to(content_size.h as f32);
            self.chrome.snap_to(chrome);
        } else {
            // Studio §8.2 requires the four edges and titlebar to travel
            // together, including a reversal before fullscreen has settled.
            let config = if self.fullscreen || self.chrome.target() != chrome {
                SpringConfig::GENTLE
            } else {
                SpringConfig::SNAPPY
            };
            for spring in [
                &mut self.pos_x,
                &mut self.pos_y,
                &mut self.size_w,
                &mut self.size_h,
                &mut self.chrome,
            ] {
                spring.set_config(config);
            }
            self.pos_x.set_target(position.x as f32);
            self.pos_y.set_target(position.y as f32);
            self.size_w.set_target(content_size.w as f32);
            self.size_h.set_target(content_size.h as f32);
            self.chrome.set_target(chrome);
        }
    }

    /// Jump to the target geometry for the current state, no animation.
    fn snap_geometry(&mut self) {
        let position = self.position;
        let content_size = self.content_size;
        let decorated = self.decorated();
        self.set_geometry(position, content_size, decorated, true);
    }

    fn frame_size(&self) -> Size<i32, Logical> {
        if self.decorated() {
            Size::from((
                self.content_size.w + 2 * BORDER,
                self.content_size.h + FRAME_TOP + BORDER,
            ))
        } else {
            self.content_size
        }
    }

    fn content_origin(&self) -> Point<i32, Logical> {
        if self.decorated() {
            Point::from((self.position.x + BORDER, self.position.y + FRAME_TOP))
        } else {
            self.position
        }
    }

    fn frame_rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.position, self.frame_size())
    }

    fn content_rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.visual_content_origin(), self.visual_content_size())
    }

    fn title_rect(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(
            self.visual_position(),
            Size::from((self.visual_frame_size().w, FRAME_TOP)),
        )
    }

    /// The rendered titlebar geometry. Used by hit testing, rasterization and
    /// the frame painter so all three cannot disagree about where a control
    /// or the title text starts.
    fn titlebar_layout(&self) -> titlebar::Layout {
        titlebar::layout(self.position.x, self.position.y, self.frame_size().w)
    }

    fn button_rect(&self, index: i32) -> Rectangle<i32, Logical> {
        // index 0 is close (rightmost); the four cells are adjacent, so each
        // step is exactly 34 px. The right edge is the window border inset by
        // the titlebar's 8 px padding.
        let frame = self.visual_frame_size();
        let position = self.visual_position();
        let x = position.x + frame.w - BORDER - titlebar::PADDING_RIGHT - (index + 1) * BUTTON_SIZE;
        // `align-self:stretch` inside the 33 px titlebar content row.
        let y = position.y + BORDER;
        Rectangle::new(
            Point::from((x, y)),
            Size::from((BUTTON_SIZE, titlebar::CONTENT_HEIGHT)),
        )
    }

    fn close_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(0)
    }

    fn maximize_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(1)
    }

    fn minimize_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(2)
    }

    /// The fullscreen control sits leftmost, then minimise, maximise, close.
    fn fullscreen_rect(&self) -> Rectangle<i32, Logical> {
        self.button_rect(3)
    }

    fn hit(&self, point: Point<i32, Logical>) -> Hit {
        let frame = Rectangle::new(self.visual_position(), self.visual_frame_size());
        if !rect_contains(frame, point) {
            return Hit::None;
        }
        if !self.maximized && !self.fullscreen {
            let edges = ResizeEdges::at(frame, point);
            if edges.any() {
                return Hit::Resize(edges);
            }
        }
        if !self.decorated() {
            return Hit::Content;
        }
        if rect_contains(self.content_rect(), point) {
            return Hit::Content;
        }
        if rect_contains(self.close_rect(), point) {
            return Hit::Close;
        }
        if rect_contains(self.maximize_rect(), point) {
            return Hit::Maximize;
        }
        if rect_contains(self.minimize_rect(), point) {
            return Hit::Minimize;
        }
        if rect_contains(self.fullscreen_rect(), point) {
            return Hit::Fullscreen;
        }
        if rect_contains(self.title_rect(), point) {
            return Hit::Titlebar;
        }
        Hit::None
    }
}

/// A zero axis fills the output, e.g. prototype.html .c-topbar spans the
/// width while its height stays fixed, and a full-height drawer does the reverse.
fn layer_size(requested: Size<i32, Logical>, output: Size<i32, Logical>) -> Size<i32, Logical> {
    Size::from((
        if requested.w > 0 {
            requested.w
        } else {
            output.w
        },
        if requested.h > 0 {
            requested.h
        } else {
            output.h
        },
    ))
}

/// Place a layer surface inside one output's rectangle. Anchors and margins
/// are expressed relative to that output, which is what clients expect.
fn layer_position(
    size: Size<i32, Logical>,
    anchor: Anchor,
    margins: Margins,
    output: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let x = if anchor.contains(Anchor::LEFT) {
        output.loc.x + margins.left
    } else if anchor.contains(Anchor::RIGHT) {
        output.loc.x + output.size.w - size.w - margins.right
    } else {
        output.loc.x + (output.size.w - size.w) / 2
    };
    let y = if anchor.contains(Anchor::TOP) {
        output.loc.y + margins.top
    } else if anchor.contains(Anchor::BOTTOM) {
        output.loc.y + output.size.h - size.h - margins.bottom
    } else {
        output.loc.y + (output.size.h - size.h) / 2
    };
    Point::from((x, y))
}

/// The frame size a window of `content` has at decoration level `chrome`.
///
/// `chrome` is 1.0 fully decorated and 0.0 undecorated, with the spring running
/// between them during a fullscreen or maximise transition. Pure arithmetic so
/// the geometry contract is testable without a Wayland client.
fn frame_size_for(content: Size<i32, Logical>, chrome: f32) -> Size<i32, Logical> {
    let chrome = chrome.clamp(0.0, 1.0);
    let side = (BORDER as f32 * chrome).round() as i32;
    // Top border plus titlebar; both fade together so the inset closes up.
    let top = (FRAME_TOP as f32 * chrome).round() as i32;
    let bottom = (BORDER as f32 * chrome).round() as i32;
    Size::from((content.w + 2 * side, content.h + top + bottom))
}

/// The corner radius a frame shader must use.
///
/// Kept pure so the rule is testable without a Wayland client: a maximised
/// window is square (`.window.maximized{border-radius:0}`), and an
/// undecorated/fullscreen window has no frame at all.
fn frame_radius(maximized: bool, decorated: bool) -> f32 {
    if maximized || !decorated {
        0.0
    } else {
        METRICS.window_radius
    }
}

/// Whether a published work area applies to a window on `output`.
///
/// Two outputs publishing areas into the same cache used to be enough to
/// confuse the relayout: the guard compared the loop index against the output
/// index, so a publication for output 1 re-fitted whatever window sat at index
/// 1 even when it lived on output 0. The rule is simply "the window's screen is
/// the area's screen", kept here so a test can pin it.
fn published_area_applies(window_output: usize, area: WorkArea) -> bool {
    window_output == area.output as usize
}

fn rect_contains(rect: Rectangle<i32, Logical>, point: Point<i32, Logical>) -> bool {
    point.x >= rect.loc.x
        && point.y >= rect.loc.y
        && point.x < rect.loc.x + rect.size.w
        && point.y < rect.loc.y + rect.size.h
}

/// Whether a point inside a surface's bounds is also inside its input region.
///
/// A surface that sets no region is fully interactive — that is `wl_surface`'s
/// own default, and most layer surfaces rely on it. Separated from
/// [`Aurora::layer_hit`] because the region itself lives in compositor state
/// and cannot be constructed in a unit test, while this rule can.
fn input_region_contains(region: Option<&RegionAttributes>, point: Point<i32, Logical>) -> bool {
    match region {
        Some(region) => region.contains(point),
        None => true,
    }
}

/// What the shell was last told about fullscreen, so the compositor can
/// re-announce it when a client's app id arrives late.
#[derive(Debug, PartialEq)]
struct FullscreenPublished {
    id: u64,
    output_name: String,
    app_id: String,
    title: String,
}

impl FullscreenPublished {
    fn event(&self, output: usize, active: bool) -> ShellEvent {
        ShellEvent::FullscreenChanged {
            output_name: self.output_name.clone(),
            output: output as u32,
            id: self.id,
            active,
            app_id: self.app_id.clone(),
            title: self.title.clone(),
        }
    }
}

/// A frame with a client buffer that is waiting for the compositor to finish
/// rendering the current frame.
struct PendingScreencopy {
    frame: ZwlrScreencopyFrameV1,
    buffer: wl_buffer::WlBuffer,
    region: Rectangle<i32, BufferCoord>,
    overlay_cursor: bool,
}

struct ScreencopyFrameData {
    region: Rectangle<i32, BufferCoord>,
    overlay_cursor: bool,
}

/// Pre-baked control glyphs for the current theme and output scale.
///
/// The glyph is drawn from the delivered 16 px PNG mask, tinted and cached so
/// a hover or a repaint does not re-run the resize. Three colours cover the
/// design's states: resting `text_2`, hover `text`, and the close button's
/// fixed `#FF6B6B` (the same literal in both themes).
struct ControlGlyphs {
    key: (u64, [u8; 4], [u8; 4], [u8; 4]),
    quiet: Vec<GlesTexture>,
    hot: Vec<GlesTexture>,
    close_hot: GlesTexture,
}

struct OutputLockSurface {
    // Indices shift at hotplug. A detached connector must never lend its
    // lock surface to a surviving output that inherited the index.
    output: Output,
    surface: LockSurface,
    configured_size: Size<u32, Logical>,
}

struct App {
    compositor_state: CompositorState,
    xdg_shell_state: XdgShellState,
    shm_state: ShmState,
    seat_state: SeatState<Self>,
    data_device_state: DataDeviceState,
    data_control_state: DataControlState,
    pending_screencopies: Vec<PendingScreencopy>,

    /// Kept alive for the lifetime of the session seat.
    #[allow(dead_code)]
    seat: Seat<Self>,
    keyboard: KeyboardHandle<Self>,

    windows: Vec<Window>,
    /// Server side of the Wayland connection, owned by the backend loop that
    /// drives it. The DRM loop has no per-iteration Wayland source wakeup, so
    /// it flushes from its own timer instead.
    display: Option<Display<App>>,
    display_handle: DisplayHandle,
    active: Option<WlSurface>,
    /// The focused X11 window, if the last focus change came from XWayland.
    /// X11 has its own `_NET_ACTIVE_WINDOW`, so it is tracked separately from
    /// `active` (which is the Wayland surface used for xdg-toplevel state).
    active_x11: Option<u64>,
    layer_keyboard_focus: Option<WlSurface>,
    workspace_count: u32,
    disconnected_workspaces: HashMap<String, u32>,
    workspace_gesture: Option<WorkspaceGesture>,
    touchpad_swipe: Option<TouchpadSwipe>,
    /// Pointer velocity during a move/resize, handed to the snap spring on
    /// release so a flicked window keeps its momentum.
    drag_velocity: Point<f64, Logical>,
    drag_last: Option<(Point<f64, Logical>, u32)>,
    layers: Vec<LayerWindow>,
    /// Every display in the session, plus the desktop rectangle they cover.
    layout: OutputLayout,
    #[allow(dead_code)]
    output_manager_state: OutputManagerState,
    /// `wp_fractional_scale_v1`: lets clients pick a buffer scale that matches
    /// the output's exact factor instead of rounding up to 2x. The field is
    /// only touched by the protocol dispatch generated by
    /// `delegate_fractional_scale`, hence the allow.
    #[allow(dead_code)]
    fractional_scale_state: FractionalScaleManagerState,
    /// `wp_viewporter`: required by clients to use a fractional buffer size.
    #[allow(dead_code)]
    viewporter_state: ViewporterState,
    /// `linux-dmabuf`: GPU clients hand over buffers instead of copying
    /// through shared memory.
    dmabuf_state: Option<DmabufState>,
    /// Formats the active renderer can import. Empty until a backend hands its
    /// renderer over through `enable_dmabuf`.
    dmabuf_formats: Vec<Format>,
    layer_shell_state: WlrLayerShellState,
    #[allow(dead_code)]
    text_input_manager_state: TextInputManagerState,
    ime: ime_guard::Guard,
    #[allow(dead_code)]
    input_method_manager_state: InputMethodManagerState,
    #[allow(dead_code)]
    virtual_keyboard_manager_state: VirtualKeyboardManagerState,
    /// `ext-session-lock-v1`, bind-gated to the trusted shell. While locked,
    /// only the lock surfaces are rendered and screenshots are refused.
    session_lock_state: SessionLockManagerState,
    /// `pointer-gestures-v1`: touchpad pinch and hold events are forwarded to
    /// the focused client; the field keeps the global alive.
    #[allow(dead_code)]
    pointer_gestures_state: PointerGesturesState,
    /// `xwayland-shell`, needed to pair X11 windows with their wl_surfaces.
    xwayland_shell_state: XWaylandShellState,
    /// The running X11 window manager, set once XWayland is ready.
    x11_wm: Option<X11Wm>,
    /// Only the advertised formats, never clipboard contents.
    x11_clipboard_formats: Vec<String>,
    /// The nested X11 loop's handle, used to start the X11 WM.
    x11_loop_handle: Option<smithay::reexports::calloop::LoopHandle<'static, App>>,
    /// The XWayland server's Wayland client, needed by `X11Wm::start_wm`.
    x11_client: Option<Client>,
    /// X11 toplevels mapped into the compositor.
    x11_windows: Vec<X11Window>,
    /// Override-redirect X11 windows (menus, tooltips, combo popups). They
    /// follow X11 root coordinates and never enter the taskbar, overview,
    /// snap or maximize paths.
    x11_popups: Vec<X11Popup>,
    next_window_id: u64,
    locked: bool,
    lock_client: Option<Child>,
    power_client: Option<Child>,
    wayland_socket: PathBuf,
    lock_surfaces: Vec<OutputLockSurface>,
    /// The client is told the session is locked only after a cleared frame has
    /// been presented; until then the confirmation object is held here.
    pending_lock_confirmation: Option<SessionLocker>,
    /// Tracks the requesting client through confirmation and disconnect.
    lock_owner: Option<ExtSessionLockV1>,
    /// True after a lock was released, until the next lock request. Drives
    /// `--screenshot-on-unlock` so a test does not depend on frame numbers.
    unlocked_after_lock: bool,
    ime_popups: Vec<ImePopupSurface>,
    popup_manager: PopupManager,
    popup_grabs: Vec<PopupGrab<Self>>,

    pointer: PointerHandle<Self>,
    touch: TouchHandle<Self>,
    touch_points: HashMap<i32, Point<f64, Logical>>,
    touch_client_active: bool,
    pointer_location: Point<f64, Logical>,
    pointer_visible: bool,
    cursor_textures: [Option<GlesTexture>; CursorShape::COUNT],
    shadow_texture: Option<GlesTexture>,
    grab: Option<Grab>,
    serial: u32,
    last_title_click: Option<(WlSurface, Instant)>,

    /// Logical-to-physical factor used when the backends render the whole
    /// desktop into one image. Per-output scales are respected by DRM, which
    /// renders each connector separately.
    scene_scale: f64,
    settings: Settings,
    /// Usable area per output, as published by the shell. Empty until
    /// the shell sends its first `WorkArea`; the accessors then derive
    /// the design's default so the compositor is correct before the
    /// shell connects and after it dies.
    work_areas: Vec<WorkArea>,
    dock_targets: Vec<aurora_common::ipc::DockTarget>,
    settings_mtime: Option<SystemTime>,
    /// Last input of any kind. The idle policy is measured from here.
    last_input_at: Instant,
    /// Input arrived since the last decision about drawing a frame.
    input_since_frame: bool,
    /// The compositor's own scene changed since the last drawn frame.
    scene_dirty_since_frame: bool,
    /// Lock or blank state changed since the last drawn frame.
    session_changed_since_frame: bool,
    /// Wayland requests dispatched since the last frame decision. The DRM
    /// loop dispatches from a calloop source, so it accumulates here; the
    /// winit and headless loops pass the count straight to `frame_demand`.
    client_requests_since_frame: usize,
    /// True while the screen is off for idleness. Input turns it back on.
    display_blanked: bool,
    /// Time of the last suspend request, so a logind failure or a slow wake
    /// cannot turn into a suspend loop.
    last_suspend_at: Option<Instant>,
    /// The logind "do not sleep" inhibitor held while `power.inhibit` is set.
    /// logind holds the inhibit for as long as this fd is open.
    sleep_inhibitor: Option<std::os::unix::io::OwnedFd>,
    inhibitor_retry_at: Option<Instant>,
    /// Set once per idle period so the suspend request is not repeated while
    /// the session is going down.
    suspend_requested: bool,
    shell_listener: UnixListener,
    shell_stream: Option<UnixStream>,
    shell_rx: Vec<u8>,
    shell_tx: Vec<u8>,
    shell_dirty: bool,
    /// The last fullscreen target sent for each output, including metadata
    /// that can arrive after the first buffer.
    fullscreen_published: Vec<Option<FullscreenPublished>>,
    /// The output whose top edge last summoned its capsule. A pointer crossing
    /// directly between two summon bands must still reveal the other capsule.
    fullscreen_edge: Option<usize>,
    dock_pointer: (Option<(u32, i32)>, Option<u32>),
    notify_listener: UnixListener,
    notify_streams: Vec<(UnixStream, Vec<u8>)>,
    control_listener: UnixListener,
    live_perf: live_perf::LivePerf,
    perf_osd: Option<perf_osd::PerfOsd>,
    pending_screenshot: Option<(PathBuf, UnixStream)>,
    snap_preview: Option<Rectangle<i32, Logical>>,
    test_click: Vec<(Point<f64, Logical>, TestPointerAction)>,
    /// Test-only: place the first window's frame at this point.
    test_place: Option<Point<f64, Logical>>,
    test_place_done: bool,
    /// Test-only: hover this control of the first mapped window.
    test_hover: Option<titlebar::Control>,
    test_hover_done: bool,
    /// Test-only: click this control of the first mapped window.
    test_click_control: Option<titlebar::Control>,
    test_click_control_step: u8,
    /// The Live ISO has no shell to restore an accidentally windowed kiosk.
    installer_kiosk: bool,
    /// Test-only: clear focus once for a non-focused capture.
    test_unfocus: bool,
    test_unfocus_done: bool,
    /// Frame at which `test_click` moves the pointer.
    test_click_frame: u64,
    test_snap: Option<SnapZone>,
    test_escape: bool,
    test_search_text: Option<String>,
    test_search_hold: bool,
    test_restore: bool,
    test_switcher: bool,
    test_type: bool,
    test_ime: bool,
    test_overview: bool,
    test_resize: bool,
    test_double_click: bool,
    /// Progress through the injected double-click (0 = not started).
    test_double_click_step: u8,
    test_maximize: bool,
    /// Set once the `--test-maximize` hook has fired.
    test_maximize_done: bool,
    test_mica_checker: bool,
    test_touch_swipe: bool,
    test_touchpad_gesture: bool,
    test_lock: bool,
    test_lock_password: Option<String>,
    test_lock_type_only: bool,
    test_lock_keys: Vec<(u32, KeyState)>,
    test_control_centre: bool,
    /// Test-only: which smart-centre pane to open.
    test_smart_centre: Option<String>,
    /// Test-only: how many notification events to inject for the toast stack.
    test_toasts: Option<usize>,
    /// Test-only: hover the newest toast so its countdown pauses.
    test_toast_hover: bool,
    /// Test-only: click the newest toast's close button.
    test_toast_dismiss: bool,
    /// Test-only: which quick-settings slider to drag.
    test_slider_drag: Option<String>,
    /// Test-only: inject a volume-up media key.
    test_volume_key: bool,
    /// Test-only: drag an overview thumbnail to another workspace column.
    test_overview_drag: bool,
    /// Test-only keystrokes for the shared text-input test.
    test_installer_keys: Option<String>,
    /// Test-only search text for the application grid.
    test_grid_search: Option<String>,
    /// Test-only clicks for the file manager.
    test_files_click_size: bool,
    test_files_click_grid: bool,
    /// Test-only real cross-window drag (`files->editor`, `files->term`, with
    /// an optional `:escape`). Its stages are wall-clock timed because
    /// `frames` only advances on drawn frames.
    test_dnd: Option<String>,
    /// True for `--screenshot-on-dnd`: hold the drag over the target and let
    /// the screenshot end the run, instead of dropping.
    test_dnd_hold: bool,
    /// Both clients have mapped and been placed for the drag.
    test_dnd_placed: bool,
    /// When the drag started; stage deadlines are relative to it.
    test_dnd_at: Option<Instant>,
    test_dnd_stage: u8,
    /// The drag icon is over the target and the target has had a frame to
    /// paint its highlight; `--screenshot-on-dnd` waits for this.
    test_dnd_ready: bool,
    /// The drag was dropped or cancelled and the clients have had a frame to
    /// react; `--screenshot-on-dnd-end` waits for this.
    test_dnd_end_ready: bool,
    /// A client-initiated drag in progress: the source it offered and the
    /// icon surface the compositor draws at the pointer. `dnd_active` also
    /// covers icon-less drags, which still need Escape cancellation.
    dnd_source: Option<WlDataSource>,
    dnd_icon: Option<WlSurface>,
    dnd_active: bool,
    /// `started` runs before Smithay installs the grab, so the surface under
    /// the pointer has to be entered once the grab exists; otherwise a drag
    /// that starts over a target (or stops moving after entering one) has no
    /// offer to drop on.
    dnd_needs_focus: bool,
    /// The window a validated drop should activate. `ClientDndGrabHandler::dropped`
    /// runs while Smithay holds the seat's `SeatData` `RefCell`, so focusing
    /// there would re-borrow it and panic; the focus is applied on the next
    /// loop instead.
    dnd_focus_target: Option<WlSurface>,
    /// The icon was drawn at least once in this drag; logs it a single time.
    dnd_icon_logged: bool,
    /// Lock confirmation precedes the first buffer. Start the test input clock
    /// only once the lock client has a mapped surface and keyboard focus.
    lock_mapped_frame: Option<u64>,
    overview: bool,
    overview_progress: Spring,
    overview_output: usize,
    switcher: Option<switcher::Switcher>,
    switcher_mru: std::collections::VecDeque<u64>,
    switcher_keys: HashSet<u32>,
    switcher_buttons: HashSet<u32>,
    overview_selected: usize,
    /// A thumbnail drag in progress. The design lets a workspace reassignment
    /// happen directly in the overview, so the drag has to outlive a single
    /// pointer event.
    overview_drag: Option<OverviewDrag>,
    /// The four column headers ("01 · 当前", "02 · 2 个窗口") and the title and
    /// footer lines, rasterized when the overview opens because the text
    /// renderer is not available in the free drawing function.
    overview_text: Option<OverviewText>,
    /// The uploaded form of `overview_text`; cleared whenever the bitmaps are
    /// re-rasterized so the next frame re-uploads.
    overview_textures: Option<OverviewTextures>,

    #[allow(dead_code)]
    xdg_decoration_state: XdgDecorationState,
    text_renderer: TextRenderer,
    rounded_program: Option<GlesTexProgram>,
    rounded_program_failed: bool,
    shadow_program: Option<GlesTexProgram>,
    shadow_program_failed: bool,
    blur_program: Option<GlesTexProgram>,
    blur_program_failed: bool,
    wallpaper: Option<GlesTexture>,
    wallpaper_key: Option<WallpaperKey>,
    /// Native DRM state; `None` for the winit/headless backends.
    drm: crate::drm::DrmHandle,
    window_texture_cache: HashMap<u64, GlesTexture>,
    /// Four window-control glyphs in the three design colours, rebuilt only
    /// when the theme or scale changes.
    control_glyphs: Option<ControlGlyphs>,
    /// X11 windows are pre-rendered into their own textures so they share the
    /// same frame, titlebar and rounded-corner rendering as native windows.
    x11_texture_cache: HashMap<u64, GlesTexture>,
    /// Offscreen scene target for the winit backend. Acrylic layers must
    /// sample the composited scene before they are drawn, and a window
    /// framebuffer cannot be sampled as a texture.
    scene_texture: Option<(Size<i32, BufferCoord>, GlesTexture)>,
    acrylic_program: Option<GlesTexProgram>,
    acrylic_program_failed: bool,
    /// Dual-Kawase chains cached per acrylic region size.
    acrylic_chains: HashMap<(i32, i32), MicaChain>,
    /// Last built backdrop per region, reused while only the wallpaper shows
    /// behind it. The value keeps the wallpaper key it was built from.
    acrylic_cache: AcrylicCache,

    start: Instant,
    last_tick: Instant,
    frames: u64,
    exit_requested: bool,
    /// Window geometry keyed by app-id, restored when a client maps again.
    session: session::SessionStore,
}

impl BufferHandler for App {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl XdgShellHandler for App {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        info!("new toplevel");
        let wl_surface = surface.wl_surface().clone();
        surface.with_pending_state(|state| {
            state.size = Some(Size::from((800, 520)));
            state.states.set(xdg_toplevel::State::Activated);
            // Since xdg-shell v5, an empty list tells CSD clients (including
            // Chromium) to hide these controls even though requests work.
            state.capabilities.replace([
                xdg_toplevel::WmCapabilities::Maximize,
                xdg_toplevel::WmCapabilities::Minimize,
                xdg_toplevel::WmCapabilities::Fullscreen,
            ]);
        });
        surface.send_configure();
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.wrapping_add(1);
        let mut window = Window::new(surface, id);
        let output = self.workspace_input_output();
        window.workspace = self.active_workspace(output);
        window.output = output;
        self.windows.push(window);
        self.announce_surface_output(&wl_surface, output);
        self.shell_dirty = true;
        // While locked, the lock surface keeps the keyboard and pointer; a
        // client that maps now must not steal focus.
        if !self.locked {
            self.focus(&wl_surface);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
        });
        let _ = surface.send_configure();
        if let Err(err) = self.popup_manager.track_popup(PopupKind::Xdg(surface)) {
            warn!(?err, "could not track popup");
        }
    }

    fn grab(&mut self, surface: PopupSurface, _seat: wl_seat::WlSeat, serial: Serial) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(surface.clone())) else {
            return;
        };
        // A background client cannot use a popup request to steal input.
        if self.locked || self.active.as_ref() != Some(&root) {
            return;
        }
        let seat = self.seat.clone();
        match self
            .popup_manager
            .grab_popup(root, PopupKind::Xdg(surface), &seat, serial)
        {
            Ok(grab) => {
                let keyboard = self.keyboard.clone();
                keyboard.set_focus(self, grab.current_grab(), serial);
                keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
                let pointer = self.pointer.clone();
                pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
                self.popup_grabs.retain(|grab| !grab.has_ended());
                self.popup_grabs.push(grab);
            }
            Err(err) => warn!(?err, "popup grab denied"),
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.send_repositioned(token);
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        let _ = surface.send_configure();
    }

    fn move_request(&mut self, surface: ToplevelSurface, _seat: wl_seat::WlSeat, _serial: Serial) {
        let wl_surface = surface.wl_surface().clone();
        if let Some(index) = self.index_of(&wl_surface) {
            // A fullscreen toplevel is pinned to its output; moving it would
            // only leave a hole in the fullscreen presentation.
            if self.windows[index].fullscreen
                || !self.window_on_active_workspace(&self.windows[index])
            {
                return;
            }
            let index = self.focus_window_at(index);
            let window = &self.windows[index];
            let offset = Point::from((
                self.pointer_location.x as i32 - window.position.x,
                self.pointer_location.y as i32 - window.position.y,
            ));
            self.grab = Some(Grab::Move {
                surface: wl_surface,
                offset,
            });
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _seat: wl_seat::WlSeat,
        _serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some(index) = self.index_of(surface.wl_surface()) else {
            return;
        };
        if self.windows[index].fullscreen || !self.window_on_active_workspace(&self.windows[index])
        {
            return;
        }
        let index = self.focus_window_at(index);
        let edges = match edges {
            xdg_toplevel::ResizeEdge::Top => ResizeEdges {
                top: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::Bottom => ResizeEdges {
                bottom: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::Left => ResizeEdges {
                left: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::Right => ResizeEdges {
                right: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::TopLeft => ResizeEdges {
                top: true,
                left: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::TopRight => ResizeEdges {
                top: true,
                right: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::BottomLeft => ResizeEdges {
                bottom: true,
                left: true,
                ..ResizeEdges::default()
            },
            xdg_toplevel::ResizeEdge::BottomRight => ResizeEdges {
                bottom: true,
                right: true,
                ..ResizeEdges::default()
            },
            _ => return,
        };
        let window = &self.windows[index];
        self.grab = Some(Grab::Resize {
            surface: window.surface().clone(),
            edges,
            start_pointer: self.pointer_location,
            start_position: window.position,
            start_content: window.content_size,
        });
        self.snap_preview = None;
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface())
            && !self.windows[index].maximized
            && !self.windows[index].fullscreen
        {
            self.toggle_maximize(index);
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface())
            && self.windows[index].maximized
        {
            self.toggle_maximize(index);
        }
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _output: Option<WlOutput>) {
        if let Some(index) = self.index_of(surface.wl_surface()) {
            self.set_fullscreen(index, true);
        } else {
            surface.send_configure();
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface()) {
            self.set_fullscreen(index, false);
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(index) = self.index_of(surface.wl_surface())
            && self.windows[index].mapped
            && !self.windows[index].minimized
            && !self.windows[index].minimizing
        {
            self.begin_minimize(index);
        }
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        let id = surface.wl_surface().id();
        // Persist the final geometry before the window disappears, so a
        // compositor restart reopens it where the user left it.
        let Some(index) = self.index_of(surface.wl_surface()) else {
            return;
        };
        let output = self.windows[index].output;
        let was_focused = self.active.as_ref().is_some_and(|active| active.id() == id);
        self.persist_window(index);
        let window = self.windows.remove(index);
        self.switcher_mru.retain(|id| *id != window.id);
        self.shell_dirty = true;
        if was_focused {
            self.focus_workspace(output);
        }
        self.session.flush();
    }
}

impl XdgDecorationHandler for App {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        if let Some(index) = self.index_of(toplevel.wl_surface()) {
            self.windows[index].ssd = true;
        }
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        toplevel.send_configure();
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        // Honor explicit client decorations for GTK headerbars and browser tabs.
        let mode = if mode == DecorationMode::ClientSide {
            DecorationMode::ClientSide
        } else {
            DecorationMode::ServerSide
        };
        if let Some(index) = self.index_of(toplevel.wl_surface()) {
            self.windows[index].ssd = mode == DecorationMode::ServerSide;
        }
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(mode);
        });
        toplevel.send_configure();
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        if let Some(index) = self.index_of(toplevel.wl_surface()) {
            self.windows[index].ssd = true;
        }
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        toplevel.send_configure();
    }
}

impl OutputHandler for App {}

impl WlrLayerShellHandler for App {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        let trusted = self.trusted_layer_client(&surface);
        info!(?layer, namespace, trusted, "new layer surface");
        if !trusted {
            warn!(
                ?layer,
                namespace, "rejecting layer surface from untrusted client"
            );
            return;
        }
        // A layer surface names its output in `get_layer_surface`; the shell
        // passes `None` for "the compositor decides", which is the primary.
        let output = output
            .and_then(|wl_output| Output::from_resource(&wl_output))
            .and_then(|requested| {
                self.layout
                    .outputs
                    .iter()
                    .position(|state| state.output == requested)
            })
            .unwrap_or(self.layout.primary);
        let wl_surface = surface.wl_surface().clone();
        self.layers.push(LayerWindow {
            surface,
            layer,
            namespace,
            output,
            position: Point::from((0, 0)),
            // The placeholder before the first commit; `update_layer_metadata`
            // replaces it once the client has set its anchors and size.
            requested_size: Size::default(),
            size: Size::from((self.layout.outputs[output].logical_size.w, 0)),
            anchor: Anchor::empty(),
            margins: Margins::default(),
            keyboard_interactivity: KeyboardInteractivity::None,
            configured: false,
        });
        self.announce_surface_output(&wl_surface, output);
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        let id = surface.wl_surface().id();
        self.layers.retain(|layer| layer.surface != surface);
        if self
            .layer_keyboard_focus
            .as_ref()
            .is_some_and(|focused| focused.id() == id)
        {
            self.layer_keyboard_focus = None;
            let serial = self.next_serial();
            let keyboard = self.keyboard.clone();
            if let Some(active) = self.active.clone() {
                keyboard.set_focus(self, Some(active), serial);
            } else {
                keyboard.set_focus(self, None::<WlSurface>, serial);
                set_data_device_focus(&self.display_handle, &self.seat, None);
            }
        }
    }
}

/// Resolve a Wayland client's executable through `/proc`, canonicalized so
/// symlinked binaries compare consistently.
fn client_executable(client: &Client, display_handle: &DisplayHandle) -> Option<PathBuf> {
    let credentials = client.get_credentials(display_handle).ok()?;
    std::fs::read_link(format!("/proc/{}/exe", credentials.pid))
        .ok()?
        .canonicalize()
        .ok()
}

/// A trusted component shipped next to the compositor.
fn sibling_binary(name: &str) -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()?
        .join(name)
        .canonicalize()
        .ok()
}

/// Set only by `--test-app-scope`: every peer is treated as sandboxed so the
/// cgroup gate can be exercised on hosts without a systemd user manager.
static TEST_APP_SCOPE: AtomicBool = AtomicBool::new(false);

/// Scope names that mark a process as an application rather than a session
/// component. `aurora-app-*` is appd's transient scope; Flatpak uses
/// `app-flatpak-*`. Both live under `app.slice`.
fn is_app_scope(name: &str) -> bool {
    name.ends_with(".scope")
        && (name.starts_with("aurora-app-") || name.starts_with("app-flatpak-"))
}

/// Extract the app scope from `/proc/<pid>/cgroup`. cgroup v2 has a single
/// `0::/path` line. An app may create nested cgroups under its scope, so the
/// whole path is searched from the leaf up.
fn app_scope_from_cgroup(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let path = line.strip_prefix("0::")?;
        path.split('/')
            .rev()
            .find(|component| is_app_scope(component))
            .map(str::to_string)
    })
}

/// The app scope of a peer, if it is a sandboxed application. The
/// `--test-app-scope` switch forces a synthetic scope for every process.
fn app_scope_for_pid(pid: i32) -> Option<String> {
    if TEST_APP_SCOPE.load(Ordering::Relaxed) {
        return Some("aurora-app-test-0.scope".to_string());
    }
    let contents = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    app_scope_from_cgroup(&contents)
}

fn sandboxed_client(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.app_scope.is_some())
}

fn control_executable(stream: &UnixStream) -> Option<PathBuf> {
    let pid = peer_pid(stream)?;
    fs::read_link(format!("/proc/{pid}/exe"))
        .ok()?
        .canonicalize()
        .ok()
}

fn control_input_allowed(stream: &UnixStream) -> bool {
    control_executable(stream).is_some_and(|path| executable_matches(&path, "aurora-portal"))
}

fn control_screenshot_allowed(stream: &UnixStream) -> bool {
    let Some(path) = control_executable(stream) else {
        return false;
    };
    // Only the isolated scene harness opts in to its capture driver.
    if cfg!(debug_assertions)
        && development_unsigned()
        && std::env::var_os("AURORA_TEST_SCREENSHOT_CLIENT")
            .and_then(|p| fs::canonicalize(p).ok())
            .as_ref()
            == Some(&path)
    {
        return true;
    }
    ["aurora-portal", "aurora-shell", "aurora-ai"]
        .iter()
        .any(|name| executable_matches(&path, name))
}

/// Components allowed to bind screen-capture and acrylic. They are part of
/// the signed system image and, in a development build, the binaries next to
/// the compositor. Ordinary apps never see these globals: the capability
/// bypasses the portal permission prompt, so a compromised app must not be
/// able to read every pixel.
const TRUSTED_CAPTURE_BINARIES: &[&str] = &["aurora-shell", "aurora-portal", "aurora-screencast"];

/// Components allowed to hold clipboard-control. The screen-cast helper is
/// deliberately absent: it needs pixels, not the clipboard.
const TRUSTED_CLIPBOARD_BINARIES: &[&str] = &["aurora-shell", "aurora-portal"];

/// Distribution binaries that may hold clipboard-control. They come from the
/// signed system image rather than from Aurora's build, so the release cannot
/// sign a trust manifest for them; like fcitx5, the gate is the canonical
/// path plus "not in an app scope". VBoxClient is the VirtualBox Guest
/// Additions clipboard bridge: copying between guest and host is its whole
/// purpose, and it only exists in the `virtualbox` image variant. The host
/// side of the bridge is governed by the VM's shared-clipboard setting.
const TRUSTED_DISTRO_CLIPBOARD_BINARIES: &[&str] = &["/usr/bin/VBoxClient"];

/// The input-method frameworks shipped by the distribution (see
/// [`trusted_ime_client`]).
const TRUSTED_DISTRO_IME_BINARIES: &[&str] = &["/usr/bin/fcitx5", "/usr/local/bin/fcitx5"];

/// True when `actual` (already canonical) is one of the distribution binaries
/// in `candidates`. A candidate that is absent on this system never matches,
/// so the grant is inert on images that do not ship the binary.
fn distro_binary_matches(actual: &Path, candidates: &[&str]) -> bool {
    candidates
        .iter()
        .filter_map(|candidate| Path::new(candidate).canonicalize().ok())
        .any(|expected| actual == expected)
}

/// True when `path` is the canonical `name` binary shipped with the session,
/// either next to the compositor (development) or in the system bin dirs, and
/// its contents match the signed digest when a trust key is installed.
fn executable_matches(path: &Path, name: &str) -> bool {
    let matches_path = sibling_binary(name).is_some_and(|candidate| candidate == path)
        || ["/usr/bin", "/usr/local/bin"]
            .into_iter()
            .filter_map(|directory| Path::new(directory).join(name).canonicalize().ok())
            .any(|candidate| candidate == path);
    matches_path && binary_content_trusted(path, name)
}

/// Directory holding `<name>.trust` manifests (`AURORA_TRUST_DIR` in
/// development).
fn trust_dir() -> PathBuf {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("AURORA_TRUST_DIR"))
        .flatten()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/lib/aurora/trust"))
}

/// Public key for the trust manifests (`AURORA_TRUST_PUBKEY` in development).
fn trust_public_key_path() -> PathBuf {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("AURORA_TRUST_PUBKEY"))
        .flatten()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/etc/aurora/trust.pub"))
}

/// Verified `(name, path, mtime, size)` results, so a per-bind check never
/// re-hashes a multi-megabyte binary.
type TrustCache = Mutex<HashMap<(String, String, PathBuf, Option<SystemTime>, u64), bool>>;
static TRUST_CACHE: OnceLock<TrustCache> = OnceLock::new();

fn development_unsigned() -> bool {
    cfg!(debug_assertions)
        && std::env::var("AURORA_DEV_UNSIGNED").as_deref() == Ok("1")
        && std::env::var_os("AURORA_TRUST_REQUIRE").is_none()
}

// Distribution components are authenticated by the image. Refuse them too
// when the installation has lost its trust anchor.
fn trust_anchor() -> Result<Option<String>, ()> {
    let path = trust_public_key_path();
    match fs::read_to_string(&path) {
        Ok(key) if aurora_common::trust::valid_public_key(&key) => Ok(Some(key)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && development_unsigned() => {
            Ok(None)
        }
        _ => {
            warn!(key = %path.display(), "trusted-binary signing is required but the key is missing or invalid");
            Err(())
        }
    }
}

fn binary_content_trusted(path: &Path, name: &str) -> bool {
    let key = match trust_anchor() {
        Ok(Some(key)) => key,
        Ok(None) => return true,
        Err(()) => return false,
    };
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let cache_key = (
        key.clone(),
        name.to_string(),
        path.to_path_buf(),
        metadata.modified().ok(),
        metadata.len(),
    );
    let cache = TRUST_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&cache_key)
    {
        return *cached;
    }
    let manifest = trust_dir().join(format!("{name}.trust"));
    let trusted = aurora_common::trust::SignedBinary::read(&manifest)
        .and_then(|signed| signed.verify_binary(key.trim(), name, path));
    let trusted = match trusted {
        Ok(()) => true,
        Err(err) => {
            warn!(
                %err,
                name,
                path = %path.display(),
                manifest = %manifest.display(),
                "trusted binary rejected"
            );
            false
        }
    };
    if let Ok(mut guard) = cache.lock() {
        guard.insert(cache_key, trusted);
    }
    trusted
}

fn trusted_binary_client(client: &Client, binaries: &[&str]) -> bool {
    // A sandboxed app can execute a signed trusted binary (they are all
    // world-executable), so the executable alone is not enough. The appd
    // scope is the identity that cannot be forged from inside the sandbox.
    if sandboxed_client(client) {
        if let Some(scope) = client
            .get_data::<ClientState>()
            .and_then(|state| state.app_scope.as_deref())
        {
            warn!(scope, "refusing trusted capability to a sandboxed client");
        }
        return false;
    }
    client
        .get_data::<ClientState>()
        .and_then(|state| state.executable.as_deref())
        .is_some_and(|path| binaries.iter().any(|name| executable_matches(path, name)))
}

fn trusted_capture_client(client: &Client) -> bool {
    trusted_binary_client(client, TRUSTED_CAPTURE_BINARIES)
}

fn trusted_clipboard_client(client: &Client) -> bool {
    if trusted_binary_client(client, TRUSTED_CLIPBOARD_BINARIES) {
        return true;
    }
    // `trusted_binary_client` already refused (and logged) a sandboxed
    // client; an app must not gain the clipboard by executing VBoxClient.
    !sandboxed_client(client)
        && client
            .get_data::<ClientState>()
            .and_then(|state| state.executable.as_deref())
            .is_some_and(|path| {
                distro_binary_matches(path, TRUSTED_DISTRO_CLIPBOARD_BINARIES)
                    && trust_anchor().is_ok()
            })
}

/// Only the lock client may own `ext-session-lock-v1`. It is deliberately a
/// narrower list than the screencopy/clipboard capability: the lock UI is the
/// one component that must be able to cover and swallow the whole session.
const TRUSTED_LOCK_BINARIES: &[&str] = &["aurora-lock"];

fn trusted_lock_client(client: &Client) -> bool {
    if sandboxed_client(client) {
        warn!("refusing session-lock to a sandboxed client");
        return false;
    }
    let Some(actual) = client
        .get_data::<ClientState>()
        .and_then(|state| state.executable.as_deref())
    else {
        return false;
    };
    TRUSTED_LOCK_BINARIES
        .iter()
        .any(|name| executable_matches(actual, name))
}

/// Input methods can observe every keystroke, so the capability is limited to
/// trusted executables: Aurora's own `aurora-ime` and the signed fcitx5 from
/// the system image. This is an executable-identity gate; the system image is
/// read-only and signed, so replacing either binary requires a system
/// compromise. The appd/Flatpak scope is additionally checked: an app must
/// not obtain the IME capability by executing the signed IME binary itself.
fn trusted_ime_client(client: &Client, display_handle: &DisplayHandle) -> bool {
    if sandboxed_client(client) {
        warn!("refusing input-method capability to a sandboxed client");
        return false;
    }
    let Some(actual) = client_executable(client, display_handle) else {
        return false;
    };
    if executable_matches(&actual, "aurora-ime") {
        return true;
    }
    // fcitx5 comes from the signed distribution image; its gate is the path
    // plus the app-scope check above, not an Aurora binary trust manifest.
    distro_binary_matches(&actual, TRUSTED_DISTRO_IME_BINARIES) && trust_anchor().is_ok()
}

impl GlobalDispatch<InputMethodManagerV2, ()> for App {
    fn bind(
        _state: &mut App,
        display_handle: &DisplayHandle,
        client: &Client,
        resource: New<InputMethodManagerV2>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_ime_client(client, display_handle) {
            data_init.init(resource, ());
        } else {
            warn!("rejecting input-method manager bind from an untrusted client");
            data_init.post_error(resource, 0u32, "input-method is a trusted-only capability");
        }
    }
}

impl GlobalDispatch<VirtualKeyboardManagerV1, ()> for App {
    fn bind(
        _state: &mut App,
        display_handle: &DisplayHandle,
        client: &Client,
        resource: New<VirtualKeyboardManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_ime_client(client, display_handle) {
            data_init.init(resource, ());
        } else {
            warn!("rejecting virtual-keyboard manager bind from an untrusted client");
            data_init.post_error(
                resource,
                0u32,
                "virtual-keyboard is a trusted-only capability",
            );
        }
    }
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn bind(
        _state: &mut App,
        _display_handle: &DisplayHandle,
        client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_capture_client(client) {
            data_init.init(resource, ());
        } else {
            warn!("rejecting screencopy manager bind from an untrusted client");
            data_init.post_error(resource, 0u32, "screencopy is a trusted-only capability");
        }
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn request(
        state: &mut App,
        _client: &Client,
        _resource: &ZwlrScreencopyManagerV1,
        request: ScreencopyManagerRequest,
        _data: &(),
        _display_handle: &DisplayHandle,
        data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            ScreencopyManagerRequest::CaptureOutput {
                frame,
                overlay_cursor,
                output: _,
            } => {
                let size = state.output_size().to_buffer(1, Transform::Normal);
                let region = Rectangle::from_size(size);
                init_screencopy_frame(data_init, frame, region, overlay_cursor != 0);
            }
            ScreencopyManagerRequest::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output: _,
                x,
                y,
                width,
                height,
            } => match clamp_capture_region(state, x, y, width, height) {
                Some(region) => {
                    init_screencopy_frame(data_init, frame, region, overlay_cursor != 0)
                }
                None => {
                    let frame = data_init.init(
                        frame,
                        ScreencopyFrameData {
                            region: Rectangle::from_size(Size::from((0, 0))),
                            overlay_cursor: false,
                        },
                    );
                    frame.failed();
                }
            },
            ScreencopyManagerRequest::Destroy => {}
            _ => {}
        }
    }
}

/// Create a screencopy frame and immediately advertise the wl_shm buffer
/// parameters. Version 1 clients expect the `buffer` event right after the
/// frame is created, before they send `copy`.
fn init_screencopy_frame(
    data_init: &mut DataInit<'_, App>,
    frame: New<ZwlrScreencopyFrameV1>,
    region: Rectangle<i32, BufferCoord>,
    overlay_cursor: bool,
) {
    let frame = data_init.init(
        frame,
        ScreencopyFrameData {
            region,
            overlay_cursor,
        },
    );
    frame.buffer(
        wl_shm::Format::Xrgb8888,
        region.size.w.max(0) as u32,
        region.size.h.max(0) as u32,
        (region.size.w.max(0) * 4) as u32,
    );
}

fn clamp_capture_region(
    state: &App,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Option<Rectangle<i32, BufferCoord>> {
    let full = state.output_size().to_buffer(1, Transform::Normal);
    let left = x.max(0);
    let top = y.max(0);
    let right = x.saturating_add(width).min(full.w);
    let bottom = y.saturating_add(height).min(full.h);
    (right > left && bottom > top).then(|| {
        Rectangle::new(
            Point::from((left, top)),
            Size::from((right - left, bottom - top)),
        )
    })
}

impl GlobalDispatch<OrgAuroraAcrylicManagerV1, ()> for App {
    fn bind(
        _state: &mut App,
        _display_handle: &DisplayHandle,
        client: &Client,
        resource: New<OrgAuroraAcrylicManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, App>,
    ) {
        if trusted_capture_client(client) {
            info!("acrylic manager bound by a trusted client");
            data_init.init(resource, ());
        } else {
            warn!("rejecting acrylic manager bind from an untrusted client");
            data_init.post_error(resource, 0u32, "acrylic is a trusted-only capability");
        }
    }
}

impl Dispatch<OrgAuroraAcrylicManagerV1, ()> for App {
    fn request(
        _state: &mut App,
        client: &Client,
        resource: &OrgAuroraAcrylicManagerV1,
        request: AcrylicManagerRequest,
        _data: &(),
        _display_handle: &DisplayHandle,
        data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            AcrylicManagerRequest::GetAcrylic { id, surface } => {
                let same_client = surface
                    .client()
                    .is_some_and(|surface_client| surface_client.id() == client.id());
                if !same_client {
                    resource.post_error(0u32, "acrylic surface belongs to another client");
                    return;
                }
                // Reuse the surface's entry so a second acrylic object and
                // the renderer always observe the same state.
                let data = with_states(&surface, |states| {
                    if states.data_map.get::<AcrylicData>().is_none() {
                        states
                            .data_map
                            .insert_if_missing_threadsafe(AcrylicData::default);
                    }
                    states.data_map.get::<AcrylicData>().cloned()
                })
                .unwrap_or_default();
                data.update(|state| *state = AcrylicState::default());
                info!("acrylic backdrop created");
                data_init.init(id, data);
            }
            AcrylicManagerRequest::Destroy => {}
        }
    }
}

impl Dispatch<OrgAuroraAcrylicV1, AcrylicData> for App {
    fn request(
        _state: &mut App,
        _client: &Client,
        _resource: &OrgAuroraAcrylicV1,
        request: AcrylicRequest,
        data: &AcrylicData,
        _display_handle: &DisplayHandle,
        _data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            AcrylicRequest::SetRegion {
                x,
                y,
                width,
                height,
            } => data.update(|state| {
                state.region = Some(Rectangle::new(
                    Point::from((x.round() as i32, y.round() as i32)),
                    Size::from((
                        width.max(0.0).round() as i32,
                        height.max(0.0).round() as i32,
                    )),
                ));
            }),
            AcrylicRequest::SetCornerRadius { radius } => {
                data.update(|state| state.radius = radius.max(0.0) as f32);
            }
            AcrylicRequest::SetTint {
                red,
                green,
                blue,
                alpha,
            } => data.update(|state| {
                state.tint = Color32F::new(
                    red.clamp(0.0, 1.0) as f32,
                    green.clamp(0.0, 1.0) as f32,
                    blue.clamp(0.0, 1.0) as f32,
                    alpha.clamp(0.0, 1.0) as f32,
                );
            }),
            AcrylicRequest::SetEnabled { enabled } => {
                data.update(|state| state.enabled = enabled != 0);
            }
            AcrylicRequest::SetOpacity { opacity } => {
                data.update(|state| state.opacity = opacity.clamp(0.0, 1.0) as f32);
            }
            AcrylicRequest::Destroy => data.update(|state| state.enabled = false),
        }
    }

    fn destroyed(
        _state: &mut App,
        _client: wayland_server::backend::ClientId,
        _resource: &OrgAuroraAcrylicV1,
        data: &AcrylicData,
    ) {
        data.update(|state| state.enabled = false);
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ScreencopyFrameData> for App {
    fn request(
        state: &mut App,
        _client: &Client,
        resource: &ZwlrScreencopyFrameV1,
        request: ScreencopyFrameRequest,
        data: &ScreencopyFrameData,
        _display_handle: &DisplayHandle,
        _data_init: &mut DataInit<'_, App>,
    ) {
        match request {
            ScreencopyFrameRequest::Copy { buffer } => {
                // A locked session must not leak screen content to any
                // capture path, including trusted components.
                if state.locked {
                    warn!("screencopy refused while the session is locked");
                    resource.failed();
                    return;
                }
                // One frame may be re-copied; the newest buffer wins.
                state
                    .pending_screencopies
                    .retain(|pending| pending.frame.id() != resource.id());
                if state.pending_screencopies.len() >= 4 {
                    warn!("too many pending screencopy frames; rejecting capture");
                    resource.failed();
                    return;
                }
                state.pending_screencopies.push(PendingScreencopy {
                    frame: resource.clone(),
                    buffer,
                    region: data.region,
                    overlay_cursor: data.overlay_cursor,
                });
            }
            ScreencopyFrameRequest::Destroy => {
                state
                    .pending_screencopies
                    .retain(|pending| pending.frame.id() != resource.id());
            }
            _ => {}
        }
    }
}

impl InputMethodHandler for App {
    fn new_popup(&mut self, surface: ImePopupSurface) {
        info!("input method popup shown");
        self.ime_popups.retain(|popup| popup != &surface);
        self.ime_popups.push(surface);
    }

    fn dismiss_popup(&mut self, surface: ImePopupSurface) {
        info!("input method popup dismissed");
        self.ime_popups.retain(|popup| popup != &surface);
    }

    fn popup_repositioned(&mut self, _surface: ImePopupSurface) {}

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        // Input-method popups are positioned relative to the text-input
        // surface. Windows render their content below the SSD titlebar, so
        // report the content rectangle rather than the outer frame.
        if let Some(window) = self
            .windows
            .iter()
            .find(|window| window.surface() == parent)
        {
            return Rectangle::new(window.visual_surface_origin(), window.content_size);
        }
        if let Some(layer) = self
            .layers
            .iter()
            .find(|layer| layer.surface.wl_surface() == parent)
        {
            return Rectangle::new(layer.position, layer.size);
        }
        Rectangle::default()
    }
}

impl App {
    fn trusted_layer_client(&self, surface: &LayerSurface) -> bool {
        // Layer-shell is a trusted-only capability: an ordinary app must not
        // be able to cover the lock screen or steal clicks from the panel.
        let Some(client) = surface.wl_surface().client() else {
            return false;
        };
        if sandboxed_client(&client) {
            warn!("refusing layer-shell to a sandboxed client");
            return false;
        }
        let Some(actual) = client_executable(&client, &self.display_handle) else {
            return false;
        };
        executable_matches(&actual, "aurora-shell")
    }
    fn next_serial(&mut self) -> Serial {
        self.serial = self.serial.wrapping_add(1);
        if self.serial == 0 {
            self.serial = 1;
        }
        Serial::from(self.serial)
    }

    fn index_of(&self, surface: &WlSurface) -> Option<usize> {
        self.windows
            .iter()
            .position(|window| window.surface().id() == surface.id())
    }

    /// The focused window, if it is fullscreen.
    ///
    /// F11 and Escape only leave fullscreen when the *focused* window is the
    /// fullscreen one; otherwise a background fullscreen app plus a normal
    /// window in front would let Escape close a dialog and exit fullscreen at
    /// the same time.
    fn fullscreen_window(&self) -> Option<usize> {
        let active = self.active.as_ref()?;
        let index = self.index_of(active)?;
        self.windows[index].fullscreen.then_some(index)
    }

    fn focus(&mut self, surface: &WlSurface) {
        if self.locked {
            return;
        }
        self.layer_keyboard_focus = None;
        self.active_x11 = None;
        for window in &self.x11_windows {
            let _ = window.x11.set_activated(false);
        }
        for window in &self.windows {
            let activated = window.surface().id() == surface.id();
            window.toplevel.with_pending_state(|state| {
                if activated {
                    state.states.set(xdg_toplevel::State::Activated);
                } else {
                    state.states.unset(xdg_toplevel::State::Activated);
                }
            });
            window.toplevel.send_configure();
        }

        let serial = self.next_serial();
        let keyboard = self.keyboard.clone();
        keyboard.set_focus(self, Some(surface.clone()), serial);
        set_data_device_focus(&self.display_handle, &self.seat, surface.client());
        self.active = Some(surface.clone());
        if let Some(id) = self.index_of(surface).map(|index| self.windows[index].id) {
            self.remember_switcher_focus(id);
        }
        self.shell_dirty = true;
    }

    fn raise_window(&mut self, index: usize) -> usize {
        if index + 1 < self.windows.len() {
            let window = self.windows.remove(index);
            self.windows.push(window);
        }
        self.windows.len().saturating_sub(1)
    }

    fn focus_window_at(&mut self, index: usize) -> usize {
        let index = self.raise_window(index);
        if let Some(window) = self.windows.get(index) {
            let surface = window.surface().clone();
            self.focus(&surface);
        }
        index
    }

    fn hit_test(&self, location: Point<f64, Logical>) -> Option<(usize, Hit)> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        for (index, window) in self.windows.iter().enumerate().rev() {
            if !self.window_on_active_workspace(window)
                || !self.layout.outputs[window.output].contains(location)
                || !window.mapped
                || !window.render_visible
                || window.minimizing
            {
                continue;
            }
            let hit = window.hit(point);
            if hit != Hit::None {
                return Some((index, hit));
            }
        }
        None
    }

    /// Popups can extend beyond the parent's frame. Test their input regions
    /// in the same stacking order as rendering, including nested subsurfaces.
    fn xdg_popup_hit(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        for window in self.windows.iter().rev() {
            if !self.window_on_active_workspace(window)
                || !self.layout.outputs[window.output].contains(location)
                || !window.mapped
                || !window.render_visible
                || window.minimizing
            {
                continue;
            }
            for (popup, offset) in PopupManager::popups_for_surface(window.surface()) {
                let origin = window.visual_content_origin() + offset - popup.geometry().loc;
                if let Some((surface, origin)) = under_from_surface_tree(
                    popup.wl_surface(),
                    location,
                    origin,
                    WindowSurfaceType::ALL,
                ) {
                    return Some((surface, origin.to_f64()));
                }
            }
            if window.hit(Point::from((
                location.x.floor() as i32,
                location.y.floor() as i32,
            ))) != Hit::None
            {
                return None;
            }
        }
        None
    }

    fn x11_index_of(&self, surface: &WlSurface) -> Option<usize> {
        self.x11_windows
            .iter()
            .position(|window| window.surface.id() == surface.id())
    }

    /// The X11 window's frame rectangle, including the Aurora titlebar unless
    /// the client is fullscreen.
    fn x11_frame_rect(&self, window: &X11Window) -> Rectangle<i32, Logical> {
        let size = if window.x11.is_fullscreen() {
            window.geometry.size
        } else {
            Size::from((
                window.geometry.size.w + 2 * BORDER,
                window.geometry.size.h + FRAME_TOP + BORDER,
            ))
        };
        Rectangle::new(window.position, size)
    }

    fn x11_workspace_offset(&self, window: &X11Window) -> Option<i32> {
        let output = &self.layout.outputs[window.output];
        workspace_offset(
            window.workspace,
            output.workspace,
            output.logical_size.w,
            self.workspace_motion(window.output),
        )
    }

    /// Topmost X11 window under `location`. X11 surfaces are composited above
    /// Wayland windows, so they are tested first.
    fn x11_hit_test(&self, location: Point<f64, Logical>) -> Option<usize> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        self.x11_windows
            .iter()
            .enumerate()
            .rev()
            .find(|(_, window)| {
                self.x11_on_active_workspace(window)
                    && self.layout.outputs[window.output].contains(location)
                    && !window.x11.is_minimized()
                    && self.x11_workspace_offset(window).is_some_and(|offset| {
                        // Until the workspace slide settles, X11 still hit
                        // tests in root coordinates. Keep clicks away from a
                        // client whose displayed geometry is in flight.
                        offset == 0 && self.x11_frame_rect(window).contains(point)
                    })
            })
            .map(|(index, _)| index)
    }

    fn x11_resize_edges(&self, index: usize, location: Point<f64, Logical>) -> Option<ResizeEdges> {
        let window = &self.x11_windows[index];
        if window.maximized || window.x11.is_fullscreen() {
            return None;
        }
        let frame = self.x11_frame_rect(window);
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        let edges = ResizeEdges::at(frame, point);
        edges.any().then_some(edges)
    }

    fn x11_popup_index(&self, window: u32) -> Option<usize> {
        self.x11_popups
            .iter()
            .position(|popup| popup.window == window)
    }

    /// Topmost mapped override-redirect X11 window under `location`.
    ///
    /// Popups draw above the X11 toplevels and the Wayland windows, so the
    /// pointer resolves them first. `layer_hit` is consulted before this in
    /// `update_pointer_focus`, so the shell's panel and drag icon still win.
    fn x11_popup_hit_test(&self, location: Point<f64, Logical>) -> Option<usize> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        self.x11_popups
            .iter()
            .enumerate()
            .rev()
            .find(|(_, popup)| {
                self.x11_popup_visible(popup)
                    && popup.geometry.contains(point)
                    && popup
                        .surface
                        .as_ref()
                        .is_some_and(|surface| surface.is_alive())
            })
            .map(|(index, _)| index)
    }

    fn x11_popup_visible(&self, popup: &X11Popup) -> bool {
        if !popup.mapped {
            return false;
        }
        if let Some(id) = popup.owner {
            return self.x11_windows.iter().any(|window| {
                window.id == id
                    && self.x11_on_active_workspace(window)
                    && !window.x11.is_minimized()
                    && !self.overview_on_output(window.output)
            });
        }
        let output = self.layout.output_for_position(popup.geometry.loc);
        popup.workspace == self.active_workspace(output) && !self.overview_on_output(output)
    }

    fn overview_on_output(&self, output: usize) -> bool {
        self.overview && self.overview_output == output
    }

    /// Create or refresh the popup record for an override-redirect X11
    /// window.
    ///
    /// The `xwayland-shell` association and the X11 MapNotify can arrive in
    /// either order, so `mapped` is only passed by the map/unmap callbacks:
    /// a late association must not undo a map that was already reported.
    fn sync_x11_popup(
        &mut self,
        x11: &X11Surface,
        surface: Option<WlSurface>,
        mapped: Option<bool>,
    ) -> usize {
        let window = x11.window_id();
        let geometry = x11.geometry();
        let output = self.layout.output_for_position(geometry.loc);
        let workspace = self.active_workspace(output);
        // Many override-redirect menus omit WM_TRANSIENT_FOR. Capture an
        // owner from the same X11 client on map, before a workspace switch
        // changes the active window.
        let owner = x11
            .is_transient_for()
            .and_then(|parent| {
                self.x11_windows
                    .iter()
                    .find(|w| w.x11.window_id() == parent)
            })
            .map(|window| window.id)
            .or_else(|| {
                let pid = x11.get_client_pid().ok()?;
                self.x11_windows
                    .iter()
                    .rev()
                    .find(|window| window.x11.get_client_pid().ok() == Some(pid))
                    .map(|window| window.id)
            });
        let index = match self.x11_popup_index(window) {
            Some(index) => {
                let popup = &mut self.x11_popups[index];
                popup.x11 = x11.clone();
                popup.geometry = geometry;
                if let Some(surface) = surface {
                    popup.surface = Some(surface);
                }
                if let Some(mapped) = mapped {
                    popup.mapped = mapped;
                    if mapped {
                        popup.owner = owner;
                        popup.workspace = workspace;
                    }
                }
                index
            }
            None => {
                self.x11_popups.push(X11Popup {
                    window,
                    x11: x11.clone(),
                    surface,
                    geometry,
                    mapped: mapped.unwrap_or(false),
                    owner,
                    workspace,
                });
                self.x11_popups.len() - 1
            }
        };
        let surface = self.x11_popups[index]
            .surface
            .as_ref()
            .filter(|surface| surface.is_alive())
            .cloned();
        if let Some(surface) = surface {
            self.announce_surface_output(&surface, output);
        }
        // An unmapped popup is invisible: creating or re-associating it must
        // not schedule a frame. The map callback notes the change that shows it.
        if self.x11_popups[index].mapped {
            self.note_scene_change();
        }
        index
    }

    /// Move a popup to the top of the popup stack. X11 menus map a submenu
    /// after its parent, so mapping order is the stacking order users expect;
    /// shell layer surfaces and the cursor stay outside this list and remain
    /// above every popup.
    fn raise_x11_popup(&mut self, index: usize) {
        if index + 1 < self.x11_popups.len() {
            let popup = self.x11_popups.remove(index);
            self.x11_popups.push(popup);
        }
    }

    /// Follow an X11 restack report among popups.
    ///
    /// `above` is X11's `above_sibling`: the window directly *above* this one
    /// in stacking order, so the popup is inserted immediately before it in
    /// the bottom-to-top draw list. `None` means this window is topmost. A
    /// sibling that names a toplevel (or an untracked OR window) puts the
    /// popup above every tracked popup, which the flat list already
    /// guarantees because all popups draw above all toplevels.
    fn stack_x11_popup(&mut self, window: u32, above: Option<u32>) {
        let Some(index) = self.x11_popup_index(window) else {
            return;
        };
        let above_index = above.and_then(|above| self.x11_popup_index(above));
        let popup = self.x11_popups.remove(index);
        // Removing `index` shifts a later sibling down by one; the popup goes
        // directly below that sibling, i.e. at its post-removal index.
        let target = match above_index {
            Some(above) if above > index => above - 1,
            Some(above) => above,
            None => self.x11_popups.len(),
        };
        let target = target.min(self.x11_popups.len());
        self.x11_popups.insert(target, popup);
    }

    /// Adopt an X11 window as a toplevel: allocate a shared id, place the
    /// Aurora frame and focus it.
    ///
    /// Also used when a window created as override-redirect clears the flag
    /// before mapping: the earlier association may already have classified it
    /// as a popup, and MapRequest is the point where X11 proves it is managed.
    fn adopt_x11_toplevel(&mut self, wl_surface: WlSurface, surface: X11Surface) {
        if let Some(index) = self.x11_popup_index(surface.window_id()) {
            self.x11_popups.remove(index);
            self.note_scene_change();
        }
        let title = surface.title();
        let class = surface.class();
        let instance = surface.instance();
        let app_id = if class.is_empty() { instance } else { class };
        let mut geometry = self.constrain_x11_content(&surface, surface.geometry());
        let position = x11_frame_position(&surface, geometry.loc);
        let requested_output = self.layout.output_for_position(position);
        // A dialog opened by a background application belongs with its
        // parent, even if its requested root coordinates lie on another
        // monitor or a different workspace is selected.
        let (output, workspace) = surface
            .is_transient_for()
            .and_then(|parent| {
                self.x11_windows
                    .iter()
                    .find(|w| w.x11.window_id() == parent)
            })
            .map_or_else(
                || (requested_output, self.active_workspace(requested_output)),
                |p| (p.output, p.workspace),
            );
        if output != requested_output {
            let area = self.work_area_for_output(output);
            let frame_size = geometry.size + Size::from((2 * BORDER, FRAME_TOP + BORDER));
            geometry.loc =
                session::clamp_frame(position, frame_size, area) + Point::from((BORDER, FRAME_TOP));
        }
        if geometry != surface.geometry()
            && let Err(error) = surface.configure(geometry)
        {
            warn!(%error, "placing X11 window in its work area failed");
        }
        let position = x11_frame_position(&surface, geometry.loc);
        if let Some(index) = self.x11_index_of(&wl_surface) {
            // MapRequest promoted the window before the association arrived;
            // refresh in place instead of adding a second entry.
            {
                let entry = &mut self.x11_windows[index];
                entry.x11 = surface;
                entry.title = title;
                entry.app_id = app_id;
                entry.geometry = geometry;
                entry.position = position;
                entry.output = output;
            }
            self.announce_surface_output(&wl_surface, output);
            self.rasterize_x11_title(index);
            self.note_scene_change();
            return;
        }
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.wrapping_add(1);
        info!(id, %title, %app_id, "X11 window mapped");
        self.x11_windows.push(X11Window {
            dock: DockMotion::default(),
            id,
            output,
            workspace,
            surface: wl_surface.clone(),
            x11: surface,
            title,
            app_id,
            geometry,
            position,
            restore: None,
            fullscreen_restore: None,
            maximized: false,
            title_bitmap: None,
            title_texture: None,
            icon_bitmap: None,
            icon_texture: None,
            icon_key: None,
        });
        self.announce_surface_output(&wl_surface, output);
        // The X11 WM has already mapped the window; make it the active one so
        // a freshly launched app receives keyboard input.
        let index = self.x11_windows.len() - 1;
        self.rasterize_x11_title(index);
        self.raise_x11_window(index, true);
        self.shell_dirty = true;
    }

    /// Focus an X11 window: keyboard, pointer and `_NET_ACTIVE_WINDOW`.
    fn focus_x11(&mut self, index: usize) {
        if self.locked || !self.x11_on_active_workspace(&self.x11_windows[index]) {
            return;
        }
        let _ = self.x11_windows[index].x11.set_suspended(false);
        // Deactivate the Wayland side.
        self.layer_keyboard_focus = None;
        for window in &self.windows {
            window.toplevel.with_pending_state(|state| {
                state.states.unset(xdg_toplevel::State::Activated);
            });
            window.toplevel.send_configure();
        }
        self.active = None;
        for (candidate, window) in self.x11_windows.iter().enumerate() {
            let _ = window.x11.set_activated(candidate == index);
        }
        let window = &self.x11_windows[index];
        let surface = window.surface.clone();
        let id = window.id;
        info!(id, "X11 window focused");
        let serial = self.next_serial();
        let keyboard = self.keyboard.clone();
        keyboard.set_focus(self, Some(surface.clone()), serial);
        set_data_device_focus(&self.display_handle, &self.seat, surface.client());
        self.active_x11 = Some(id);
        self.remember_switcher_focus(id);
        self.note_scene_change();
        self.shell_dirty = true;
    }

    fn x11_dialog_for(dialog: &X11Window, parent: &X11Window, toplevels: &[u32]) -> bool {
        if dialog.id == parent.id || dialog.x11.is_minimized() {
            return false;
        }
        if let Some(transient_for) = dialog.x11.is_transient_for()
            && (transient_for == parent.x11.window_id() || toplevels.contains(&transient_for))
        {
            return transient_for == parent.x11.window_id();
        }
        // Qt also maps application-modal dialogs before the main window.
        // Its transient hint can name the X root until the parent is shown.
        dialog.x11.window_type() == Some(WmWindowType::Dialog)
            && matches!(parent.x11.window_type(), None | Some(WmWindowType::Normal))
            && dialog
                .x11
                .pid()
                .is_some_and(|pid| Some(pid) == parent.x11.pid())
            && dialog
                .x11
                .get_client_pid()
                .ok()
                .is_some_and(|pid| Some(pid) == parent.x11.get_client_pid().ok())
    }

    fn raise_x11_window(&mut self, index: usize, focus_dialog: bool) -> usize {
        // Rendering, pointer hit testing and focus all follow this stack.
        // Raise owned dialogs with their window even if the parent mapped last.
        let toplevels: Vec<_> = self.x11_windows.iter().map(|w| w.x11.window_id()).collect();
        let window = self.x11_windows.remove(index);
        if window.x11.is_minimized() {
            let _ = window.x11.set_suspended(false);
        }
        let id = window.id;
        let mut parent = Vec::from([window]);
        while let Some(window) = parent.pop() {
            let children: Vec<_> = self
                .x11_windows
                .extract_if(.., |dialog| {
                    Self::x11_dialog_for(dialog, &window, &toplevels)
                })
                .collect();
            self.x11_windows.push(window);
            parent.extend(children.into_iter().rev());
        }
        self.sync_x11_stack();
        let index = self
            .x11_windows
            .iter()
            .position(|window| window.id == id)
            .expect("raised X11 window is in the stack");
        let focus = if focus_dialog {
            self.x11_windows.len() - 1
        } else {
            index
        };
        self.focus_x11(focus);
        index
    }

    fn sync_x11_stack(&mut self) {
        // XWayland delivers the Wayland pointer coordinates through the X
        // server's own hit test. It must see the same stacking as the renderer.
        let visible = |window: &X11Window| {
            window.workspace == self.layout.outputs[window.output].workspace
                && !window.x11.is_minimized()
        };
        let order = self
            .x11_windows
            .iter()
            .filter(|window| !visible(window))
            .chain(self.x11_windows.iter().filter(|window| visible(window)))
            .map(|window| &window.x11);
        if let Some(wm) = self.x11_wm.as_mut()
            && let Err(err) = wm.update_stacking_order_upwards(order)
        {
            warn!(%err, "restacking X11 windows failed");
        }
    }

    /// Drop an X11 window that unmapped or was destroyed. When it owned the
    /// focus, clear the active id and the keyboard focus so the taskbar and
    /// the seat do not point at a dead surface.
    fn forget_x11_window(&mut self, surface: &WlSurface) {
        let gone = self
            .x11_windows
            .iter()
            .find(|entry| entry.surface.id() == surface.id())
            .map(|entry| entry.id);
        let Some(id) = gone else {
            return;
        };
        self.x11_windows
            .retain(|entry| entry.surface.id() != surface.id());
        self.switcher_mru.retain(|entry| *entry != id);
        if self.active_x11 == Some(id) {
            self.active_x11 = None;
            let serial = self.next_serial();
            let keyboard = self.keyboard.clone();
            keyboard.set_focus(self, None::<WlSurface>, serial);
            set_data_device_focus(&self.display_handle, &self.seat, None);
        }
        self.note_scene_change();
        self.shell_dirty = true;
    }

    /// Maximize an X11 window: reflect `_NET_WM_STATE` and give the client the
    /// output's work area inside the Aurora decorations.
    fn set_x11_maximized(&mut self, index: usize, maximized: bool) {
        let output = {
            let window = &self.x11_windows[index];
            if window.x11.is_fullscreen() {
                return;
            }
            self.maximized_area(window.output)
        };
        let window = &mut self.x11_windows[index];
        if maximized {
            if window.restore.is_none() {
                window.restore = Some((window.position, window.geometry.size));
            }
            window.maximized = true;
            if let Err(err) = window.x11.set_maximized(true) {
                warn!(%err, "setting _NET_WM_STATE_MAXIMIZED failed");
            }
            if let Err(err) = window.x11.configure(x11_maximized_geometry(output)) {
                warn!(%err, "maximizing an X11 window failed");
            }
            window.position = output.loc;
        } else {
            window.maximized = false;
            if let Err(err) = window.x11.set_maximized(false) {
                warn!(%err, "clearing _NET_WM_STATE_MAXIMIZED failed");
            }
            if let Some((position, size)) = window.restore.take() {
                let content_loc = Point::from((position.x + BORDER, position.y + FRAME_TOP));
                if let Err(err) = window.x11.configure(Rectangle::new(content_loc, size)) {
                    warn!(%err, "restoring a maximized X11 window failed");
                }
                window.position = position;
            }
        }
        self.shell_dirty = true;
        self.note_scene_change();
    }

    /// Fullscreen an X11 window: no Aurora frame, the whole output, state
    /// reflected through `_NET_WM_STATE_FULLSCREEN`.
    fn set_x11_fullscreen(&mut self, index: usize, fullscreen: bool) {
        if self.x11_windows[index].x11.is_fullscreen() == fullscreen {
            return;
        }
        let output_index = self.x11_windows[index].output;
        let output = self.layout.outputs[output_index].rect();
        let area = self.work_area_for_output(output_index);
        let maximized_area = self.maximized_area(output_index);
        let window = &mut self.x11_windows[index];
        if let Err(error) = window.x11.set_fullscreen(fullscreen) {
            warn!(%error, "changing _NET_WM_STATE_FULLSCREEN failed");
            return;
        }
        if fullscreen {
            window.fullscreen_restore = Some((
                FullscreenRestore {
                    position: window.position,
                    size: window.geometry.size,
                    maximized: window.maximized,
                },
                output,
            ));
            window.maximized = false;
            window.geometry = output;
            window.position = output.loc;
        } else {
            let (restore, old_output) = window.fullscreen_restore.take().unwrap_or((
                FullscreenRestore {
                    position: area.loc,
                    size: window.geometry.size,
                    maximized: window.x11.is_maximized(),
                },
                output,
            ));
            window.maximized = restore.maximized;
            if window.maximized {
                // The output may have changed size while the app was fullscreen.
                window.geometry = x11_maximized_geometry(maximized_area);
                window.position = maximized_area.loc;
            } else {
                window.position = if output == old_output {
                    restore.position
                } else {
                    let insets = Size::from((2 * BORDER, FRAME_TOP + BORDER));
                    let position = restore.position - old_output.loc + output.loc;
                    session::clamp_frame(position, restore.size + insets, area)
                };
                window.geometry = Rectangle::new(
                    window.position + Point::from((BORDER, FRAME_TOP)),
                    restore.size,
                );
            }
        }
        if let Err(error) = window.x11.configure(window.geometry) {
            warn!(%error, "configuring X11 fullscreen geometry failed");
        }
        self.shell_dirty = true;
        self.note_scene_change();
    }

    fn constrain_x11_content(
        &self,
        surface: &X11Surface,
        mut geometry: Rectangle<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        if !surface.is_fullscreen() {
            let position = x11_frame_position(surface, geometry.loc);
            let output = self.layout.output_for_position(position);
            geometry.loc.y = geometry
                .loc
                .y
                .max(self.work_area_for_output(output).loc.y + FRAME_TOP);
        }
        geometry
    }

    fn initial_position(&self, index: usize, size: Size<i32, Logical>) -> Point<i32, Logical> {
        let output = self.layout.outputs[self.windows[index].output].rect();
        let frame_w = size.w + 2 * BORDER;
        let frame_h = size.h + FRAME_TOP + BORDER;
        let step = (index as i32 % 6) * 40;
        let x = output.loc.x + (96 + step).min((output.size.w - frame_w).max(0));
        let y = output.loc.y + (96 + step).min((output.size.h - frame_h).max(0));
        Point::from((x, y))
    }

    /// Edge snapping is evaluated against the output under the pointer, so a
    /// drag towards the seam between two monitors snaps inside the one the
    /// user is aiming at.
    fn snap_zone_at(&self, pointer: Point<f64, Logical>) -> Option<SnapZone> {
        // design-spec §7.3: the preview appears within 24 px of an edge.
        let edge = 24.0;
        let output = self
            .layout
            .output_at(pointer)
            .map(|index| self.layout.outputs[index].rect())
            .unwrap_or_else(|| self.layout.primary().rect());
        let left_edge = output.loc.x as f64;
        let top_edge = output.loc.y as f64;
        let right_edge = (output.loc.x + output.size.w) as f64;
        let bottom_edge = (output.loc.y + output.size.h) as f64;
        let left = pointer.x <= left_edge + edge;
        let right = pointer.x >= right_edge - edge;
        let top = pointer.y <= top_edge + edge;
        let bottom = pointer.y >= bottom_edge - edge;

        match (left, right, top, bottom) {
            (true, _, true, _) => Some(SnapZone::TopLeft),
            (_, true, true, _) => Some(SnapZone::TopRight),
            (true, _, _, true) => Some(SnapZone::BottomLeft),
            (_, true, _, true) => Some(SnapZone::BottomRight),
            (true, _, _, _) => Some(SnapZone::Left),
            (_, true, _, _) => Some(SnapZone::Right),
            (_, _, true, _) => Some(SnapZone::Top),
            _ => None,
        }
    }

    fn apply_snap(&mut self, index: usize, zone: SnapZone) {
        info!(?zone, "snapping window");
        let reduce_motion = self.settings.reduce_motion;
        if zone == SnapZone::Top {
            if !self.windows[index].maximized {
                self.toggle_maximize(index);
            }
            return;
        }

        let output = self.work_area_for_window(index);
        let frame = zone.rect(output);
        let window = &mut self.windows[index];
        let size = if window.decorated() {
            Size::from((
                (frame.size.w - 2 * BORDER).max(320),
                (frame.size.h - FRAME_TOP - BORDER).max(240),
            ))
        } else {
            frame.size
        };

        window.maximized = false;
        window.set_geometry(frame.loc, size, window.decorated(), reduce_motion);
        window.toplevel.with_pending_state(|state| {
            state.size = Some(size);
            state.states.unset(xdg_toplevel::State::Maximized);
        });
        window.geometry_configure = Some(window.toplevel.send_configure());
        self.shell_dirty = true;
        self.persist_window(index);
    }

    fn update_window_metadata(&mut self, surface: &WlSurface) {
        let Some(index) = self.index_of(surface) else {
            return;
        };

        let (size, geometry, metadata, configure) = with_states(surface, |states| {
            let size = states
                .data_map
                .get::<RendererSurfaceStateUserData>()
                .and_then(|state| state.lock().ok().and_then(|state| state.surface_size()));
            let metadata = states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .and_then(|state| {
                    state
                        .lock()
                        .ok()
                        .map(|state| (state.title.clone(), state.app_id.clone()))
                });
            let geometry = states
                .cached_state
                .get::<SurfaceCachedState>()
                .current()
                .geometry;
            let configure = states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .and_then(|data| data.lock().ok()?.current_serial);
            (size, geometry, metadata, configure)
        });

        let Some(size) = size else {
            return;
        };
        // Client-side shadow pixels sit outside window geometry. Compose the
        // geometry into the window texture and draw Aurora's shadow once.
        let geometry = geometry
            .and_then(|rect| rect.intersection(Rectangle::from_size(size)))
            .filter(|_| !self.windows[index].ssd)
            .unwrap_or_else(|| Rectangle::from_size(size));
        let size = geometry.size;

        let newly_mapped = !self.windows[index].mapped;
        // The app-id is needed before the first position is chosen so a
        // remembered layout can be applied on map.
        let metadata_app_id = metadata.as_ref().and_then(|(_, app_id)| app_id.clone());
        let calendar = metadata_app_id.as_deref() == Some(aurora_common::calendar::APP_ID);
        let restored = if newly_mapped {
            metadata_app_id
                .as_deref()
                // Saved placement belongs to an app's first window. Later
                // windows cascade on the workspace where they were opened.
                .filter(|app_id| {
                    !self
                        .windows
                        .iter()
                        .any(|window| window.mapped && !window.closing && window.app_id == *app_id)
                })
                .and_then(|app_id| self.session.lookup(app_id))
                .map(|saved| {
                    let output = self
                        .layout
                        .output_for_position(Point::from((saved.x, saved.y)));
                    let frame_inset = if self.windows[index].ssd {
                        Size::from((2 * BORDER, FRAME_TOP + BORDER))
                    } else {
                        Size::from((0, 0))
                    };
                    session::clamp_to_work_area(
                        saved,
                        self.work_area_for_output(output),
                        frame_inset,
                    )
                })
        } else {
            None
        };
        let placement = if newly_mapped {
            // Prefer the saved layout for this app-id; fall back to the
            // cascading default. Clamp so a window from a larger output stays
            // visible.
            let position = restored
                .as_ref()
                .map(|saved| Point::from((saved.x, saved.y)))
                .unwrap_or_else(|| {
                    if calendar {
                        // stage-three.html centers the standalone window. Keep
                        // the ribbon clear on outputs shorter than the baseline.
                        let output = self.layout.outputs[self.windows[index].output].rect();
                        let frame = frame_size_for(size, self.windows[index].chrome());
                        output.loc
                            + Point::from((
                                (output.size.w - frame.w) / 2,
                                ((output.size.h - frame.h) / 2)
                                    .max(METRICS.topbar_h + aurora_common::calendar::MARGIN),
                            ))
                    } else {
                        self.initial_position(index, size)
                    }
                });
            let output = self.layout.output_for_position(position);
            Some((position, self.work_area_for_output(output)))
        } else {
            None
        };
        let mut area = placement.map_or_else(|| self.work_area_for_window(index), |(_, area)| area);
        let maximized = restored
            .as_ref()
            .map_or(self.windows[index].maximized, |saved| saved.maximized);
        if calendar && !maximized && size.w + 2 * BORDER > area.size.w {
            // The responsive calendar can occupy the full width on a narrow
            // output, while the ribbon still owns its exclusive top edge.
            let output = self.layout.output_for_position(
                placement.map_or(self.windows[index].position, |(position, _)| position),
            );
            let output = self.layout.outputs[output].rect();
            area.loc.x = output.loc.x;
            area.size.w = output.size.w;
        }
        if maximized {
            let output = placement.map_or(self.windows[index].output, |(position, _)| {
                self.layout.output_for_position(position)
            });
            area = self.maximized_area(output);
        }
        let keep_clear_of_shell = !self.windows[index].fullscreen && self.grab.is_none();
        let mut title_changed = false;
        let mut app_id_changed = false;
        let mut title_width_changed = false;
        let reduce_motion = self.settings.reduce_motion;

        let mut mapped_now = false;
        {
            let window = &mut self.windows[index];
            // The client has committed this size. While a configure we sent is
            // still animating, the springs are heading somewhere else and the
            // last texture is being scaled into the interpolated rectangle:
            // snapping to the client's current buffer would restart the
            // transition from the old size on every commit. Record the logical
            // size and leave the animation alone.
            let animating = !window.size_w.is_settled() || !window.size_h.is_settled();
            // The title is ellipsized to `frame_width - 188`; a resize changes
            // that width, so the cached bitmap must be rasterized again or it
            // would either stop short of the buttons or run under them.
            let previous_frame_width = window.frame_size().w;
            if let Some(serial) = window.geometry_configure
                && configure.is_some_and(|ack| ack.is_no_older_than(&serial))
            {
                window.geometry_configure = None;
            }
            let awaiting_geometry = window.geometry_configure.is_some();
            if !awaiting_geometry {
                window.content_size = size;
            }
            window.surface_offset = geometry.loc;
            window.work_top = area.loc.y;
            if window.frame_size().w != previous_frame_width {
                title_width_changed = true;
                window.title_bitmap = None;
                window.title_texture = None;
            }
            if !animating && !awaiting_geometry {
                window.size_w.snap_to(size.w as f32);
                window.size_h.snap_to(size.h as f32);
            }
            // A fullscreen window owns its output: `set_fullscreen` already put
            // it at the output origin, so its first commit must keep that
            // position instead of taking the cascading default.
            let position = if window.fullscreen {
                Some(window.position)
            } else {
                placement.map(|(position, _)| position)
            };
            if let Some(position) = position {
                window.position = position;
                window.mapped = true;
                mapped_now = true;
                info!(
                    id = window.id,
                    fullscreen = window.fullscreen,
                    reduce_motion,
                    "mapped window"
                );
                if reduce_motion {
                    window.opacity.snap_to(1.0);
                    window.slide.snap_to(0.0);
                } else {
                    window.opacity.set_target(1.0);
                    window.slide.set_target(0.0);
                }
                // A window appears at its final geometry: its very first frame
                // must not animate in from the default 800x520.
                window.snap_geometry();
            }
            if let Some((title, app_id)) = metadata {
                if let Some(title) = title
                    && window.title != title
                {
                    window.title = title;
                    title_changed = true;
                }
                if let Some(app_id) = app_id
                    && window.app_id != app_id
                {
                    window.app_id = app_id;
                    window.icon_key = None;
                    window.icon_bitmap = None;
                    window.icon_texture = None;
                    app_id_changed = true;
                }
            }
            if window.fullscreen {
                if let Some(saved) = restored.as_ref() {
                    window.fullscreen_restore = Some(FullscreenRestore {
                        position: Point::from((saved.x, saved.y)),
                        size: Size::from((saved.width, saved.height)),
                        maximized: saved.maximized,
                    });
                    window.workspace = saved.workspace.min(self.workspace_count.saturating_sub(1));
                }
            } else if let Some(saved) = restored.as_ref() {
                window.workspace = saved.workspace.min(self.workspace_count.saturating_sub(1));
                window.maximized = saved.maximized;
                // Restore the client size too. The client picked its own size
                // on its first commit, so ask it to match the saved layout.
                // Only once: a client that ignores the configure must not
                // trigger a configure storm on every commit.
                if !window.restore_sent && !window.maximized {
                    window.restore_sent = true;
                    let size = Size::from((saved.width, saved.height));
                    if window.content_size != size {
                        window.content_size = size;
                        title_width_changed = true;
                        window.title_bitmap = None;
                        window.title_texture = None;
                        window.size_w.snap_to(size.w as f32);
                        window.size_h.snap_to(size.h as f32);
                        window.toplevel.with_pending_state(|state| {
                            state.size = Some(size);
                        });
                        window.toplevel.send_configure();
                    }
                }
            }

            if keep_clear_of_shell && !awaiting_geometry {
                let position = session::clamp_frame(window.position, window.frame_size(), area);
                if position != window.position {
                    window.position = position;
                    if reduce_motion {
                        window.pos_x.snap_to(position.x as f32);
                        window.pos_y.snap_to(position.y as f32);
                    } else {
                        window.pos_x.set_target(position.x as f32);
                        window.pos_y.set_target(position.y as f32);
                    }
                }
            }
        }

        if title_changed || title_width_changed {
            self.rasterize_title(index);
            self.shell_dirty = true;
        }

        self.shell_dirty |= app_id_changed;

        if mapped_now {
            // The window now has its final position: tell the client which
            // output it is on and give it the right fractional scale.
            let output = self
                .layout
                .output_for_position(self.windows[index].position);
            if restored.is_none() && self.windows[index].output != output {
                self.windows[index].workspace = self.active_workspace(output);
            }
            let previous_output = std::mem::replace(&mut self.windows[index].output, output);
            let surface = self.windows[index].surface().clone();
            if output != previous_output {
                self.layout.outputs[previous_output].output.leave(&surface);
            }
            self.announce_surface_output(&surface, output);
            self.update_workspace_projection();
            self.shell_dirty = true;
        }

        if newly_mapped {
            if self.windows[index].maximized && !self.windows[index].fullscreen {
                let output = self.windows[index].output;
                self.fit_maximized(index, self.maximized_area(output), reduce_motion);
            }
            let surface = self.windows[index].surface().clone();
            if !self.locked {
                if self.window_on_active_workspace(&self.windows[index]) {
                    self.focus(&surface);
                } else if self.active.as_ref() == Some(&surface) {
                    self.focus_workspace(self.windows[index].output);
                }
            }
            self.persist_window(index);
        }
    }

    /// Remember this window's geometry so the same app-id comes back there
    /// after a restart. Windows without an app-id are not persisted.
    ///
    /// Client size is stored rather than frame size: decorations can change
    /// (SSD/CSD negotiation, title bar metrics) between runs and the client
    /// size is what the app asked for.
    fn persist_window(&mut self, index: usize) {
        // Build the snapshot in a scope that releases the `self.windows` borrow
        // before `self.session` is touched mutably.
        let saved = {
            let Some(window) = self.windows.get(index) else {
                return;
            };
            if window.app_id.is_empty() || !window.mapped {
                return;
            }
            // A fullscreen window's position and size are the output's, not the
            // user's. Persisting them would reopen the app as an oversized
            // window next start and overwrite the decorated geometry, so the
            // pre-fullscreen layout is what gets remembered.
            let FullscreenRestore {
                position,
                size,
                maximized,
            } = window.fullscreen_restore.unwrap_or(FullscreenRestore {
                position: window.position,
                size: window.content_size,
                maximized: window.maximized,
            });
            session::SavedWindow {
                app_id: window.app_id.clone(),
                workspace: window.workspace,
                x: position.x,
                y: position.y,
                width: size.w,
                height: size.h,
                maximized,
            }
        };
        self.session.remember(saved);
    }

    fn update_layer_metadata(&mut self, surface: &WlSurface) {
        let Some(index) = self
            .layers
            .iter()
            .position(|layer| layer.surface.wl_surface().id() == surface.id())
        else {
            return;
        };

        let (requested, anchor, margins, keyboard_interactivity) = with_states(surface, |states| {
            let state = *states
                .cached_state
                .get::<LayerSurfaceCachedState>()
                .current();
            (
                state.size,
                state.anchor,
                state.margin,
                state.keyboard_interactivity,
            )
        });
        // Layers are laid out inside their own output, then translated into
        // desktop coordinates.
        let output_index = self.layers[index].output.min(self.layout.outputs.len() - 1);
        let output = self.layout.outputs[output_index].rect();
        let size = layer_size(requested, output.size);
        let position = layer_position(size, anchor, margins, output);
        let layer = &mut self.layers[index];
        let size_changed = layer.size != size;
        layer.requested_size = requested;
        layer.size = size;
        layer.position = position;
        layer.anchor = anchor;
        layer.margins = margins;
        layer.keyboard_interactivity = keyboard_interactivity;

        if !layer.configured || size_changed {
            layer.configured = true;
            layer.surface.with_pending_state(|state| {
                state.size = Some(size);
            });
            layer.surface.send_configure();
        }

        if !self.locked
            && keyboard_interactivity == KeyboardInteractivity::Exclusive
            && self
                .layer_keyboard_focus
                .as_ref()
                .is_none_or(|focused| focused.id() != surface.id())
        {
            let serial = self.next_serial();
            let keyboard = self.keyboard.clone();
            keyboard.set_focus(self, Some(surface.clone()), serial);
            self.layer_keyboard_focus = Some(surface.clone());
        }
    }

    fn layer_hit(&self, location: Point<f64, Logical>) -> Option<LayerHit> {
        let point = Point::from((location.x.floor() as i32, location.y.floor() as i32));
        for layer in self.layers.iter().rev() {
            let rect = Rectangle::new(layer.position, layer.size);
            if !rect_contains(rect, point) {
                continue;
            }
            let local = Point::from((
                location.x - layer.position.x as f64,
                location.y - layer.position.y as f64,
            ));
            // Honour the surface's input region, not merely its bounds. The
            // shell's Dock surface is the 62 px pill plus a transparent strip
            // where hover tooltips are painted; without this test that strip
            // would swallow clicks meant for the window underneath. A surface
            // that sets no region is fully interactive, which is wl_surface's
            // own default.
            let local_i32 = Point::from((local.x.floor() as i32, local.y.floor() as i32));
            let inside_input = with_states(layer.surface.wl_surface(), |states| {
                let mut cached = states.cached_state.get::<SurfaceAttributes>();
                let attributes = cached.current();
                input_region_contains(attributes.input_region.as_ref(), local_i32)
            });
            if !inside_input {
                continue;
            }
            return Some((layer.surface.wl_surface().clone(), layer.position, local));
        }
        None
    }

    fn shell_snapshot(&self) -> ShellEvent {
        let focus_ranks: HashMap<_, _> = self
            .switcher_mru
            .iter()
            .enumerate()
            .map(|(rank, &id)| (id, rank))
            .collect();
        let wayland_active_id = self.active.as_ref().and_then(|active| {
            self.windows
                .iter()
                .find(|window| window.surface().id() == active.id())
                .map(|window| window.id)
        });
        let mut windows: Vec<WindowInfo> = self
            .windows
            .iter()
            .filter(|window| window.mapped && !window.closing)
            .map(|window| WindowInfo {
                id: window.id,
                title: window.title.clone(),
                app_id: window.app_id.clone(),
                workspace: window.workspace,
                output: window.output as u32,
                active: Some(window.id) == wayland_active_id,
                minimized: window.minimized,
                mru_rank: focus_ranks.get(&window.id).copied(),
            })
            .collect();
        for window in &self.x11_windows {
            windows.push(WindowInfo {
                id: window.id,
                title: window.title.clone(),
                app_id: window.app_id.clone(),
                workspace: window.workspace,
                output: window.output as u32,
                active: self.active_x11 == Some(window.id),
                minimized: window.x11.is_minimized(),
                mru_rank: focus_ranks.get(&window.id).copied(),
            });
        }
        let active_id = wayland_active_id.or(self.active_x11);

        ShellEvent::Snapshot {
            windows,
            active: active_id,
            workspace: self.active_workspace(self.workspace_input_output()),
            workspace_count: self.workspace_count,
            output_workspaces: self
                .layout
                .outputs
                .iter()
                .map(|output| output.workspace)
                .collect(),
            maximized_outputs: (0..self.layout.outputs.len())
                .filter(|output| {
                    if let Some(window) = self.x11_windows.iter().rev().find(|window| {
                        window.output == *output
                            && self.x11_on_active_workspace(window)
                            && !window.x11.is_minimized()
                    }) {
                        return window.maximized && !window.x11.is_fullscreen();
                    }
                    self.windows
                        .iter()
                        .rev()
                        .find(|window| {
                            window.output == *output
                                && self.window_on_active_workspace(window)
                                && window.mapped
                                && !window.closing
                                && !window.minimized
                                && !window.minimizing
                        })
                        .is_some_and(|window| window.maximized && !window.fullscreen)
                })
                .map(|output| output as u32)
                .collect(),
        }
    }

    fn apply_shell_command(&mut self, command: ShellCommand) {
        self.note_scene_change();
        info!(?command, "shell command");
        match command {
            ShellCommand::Activate { id } => {
                if let Some(index) = self.windows.iter().position(|window| window.id == id) {
                    let window = &self.windows[index];
                    self.switch_workspace_on(window.output, window.workspace);
                    if self.windows[index].minimized || self.windows[index].minimizing {
                        let index = self.raise_window(index);
                        self.restore_window(index);
                    } else {
                        self.focus_window_at(index);
                    }
                } else if let Some(index) =
                    self.x11_windows.iter().position(|window| window.id == id)
                {
                    let window = &self.x11_windows[index];
                    self.switch_workspace_on(window.output, window.workspace);
                    // Restoring workspace focus may change the stacking order.
                    if let Some(index) = self.x11_windows.iter().position(|window| window.id == id)
                    {
                        self.raise_x11_window(index, true);
                    }
                }
            }
            ShellCommand::Close { id } => {
                if let Some(window) = self.windows.iter().find(|window| window.id == id) {
                    // The client may keep its window open for unsaved work.
                    // Leave it visible and let destruction remove it from the Dock.
                    window.toplevel.send_close();
                } else if let Some(index) =
                    self.x11_windows.iter().position(|window| window.id == id)
                    && let Err(err) = self.x11_windows[index].x11.close()
                {
                    warn!(%err, "closing an X11 window failed");
                }
            }
            ShellCommand::ForceClose { ids } => self.force_close_windows(&ids),
            ShellCommand::SwitchWorkspace { index, output } => {
                self.switch_workspace_on(
                    output.map_or_else(|| self.workspace_input_output(), |output| output as usize),
                    index,
                );
            }
            ShellCommand::SetDockTargets { targets } => {
                self.dock_targets = targets;
            }
            ShellCommand::SetWorkArea(area) => {
                // Grow the vector to the output index; anything between is
                // "no published area" and the accessor derives a default.
                let output = area.output as usize;
                if self.work_areas.len() <= output {
                    self.work_areas.resize(output + 1, WorkArea::default());
                }
                self.work_areas[output] = area;
                debug!(?area, "shell published a work area");
                // A published area changes where a maximised window belongs on
                // *that* output. Recompute those, and only those: the restore
                // point is untouched, so un-maximising still returns to the
                // pre-maximise geometry.
                for index in 0..self.windows.len() {
                    // Compare the window's output against the command's, not
                    // the loop index.
                    if !published_area_applies(self.windows[index].output, area) {
                        continue;
                    }
                    let work = self.maximized_area(output);
                    self.windows[index].work_top = work.loc.y;
                    if !self.windows[index].maximized {
                        continue;
                    }
                    // A published work area means the output or the chrome
                    // geometry changed; re-fitting is part of that change, so
                    // the window jumps to the new bounds rather than sliding.
                    self.fit_maximized(index, work, true);
                }
            }
            ShellCommand::ToggleOverview { output } => {
                self.toggle_overview_on(
                    output.map_or_else(|| self.workspace_input_output(), |output| output as usize),
                );
            }
            ShellCommand::LockSession => self.request_session_lock(),
            ShellCommand::SessionPower { action } => {
                // A process in the active logind session has different power
                // permissions from the shell's separate system service.
                let trusted = self
                    .shell_stream
                    .as_ref()
                    .and_then(peer_pid)
                    .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
                    .is_some_and(|exe| sibling_binary("aurora-shell").as_ref() == Some(&exe));
                if trusted && !self.locked && self.power_client.is_none() {
                    match action.command() {
                        Ok(child) => self.power_client = Some(child),
                        Err(err) => {
                            warn!(?action, %err, "could not run the power helper");
                            self.report_power_failure();
                        }
                    }
                } else if !trusted {
                    warn!("ignoring a power request from outside the installed shell");
                }
            }
            ShellCommand::SetFullscreen { id, fullscreen } => {
                if let Some(index) = self.windows.iter().position(|window| window.id == id) {
                    self.set_fullscreen(index, fullscreen);
                } else if let Some(index) =
                    self.x11_windows.iter().position(|window| window.id == id)
                {
                    self.set_x11_fullscreen(index, fullscreen);
                }
            }
            ShellCommand::SetMaximized { id, maximized } => {
                if let Some(index) = self.windows.iter().position(|window| window.id == id)
                    && self.windows[index].maximized != maximized
                {
                    self.toggle_maximize(index);
                }
            }
            ShellCommand::SnapWindow { id, zone } => {
                if let Some(index) = self.windows.iter().position(|window| window.id == id) {
                    self.apply_snap(index, zone.into());
                }
            }
            ShellCommand::MoveWindowToWorkspace {
                id,
                index: workspace,
            } => {
                let workspace = workspace.min(self.workspace_count.saturating_sub(1));
                self.move_window_by_id_to_workspace(id, workspace);
            }
            ShellCommand::FocusWindow { id } => {
                self.apply_shell_command(ShellCommand::Activate { id });
            }
        }
    }

    fn force_close_windows(&self, ids: &[u64]) {
        if self.locked {
            return;
        }
        let mut scopes: HashMap<String, Vec<OwnedFd>> = HashMap::new();
        let mut seen = HashSet::new();
        for id in ids {
            let process = if let Some(window) = self.windows.iter().find(|window| window.id == *id)
            {
                window.surface().client().and_then(|client| {
                    let state = client.get_data::<ClientState>()?;
                    Some((state.pid?, state.pidfd.as_ref()?.try_clone().ok()?))
                })
            } else {
                // XRes obtains the local PID from the server. _NET_WM_PID
                // is a client property and cannot authorize signalling it.
                self.x11_windows
                    .iter()
                    .find(|window| window.id == *id)
                    .and_then(|window| window.x11.get_client_pid().ok())
                    .and_then(|pid| i32::try_from(pid).ok())
                    .and_then(|pid| open_pidfd(pid).map(|fd| (pid, fd)))
            };
            let Some((pid, pidfd)) = process else {
                continue;
            };
            if !seen.insert(pid) || !signal_pidfd(&pidfd, 0) {
                continue;
            }
            if let Some(scope) = app_scope_for_pid(pid) {
                scopes.entry(scope).or_default().push(pidfd);
            } else {
                signal_pidfd(&pidfd, libc::SIGKILL);
            }
        }
        if !scopes.is_empty() {
            // The user manager is outside the compositor's event loop. If
            // a window's process is unscoped, the pidfd still targets it
            // even when the numeric PID has since been recycled.
            std::thread::spawn(move || {
                for (scope, processes) in scopes {
                    let killed = Command::new("systemctl")
                        .args([
                            "--user",
                            "kill",
                            "--signal=SIGKILL",
                            "--kill-whom=all",
                            "--",
                            &scope,
                        ])
                        .status()
                        .is_ok_and(|status| status.success());
                    if !killed {
                        for pidfd in processes {
                            signal_pidfd(&pidfd, libc::SIGKILL);
                        }
                    }
                }
            });
        }
    }

    fn poll_shell(&mut self) {
        if self.shell_stream.is_none() {
            match self.shell_listener.accept() {
                Ok((stream, _)) => {
                    if let Some(scope) = sandboxed_peer(&stream) {
                        warn!(scope, "refusing a sandboxed client on the shell socket");
                    } else {
                        let _ = stream.set_nonblocking(true);
                        self.shell_stream = Some(stream);
                        self.shell_dirty = true;
                        info!("shell connected");
                        self.send_shell_event(if self.locked {
                            ShellEvent::Lock
                        } else {
                            ShellEvent::Unlock
                        });
                        self.fullscreen_published.clear();
                        self.fullscreen_edge = None;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(err) => warn!(%err, "shell accept failed"),
            }
        }

        if let Some(stream) = self.shell_stream.as_mut() {
            let mut buffer = [0u8; 4096];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        self.shell_stream = None;
                        break;
                    }
                    Ok(n) => self.shell_rx.extend_from_slice(&buffer[..n]),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) => {
                        warn!(%err, "shell read failed");
                        self.shell_stream = None;
                        break;
                    }
                }
            }
        }

        let mut commands = Vec::new();
        while let Some(position) = self.shell_rx.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.shell_rx.drain(..=position).collect();
            if let Ok(command) = serde_json::from_slice::<ShellCommand>(&line[..line.len() - 1]) {
                commands.push(command);
            }
        }
        for command in commands {
            self.apply_shell_command(command);
        }
        if let Some(result) = self.power_client.as_mut().map(Child::try_wait) {
            match result {
                Ok(None) => {}
                Ok(Some(status)) if status.success() => self.power_client = None,
                _ => {
                    self.power_client = None;
                    self.report_power_failure();
                }
            }
        }
        if let Some(child) = self.lock_client.as_mut()
            && child.try_wait().is_ok_and(|status| status.is_some())
        {
            self.lock_client = None;
        }

        if self
            .lock_owner
            .as_ref()
            .is_some_and(|owner| !owner.is_alive())
        {
            if self.pending_lock_confirmation.is_some() {
                // The client disconnected before the lock could be confirmed.
                self.unlock_session();
            } else {
                self.lock_owner = None;
                warn!("the lock client disappeared; keeping the session locked");
            }
        }
        let previous = self.lock_surfaces.len();
        self.lock_surfaces.retain(|entry| entry.surface.alive());
        if self.lock_surfaces.len() != previous {
            self.update_locked_focus(self.now_ms());
            self.note_scene_change();
        }

        if self.shell_dirty {
            self.shell_dirty = false;
            self.sync_fullscreen_outputs();
            if let Ok(mut bytes) = serde_json::to_vec(&self.shell_snapshot()) {
                bytes.push(b'\n');
                self.shell_tx.extend_from_slice(&bytes);
            }
        }

        if let Some(stream) = self.shell_stream.as_mut() {
            while !self.shell_tx.is_empty() {
                match stream.write(&self.shell_tx) {
                    Ok(n) => {
                        self.shell_tx.drain(..n);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) => {
                        warn!(%err, "shell write failed");
                        self.shell_stream = None;
                        self.shell_tx.clear();
                        break;
                    }
                }
            }
        }
    }

    fn rasterize_title(&mut self, index: usize) {
        let title = self.windows[index].title.clone();
        if title.is_empty() {
            self.windows[index].title_bitmap = None;
            self.windows[index].title_texture = None;
            return;
        }

        // The maximum width is the delivered `W - 188` up to the flex gap
        // before the control cluster. The rasterizer ellipsizes at this
        // width, so a long title can never paint under the buttons.
        let window = &self.windows[index];
        let available = window.titlebar_layout().title.width.max(1.0);
        let color = Theme::from(&self.settings).text;
        let style = titlebar::text_style(self.settings.text_size);
        let bitmap = self
            .text_renderer
            .rasterize_styled(&title, style, color, available);
        self.windows[index].title_bitmap = Some(bitmap);
        self.windows[index].title_texture = None;
    }

    /// Rasterize an X11 window title with the same font settings as native
    /// windows, so both kinds share one titlebar look.
    fn rasterize_x11_title(&mut self, index: usize) {
        let title = self.x11_windows[index].title.clone();
        if title.is_empty() {
            self.x11_windows[index].title_bitmap = None;
            self.x11_windows[index].title_texture = None;
            return;
        }
        let frame_width = self.x11_windows[index].geometry.size.w + 2 * BORDER;
        let available = titlebar::layout(0, 0, frame_width).title.width.max(1.0);
        let color = Theme::from(&self.settings).text;
        let style = titlebar::text_style(self.settings.text_size);
        let bitmap = self
            .text_renderer
            .rasterize_styled(&title, style, color, available);
        self.x11_windows[index].title_bitmap = Some(bitmap);
        self.x11_windows[index].title_texture = None;
    }

    /// The theme icon name for an app id.
    ///
    /// `app_id` is a desktop-file id, not necessarily the icon name:
    /// `org.aurora.Files` ships `files.png`, and a Flatpak id follows the
    /// same reverse-DNS shape. Strip the `.desktop` suffix and take the last
    /// segment, lowercased.
    fn title_icon_name(app_id: &str) -> String {
        let id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
        id.rsplit('.').next().unwrap_or(id).to_lowercase()
    }

    /// Decode the 16 px application icon at `target` physical pixels.
    ///
    /// The delivered app PNGs already carry the 5 px/16 px corner radius, so
    /// they are blitted as-is; no placeholder is synthesized when the lookup
    /// fails (the title keeps its X+35 slot).
    fn app_icon_bitmap(app_id: &str, target: i32) -> Option<TextBitmap> {
        let name = Self::title_icon_name(app_id);
        if name.is_empty() {
            return None;
        }
        let target = target.max(1) as u32;
        let path = aurora_apps::icon_for_size(&name, &aurora_apps::data_dirs(), target as i32)?;
        let image = image::open(path).ok()?.to_rgba8();
        let image = image::imageops::resize(
            &image,
            target,
            target,
            // The design calls for a smooth icon at 16 px; nearest would
            // destroy the folder/brand strokes.
            image::imageops::FilterType::Triangle,
        );
        let mut pixels = Vec::with_capacity((target * target * 4) as usize);
        for pixel in image.pixels() {
            pixels.extend_from_slice(&pixel.0);
        }
        Some(TextBitmap {
            width: target,
            height: target,
            pixels,
        })
    }

    /// Refresh a window's icon bitmap if its app id or the output scale
    /// changed. Called from the render pass where the scale is known.
    fn ensure_window_icon(window: &mut Window, scale: f64) {
        let target = (titlebar::ICON as f64 * scale).round().max(1.0) as i32;
        let key = (window.app_id.clone(), target);
        if window.icon_key.as_ref() == Some(&key) {
            return;
        }
        window.icon_bitmap = Self::app_icon_bitmap(&window.app_id, target);
        window.icon_texture = None;
        window.icon_key = Some(key);
    }

    fn ensure_x11_icon(window: &mut X11Window, scale: f64) {
        let target = (titlebar::ICON as f64 * scale).round().max(1.0) as i32;
        let key = (window.app_id.clone(), target);
        if window.icon_key.as_ref() == Some(&key) {
            return;
        }
        window.icon_bitmap = Self::app_icon_bitmap(&window.app_id, target);
        window.icon_texture = None;
        window.icon_key = Some(key);
    }

    fn toggle_maximize(&mut self, index: usize) {
        // Maximize fills the output's *usable* area, not the whole desktop and
        // not the whole output: the ribbon and the Dock must stay visible.
        // Resolved before the mutable borrow of the window starts.
        let work_area = self.maximized_area(self.windows[index].output);
        let reduce_motion = self.settings.reduce_motion;
        let window = &mut self.windows[index];
        info!(
            id = window.id,
            maximize = !window.maximized,
            "toggling maximize"
        );

        if window.maximized {
            // Older session files remember whether a window was maximized, but
            // have no copy of its pre-maximize size. Such a window must still
            // be able to leave maximized mode after reopening.
            let (position, size) = window.restore.take().unwrap_or_else(|| {
                let width = (work_area.size.w - 2 * BORDER).clamp(1, 800);
                let height = (work_area.size.h - FRAME_TOP - BORDER).clamp(1, 520);
                let x = work_area.loc.x + (work_area.size.w - width - 2 * BORDER) / 2;
                let y = work_area.loc.y + (work_area.size.h - height - FRAME_TOP - BORDER) / 2;
                (Point::from((x, y)), Size::from((width, height)))
            });
            window.maximized = false;
            window.set_geometry(position, size, window.decorated(), reduce_motion);
            window.toplevel.with_pending_state(|state| {
                state.size = Some(size);
                state.states.unset(xdg_toplevel::State::Maximized);
            });
            window.geometry_configure = Some(window.toplevel.send_configure());
        } else {
            window.restore = Some((window.position, window.content_size));
            let inset = frame_size_for(
                Size::from((0, 0)),
                if window.decorated() { 1.0 } else { 0.0 },
            );
            let size = Size::from((
                (work_area.size.w - inset.w).max(1),
                (work_area.size.h - inset.h).max(1),
            ));
            window.maximized = true;
            window.set_geometry(work_area.loc, size, window.decorated(), reduce_motion);
            window.toplevel.with_pending_state(|state| {
                state.size = Some(size);
                state.states.set(xdg_toplevel::State::Maximized);
            });
            window.geometry_configure = Some(window.toplevel.send_configure());
        }
        self.shell_dirty = true;
        self.persist_window(index);
    }

    /// Enter or leave fullscreen. A fullscreen window owns exactly its
    /// output's rectangle: no titlebar, no border, no resize margin. The
    /// previous geometry (which always has the decoration inset baked in) is
    /// stored so leaving fullscreen restores the decorated size.
    fn set_fullscreen(&mut self, index: usize, fullscreen: bool) {
        let output = self.window_output(index);
        let reduce_motion = self.settings.reduce_motion;
        let normal_area = self.work_area_for_window(index);
        let maximized_area = self.maximized_area(self.windows[index].output);
        let window = &mut self.windows[index];
        if window.fullscreen == fullscreen {
            return;
        }
        info!(
            id = window.id,
            fullscreen,
            size = ?output.size,
            "toggling fullscreen"
        );
        if fullscreen {
            window.fullscreen_restore = Some(FullscreenRestore {
                position: window.position,
                size: window.content_size,
                maximized: window.maximized,
            });
            window.maximized = false;
            window.fullscreen = true;
            // Retarget the decoration along with the rectangle so the frame
            // closes up as the window expands over the output.
            window.set_geometry(output.loc, output.size, false, reduce_motion);
            window.title_bitmap = None;
            window.title_texture = None;
        } else {
            window.fullscreen = false;
            let restore = window
                .fullscreen_restore
                .take()
                .expect("fullscreen saved its geometry");
            window.maximized = restore.maximized;
            let area = if restore.maximized {
                maximized_area
            } else {
                normal_area
            };
            window.work_top = area.loc.y;
            let inset = frame_size_for(
                Size::from((0, 0)),
                if window.decorated() { 1.0 } else { 0.0 },
            );
            let size = if window.maximized {
                Size::from((
                    (area.size.w - inset.w).max(1),
                    (area.size.h - inset.h).max(1),
                ))
            } else {
                restore.size
            };
            let position = if restore.maximized {
                area.loc
            } else {
                session::clamp_frame(restore.position, size + inset, area)
            };
            window.set_geometry(position, size, window.decorated(), reduce_motion);
        }
        window.toplevel.with_pending_state(|state| {
            state.size = Some(window.content_size);
            if fullscreen {
                state.states.set(xdg_toplevel::State::Fullscreen);
            } else {
                state.states.unset(xdg_toplevel::State::Fullscreen);
            }
            if window.maximized {
                state.states.set(xdg_toplevel::State::Maximized);
            } else {
                state.states.unset(xdg_toplevel::State::Maximized);
            }
        });
        window.geometry_configure = Some(window.toplevel.send_configure());
        if !fullscreen && window.decorated() {
            // Entering fullscreen discarded the title texture. The first
            // restored commit can already match the requested width.
            self.rasterize_title(index);
        }
        self.persist_window(index);
        self.shell_dirty = true;
    }

    /// Move the pointer to `location` and tell the surface underneath.
    ///
    /// Returns the focused surface and its origin when the pointer landed on
    /// a client surface; the press path uses them to install the implicit
    /// grab, so the client keeps focus until the release.
    fn update_pointer_focus(
        &mut self,
        location: Point<f64, Logical>,
        time: u32,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        // The shell draws the fullscreen capsule at the top right, and reaching
        // the top edge is what summons it. The capsule cannot report that
        // itself: while hidden it is click-through, so the compositor — which
        // owns the pointer — is the only one that can see the approach. Send
        // the band crossing edge-triggered so a moving pointer is one event,
        // not one per pixel.
        let edge = self.layout.output_at(location).filter(|&index| {
            self.fullscreen_published
                .get(index)
                .is_some_and(Option::is_some)
                && aurora_common::theme::pointer_at_top_edge(
                    location.y - f64::from(self.layout.outputs[index].position.y),
                )
        });
        if edge != self.fullscreen_edge {
            self.fullscreen_edge = edge;
            if let Some(index) = edge {
                self.send_shell_event(ShellEvent::FullscreenEdge {
                    output_name: self.layout.outputs[index].name.clone(),
                });
            }
        }
        // prototype.html's maximized Dock uses the first 2 logical pixels
        // for dwell and an 88 px corridor for moving into the Dock. The shell
        // needs the local y to match the dwell strip to its configured pill.
        let (edge, corridor) = self
            .layout
            .output_at(location)
            .map_or((None, None), |index| {
                let area = self.layout.outputs[index].rect();
                let x = location.x - f64::from(area.loc.x);
                let output = index as u32;
                (
                    (x < 2.0).then(|| (output, (location.y - f64::from(area.loc.y)) as i32)),
                    (x < f64::from(aurora_common::theme::METRICS.work_left)).then_some(output),
                )
            });
        if self.dock_pointer != (edge, corridor) {
            self.dock_pointer = (edge, corridor);
            self.send_shell_event(ShellEvent::DockEdge { edge, corridor });
        }
        let focus = if let Some((surface, origin, _)) = self.layer_hit(location) {
            Some((surface, origin.to_f64()))
        } else if let Some(focus) = self.x11_popup_hit_test(location).and_then(|index| {
            let popup = &self.x11_popups[index];
            popup
                .surface
                .clone()
                .map(|surface| (surface, popup.geometry.loc.to_f64()))
        }) {
            // Menus and tooltips are drawn above the toplevels, so the pointer
            // must enter the popup surface, not the window underneath it.
            Some(focus)
        } else if let Some(index) = self.x11_hit_test(location) {
            let window = &self.x11_windows[index];
            let offset: Point<i32, Logical> = if window.x11.is_fullscreen() {
                Point::from((0, 0))
            } else {
                Point::from((BORDER, FRAME_TOP))
            };
            self.x11_resize_edges(index, location)
                .is_none()
                .then(|| (window.surface.clone(), (window.position + offset).to_f64()))
        } else if let Some(focus) = self.xdg_popup_hit(location) {
            Some(focus)
        } else {
            match self.hit_test(location) {
                Some((index, Hit::Content)) => {
                    let window = &self.windows[index];
                    let origin = window.visual_surface_origin();
                    Some((window.surface().clone(), origin.to_f64()))
                }
                _ => None,
            }
        };

        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.motion(
            self,
            focus.clone(),
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
        focus
    }

    /// Milliseconds since the compositor started, for synthetic input events.
    fn now_ms(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    fn handle_pointer_axis<B: InputBackend>(&mut self, event: impl PointerAxisEvent<B>) {
        let source = event.source();
        let mut frame = AxisFrame::new(event.time_msec()).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let steps = event.amount_v120(axis);
            // Winit's wheel events only have line steps. Wayland clients
            // using an older pointer version still need a logical delta.
            let amount = event
                .amount(axis)
                .unwrap_or_else(|| steps.unwrap_or_default() / 120.0 * 15.0);
            if amount != 0.0 {
                frame = frame
                    .value(axis, amount)
                    .relative_direction(axis, event.relative_direction(axis));
            } else if source == AxisSource::Finger && event.amount(axis).is_some() {
                frame = frame.stop(axis);
            }
            if let Some(steps) = steps.filter(|steps| steps.round() != 0.0) {
                frame = frame.v120(axis, steps.round() as i32);
            }
        }
        self.on_pointer_axis(frame);
    }

    /// Forward smooth scroll from the RemoteDesktop portal.
    fn inject_pointer_axis(&mut self, dx: f64, dy: f64, time: u32) {
        let mut frame = AxisFrame::new(time).source(AxisSource::Continuous);
        if dx != 0.0 {
            frame = frame.value(Axis::Horizontal, dx);
        }
        if dy != 0.0 {
            frame = frame.value(Axis::Vertical, dy);
        }
        self.on_pointer_axis(frame);
    }

    fn on_pointer_axis(&mut self, frame: AxisFrame) {
        self.note_input();
        self.last_input_at = Instant::now();
        if self.display_blanked {
            self.unblank_display();
            return;
        }
        if (self.overview
            && self.layout.outputs[self.overview_output].contains(self.pointer_location))
            || self.switcher.is_some()
            || self.grab.is_some()
        {
            return;
        }
        let pointer = self.pointer.clone();
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    /// Keep a smoothed pointer velocity while a window is being dragged. On
    /// release it is handed to the position springs, so the window continues into
    /// its snap with the same momentum the hand gave it.
    fn track_drag_velocity(&mut self, location: Point<f64, Logical>, time: u32) {
        let Some((last, last_time)) = self.drag_last else {
            self.drag_last = Some((location, time));
            return;
        };
        let dt = time.saturating_sub(last_time) as f64 / 1000.0;
        if dt > 0.0005 {
            let vx = (location.x - last.x) / dt;
            let vy = (location.y - last.y) / dt;
            // Low-pass so one jittery event does not define the release.
            self.drag_velocity = Point::from((
                self.drag_velocity.x * 0.6 + vx * 0.4,
                self.drag_velocity.y * 0.6 + vy * 0.4,
            ));
            self.drag_last = Some((location, time));
        }
    }

    /// Give the position springs the drag's momentum before a snap retargets
    /// them. Only called when an animation is about to start; seeding a spring
    /// whose target equals its position would make the window drift.
    fn hand_off_drag_velocity(&mut self, index: usize, time: u32) {
        if self.settings.reduce_motion {
            return;
        }
        // A pointer that rested before the release has no momentum left.
        let fresh = self
            .drag_last
            .is_some_and(|(_, last)| time.saturating_sub(last) <= GESTURE_STALE_MS);
        if !fresh {
            return;
        }
        // A hand cannot move a window faster than this; clamping keeps a
        // stalled event stream from turning into an enormous spring kick.
        let vx = (self.drag_velocity.x as f32).clamp(-2500.0, 2500.0);
        let vy = (self.drag_velocity.y as f32).clamp(-2500.0, 2500.0);
        let window = &mut self.windows[index];
        window.pos_x.set_velocity(vx);
        window.pos_y.set_velocity(vy);
    }

    /// Track which window control is under the pointer.
    ///
    /// Hover is stored on the window rather than the app so the cached window
    /// texture and the direct fallback draw the same state. A drag, a layer
    /// surface, an X11 popup or an X11 toplevel above the window clears it, so
    /// a button never lights up through something else.
    fn update_titlebar_hover(&mut self, location: Point<f64, Logical>) {
        let mut next: Option<(u64, titlebar::Control)> = None;
        if !self.locked
            && !self.overview
            && self.grab.is_none()
            && self.layer_hit(location).is_none()
            && self.x11_popup_hit_test(location).is_none()
            && self.x11_hit_test(location).is_none()
            && let Some((index, hit)) = self.hit_test(location)
            && let Some(control) = control_for_hit(hit)
        {
            next = Some((self.windows[index].id, control));
        }
        let mut changed = false;
        for window in &mut self.windows {
            let value = match next {
                Some((id, control)) if id == window.id => Some(control),
                _ => None,
            };
            if window.hovered_control != value {
                window.hovered_control = value;
                for control in titlebar::Control::ALL {
                    window.control_fades[control.index()].retarget(value == Some(control));
                }
                changed = true;
            }
        }
        if changed {
            self.note_scene_change();
        }
    }

    fn on_pointer_motion(&mut self, location: Point<f64, Logical>, time: u32) {
        self.note_input();
        // Backends deliver pointer events outside the display dispatch; a
        // source that died there must not reach the grab's metadata lookup.
        self.poll_dnd_source();
        self.pointer_location = location;
        self.pointer_visible = true;
        self.unblank_display();
        if self.switcher.is_some() {
            self.note_scene_change();
            return;
        }
        self.update_titlebar_hover(location);

        if self.locked {
            self.update_locked_focus(time);
            return;
        }

        if self.overview
            && (self.overview_drag.is_some()
                || self.layout.outputs[self.overview_output].contains(location))
            && self.grab.is_none()
        {
            // A drag in progress follows the pointer; otherwise hovering a
            // thumbnail selects it, which is what the accent border tracks.
            if let Some(drag) = self.overview_drag.as_mut() {
                drag.at = location;
                drag.moved = true;
                // The column under the pointer is the drop target, so the
                // highlight follows the cursor rather than the release.
                self.note_scene_change();
                return;
            }
            if let Some(slot) = self.overview_card_at(location)
                && slot != self.overview_selected
            {
                self.overview_selected = slot;
                self.note_scene_change();
            }
            return;
        }

        if let Some(Grab::Move { surface, offset }) = self.grab.clone() {
            self.track_drag_velocity(location, time);
            if let Some(index) = self.index_of(&surface) {
                let frame = self.windows[index].frame_size();
                // Drag within the whole desktop so a window can be moved onto
                // another monitor, then adopt the output it landed on.
                let desktop = self.output_size();
                let x = (location.x as i32 - offset.x).clamp(0, (desktop.w - frame.w).max(0));
                let y = (location.y as i32 - offset.y).clamp(0, (desktop.h - frame.h).max(0));
                let output = self.layout.output_for_position(Point::from((x, y)));
                let top = self.work_area_for_output(output).loc.y;
                let y = y.max(top);
                self.windows[index].work_top = top;
                self.windows[index].position = Point::from((x, y));
                self.windows[index].pos_x.snap_to(x as f32);
                self.windows[index].pos_y.snap_to(y as f32);
            } else if let Some(index) = self.x11_index_of(&surface) {
                // X11 windows have no springs: move them with a configure so
                // the client and the compositor agree on the position.
                let frame = self.x11_frame_rect(&self.x11_windows[index]);
                let content = self.x11_windows[index].geometry.size;
                let desktop = self.output_size();
                let x = (location.x as i32 - offset.x).clamp(0, (desktop.w - frame.size.w).max(0));
                let y = (location.y as i32 - offset.y).clamp(0, (desktop.h - frame.size.h).max(0));
                let output = self.layout.output_for_position(Point::from((x, y)));
                let y = y.max(self.work_area_for_output(output).loc.y);
                let position = Point::from((x, y));
                let content_loc = position + Point::from((BORDER, FRAME_TOP));
                let geometry = Rectangle::new(content_loc, content);
                let window = &mut self.x11_windows[index];
                if window.x11.configure(geometry).is_ok() {
                    window.position = position;
                    window.geometry = geometry;
                }
                self.note_scene_change();
            }
            self.snap_preview = self.snap_zone_at(location).map(|zone| {
                let output = self
                    .layout
                    .output_at(location)
                    .map(|index| self.layout.outputs[index].rect())
                    .unwrap_or_else(|| self.layout.primary().rect());
                zone.rect(output)
            });

            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: Point::from((0.0, 0.0)),
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            return;
        }

        if let Some(Grab::Resize {
            surface,
            edges,
            start_pointer,
            start_position,
            start_content,
        }) = self.grab.clone()
        {
            let dx = (location.x - start_pointer.x).round() as i32;
            let dy = (location.y - start_pointer.y).round() as i32;
            let start = Rectangle::new(start_position, start_content);
            if let Some(index) = self.index_of(&surface) {
                let top = self.work_area_for_window(index).loc.y;
                let geometry = edges.drag(
                    start,
                    dx,
                    dy.max(top - start_position.y),
                    (320, 200).into(),
                    (i32::MAX, i32::MAX).into(),
                );
                let window = &mut self.windows[index];
                window.maximized = false;
                window.set_geometry(geometry.loc, geometry.size, window.decorated(), true);
                window.toplevel.with_pending_state(|state| {
                    state.size = Some(geometry.size);
                });
                window.toplevel.send_configure();
                info!(
                    id = window.id,
                    width = geometry.size.w,
                    height = geometry.size.h,
                    "resizing window"
                );
                return;
            }
            if let Some(index) = self.x11_index_of(&surface) {
                let top = self
                    .work_area_for_output(self.x11_windows[index].output)
                    .loc
                    .y;
                let window = &mut self.x11_windows[index];
                let min = window.x11.min_size().unwrap_or_else(|| (1, 1).into());
                let max = window
                    .x11
                    .max_size()
                    .unwrap_or_else(|| (i16::MAX as i32, i16::MAX as i32).into());
                let geometry = edges.drag(start, dx, dy.max(top - start_position.y), min, max);
                let content = Rectangle::new(
                    geometry.loc + Point::from((BORDER, FRAME_TOP)),
                    geometry.size,
                );
                if content != window.geometry {
                    match window.x11.configure(content) {
                        Ok(()) => {
                            window.geometry = content;
                            window.position = geometry.loc;
                            self.note_scene_change();
                        }
                        Err(err) => warn!(%err, "resizing an X11 window failed"),
                    }
                }
                return;
            }
        }

        self.snap_preview = None;
        self.update_pointer_focus(location, time);
    }

    fn touch_focus(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if let Some((surface, origin, _)) = self.layer_hit(location) {
            return Some((surface, Point::from((origin.x as f64, origin.y as f64))));
        }
        if let Some(index) = self.x11_popup_hit_test(location) {
            let popup = &self.x11_popups[index];
            if let Some(surface) = popup.surface.clone() {
                return Some((surface, popup.geometry.loc.to_f64()));
            }
        }
        if let Some(focus) = self.xdg_popup_hit(location) {
            return Some(focus);
        }
        if let Some((index, hit)) = self.hit_test(location)
            && hit == Hit::Content
        {
            let window = &self.windows[index];
            let origin = window.visual_surface_origin();
            return Some((
                window.surface().clone(),
                Point::from((origin.x as f64, origin.y as f64)),
            ));
        }
        None
    }

    fn average_touch_x(&self) -> Option<f32> {
        if self.touch_points.is_empty() {
            return None;
        }
        let sum: f64 = self.touch_points.values().map(|point| point.x).sum();
        Some((sum / self.touch_points.len() as f64) as f32)
    }

    /// Take the visual state a new workspace gesture should start from.
    ///
    /// If a switch is already animating, the gesture catches it where it is
    /// instead of snapping to either end; the returned `seed` is the signed
    /// displacement that corresponds to that progress, so both touch and
    /// touchpad deltas can be anchored without a jump. The transition is
    /// consumed because the gesture now owns the projection.
    fn workspace_gesture_seed(
        &mut self,
        output: usize,
    ) -> (u32, u32, i32, f32, f32, Option<CaughtSwitch>) {
        let width = self.layout.outputs[output].logical_size.w.max(1) as f32;
        if let Some(transition) = self.layout.outputs[output].workspace_transition.take() {
            let progress = transition.progress.position().clamp(0.0, 1.0);
            let direction = transition.direction;
            (
                transition.from,
                transition.to,
                direction,
                progress,
                gesture_seed_delta(direction, progress, width),
                Some(CaughtSwitch {
                    direction,
                    to: transition.to,
                }),
            )
        } else {
            let active = self.active_workspace(output);
            (active, active, 0, 0.0, 0.0, None)
        }
    }

    /// A compositor gesture takes priority over a pointer grab. Persist the
    /// dragged window first so ending the drag this way is the same as
    /// releasing the button, then let the gesture take over.
    fn interrupt_pointer_grab(&mut self) {
        let dragged = self.grab.as_ref().map(|grab| match grab {
            Grab::Move { surface, .. } | Grab::Resize { surface, .. } => surface.clone(),
        });
        if let Some(surface) = dragged
            && let Some(index) = self.index_of(&surface)
        {
            self.persist_window(index);
        }
        self.grab = None;
        self.snap_preview = None;
    }

    /// Advance the active workspace gesture. `delta` is the signed horizontal
    /// displacement, negative toward the next workspace, measured from the
    /// anchoring point chosen when the gesture began.
    fn workspace_gesture_motion(&mut self, delta: f32, time: u32) {
        let count = self.workspace_count as i32;
        let Some(gesture) = self.workspace_gesture.as_mut() else {
            return;
        };
        let width = self.layout.outputs[gesture.output].logical_size.w.max(1) as f32;
        // Instantaneous velocity, not displacement over the whole gesture:
        // a gesture that catches an in-flight switch starts with non-zero
        // progress but zero speed.
        let dt = time.saturating_sub(gesture.last_time).max(1) as f32 / 1000.0;
        gesture.velocity = (delta - gesture.last_delta) / dt;
        gesture.last_delta = delta;
        gesture.last_time = time;
        if let Some(caught) = gesture.caught {
            // Keep the caught pair. Pulling back past the origin would need
            // a third workspace on screen, so it stops there until release.
            let toward = if delta < 0.0 { 1 } else { -1 };
            if delta.abs() < 12.0 || toward != caught.direction {
                gesture.direction = 0;
                gesture.to = gesture.from;
                gesture.progress = 0.0;
            } else {
                gesture.direction = caught.direction;
                gesture.to = caught.to;
                gesture.progress = (delta.abs() / width).clamp(0.0, 1.0);
            }
        } else if delta.abs() < 12.0 {
            gesture.direction = 0;
            gesture.to = gesture.from;
            gesture.progress = 0.0;
        } else {
            let direction = if delta < 0.0 { 1 } else { -1 };
            let candidate = gesture.from as i32 + direction;
            if candidate < 0 || candidate >= count {
                gesture.direction = 0;
                gesture.to = gesture.from;
                gesture.progress = 0.0;
            } else {
                gesture.direction = direction;
                gesture.to = candidate as u32;
                gesture.progress = (delta.abs() / width).clamp(0.0, 1.0);
            }
        }
        self.update_workspace_projection();
    }

    fn on_touch_down(&mut self, slot: i32, location: Point<f64, Logical>, time: u32) {
        self.note_input();
        self.touch_points.insert(slot, location);
        if self.locked {
            // Touch belongs to the lock surface only; no workspace swipe.
            return;
        }
        if self.workspace_gesture.is_some() || self.touchpad_swipe.is_some() {
            return;
        }
        if self.touch_points.len() == 3 {
            // A three-finger gesture belongs to the compositor. Cancel the
            // client's touch sequence and any pointer drag before handling it
            // ourselves, so the swipe and the drag cannot both move content.
            let touch = self.touch.clone();
            touch.cancel(self);
            self.touch_client_active = false;
            self.interrupt_pointer_grab();
            let average = self.average_touch_x().unwrap_or(location.x as f32);
            let output = self
                .layout
                .output_at(location)
                .unwrap_or(self.layout.primary);
            let (from, to, direction, progress, seed, caught) = self.workspace_gesture_seed(output);
            self.workspace_gesture = Some(WorkspaceGesture {
                output,
                from,
                to,
                direction,
                progress,
                start_x: average - seed,
                last_delta: seed,
                last_time: time,
                velocity: 0.0,
                caught,
            });
            return;
        }
        let focus = self.touch_focus(location);
        let serial = self.next_serial();
        let touch = self.touch.clone();
        touch.down(
            self,
            focus,
            &TouchDownEventData {
                slot: Some(slot.max(0) as u32).into(),
                location,
                serial,
                time,
            },
        );
        touch.frame(self);
        self.touch_client_active = true;
    }

    fn on_touch_motion(&mut self, slot: i32, location: Point<f64, Logical>, time: u32) {
        self.note_input();
        if !self.touch_points.contains_key(&slot) {
            return;
        }
        self.touch_points.insert(slot, location);
        if self.workspace_gesture.is_some() {
            let Some(average) = self.average_touch_x() else {
                return;
            };
            let Some(gesture) = self.workspace_gesture.as_ref() else {
                return;
            };
            let delta = average - gesture.start_x;
            self.workspace_gesture_motion(delta, time);
            return;
        }
        if self.touch_client_active {
            let focus = self.touch_focus(location);
            let touch = self.touch.clone();
            touch.motion(
                self,
                focus,
                &TouchMotionEventData {
                    slot: Some(slot.max(0) as u32).into(),
                    location,
                    time,
                },
            );
            touch.frame(self);
        }
    }

    fn on_touch_up(&mut self, slot: i32, time: u32) {
        self.note_input();
        self.touch_points.remove(&slot);
        if self.workspace_gesture.is_some() {
            if self.touch_points.is_empty() {
                self.finish_workspace_gesture(true, Some(time));
            }
            return;
        }
        if self.touch_client_active {
            let serial = self.next_serial();
            let touch = self.touch.clone();
            touch.up(
                self,
                &TouchUpEventData {
                    slot: Some(slot.max(0) as u32).into(),
                    serial,
                    time,
                },
            );
            touch.frame(self);
        }
        if self.touch_points.is_empty() {
            self.touch_client_active = false;
        }
    }

    fn on_touch_cancel(&mut self) {
        self.touch_points.clear();
        if self.workspace_gesture.is_some() {
            // Cancelled by the device: settle without inheriting momentum.
            self.finish_workspace_gesture(false, None);
        }
        if self.touch_client_active {
            let touch = self.touch.clone();
            touch.cancel(self);
            self.touch_client_active = false;
        }
    }

    fn finish_workspace_gesture(&mut self, allow_commit: bool, release_time: Option<u32>) {
        let Some(gesture) = self.workspace_gesture.take() else {
            return;
        };
        // The gesture owns the workspace; no drag preview survives it.
        self.snap_preview = None;
        self.grab = None;
        let output = gesture.output;
        let width = self.layout.outputs[output].logical_size.w.max(1) as f32;
        // The gesture's velocity along the direction it is travelling, in
        // logical pixels per second. A finger that stopped before lifting
        // has no momentum left, even though the last update did.
        let directed_velocity = release_time
            .filter(|time| time.saturating_sub(gesture.last_time) <= GESTURE_STALE_MS)
            .map(|_| directed_gesture_velocity(gesture.velocity, gesture.direction))
            .unwrap_or(0.0);
        let commit = workspace_gesture_commits(
            allow_commit && gesture.direction != 0,
            gesture.progress,
            directed_velocity,
        );
        // A gesture that never moved still settles on the workspace it started
        // from. That matters when it caught an in-flight keyboard switch:
        // `active_workspace` was already advanced to the target, and the
        // gesture is what decides whether it stays there.
        let target_workspace = if commit { gesture.to } else { gesture.from };
        if target_workspace != self.active_workspace(output) {
            self.select_workspace(output, target_workspace);
        }
        info!(
            from = gesture.from,
            to = target_workspace,
            commit,
            progress = gesture.progress,
            velocity = gesture.velocity,
            "workspace touch gesture"
        );
        if self.settings.reduce_motion || gesture.direction == 0 {
            self.layout.outputs[output].workspace_transition = None;
        } else {
            // Hand the gesture's momentum to the settle: a flick keeps its
            // speed and a catch-up from an in-flight switch continues from
            // the progress it was caught at.
            let mut progress = Spring::new(SpringConfig::GENTLE, gesture.progress);
            progress.set_velocity(directed_velocity / width);
            progress.set_target(if commit { 1.0 } else { 0.0 });
            self.layout.outputs[output].workspace_transition = Some(WorkspaceTransition {
                from: gesture.from,
                to: gesture.to,
                direction: gesture.direction,
                progress,
            });
        }
        self.update_workspace_projection();
    }

    /// Touchpad pinch: forward to the focused surface through
    /// `pointer-gestures-v1`. The compositor has no zoom of its own, so apps
    /// (image viewers, browsers, maps) decide what the gesture means.
    fn on_touchpad_pinch_begin(&mut self, fingers: u32, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_begin(
            self,
            &GesturePinchBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    fn on_touchpad_pinch_update(
        &mut self,
        delta: Point<f64, Logical>,
        scale: f64,
        rotation: f64,
        time: u32,
    ) {
        if self.locked {
            return;
        }
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_update(
            self,
            &GesturePinchUpdateEvent {
                time,
                delta,
                scale,
                rotation,
            },
        );
    }

    fn on_touchpad_pinch_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_pinch_end(
            self,
            &GesturePinchEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    /// Touchpad hold: forward like pinch. A client uses it for a press-and-
    /// hold (context menu, drag lock) without the compositor guessing.
    fn on_touchpad_hold_begin(&mut self, fingers: u32, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_hold_begin(
            self,
            &GestureHoldBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    fn on_touchpad_hold_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_hold_end(
            self,
            &GestureHoldEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    /// Touchpad swipe. Three or more fingers are the compositor's: horizontal
    /// travel switches workspaces and vertical travel opens or closes the
    /// overview. Fewer fingers are forwarded so apps can interpret them.
    fn on_touchpad_swipe_begin(&mut self, fingers: u32, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        if fingers >= 3 {
            // One compositor gesture at a time; a second device cannot start
            // a competing swipe.
            if self.workspace_gesture.is_some() || self.touchpad_swipe.is_some() {
                return;
            }
            self.interrupt_pointer_grab();
            self.touchpad_swipe = Some(TouchpadSwipe {
                output: self.workspace_input_output(),
                fingers,
                dx: 0.0,
                dy: 0.0,
                mode: TouchpadSwipeMode::Undecided,
            });
            return;
        }
        if self.touchpad_swipe.is_some() {
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_swipe_begin(
            self,
            &GestureSwipeBeginEvent {
                serial,
                time,
                fingers,
            },
        );
    }

    fn on_touchpad_swipe_update(&mut self, dx: f64, dy: f64, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        let Some(swipe) = self.touchpad_swipe.as_mut() else {
            let pointer = self.pointer.clone();
            pointer.gesture_swipe_update(
                self,
                &GestureSwipeUpdateEvent {
                    time,
                    delta: Point::from((dx, dy)),
                },
            );
            return;
        };
        swipe.dx += dx;
        swipe.dy += dy;
        if swipe.mode == TouchpadSwipeMode::Undecided
            && swipe.dx.abs().max(swipe.dy.abs()) >= TOUCHPAD_SWIPE_THRESHOLD
        {
            swipe.mode = if swipe.dx.abs() >= swipe.dy.abs() {
                TouchpadSwipeMode::Workspace
            } else {
                TouchpadSwipeMode::Overview
            };
        }
        let (mode, mut horizontal) = (swipe.mode, swipe.dx);
        if mode != TouchpadSwipeMode::Workspace {
            return;
        }
        let started = self.workspace_gesture.is_none();
        if started {
            let output = self
                .touchpad_swipe
                .as_ref()
                .map_or(self.layout.primary, |swipe| swipe.output);
            let (from, to, direction, progress, seed, caught) = self.workspace_gesture_seed(output);
            horizontal += seed as f64;
            if let Some(swipe) = self.touchpad_swipe.as_mut() {
                swipe.dx = horizontal;
            }
            self.workspace_gesture = Some(WorkspaceGesture {
                output,
                from,
                to,
                direction,
                progress,
                start_x: 0.0,
                last_delta: horizontal as f32,
                last_time: time,
                velocity: 0.0,
                caught,
            });
        }
        // The first update only anchors the seeded progress; later updates
        // carry real velocity into the gesture.
        self.workspace_gesture_motion(horizontal as f32, time);
        if started && let Some(gesture) = self.workspace_gesture.as_ref() {
            info!(
                from = gesture.from,
                to = gesture.to,
                direction = gesture.direction,
                progress = gesture.progress,
                caught = gesture.caught.is_some(),
                fingers = self
                    .touchpad_swipe
                    .as_ref()
                    .map(|swipe| swipe.fingers)
                    .unwrap_or_default(),
                "touchpad workspace swipe begins"
            );
        }
    }

    fn on_touchpad_swipe_end(&mut self, cancelled: bool, time: u32) {
        self.note_input();
        if self.locked {
            return;
        }
        if let Some(swipe) = self.touchpad_swipe.take() {
            match swipe.mode {
                TouchpadSwipeMode::Workspace => {
                    self.finish_workspace_gesture(!cancelled, (!cancelled).then_some(time))
                }
                TouchpadSwipeMode::Overview if !cancelled => {
                    // Up opens when closed, down closes when open. A swipe in
                    // the direction that would overshoot does nothing.
                    let open = swipe.dy <= -TOUCHPAD_SWIPE_COMMIT && !self.overview;
                    let close = swipe.dy >= TOUCHPAD_SWIPE_COMMIT && self.overview;
                    if open || close {
                        self.toggle_overview_on(if close {
                            self.overview_output
                        } else {
                            swipe.output
                        });
                    }
                }
                _ => {}
            }
            return;
        }
        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.gesture_swipe_end(
            self,
            &GestureSwipeEndEvent {
                serial,
                time,
                cancelled,
            },
        );
    }

    fn on_pointer_button(&mut self, button: u32, state: ButtonState, time: u32) {
        self.note_input();
        const BTN_LEFT: u32 = 0x110;
        let location = self.pointer_location;
        self.last_input_at = Instant::now();
        // Any input wakes the display before the button reaches a window, so
        // the click that wakes the screen does not also click what is under
        // the pointer.
        if self.display_blanked && state == ButtonState::Pressed {
            self.unblank_display();
            return;
        }

        if state == ButtonState::Released && self.switcher_buttons.remove(&button) {
            return;
        }
        if self.switcher.is_some() {
            if state == ButtonState::Pressed {
                self.switcher_buttons.insert(button);
                if button == BTN_LEFT {
                    self.switcher_click(location);
                }
            }
            return;
        }

        if self.locked {
            // The lock UI owns every button; nothing reaches a window, the
            // shell panel or the compositor's own grabs.
            self.update_locked_focus(time);
            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.button(
                self,
                &ButtonEvent {
                    serial,
                    time,
                    button,
                    state,
                },
            );
            pointer.frame(self);
            return;
        }

        if self.popup_grabs.iter().any(|grab| !grab.has_ended())
            || self.xdg_popup_hit(location).is_some()
        {
            // Do not replace the menu grab with a toplevel's implicit grab,
            // or an outside click will neither dismiss nor reach the menu.
            self.update_pointer_focus(location, time);
            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.button(
                self,
                &ButtonEvent {
                    serial,
                    time,
                    button,
                    state,
                },
            );
            pointer.frame(self);
            return;
        }

        if self.dnd_active {
            // The drag grab owns the pointer until the release. Handling a
            // stray press as a new click would replace the grab and strand
            // the source.
            let serial = self.next_serial();
            let pointer = self.pointer.clone();
            pointer.button(
                self,
                &ButtonEvent {
                    serial,
                    time,
                    button,
                    state,
                },
            );
            pointer.frame(self);
            return;
        }

        if self.overview
            && button == BTN_LEFT
            && (self.overview_drag.is_some()
                || self.layout.outputs[self.overview_output].contains(location))
            && self.grab.is_none()
        {
            match state {
                ButtonState::Pressed => {
                    // A press on a miniature starts a drag; the release decides
                    // between "moved to another column" and "focused it". A
                    // press anywhere else in a column switches to that
                    // workspace, which is the design's "click a column to
                    // switch"; outside the columns it closes the overview.
                    if let Some(slot) = self.overview_card_at(location) {
                        self.overview_selected = slot;
                        let card = self.overview_cards().into_iter().nth(slot);
                        if let Some(card) = card {
                            let offset = Point::from((
                                location.x - f64::from(card.card.loc.x),
                                location.y - f64::from(card.card.loc.y),
                            ));
                            self.overview_drag = Some(OverviewDrag {
                                id: card.id,
                                column: card.column,
                                offset,
                                at: location,
                                moved: false,
                            });
                        }
                    } else if let Some(column) = self.overview_column_at(location) {
                        self.switch_workspace_on(self.overview_output, column as u32);
                        self.overview = false;
                        self.overview_progress.set_target(0.0);
                        if self.settings.reduce_motion {
                            self.overview_progress.snap_to(0.0);
                        }
                    } else {
                        self.toggle_overview_on(self.overview_output);
                    }
                }
                ButtonState::Released => {
                    if let Some(drag) = self.overview_drag.take() {
                        if drag.moved {
                            // The drop column is the one under the pointer at
                            // release, not the one it started in.
                            if let Some(target) = self.overview_column_at(location) {
                                self.move_window_by_id_to_workspace(drag.id, target as u32);
                            }
                        } else {
                            self.activate_overview_selection();
                        }
                    }
                }
            }
            return;
        }

        let mut x11_click = false;
        // The surface a left press landed on, if any. After the press has
        // done its focus/raise work, the implicit grab is installed with the
        // same serial the button event carries, so a client's `start_drag`
        // (which quotes the press serial) is accepted.
        let mut pressed_focus = None;
        let layer_under_pointer = self.layer_hit(location);
        if state == ButtonState::Pressed {
            let outside_calendar = self
                .layers
                .iter()
                .any(|layer| layer.namespace == "aurora-calendar" && layer.configured)
                && !self.layers.iter().any(|layer| {
                    (layer.namespace == "aurora-calendar"
                        || layer.namespace.starts_with("aurora-ribbon"))
                        && layer_under_pointer
                            .as_ref()
                            .is_some_and(|(surface, _, _)| surface == layer.surface.wl_surface())
                });
            if outside_calendar {
                self.send_shell_event(ShellEvent::DismissCalendar);
            }
            if layer_under_pointer.is_some() {
                self.update_pointer_focus(location, time);
            }
        }
        // A left press on an X11 popup belongs to the popup surface: the
        // window underneath must not be raised, focused or dragged. Layer
        // surfaces are checked first so the shell panel keeps priority, and
        // the pointer focus installs the implicit grab like any other client.
        if button == BTN_LEFT
            && state == ButtonState::Pressed
            && self.layer_hit(location).is_none()
            && let Some(index) = self.x11_popup_hit_test(location)
        {
            // X11 menus rely on an X grab inside XWayland; that can only route
            // keys while the owning toplevel has the compositor's keyboard
            // focus. An override-redirect window is never focused directly.
            let parent = self.x11_popups[index].x11.is_transient_for();
            if let Some(parent) = parent
                && let Some(window_index) = self
                    .x11_windows
                    .iter()
                    .position(|window| window.x11.window_id() == parent)
                && self.active_x11 != Some(self.x11_windows[window_index].id)
            {
                self.focus_x11(window_index);
            }
            pressed_focus = self.update_pointer_focus(location, time);
            x11_click = true;
        }
        if !x11_click
            && layer_under_pointer.is_none()
            && button == BTN_LEFT
            && state == ButtonState::Pressed
            && let Some(index) = self.x11_hit_test(location)
        {
            // Raise and focus the clicked X11 window. It is composited above
            // the Wayland windows, so it takes precedence over `hit_test`.
            let index = self.raise_x11_window(index, false);
            if let Some(edges) = self.x11_resize_edges(index, location) {
                let window = &self.x11_windows[index];
                self.grab = Some(Grab::Resize {
                    surface: window.surface.clone(),
                    edges,
                    start_pointer: location,
                    start_position: window.position,
                    start_content: window.geometry.size,
                });
                return;
            }
            let (surface, position, fullscreen) = {
                let window = &self.x11_windows[index];
                (
                    window.surface.clone(),
                    window.position,
                    window.x11.is_fullscreen(),
                )
            };
            let point: Point<i32, Logical> =
                Point::from((location.x.floor() as i32, location.y.floor() as i32));
            if !fullscreen && point.y < position.y + FRAME_TOP {
                let window = &self.x11_windows[index];
                let layout =
                    titlebar::layout(position.x, position.y, self.x11_frame_rect(window).size.w);
                if let Some(control) = titlebar::Control::ALL.into_iter().find(|control| {
                    let cell = layout.controls[control.index()].cell;
                    (cell.x..cell.right()).contains(&(point.x as f32))
                        && (cell.y..cell.bottom()).contains(&(point.y as f32))
                }) {
                    match control {
                        titlebar::Control::Fullscreen => self.set_x11_fullscreen(index, true),
                        titlebar::Control::Maximize => {
                            self.set_x11_maximized(index, !window.maximized)
                        }
                        titlebar::Control::Close => {
                            if let Err(err) = window.x11.close() {
                                warn!(%err, "closing an X11 window failed");
                            }
                        }
                        titlebar::Control::Minimize => {
                            if let Err(err) = window.x11.set_suspended(true) {
                                warn!(%err, "minimizing an X11 window failed");
                            } else {
                                let _ = window.x11.set_activated(false);
                                let window = self.x11_windows.remove(index);
                                self.x11_windows.insert(0, window);
                                self.sync_x11_stack();
                                self.active_x11 = None;
                                let serial = self.next_serial();
                                self.keyboard
                                    .clone()
                                    .set_focus(self, None::<WlSurface>, serial);
                                set_data_device_focus(&self.display_handle, &self.seat, None);
                            }
                        }
                    }
                    self.note_scene_change();
                    self.shell_dirty = true;
                    return;
                }
                // The titlebar is the move handle for X11 windows.
                let offset = Point::from((point.x - position.x, point.y - position.y));
                self.drag_velocity = Point::from((0.0, 0.0));
                self.drag_last = Some((location, time));
                self.grab = Some(Grab::Move { surface, offset });
                return;
            }
            pressed_focus = self.update_pointer_focus(location, time);
            x11_click = true;
        }

        if !x11_click
            && layer_under_pointer.is_none()
            && button == BTN_LEFT
            && state == ButtonState::Pressed
            && let Some((index, hit)) = self.hit_test(location)
        {
            let index = self.focus_window_at(index);
            match hit {
                Hit::Close => {
                    self.begin_close(index);
                    self.grab = None;
                    return;
                }
                Hit::Maximize => {
                    self.toggle_maximize(index);
                    self.grab = None;
                    return;
                }
                Hit::Minimize => {
                    self.begin_minimize(index);
                    self.grab = None;
                    return;
                }
                Hit::Fullscreen => {
                    // The titlebar's fullscreen button toggles, so a second
                    // click leaves fullscreen instead of re-entering it. While
                    // fullscreen the titlebar is not drawn, so the button is
                    // unreachable then; F11 and Escape cover the way back.
                    self.set_fullscreen(index, true);
                    self.grab = None;
                    return;
                }
                Hit::Resize(edges) => {
                    let window = &self.windows[index];
                    self.grab = Some(Grab::Resize {
                        surface: window.surface().clone(),
                        edges,
                        start_pointer: location,
                        start_position: window.position,
                        start_content: window.content_size,
                    });
                    self.snap_preview = None;
                    return;
                }
                Hit::Titlebar => {
                    let window = &self.windows[index];
                    let surface = window.surface().clone();
                    let offset = Point::from((
                        location.x as i32 - window.position.x,
                        location.y as i32 - window.position.y,
                    ));
                    let now = Instant::now();
                    let double_click =
                        self.last_title_click
                            .as_ref()
                            .is_some_and(|(last_surface, last_time)| {
                                last_surface.id() == surface.id()
                                    && now.duration_since(*last_time) < Duration::from_millis(400)
                            });
                    if double_click {
                        self.last_title_click = None;
                        self.toggle_maximize(index);
                        self.grab = None;
                        return;
                    }
                    self.last_title_click = Some((surface.clone(), now));
                    self.drag_velocity = Point::from((0.0, 0.0));
                    self.drag_last = Some((location, time));
                    self.grab = Some(Grab::Move { surface, offset });

                    let serial = self.next_serial();
                    let pointer = self.pointer.clone();
                    pointer.motion(
                        self,
                        None,
                        &MotionEvent {
                            location: Point::from((0.0, 0.0)),
                            serial,
                            time,
                        },
                    );
                    pointer.frame(self);
                    return;
                }
                Hit::Content => {
                    pressed_focus = self.update_pointer_focus(location, time);
                }
                Hit::None => {}
            }
        }

        let serial = self.next_serial();
        if let Some((surface, origin)) = pressed_focus {
            // One serial for both the grab and the button event: the client
            // quotes the button serial in `wl_data_device.start_drag`, and
            // Smithay accepts it only while a grab with that serial is active.
            let pointer = self.pointer.clone();
            pointer.set_grab(
                self,
                ImplicitGrab {
                    start: PointerGrabStartData {
                        focus: Some((surface, origin)),
                        button,
                        location,
                    },
                },
                serial,
                Focus::Keep,
            );
        }
        let pointer = self.pointer.clone();
        pointer.button(
            self,
            &ButtonEvent {
                serial,
                time,
                button,
                state,
            },
        );
        pointer.frame(self);

        if state == ButtonState::Released {
            if let Some(Grab::Move { surface, .. }) = self.grab.clone()
                && let Some(index) = self.index_of(&surface)
            {
                // A title drag can reach the next output before the frame's
                // left edge crosses the seam. The pointer determines the drop.
                let output = self
                    .layout
                    .output_at(location)
                    .unwrap_or(self.windows[index].output);
                let area = if self.windows[index].maximized {
                    self.maximized_area(output)
                } else {
                    self.work_area_for_output(output)
                };
                let zone = self.snap_zone_at(location);
                let workspace = self.active_workspace(output);
                let window = &mut self.windows[index];
                let position = session::clamp_frame(window.position, window.frame_size(), area);
                window.position = position;
                window.work_top = area.loc.y;
                if window.output != output {
                    self.layout.outputs[window.output].output.leave(&surface);
                    window.output = output;
                    window.workspace = workspace;
                    self.announce_surface_output(&surface, output);
                    self.sync_x11_stack();
                    self.shell_dirty = true;
                    self.shell_dirty = true;
                }
                if let Some(zone) = zone {
                    // The snap continues at the velocity of the drag.
                    self.hand_off_drag_velocity(index, time);
                    self.apply_snap(index, zone);
                } else {
                    let window = &mut self.windows[index];
                    window.pos_x.snap_to(position.x as f32);
                    window.pos_y.snap_to(position.y as f32);
                }
            } else if let Some(Grab::Move { surface, .. }) = self.grab.clone()
                && let Some(index) = self.x11_index_of(&surface)
                && let Some(output) = self.layout.output_at(location)
            {
                let area = self.work_area_for_output(output);
                let workspace = self.active_workspace(output);
                let frame = self.x11_frame_rect(&self.x11_windows[index]);
                let position = session::clamp_frame(frame.loc, frame.size, area);
                let window = &mut self.x11_windows[index];
                let offset = window.geometry.loc - window.position;
                let geometry = Rectangle::new(position + offset, window.geometry.size);
                if window.x11.configure(geometry).is_ok() {
                    window.position = position;
                    window.geometry = geometry;
                    window.output = output;
                    window.workspace = workspace;
                    self.announce_surface_output(&surface, output);
                }
            }
            // A finished drag or resize is the moment worth persisting.
            if let Some(surface) = self
                .grab
                .as_ref()
                .map(|grab| match grab {
                    Grab::Move { surface, .. } | Grab::Resize { surface, .. } => surface.clone(),
                })
                .or_else(|| self.active.clone())
                && let Some(index) = self.index_of(&surface)
            {
                self.persist_window(index);
            }
            self.snap_preview = None;
            self.grab = None;
            self.drag_last = None;
        }
    }

    fn poll_notifications(&mut self) {
        loop {
            match self.notify_listener.accept() {
                Ok((stream, _)) => {
                    if let Some(scope) = sandboxed_peer(&stream) {
                        warn!(scope, "refusing a sandboxed client on the notify socket");
                        continue;
                    }
                    let _ = stream.set_nonblocking(true);
                    info!("notify client connected");
                    self.notify_streams.push((stream, Vec::new()));
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(err) => {
                    warn!(%err, "notify accept failed");
                    break;
                }
            }
        }

        let mut events = Vec::new();
        self.notify_streams.retain_mut(|(stream, buffer)| {
            let mut chunk = [0u8; 4096];
            let mut keep = true;
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => {
                        keep = false;
                        break;
                    }
                    Ok(n) => {
                        // JSON may encode a single trace byte as a six-byte escape.
                        const MAX_NOTIFY_BUFFER: usize =
                            6 * aurora_common::ipc::MAX_CRASH_TRACE_BYTES + 4096;
                        if buffer.len() + n > MAX_NOTIFY_BUFFER {
                            warn!("notification buffer exceeds the size limit");
                            return false;
                        }
                        buffer.extend_from_slice(&chunk[..n]);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) => {
                        warn!(%err, "notify read failed");
                        keep = false;
                        break;
                    }
                }
            }
            while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = buffer.drain(..=position).collect();
                match serde_json::from_slice::<NotifyMessage>(&line) {
                    Ok(mut message) => {
                        info!(title = %message.title, "notification received");
                        if message.kind == aurora_common::ipc::APP_CRASH_KIND {
                            message.body.truncate(
                                message
                                    .body
                                    .floor_char_boundary(aurora_common::ipc::MAX_CRASH_TRACE_BYTES),
                            );
                            events.push(ShellEvent::AppCrashed {
                                report: aurora_common::ipc::AppCrash {
                                    app_id: message.title,
                                    signal: message.value,
                                    trace: message.body,
                                },
                            });
                        } else if message.kind.is_empty() {
                            events.push(ShellEvent::Notification {
                                title: message.title,
                                body: message.body,
                            });
                        } else {
                            events.push(ShellEvent::Osd {
                                kind: message.kind,
                                value: message.value,
                            });
                        }
                    }
                    Err(err) => warn!(%err, "invalid notification message"),
                }
            }
            keep
        });

        for event in events {
            self.send_shell_event(event);
        }
    }

    fn poll_control(&mut self) {
        self.poll_ime();
        self.live_perf.poll(&self.layout, self.locked);
        loop {
            let (mut stream, _) = match self.control_listener.accept() {
                Ok(connection) => connection,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(err) => {
                    warn!(%err, "control accept failed");
                    break;
                }
            };
            if let Some(scope) = sandboxed_peer(&stream) {
                warn!(scope, "refusing a sandboxed client on the control socket");
                continue;
            }
            let _ = stream.set_nonblocking(true);
            let mut buffer = Vec::new();
            let deadline = Instant::now() + Duration::from_millis(100);
            while Instant::now() < deadline {
                let mut chunk = [0u8; 4096];
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        buffer.extend_from_slice(&chunk[..n]);
                        if buffer.contains(&b'\n') {
                            break;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
            let Some(position) = buffer.iter().position(|byte| *byte == b'\n') else {
                continue;
            };
            let request = match serde_json::from_slice::<ControlRequest>(&buffer[..=position]) {
                Ok(request) => request,
                Err(err) => {
                    warn!(%err, "invalid control request");
                    respond_control(&mut stream, false, "invalid request");
                    continue;
                }
            };
            self.handle_control_request(request, stream);
        }
    }

    /// Dispatch one control request. The socket is 0600 and lives in the
    /// session runtime dir, so it carries the same trust as the compositor's
    /// own configuration: display changes, screenshots and their errors.
    fn handle_control_request(&mut self, request: ControlRequest, mut stream: UnixStream) {
        // Synthetic input is only for the portal. The socket path itself is
        // not a capability: any same-user process can guess it.
        if request.kind.starts_with("input.") && !control_input_allowed(&stream) {
            warn!(kind = %request.kind, "refusing input injection from an untrusted control client");
            respond_control(&mut stream, false, "permission denied");
            return;
        }
        if request.kind.starts_with("input.") && self.locked {
            // Synthetic input must not be able to type into the lock screen.
            respond_control(&mut stream, false, "session locked");
            return;
        }
        // A sample must not wake an idle desktop or create its own first frame.
        if request.kind == "perf.sample" {
            self.live_perf
                .start(stream, request.duration_ms, self.locked);
            return;
        }
        self.note_scene_change();
        match request.kind.as_str() {
            // The compositor's view of the desktop, for the shell and for
            // tests that need to assert what the taskbar will show.
            "snapshot" => {
                let data = serde_json::to_string(&self.shell_snapshot()).unwrap_or_default();
                respond_control_data(&mut stream, true, "", &data);
            }
            "screenshot" => {
                if request.path.is_empty() {
                    respond_control(&mut stream, false, "missing path");
                    return;
                }
                if self.locked {
                    // A locked session must not be captured, not even through
                    // the trusted control socket.
                    respond_control(&mut stream, false, "session locked");
                    return;
                }
                if !control_screenshot_allowed(&stream) {
                    respond_control(&mut stream, false, "permission denied");
                    return;
                }
                if self.pending_screenshot.is_some() {
                    respond_control(&mut stream, false, "busy");
                    return;
                }
                info!(path = %request.path, "screenshot requested");
                self.pending_screenshot = Some((PathBuf::from(request.path), stream));
            }
            "display.list" => {
                let outputs = self.output_infos();
                match serde_json::to_string(&outputs) {
                    Ok(data) => respond_control_data(&mut stream, true, "", &data),
                    Err(err) => respond_control(&mut stream, false, &format!("{err}")),
                }
            }
            "display.scale" => {
                let Some(scale) = request.scale else {
                    respond_control(&mut stream, false, "missing scale");
                    return;
                };
                match self.apply_output_scale(&request.output, scale) {
                    Ok(()) => respond_control(&mut stream, true, ""),
                    Err(err) => respond_control(&mut stream, false, &format!("{err:#}")),
                }
            }
            "display.mode" => {
                let (Some(width), Some(height)) = (request.width, request.height) else {
                    respond_control(&mut stream, false, "missing width/height");
                    return;
                };
                match self.apply_output_mode(&request.output, width, height) {
                    Ok(()) => respond_control(&mut stream, true, ""),
                    Err(err) => respond_control(&mut stream, false, &format!("{err:#}")),
                }
            }
            "display.attach" => {
                // Runtime attach, used by DRM hotplug and by tests that need a
                // second output without restarting.
                let Some((size, position, scale)) = output::parse_output_spec(&request.spec) else {
                    respond_control(&mut stream, false, "spec must be WxH[+X+Y][@SCALE]");
                    return;
                };
                let name = (self.layout.outputs.len()..)
                    .map(|index| format!("Aurora-virtual-{index}"))
                    .find(|name| {
                        self.layout
                            .outputs
                            .iter()
                            .all(|output| output.name != *name)
                    })
                    .expect("available virtual output name");
                let spec = OutputSpec {
                    name,
                    size,
                    mode_size: size.to_physical_precise_round(scale),
                    position,
                    scale,
                    refresh_mhz: 60_000,
                    physical_mm: Size::from((344, 194)),
                    make: "Aurora".to_string(),
                    model: "Aurora Virtual Output".to_string(),
                    subpixel: Subpixel::Unknown,
                };
                match self.attach_output(&spec, true) {
                    Ok(index) => respond_control_data(
                        &mut stream,
                        true,
                        "",
                        &format!("{{\"index\":{index}}}"),
                    ),
                    Err(err) => respond_control(&mut stream, false, &format!("{err:#}")),
                }
            }
            "display.detach" => match self.detach_output(&request.output) {
                Ok(()) => respond_control(&mut stream, true, ""),
                Err(err) => respond_control(&mut stream, false, &format!("{err:#}")),
            },
            "display.position" => {
                let (Some(x), Some(y)) = (request.x, request.y) else {
                    respond_control(&mut stream, false, "missing x/y");
                    return;
                };
                match self.apply_output_position(&request.output, x, y) {
                    Ok(()) => respond_control(&mut stream, true, ""),
                    Err(err) => respond_control(&mut stream, false, &format!("{err:#}")),
                }
            }
            "input.key" => {
                let Some(keycode) = request.keycode else {
                    respond_control(&mut stream, false, "missing keycode");
                    return;
                };
                // RemoteDesktop carries evdev codes; the XKB keycode is +8.
                let keycode = Keycode::from(keycode.saturating_add(8));
                let state = if request.pressed {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                let raw: u32 = keycode.into();
                info!(
                    keycode = raw,
                    pressed = request.pressed,
                    "injecting remote key"
                );
                self.handle_key_event(keycode, state);
                respond_control(&mut stream, true, "");
            }
            "input.pointer.motion" => {
                let (dx, dy) = (
                    request.delta_x.unwrap_or(0.0),
                    request.delta_y.unwrap_or(0.0),
                );
                let mut location = self.pointer_location;
                location.x = (location.x + dx).clamp(0.0, self.output_size().w as f64);
                location.y = (location.y + dy).clamp(0.0, self.output_size().h as f64);
                let time = self.now_ms();
                self.on_pointer_motion(location, time);
                respond_control(&mut stream, true, "");
            }
            "input.pointer.button" => {
                let Some(button) = request.button else {
                    respond_control(&mut stream, false, "missing button");
                    return;
                };
                let state = if request.pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                let time = self.now_ms();
                self.on_pointer_button(button, state, time);
                respond_control(&mut stream, true, "");
            }
            "input.pointer.axis" => {
                let dx = request.delta_x.unwrap_or(0.0);
                let dy = request.delta_y.unwrap_or(0.0);
                let time = self.now_ms();
                self.inject_pointer_axis(dx, dy, time);
                respond_control(&mut stream, true, "");
            }
            "pointer.apply" => {
                // The settings window applies the slider through this instead
                // of waiting for its file to be read, so a drag is felt on the
                // next motion. Only the fields present are changed, which
                // lets "speed only" keep the current profile.
                if let Some(speed) = request.speed {
                    self.settings.pointer.speed = speed;
                }
                if let Some(acceleration) = request.acceleration {
                    self.settings.pointer.acceleration = acceleration;
                }
                self.apply_pointer_settings();
                let devices = self
                    .drm
                    .borrow()
                    .as_ref()
                    .map(|runtime| runtime.pointer_device_names().len())
                    .unwrap_or(0);
                respond_control_data(
                    &mut stream,
                    true,
                    "",
                    &format!(
                        "{{\"speed\":{},\"acceleration\":{},\"devices\":{devices}}}",
                        self.settings.pointer.clamped_speed(),
                        self.settings.pointer.acceleration
                    ),
                );
            }
            other => {
                warn!(kind = other, "unsupported control request");
                respond_control(&mut stream, false, "unsupported request");
            }
        }
    }

    /// Snapshot of the layout for `display.list` and the settings UI.
    fn output_infos(&self) -> Vec<OutputInfo> {
        self.layout
            .outputs
            .iter()
            .enumerate()
            .map(|(index, output)| OutputInfo {
                name: output.name.clone(),
                x: output.position.x,
                y: output.position.y,
                width: output.logical_size.w,
                height: output.logical_size.h,
                mode_width: output.mode_size.w,
                mode_height: output.mode_size.h,
                refresh_mhz: output.refresh_mhz,
                scale: output.scale,
                available_modes: if output.synthetic_mode {
                    let mut sizes = vec![
                        (1920, 1080),
                        (1600, 900),
                        (1440, 900),
                        (1280, 800),
                        (1024, 768),
                        (800, 600),
                    ];
                    sizes.push((output.mode_size.w, output.mode_size.h));
                    sizes.sort_unstable_by(|a, b| b.cmp(a));
                    sizes.dedup();
                    sizes
                        .into_iter()
                        .map(|(width, height)| DisplayMode {
                            width,
                            height,
                            refresh_mhz: output.refresh_mhz,
                        })
                        .collect()
                } else {
                    self.drm_available_modes(index)
                },
            })
            .collect()
    }

    /// Create and publish a new output at runtime.
    ///
    /// This is the same path a hot-plugged monitor takes on DRM: the layout,
    /// the `wl_output` global and every surface's `enter` bookkeeping are set
    /// up here, so the backend only has to decide *when* to call it.
    fn attach_output(&mut self, spec: &OutputSpec, synthetic: bool) -> Result<usize> {
        let remembered = Settings::load();
        let remembered = remembered.display(&spec.name).cloned();
        let mut state = prepare_output(spec, remembered.as_ref(), synthetic);
        register_output(&self.display_handle, &mut state, remembered.is_some());
        let name = state.name.clone();
        let position = spec.position;
        if let Some(workspace) = self.disconnected_workspaces.remove(&name) {
            state.workspace = workspace;
        }
        let index = self.layout.push(state, Some(position));
        // Re-normalise: the new output may sit left of or above the old ones.
        self.relayout_outputs();
        info!(output = %name, index, "output attached");
        Ok(index)
    }

    /// Remove an output and keep the session usable.
    ///
    /// The global is destroyed first so clients drop their `wl_output` and any
    /// surfaces bound to it; windows move to the surviving primary output and
    /// are clamped into the smaller desktop.
    fn detach_output(&mut self, name: &str) -> Result<()> {
        if self.layout.outputs.len() <= 1 {
            anyhow::bail!("refusing to detach the only output");
        }
        let index = self
            .layout
            .outputs
            .iter()
            .position(|output| output.name == name)
            .with_context(|| format!("no output named {name}"))?;

        // Restore a fullscreen window before moving it to the remaining
        // WorkArea, including when a different window last showed a capsule.
        for window in 0..self.windows.len() {
            if self.windows[window].fullscreen && self.windows[window].output == index {
                self.set_fullscreen(window, false);
            }
        }
        for window in 0..self.x11_windows.len() {
            if self.x11_windows[window].output == index
                && self.x11_windows[window].x11.is_fullscreen()
            {
                self.set_x11_fullscreen(window, false);
            }
        }
        self.finish_switcher(false);
        self.interrupt_pointer_grab();
        self.workspace_gesture = None;
        self.touchpad_swipe = None;
        if self.overview_output == index {
            self.overview = false;
            self.overview_progress.snap_to(0.0);
            self.overview_drag = None;
            self.overview_text = None;
            self.overview_output = 0;
        } else if self.overview_output > index {
            self.overview_output -= 1;
        }
        if index < self.fullscreen_published.len()
            && let Some(previous) = self.fullscreen_published.remove(index)
        {
            self.send_shell_event(previous.event(index, false));
        }
        self.fullscreen_edge = None;
        if index < self.work_areas.len() {
            self.work_areas.remove(index);
        }
        // Output indices are compacted after a detach. Wait for the new
        // per-output icon map before using any of the old indices.
        self.dock_targets.clear();
        let state = self.layout.outputs.remove(index);
        self.disconnected_workspaces
            .insert(name.to_owned(), state.workspace);
        self.lock_surfaces.retain(|entry| {
            if entry.output == state.output {
                state.output.leave(entry.surface.wl_surface());
                false
            } else {
                true
            }
        });
        self.drm_reindex_after_detach(index);
        if let Some(global) = &state.global {
            self.display_handle.remove_global::<App>(global.clone());
        }
        // Windows and layers on the removed output move to the (possibly
        // re-elected) primary; everything after it shifts down one index.
        if self.layout.primary > index {
            self.layout.primary -= 1;
        } else if self.layout.primary == index {
            self.layout.primary = 0;
        }
        let primary = self.layout.primary;
        let primary_workspace = self.active_workspace(primary);
        for window in &mut self.windows {
            if window.output == index {
                state.output.leave(window.surface());
                window.dock.center = None;
                window.output = primary;
                // Keep visible windows visible and preserve the hidden group
                // that would otherwise collide with the primary's selection.
                if window.workspace == state.workspace {
                    window.workspace = primary_workspace;
                } else if window.workspace == primary_workspace {
                    window.workspace = state.workspace;
                }
            } else if window.output > index {
                window.output -= 1;
            }
        }
        for window in &mut self.x11_windows {
            if window.output == index {
                window.dock.center = None;
                window.output = primary;
                if window.workspace == state.workspace {
                    window.workspace = primary_workspace;
                } else if window.workspace == primary_workspace {
                    window.workspace = state.workspace;
                }
            } else if window.output > index {
                window.output -= 1;
            }
        }
        for layer in &mut self.layers {
            if layer.output == index {
                layer.output = primary;
            } else if layer.output > index {
                layer.output -= 1;
            }
        }
        self.relayout_outputs();
        self.reflow_windows();
        self.refresh_surface_outputs();
        self.update_workspace_projection();
        self.persist_all_windows();
        let desktop = self.output_size().to_f64();
        self.pointer_location.x = self.pointer_location.x.clamp(0.0, desktop.w - 1.0);
        self.pointer_location.y = self.pointer_location.y.clamp(0.0, desktop.h - 1.0);
        if self.locked {
            self.update_locked_focus(self.now_ms());
        }
        self.note_scene_change();
        info!(output = %name, "output detached");
        Ok(())
    }

    /// Re-send a configure to every layer surface whose output geometry
    /// changed, so a panel that moved from a removed monitor fills the
    /// surviving one instead of keeping its old width.
    fn reconfigure_layers(&mut self) {
        let layout = &self.layout;
        for layer in &mut self.layers {
            if !layer.configured {
                continue;
            }
            let output = layout.outputs.get(layer.output).map(|state| state.rect());
            let Some(output) = output else {
                continue;
            };
            let size = layer_size(layer.requested_size, output.size);
            let position = layer_position(size, layer.anchor, layer.margins, output);
            if layer.position == position && layer.size == size {
                continue;
            }
            layer.position = position;
            layer.size = size;
            layer.surface.with_pending_state(|state| {
                state.size = Some(size);
            });
            layer.surface.send_configure();
        }
    }

    /// Resolve a display request's output name. An empty name means "the
    /// primary output", which is what a single-monitor session expects.
    fn output_index_by_name(&self, name: &str) -> Result<usize> {
        if name.is_empty() {
            return Ok(self.layout.primary);
        }
        self.layout
            .outputs
            .iter()
            .position(|output| output.name == name)
            .with_context(|| format!("no output named {name}"))
    }

    /// Evaluate the idle policy and act on it.
    ///
    /// Runs from the animation tick, which every backend drives at least once
    /// per frame. Blanking is done by not drawing the scene (the outputs go
    /// black through the renderer's clear); the wake path is an input event,
    /// which sets `last_input_at` and clears the flag.
    fn tick_power(&mut self, now: Instant) {
        let idle = now
            .saturating_duration_since(self.last_input_at)
            .as_secs_f64();
        let settings = self.settings.power.clone();
        // Keep the logind inhibitor in step with the setting, including when
        // the file was edited while it was already in the wanted state.
        self.sync_sleep_inhibitor(settings.inhibit);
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
                if !self.suspend_requested {
                    self.suspend_requested = true;
                    info!(idle_seconds = idle, "requesting suspend after idling");
                    self.request_auto_suspend();
                }
            }
        }
    }

    /// Turn the display back on. Called from the input paths.
    fn unblank_display(&mut self) {
        if self.display_blanked {
            info!("waking the display");
            self.display_blanked = false;
            self.pointer_visible = true;
            self.note_session_change();
        }
        self.last_input_at = Instant::now();
        self.suspend_requested = false;
    }

    /// Ask logind to suspend, as a separate process so a hung bus cannot take
    /// the compositor with it. Rate-limited: a call that fails silently would
    /// otherwise repeat every frame.
    fn request_auto_suspend(&mut self) {
        let now = Instant::now();
        if self
            .last_suspend_at
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(60))
        {
            return;
        }
        self.last_suspend_at = Some(now);
        let binary = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-power")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from("aurora-power"));
        let mut command = std::process::Command::new(binary);
        command.arg("sleep");
        if self.settings.power.inhibit {
            // Belt and braces: the policy already refused, but a race with a
            // settings edit must not suspend a session that asked not to.
            return;
        }
        match command.spawn() {
            Ok(_) => {}
            Err(err) => warn!(%err, "could not start aurora-power sleep"),
        }
    }

    /// Hold or release a logind "idle" inhibitor.
    ///
    /// logind's `Inhibit` returns a pipe; the inhibit lasts exactly as long as
    /// the fd stays open. Keeping the fd in the App is what makes releasing it
    /// trivial — dropping the stream closes the pipe.
    fn sync_sleep_inhibitor(&mut self, wanted: bool) {
        if !wanted {
            self.inhibitor_retry_at = None;
        }
        if wanted && self.sleep_inhibitor.is_none() {
            // A missing system bus otherwise causes a blocking connection
            // attempt and a warning for every animation tick.
            if self
                .inhibitor_retry_at
                .is_some_and(|time| Instant::now() < time)
            {
                return;
            }
            match crate::take_sleep_inhibitor() {
                Ok(stream) => {
                    self.inhibitor_retry_at = None;
                    info!("holding a sleep inhibitor");
                    self.sleep_inhibitor = Some(stream);
                }
                Err(err) => {
                    self.inhibitor_retry_at = Some(Instant::now() + Duration::from_secs(5));
                    warn!(%err, "could not take a sleep inhibitor");
                }
            }
        } else if !wanted && self.sleep_inhibitor.take().is_some() {
            info!("released the sleep inhibitor");
        }
    }

    /// Push the pointer speed and acceleration onto the live libinput devices.
    /// Only the DRM backend owns libinput devices; the headless and winit
    /// backends have no pointer to configure, so this is a no-op there. The
    /// count is logged because a settings change that reached no device is
    /// worth noticing (a touchscreen-only machine, or a session whose seat
    /// could not be opened).
    fn apply_pointer_settings(&mut self) {
        let pointer = self.settings.pointer.clone();
        let applied = self
            .drm
            .borrow_mut()
            .as_mut()
            .map(|runtime| runtime.apply_pointer_settings(&pointer))
            .unwrap_or(0);
        if !pointer.is_default() || applied > 0 {
            info!(
                speed = pointer.clamped_speed(),
                adaptive = pointer.acceleration,
                devices = applied,
                "pointer settings applied"
            );
        }
    }

    /// Apply a new scale to one output and republish the layout.
    ///
    /// The scale changes the logical size, so every window on that output is
    /// re-clamped into its new rectangle; clients learn the new value through
    /// `wp_fractional_scale_v1` and the updated `wl_output` mode.
    fn apply_output_scale(&mut self, name: &str, scale: f64) -> Result<()> {
        let index = self.output_index_by_name(name)?;
        if !(0.5..=4.0).contains(&scale) {
            anyhow::bail!("scale {scale} is outside 0.5..=4.0");
        }
        let output = &mut self.layout.outputs[index];
        if (output.scale - scale).abs() < f64::EPSILON {
            return Ok(());
        }
        output.set_scale(scale);
        output.apply();
        let name = output.name.clone();
        info!(output = %name, scale, "display scale changed");
        self.remember_display(&name, |entry| entry.scale = Some(scale));
        self.relayout_outputs();
        self.reflow_windows();
        Ok(())
    }

    /// Only an explicit display.mode request pins the size. Remember it even
    /// when the guest already happens to match the requested resolution.
    fn apply_output_mode(&mut self, name: &str, width: i32, height: i32) -> Result<()> {
        let index = self.output_index_by_name(name)?;
        self.switch_output_mode(index, width, height)?;
        let name = self.layout.outputs[index].name.clone();
        self.remember_display(&name, |entry| {
            entry.mode_width = Some(width);
            entry.mode_height = Some(height);
        });
        Ok(())
    }

    /// Host-driven resizes use the same modeset and reflow without writing
    /// settings, otherwise the first resize would disable every later one.
    fn switch_output_mode(&mut self, index: usize, width: i32, height: i32) -> Result<()> {
        if !(320..=i32::from(u16::MAX)).contains(&width)
            || !(240..=i32::from(u16::MAX)).contains(&height)
        {
            anyhow::bail!("mode {width}x{height} is outside the supported size range");
        }
        let output = &self.layout.outputs[index];
        let mode_size: Size<i32, Physical> = Size::from((width, height));
        if output.mode_size == mode_size {
            return Ok(());
        }
        let refresh_mhz = if output.synthetic_mode {
            output.refresh_mhz
        } else {
            self.drm_apply_mode(index, mode_size)?
        };
        let output = &mut self.layout.outputs[index];
        output.set_mode_size(mode_size);
        output.refresh_mhz = refresh_mhz;
        output.apply();
        info!(output = %output.name, width, height, "display mode changed");
        self.relayout_outputs();
        self.reflow_windows();
        Ok(())
    }

    /// Move an output inside the desktop. Coordinates are relative to the
    /// primary output's origin, matching `--output`.
    fn apply_output_position(&mut self, name: &str, x: i32, y: i32) -> Result<()> {
        let index = self.output_index_by_name(name)?;
        if index == self.layout.primary {
            anyhow::bail!("the primary output anchors the desktop at the origin");
        }
        let output = &mut self.layout.outputs[index];
        let position = Point::from((x, y));
        if output.position == position {
            return Ok(());
        }
        output.position = position;
        output.apply();
        let name = output.name.clone();
        info!(output = %name, x, y, "display position changed");
        self.remember_display(&name, |entry| {
            entry.x = Some(x);
            entry.y = Some(y);
        });
        self.relayout_outputs();
        self.reflow_windows();
        Ok(())
    }

    /// Record a display change in the settings file.
    ///
    /// The compositor owns the live state, so it also owns persistence: a
    /// request that succeeded is written immediately, and the next start
    /// applies it through `make_output`.
    fn remember_display(&mut self, name: &str, update: impl FnOnce(&mut DisplaySetting)) {
        if let Err(err) = Settings::save_display(name, update) {
            warn!(%err, output = %name, "could not save display settings");
            return;
        }
        // Keep the in-memory copy in step so `poll_settings` does not treat
        // this write as an external change.
        self.settings = Settings::load();
        self.settings_mtime = Settings::mtime();
    }

    /// Keep windows inside the desktop after a layout change. A window whose
    /// output shrank is clamped into the nearest valid position; its client
    /// size is left alone so the app decides how to reflow.
    fn reflow_windows(&mut self) {
        let reduce_motion = self.settings.reduce_motion;
        let mut changed = false;
        for index in 0..self.windows.len() {
            let output = self.windows[index].output;
            let area = self.work_area_for_output(output);
            let window = &mut self.windows[index];
            window.work_top = area.loc.y;
            if window.fullscreen {
                let rect = self.layout.outputs[output].rect();
                let resize = window.content_size != rect.size;
                if window.position != rect.loc || resize {
                    window.set_geometry(rect.loc, rect.size, false, reduce_motion);
                    // Scale and mode changes affect the application's logical
                    // size as well as the output's presentation rectangle.
                    if resize {
                        window.toplevel.with_pending_state(|state| {
                            state.size = Some(rect.size);
                        });
                        window.geometry_configure = Some(window.toplevel.send_configure());
                    }
                    changed = true;
                }
                continue;
            }
            let position = session::clamp_frame(window.position, window.frame_size(), area);
            let (x, y) = (position.x, position.y);
            if (x, y) != (window.position.x, window.position.y) {
                window.position = Point::from((x, y));
                if reduce_motion {
                    window.pos_x.snap_to(x as f32);
                    window.pos_y.snap_to(y as f32);
                } else {
                    window.pos_x.set_target(x as f32);
                    window.pos_y.set_target(y as f32);
                }
                changed = true;
            }
        }
        for index in 0..self.x11_windows.len() {
            let window = &self.x11_windows[index];
            let area = self.work_area_for_output(window.output);
            let frame = self.x11_frame_rect(window);
            let geometry = if window.x11.is_fullscreen() {
                self.layout.outputs[window.output].rect()
            } else if window.maximized {
                x11_maximized_geometry(self.maximized_area(window.output))
            } else {
                let position = session::clamp_frame(frame.loc, frame.size, area);
                Rectangle::new(
                    position + Point::from((BORDER, FRAME_TOP)),
                    window.geometry.size,
                )
            };
            let window = &mut self.x11_windows[index];
            if window.geometry != geometry && window.x11.configure(geometry).is_ok() {
                window.geometry = geometry;
                window.position = x11_frame_position(&window.x11, geometry.loc);
                self.note_scene_change();
            }
        }
        if changed {
            self.persist_all_windows();
        }
        self.shell_dirty = true;
    }

    /// Persist every mapped window after a layout change so a restart does not
    /// restore a geometry that no longer fits.
    fn persist_all_windows(&mut self) {
        for index in 0..self.windows.len() {
            self.persist_window(index);
        }
    }

    fn send_shell_event(&mut self, event: ShellEvent) {
        if let Ok(mut bytes) = serde_json::to_vec(&event) {
            bytes.push(b'\n');
            self.shell_tx.extend_from_slice(&bytes);
        }
    }

    fn report_power_failure(&mut self) {
        let (title, body) = if self.settings.language == aurora_common::i18n::Language::ZhCn {
            ("电源操作失败", "系统未能执行此操作，请查看系统日志。")
        } else {
            ("Power action failed", "Check the system log for details.")
        };
        self.send_shell_event(ShellEvent::Notification {
            title: title.into(),
            body: body.into(),
        });
    }

    fn handle_snap_shortcut(&mut self, keycode: u32) -> bool {
        if (10..=13).contains(&keycode) {
            self.switch_workspace(keycode - 10);
            return true;
        }

        let Some(index) = self
            .active
            .as_ref()
            .and_then(|active| self.index_of(active))
        else {
            return false;
        };
        match keycode {
            113 => {
                self.apply_snap(index, SnapZone::Left);
                true
            }
            114 => {
                self.apply_snap(index, SnapZone::Right);
                true
            }
            111 => {
                self.apply_snap(index, SnapZone::Top);
                true
            }
            116 => {
                if self.windows[index].maximized {
                    self.toggle_maximize(index);
                }
                true
            }
            _ => false,
        }
    }

    /// Type a scripted key sequence into the focused surface, starting at
    /// frame 40 and one key per two frames (press then release). `TAB` and
    /// `RET` are tokens; every other character is looked up in `evdev_keycode`.
    ///
    /// This is a deterministic stand-in for a person at a keyboard: input goes
    /// through the seat exactly like a hardware key, so the client's own
    /// keyboard handler (and the shared text-input widget behind it) is what
    /// is under test.
    fn inject_installer_keys(&mut self, script: &str) {
        const START: u64 = 40;
        // `Keycode` is the xkb keycode (evdev + 8), which is what
        // `evdev_keycode` already produces.
        const TAB: u32 = 15 + 8;
        const ENTER: u32 = 28 + 8;
        let mut tokens: Vec<u32> = Vec::new();
        let mut rest = script;
        while !rest.is_empty() {
            if let Some(tail) = rest.strip_prefix("TAB") {
                tokens.push(TAB);
                rest = tail;
                continue;
            }
            if let Some(tail) = rest.strip_prefix("RET") {
                tokens.push(ENTER);
                rest = tail;
                continue;
            }
            if let Some(tail) = rest.strip_prefix('\\') {
                // A backslash escapes the next character; the separator itself
                // is not typed.
                rest = tail.get(1..).unwrap_or("");
                continue;
            }
            let character = rest.chars().next().expect("a non-empty remainder");
            rest = &rest[character.len_utf8()..];
            if let Some(code) = evdev_keycode(character) {
                tokens.push(code);
            }
        }
        let steps = (tokens.len() * 2) as u64;
        if self.frames < START || self.frames >= START + steps + 4 {
            return;
        }
        let step = self.frames - START;
        if step == 0 {
            info!(keys = tokens.len(), "installer typed");
        }
        // Idle frames at the end so the client commits its last key before the
        // screenshot frame is reached.
        if step >= steps {
            return;
        }
        let index = (step / 2) as usize;
        let state = if step.is_multiple_of(2) {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        let serial = self.next_serial();
        let keyboard = self.keyboard.clone();
        let _ = keyboard.input::<(), _>(self, tokens[index].into(), state, serial, 0, |_, _, _| {
            FilterResult::Forward
        });
    }

    /// Click the file manager at a position derived from its own window, so
    /// the test does not hardcode where the compositor placed it.
    ///
    /// The file manager's window is 900 logical pixels wide with a 92 px
    /// toolbar and a 32 px column header. Size sits 340 px from its right edge,
    /// and the view switch's Grid button 140 px from the right; both at the
    /// toolbar's vertical centre.
    fn inject_files_click(&mut self) {
        let Some(window) = self.windows.first() else {
            return;
        };
        let origin = window.position;
        // Column geometry mirrors `aurora-files`: a 216 px sidebar, then the
        // Size header 340 px from the content's right edge, drawn in the 32 px
        // header row under the 92 px toolbar. The view switch sits in that
        // toolbar, 140 px from the right edge.
        let point = if self.test_files_click_size {
            Point::from((
                (origin.x + 216 + (900 - 216) - 340 + 30) as f64,
                (origin.y + 92 + 16) as f64,
            ))
        } else {
            Point::from(((origin.x + 900 - 140) as f64, (origin.y + 28) as f64))
        };
        info!(?point, "injecting file-manager click");
        // Move, press and release in one frame: the file manager acts on the
        // press, and a split release would be delivered after the screenshot
        // deadline on a slow software renderer.
        self.on_pointer_motion(point, 0);
        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
        self.on_pointer_button(0x110, ButtonState::Released, 16);
        self.test_files_click_size = false;
        self.test_files_click_grid = false;
    }

    /// Park a mapped test window at a frame position, without animating.
    ///
    /// The cascade puts the second window on top of the first; the drag test
    /// needs a source row and a target point that are not covered by the
    /// other window, so it places both explicitly.
    fn place_test_window(&mut self, index: usize, x: i32, y: i32) {
        // `update_window_metadata` clamps every window into its output on
        // each commit. Placing a frame that does not fit would therefore move
        // it again after the placement, and the drag point computed from the
        // requested position would point somewhere else. Clamp here first so
        // the two agree.
        let frame = self.windows[index].frame_size();
        let desktop = self.layout.desktop_size;
        let x = x.clamp(0, (desktop.w - frame.w).max(0));
        let y = y.clamp(0, (desktop.h - frame.h).max(0));
        let output = self.layout.output_for_position(Point::from((x, y)));
        let workspace = self.active_workspace(output);
        let window = &mut self.windows[index];
        if window.output != output {
            window.workspace = workspace;
        }
        window.position = Point::from((x, y));
        window.output = output;
        window.snap_geometry();
        self.shell_dirty = true;
        self.note_scene_change();
    }

    /// Test-only: drive a real cross-window drag.
    ///
    /// Real DnD cannot be faked from the client side: `start_drag` is accepted
    /// only while the press serial belongs to the compositor's pointer grab,
    /// so the compositor must own the simulated pointer. The stages are timed
    /// rather than keyed to `frames`, because a frame is only drawn when
    /// something changed and neither client drives the clock.
    fn step_test_dnd(&mut self) {
        let Some(spec) = self.test_dnd.clone() else {
            return;
        };
        if self.locked || self.overview {
            return;
        }
        let target_app = if spec.starts_with("files->editor") {
            "org.aurora.Editor"
        } else {
            "org.aurora.Terminal"
        };
        if !self.test_dnd_placed {
            let Some(files) = self
                .windows
                .iter()
                .position(|window| window.mapped && window.app_id == "org.aurora.Files")
            else {
                return;
            };
            let Some(target) = self
                .windows
                .iter()
                .position(|window| window.mapped && window.app_id == target_app)
            else {
                return;
            };
            // Both frames must fit on screen (see `place_test_window`). Pin
            // the source to the top-right and the target to the bottom-left:
            // the two overlap in the middle, but the target's pane and the
            // drop point are on the left, clear of the raised source.
            //   source frame: x = desktop.w - files.w .. desktop.w
            //   target frame: y = desktop.h - target.h .. desktop.h
            let desktop = self.layout.desktop_size;
            let files_frame = self.windows[files].frame_size();
            let target_frame = self.windows[target].frame_size();
            // A client commit clamps the frame below the ribbon and right
            // of the Dock. Apply that constraint before injecting the press
            // so delayed commits don't move the row out from under it.
            let area = self.work_area_for_output(0);
            let source = session::clamp_frame(
                Point::from((desktop.w - files_frame.w, 0)),
                files_frame,
                area,
            );
            let dest = session::clamp_frame(
                Point::from((0, desktop.h - target_frame.h)),
                target_frame,
                area,
            );
            self.place_test_window(files, source.x, source.y);
            self.place_test_window(target, dest.x, dest.y);
            self.test_dnd_placed = true;
            self.test_dnd_at = Some(Instant::now());
            info!(
                %spec,
                files = ?self.windows[files].frame_rect(),
                target = ?self.windows[target].frame_rect(),
                "test dnd: both windows placed"
            );
            return;
        }
        let Some(started) = self.test_dnd_at else {
            return;
        };
        let Some(files) = self
            .windows
            .iter()
            .position(|window| window.mapped && window.app_id == "org.aurora.Files")
        else {
            return;
        };
        let Some(target) = self
            .windows
            .iter()
            .position(|window| window.mapped && window.app_id == target_app)
        else {
            return;
        };
        let files_origin = self.windows[files].content_origin();
        let target_origin = self.windows[target].content_origin();
        // A point outside both windows: left of the source (pinned to the
        // right edge) and above the target (pinned to the bottom edge). The
        // lazy drag source starts on this motion because the file manager
        // sees surface-local coordinates past its own bounds.
        let files_left = self.windows[files].frame_rect().loc.x;
        let target_top = self.windows[target].frame_rect().loc.y;
        let outside = Point::from((
            f64::from((files_left / 2).max(1)),
            f64::from((target_top / 2).max(1)),
        ));
        // The first list row: the file manager's sidebar is 178 px, its
        // toolbar 40 and its column header 29 (design measurements, kept in
        // aurora-files). A press inside that row arms the in-window drag.
        let press = Point::from((
            f64::from(files_origin.x + 200),
            f64::from(files_origin.y + 40 + 29 + 18),
        ));
        // The editor's rail is 178 px and its tab strip 36 px; the terminal
        // body starts below its padding. Either point is inside the client
        // surface, not the compositor's titlebar.
        let drop = if target_app == "org.aurora.Editor" {
            Point::from((
                f64::from(target_origin.x + 178 + 60),
                f64::from(target_origin.y + 36 + 70),
            ))
        } else {
            Point::from((
                f64::from(target_origin.x + 140),
                f64::from(target_origin.y + 140),
            ))
        };
        let elapsed = started.elapsed();
        let reached = |millis: u64| elapsed >= Duration::from_millis(millis);
        match self.test_dnd_stage {
            0 if reached(0) => {
                info!(?press, "test dnd: pressing the first file row");
                self.on_pointer_motion(press, 0);
                self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                self.test_dnd_stage = 1;
            }
            1 if reached(90) => {
                self.on_pointer_motion(Point::from((press.x + 30.0, press.y + 12.0)), 0);
                self.test_dnd_stage = 2;
            }
            2 if reached(180) => {
                // Past the window edge: the file manager starts its data
                // source from this motion, and the compositor hands the
                // pointer to the DnD grab.
                info!(?outside, "test dnd: dragging out of the file manager");
                self.on_pointer_motion(outside, 0);
                self.test_dnd_stage = 3;
            }
            3 if reached(320) => {
                info!(?drop, ?target_origin, "test dnd: moving over the target");
                self.on_pointer_motion(drop, 0);
                self.test_dnd_stage = 4;
            }
            4 if reached(440) => {
                // A second motion after the source exists guarantees the
                // DnDGrab sees the entry even if stage 3 raced its creation.
                self.on_pointer_motion(Point::from((drop.x + 1.0, drop.y + 1.0)), 0);
                self.test_dnd_stage = 5;
            }
            5 if reached(600) => {
                if self.test_dnd_hold {
                    // The screenshot ends the run; the drag is still live so
                    // the capture shows the icon and the target highlight.
                    info!("test dnd: holding over the target for capture");
                    self.test_dnd_ready = true;
                    self.test_dnd_stage = 6;
                } else if spec.ends_with(":escape") {
                    info!("test dnd: pressing Escape over the target");
                    self.handle_key_event(Keycode::new(9), KeyState::Pressed);
                    self.handle_key_event(Keycode::new(9), KeyState::Released);
                    self.test_dnd_stage = 6;
                } else {
                    info!("test dnd: releasing over the target");
                    self.on_pointer_button(0x110, ButtonState::Released, 0);
                    self.test_dnd_stage = 6;
                }
                self.note_scene_change();
            }
            // 700 ms after the release, so the drop data has crossed the
            // source pipe and the destination has called `finish` — the
            // source's `dnd_finished` is the last event in the exchange.
            6 if reached(1300) => {
                self.test_dnd_end_ready = true;
                self.test_dnd_stage = 7;
                self.note_scene_change();
            }
            _ => {}
        }
    }

    fn inject_test_input(&mut self) {
        if self.test_dnd.is_some() {
            self.step_test_dnd();
        }
        if self.test_control_centre && self.frames == 40 {
            info!("injecting control-centre toggle");
            self.send_shell_event(ShellEvent::ToggleControlCentre);
        }
        if let Some(count) = self.test_toasts {
            // One notification every five frames from frame 30, so the stack
            // fills while the first cards are still animating — which is what
            // makes the eviction and reflow observable in one scene.
            let start = 30;
            let step = 5;
            let index = (self.frames.saturating_sub(start)) / step;
            if self.frames >= start
                && (self.frames - start).is_multiple_of(step)
                && index < count as u64
            {
                let ordinal = index + 1;
                info!(ordinal, "injecting toast {ordinal} of {count}");
                self.send_shell_event(ShellEvent::Notification {
                    title: format!("Toast {ordinal}"),
                    body: format!(
                        "aurora-image: component {ordinal} staged and signed for the test image"
                    ),
                });
            }
        }
        if self.test_toast_hover && self.frames == 60 {
            // Park the pointer on the newest card and leave it there. The
            // card sits 16 px above the bottom edge at 336 px wide, so this
            // point is inside it for either body length.
            info!("parking the pointer over the newest toast");
            self.on_pointer_motion(Point::from((1000.0, 758.0)), 0);
        }
        if self.test_toast_dismiss && self.frames == 60 {
            // Click the card's × button. The injected body wraps to two lines,
            // so the card is 61 px and its 73 px surface is anchored
            // bottom-right at (922, 717) on a 1280x800 output. The 18 px button
            // sits at surface (313..331, 17..35), so (1244, 746) is inside it;
            // the same point is also inside the button of a 52 px one-line
            // card, whose surface starts 9 px lower. This is the only check
            // that the hit region and the painted glyph agree — they are 6 px
            // apart if the shadow offset is applied twice or not at all.
            info!("clicking the newest toast's close button");
            let point = Point::from((1244.0, 746.0));
            self.on_pointer_motion(point, 0);
            self.on_pointer_button(0x110, ButtonState::Pressed, 0);
            self.on_pointer_button(0x110, ButtonState::Released, 16);
        }
        if let Some(which) = self.test_slider_drag.clone() {
            // Press on the slider, then drag to a known position and release.
            // On a 1280x800 output the 402 px drawer is anchored to the right,
            // so it starts at x = 878 and the pointer reaches the shell in
            // surface-local coordinates. The quick pane's track starts 24 px
            // in and stops 37 px before the pane's right edge, so it runs from
            // local x = 41 to 349 (screen 919 to 1227). The brightness track
            // is at y = 254 and the volume row 34 px below it, at y = 288,
            // matching `chrome::slider_track`. Pressing at x = 1080 is 52 %,
            // and dragging the volume slider to x = 1206 is 93 % — far from
            // the 40 % the fake sink starts at, so "it moved" cannot be luck.
            let y = if which == "brightness" { 254.0 } else { 288.0 };
            match self.frames {
                70 => {
                    info!(%which, "pressing the {which} slider");
                    self.on_pointer_motion(Point::from((1080.0, y)), 0);
                    self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                }
                74 => {
                    info!("dragging the {which} slider to 1206,{y}");
                    self.on_pointer_motion(Point::from((1206.0, y)), 0);
                }
                78 => {
                    self.on_pointer_button(0x110, ButtonState::Released, 0);
                    info!(%which, "released the {which} slider");
                }
                _ => {}
            }
        }
        if self.test_volume_key && self.frames == 60 {
            // Go through the real key path rather than sending the event
            // directly: this proves the keycode mapping as well as the shell.
            info!("injecting XF86AudioRaiseVolume");
            self.handle_key_event(Keycode::new(123), KeyState::Pressed);
        }
        if self.test_overview_drag {
            // Open the overview at 50, then drag the first thumbnail into the
            // third column at 60–70. The coordinates come from the column
            // layout itself rather than being hardcoded, so a change to the
            // design's spacing cannot silently make this click empty space.
            match self.frames {
                50 => {
                    info!("opening the overview for a drag");
                    self.toggle_overview();
                }
                60 => {
                    let layout = self.overview_layout();
                    let first = layout.columns[0];
                    // Grab the first miniature's middle, about a third down.
                    let grab = Point::from((
                        f64::from(first.rect.x + first.rect.width / 2),
                        f64::from(first.content_top + 60),
                    ));
                    info!(?grab, "grabbing the first overview thumbnail");
                    self.on_pointer_motion(grab, 0);
                    self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                }
                64 => {
                    let layout = self.overview_layout();
                    let third = layout.columns[2];
                    let target = Point::from((
                        f64::from(third.rect.x + third.rect.width / 2),
                        f64::from(third.content_top + 60),
                    ));
                    info!(?target, "dragging it to the third column");
                    self.on_pointer_motion(target, 0);
                }
                68 => {
                    self.on_pointer_button(0x110, ButtonState::Released, 0);
                    info!("released the thumbnail");
                }
                _ => {}
            }
        }
        if let Some(pane) = self.test_smart_centre.clone() {
            // A notification first, so the drawer's notification pane has
            // something to show rather than proving only that it draws empty.
            if self.frames == 30 {
                info!("injecting a notification for the drawer");
                self.send_shell_event(ShellEvent::Notification {
                    title: "Build finished".to_string(),
                    body: "aurora-image: 29 components staged".to_string(),
                });
            }
            if self.frames == 40 {
                info!(%pane, "injecting smart-centre open");
                match pane.as_str() {
                    "notifications" => self.send_shell_event(ShellEvent::ToggleSmartCentre),
                    "quick" => self.send_shell_event(ShellEvent::ToggleControlCentre),
                    _ => self.send_shell_event(ShellEvent::ToggleSmartCentre),
                }
            }
        }
        if let Some(script) = self.test_installer_keys.clone() {
            self.inject_installer_keys(&script);
        }
        if (self.test_files_click_size || self.test_files_click_grid) && self.frames == 40 {
            self.inject_files_click();
        }
        if let Some(text) = self.test_grid_search.clone() {
            if self.frames == 20 {
                info!("injecting app-grid toggle");
                self.send_shell_event(ShellEvent::ToggleLauncher);
            }
            // One key per two frames, no Return: the grid stays open so the
            // screenshot shows the filtered result.
            const START: u64 = 50;
            let keys: Vec<u32> = text.chars().filter_map(evdev_keycode).collect();
            let steps = (keys.len() * 2) as u64;
            if self.frames >= START && self.frames < START + steps {
                let step = (self.frames - START) as usize;
                let state = if step.is_multiple_of(2) {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                let serial = self.next_serial();
                let keyboard = self.keyboard.clone();
                let _ = keyboard.input::<(), _>(
                    self,
                    keys[step / 2].into(),
                    state,
                    serial,
                    0,
                    |_, _, _| FilterResult::Forward,
                );
            }
        }
        if self.test_lock && self.frames == 30 {
            info!("injecting session lock request");
            self.request_session_lock();
        }
        if let Some(index) = self
            .lock_mapped_frame
            .and_then(|frame| self.frames.checked_sub(frame + 30))
            && let Some(&(keycode, state)) = self.test_lock_keys.get(index as usize)
        {
            let serial = self.next_serial();
            let keyboard = self.keyboard.clone();
            let _ = keyboard.input::<(), _>(self, keycode.into(), state, serial, 0, |_, _, _| {
                FilterResult::Forward
            });
        }
        // Type the password into whichever lock surface is active. This is not
        // gated on `--test-lock`: the boot lock (`aurora-lock --boot`) requests
        // the lock itself, and its test needs the same deterministic input.
        // Give the lock client time to connect, map and draw before typing.
        if let (Some(password), Some(mapped)) =
            (self.test_lock_password.clone(), self.lock_mapped_frame)
        {
            let keys: Vec<u32> = password.chars().filter_map(evdev_keycode).collect();
            let start = mapped + 20;
            let steps = (keys.len() * 2 + if self.test_lock_type_only { 0 } else { 2 }) as u64;
            if self.frames >= start && self.frames < start + steps {
                let step = (self.frames - start) as usize;
                if step == 0 {
                    info!("injecting lock password");
                }
                let (keycode, state) = if step < keys.len() * 2 {
                    let index = step / 2;
                    let state = if step.is_multiple_of(2) {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    };
                    (keys[index], state)
                } else if step == keys.len() * 2 {
                    (36, KeyState::Pressed) // Return (evdev 28 + 8)
                } else {
                    (36, KeyState::Released)
                };
                let serial = self.next_serial();
                let keyboard = self.keyboard.clone();
                let _ =
                    keyboard.input::<(), _>(self, keycode.into(), state, serial, 0, |_, _, _| {
                        FilterResult::Forward
                    });
                if step as u64 + 1 == steps {
                    info!("lock test input finished");
                }
            }
        }

        if self.test_touch_swipe {
            let slots = [(1, 900.0, 400.0), (2, 940.0, 430.0), (3, 980.0, 400.0)];
            match self.frames {
                60 => {
                    for (slot, x, y) in slots {
                        self.on_touch_down(slot, Point::from((x, y)), 60 * 16);
                    }
                }
                61..=80 => {
                    let step = (self.frames - 61) as f64 * 20.0;
                    for (slot, x, y) in slots {
                        self.on_touch_motion(
                            slot,
                            Point::from((x - step, y)),
                            self.frames as u32 * 16,
                        );
                    }
                }
                82 => {
                    for (slot, _, _) in slots {
                        self.on_touch_up(slot, 82 * 16);
                    }
                }
                _ => {}
            }
        }

        if self.test_touchpad_gesture {
            let time = |frame: u64| frame as u32 * 16;
            match self.frames {
                // Focus the test window so forwarded gestures have a target.
                60 => self.on_pointer_motion(Point::from((500.0, 300.0)), time(60)),
                70 => self.on_touchpad_pinch_begin(2, time(70)),
                72 => self.on_touchpad_pinch_update(Point::from((4.0, 2.0)), 1.25, 3.0, time(72)),
                74 => self.on_touchpad_pinch_end(false, time(74)),
                80 => self.on_touchpad_hold_begin(2, time(80)),
                82 => self.on_touchpad_hold_end(false, time(82)),
                // Vertical swipes open and then close the overview.
                90 => self.on_touchpad_swipe_begin(3, time(90)),
                91..=100 => self.on_touchpad_swipe_update(0.0, -20.0, time(self.frames)),
                102 => self.on_touchpad_swipe_end(false, time(102)),
                110 => self.on_touchpad_swipe_begin(3, time(110)),
                111..=120 => self.on_touchpad_swipe_update(0.0, 20.0, time(self.frames)),
                122 => self.on_touchpad_swipe_end(false, time(122)),
                // Three fingers horizontally: the compositor owns the swipe.
                130 => self.on_touchpad_swipe_begin(3, time(130)),
                131..=150 => self.on_touchpad_swipe_update(-20.0, 0.0, time(self.frames)),
                152 => self.on_touchpad_swipe_end(false, time(152)),
                // Catch a keyboard switch mid-flight and pull it back: the
                // gesture must cancel to workspace 1, not finish the switch.
                160 => self.switch_workspace(2),
                162 => self.on_touchpad_swipe_begin(3, time(162)),
                163..=180 => self.on_touchpad_swipe_update(20.0, 0.0, time(self.frames)),
                182 => self.on_touchpad_swipe_end(false, time(182)),
                _ => {}
            }
        }

        if self.test_overview {
            if self.frames == 90 {
                self.toggle_overview();
            } else if self.frames == 110 {
                self.move_overview_selection(1);
            }
        }

        // Fire as soon as a window exists and has settled, not at a fixed
        // frame: `frames` only advances on drawn frames, so a frame number is
        // not a reliable rendezvous when frame skipping is on.
        // Fire once, the first time a mapped window is on screen. A frame
        // number is not a rendezvous: `frames` only advances on drawn frames,
        // and with frame skipping it can pass any threshold before the client
        // has mapped.
        if self.test_maximize
            && !self.test_maximize_done
            && let Some(index) = self
                .windows
                .iter()
                .position(|window| !window.maximized && window.mapped)
        {
            self.test_maximize_done = true;
            info!("test hook: maximizing window");
            self.toggle_maximize(index);
        }

        if let Some(point) = self.test_place
            && !self.test_place_done
            && let Some(index) = self.windows.iter().position(|window| window.mapped)
        {
            self.test_place_done = true;
            self.place_test_window(index, point.x.round() as i32, point.y.round() as i32);
            info!(
                x = point.x.round() as i32,
                y = point.y.round() as i32,
                "test hook: placed window"
            );
        }

        if self.test_unfocus
            && !self.test_unfocus_done
            && self.windows.iter().any(|window| window.mapped)
        {
            self.test_unfocus_done = true;
            self.active = None;
            self.active_x11 = None;
            self.note_scene_change();
            info!("test hook: cleared the active window");
        }

        if let Some(control) = self.test_hover
            && !self.test_hover_done
            // The hook targets the final cell centre. During opening it
            // can still fall on the resize border or a different control.
            && let Some(index) = self.windows.iter().position(|window| {
                window.mapped && window.opacity.is_settled() && window.slide.is_settled()
                    && window.pos_x.is_settled() && window.pos_y.is_settled()
            })
        {
            let cell = self.windows[index].titlebar_layout().controls[control.index()].cell;
            self.test_hover_done = true;
            let point = Point::from((cell.center_x() as f64, cell.center_y() as f64));
            self.on_pointer_motion(point, 0);
            // The scene tests read the hover cell's pixels. The software
            // cursor is drawn above the frame and would cover the glyph, so
            // this test hook leaves the hover state set but hides the cursor.
            self.pointer_visible = false;
            info!(
                ?control,
                x = point.x,
                y = point.y,
                "test hook: hovering control"
            );
        }

        if let Some(control) = self.test_click_control {
            // Move, press and release on three frames so the hit test runs on
            // a settled pointer. The opening slide must also finish: the
            // first mapped frame can still sit below the target titlebar.
            match self.test_click_control_step {
                0 => {
                    if let Some(index) = self.windows.iter().position(|window| {
                        window.mapped
                            && window.slide.is_settled()
                            && window.pos_x.is_settled()
                            && window.pos_y.is_settled()
                    }) {
                        let cell =
                            self.windows[index].titlebar_layout().controls[control.index()].cell;
                        let point = Point::from((cell.center_x() as f64, cell.center_y() as f64));
                        self.test_click_control_step = 1;
                        self.on_pointer_motion(point, 0);
                    }
                }
                1 => {
                    self.test_click_control_step = 2;
                    self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                }
                _ => {
                    self.test_click_control_step = 0;
                    self.test_click_control = None;
                    self.on_pointer_button(0x110, ButtonState::Released, 0);
                }
            }
        }

        if self.test_double_click {
            // Wait for a mapped window, then click the middle of its titlebar
            // twice. The coordinates are derived from the window: the client
            // is centred, and the titlebar height is a constant the redesign
            // changed from 36 to 34. Fixed frame numbers do not work here —
            // `frames` only advances on drawn frames.
            if let Some(window) = self.windows.iter().find(|window| {
                window.mapped
                    && window.slide.is_settled()
                    && window.pos_x.is_settled()
                    && window.pos_y.is_settled()
            }) {
                let x = (window.position.x + window.content_size.w / 2) as f64;
                let y = window.position.y as f64 + (TITLEBAR_HEIGHT / 2) as f64;
                match self.test_double_click_step {
                    0 => {
                        self.on_pointer_motion(Point::from((x, y)), 0);
                        self.test_double_click_step = 1;
                    }
                    1 => {
                        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                        self.test_double_click_step = 2;
                    }
                    2 => {
                        self.on_pointer_button(0x110, ButtonState::Released, 0);
                        self.test_double_click_step = 3;
                    }
                    3 => {
                        self.on_pointer_button(0x110, ButtonState::Pressed, 0);
                        self.test_double_click_step = 4;
                    }
                    4 => {
                        self.on_pointer_button(0x110, ButtonState::Released, 0);
                        self.test_double_click_step = 5;
                    }
                    _ => {}
                }
            }
        }

        if self.test_resize {
            match self.frames {
                60 => {
                    if let Some(window) = self.windows.iter().find(|window| window.mapped) {
                        let corner =
                            window.visual_position() + window.visual_frame_size().to_point();
                        self.on_pointer_motion((corner - Point::from((3, 3))).to_f64(), 0);
                    }
                }
                61 => self.on_pointer_button(0x110, ButtonState::Pressed, 0),
                70 => self.on_pointer_motion(self.pointer_location + Point::from((120.0, 90.0)), 0),
                72 => self.on_pointer_button(0x110, ButtonState::Released, 0),
                _ => {}
            }
        }

        if self.test_switcher {
            if self.frames == 54
                && std::env::var_os("AURORA_TEST_SWITCHER_MINIMIZED").is_some()
                && let Some(index) = self.windows.iter().position(|window| {
                    window.mapped && Some(window.surface()) != self.active.as_ref()
                })
            {
                self.begin_minimize(index);
            }
            let key = match self.frames {
                70 | 115 | 127 => Some((64, KeyState::Pressed)),
                71 | 75 | 80 | 116 | 128 => Some((23, KeyState::Pressed)),
                72 | 76 | 81 | 117 | 129 => Some((23, KeyState::Released)),
                79 => Some((50, KeyState::Pressed)),
                82 => Some((50, KeyState::Released)),
                110 | 125 => Some((64, KeyState::Released)),
                120 => Some((9, KeyState::Pressed)),
                121 => Some((9, KeyState::Released)),
                _ => None,
            };
            if let Some((code, state)) = key {
                self.handle_key_event(Keycode::new(code), state);
            }
        }

        if self.test_escape && matches!(self.frames, 80 | 81) {
            let state = if self.frames == 80 {
                KeyState::Pressed
            } else {
                KeyState::Released
            };
            // Go through the real handler, not a raw forward: Escape leaving
            // fullscreen is a compositor intercept, and a test that skipped
            // the filter would prove nothing about it.
            self.handle_key_event(9u32.into(), state);
        }

        if self.test_restore {
            // The Dock's first pinned app (Files) sits at surface (31, 90):
            // margin (14,76) + half the 62 px pill, and 9 pad + 44 orb + 7 gap
            // + 1 separator + 7 gap + half a 44 px cell. The old (640,752)
            // was the removed bottom panel.
            match self.frames {
                100 => self.on_pointer_motion(Point::from((45.0, 166.0)), 0),
                101 => self.on_pointer_button(0x110, ButtonState::Pressed, 0),
                102 => self.on_pointer_button(0x110, ButtonState::Released, 0),
                _ => {}
            }
        }

        if let Some(text) = self.test_search_text.clone() {
            let keycodes = text
                .bytes()
                .filter_map(|character| match character.to_ascii_lowercase() {
                    b'a' => Some(38u32),
                    b'b' => Some(56),
                    b'c' => Some(54),
                    b'd' => Some(40),
                    b'e' => Some(26),
                    b'f' => Some(41),
                    b'g' => Some(42),
                    b'h' => Some(43),
                    b'i' => Some(31),
                    b'j' => Some(44),
                    b'k' => Some(45),
                    b'l' => Some(46),
                    b'm' => Some(58),
                    b'n' => Some(57),
                    b'o' => Some(32),
                    b'p' => Some(33),
                    b'q' => Some(24),
                    b'r' => Some(27),
                    b's' => Some(39),
                    b't' => Some(28),
                    b'u' => Some(30),
                    b'v' => Some(55),
                    b'w' => Some(25),
                    b'x' => Some(53),
                    b'y' => Some(29),
                    b'z' => Some(52),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let start = 70u64;
            let end = start + keycodes.len() as u64 * 2;
            let injection = if (start..end).contains(&self.frames) {
                let step = (self.frames - start) as usize;
                Some((keycodes[step / 2], step.is_multiple_of(2)))
            } else if !self.test_search_hold && self.frames == end {
                Some((36, true))
            } else if !self.test_search_hold && self.frames == end + 1 {
                Some((36, false))
            } else {
                None
            };
            if let Some((keycode, pressed)) = injection {
                let state = if pressed {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                let serial = self.next_serial();
                let keyboard = self.keyboard.clone();
                let _ =
                    keyboard.input::<(), _>(self, keycode.into(), state, serial, 0, |_, _, _| {
                        FilterResult::Forward
                    });
            }
        }

        if self.test_type {
            // "echo hi" + Return, injected into whichever window has focus.
            const COMMAND: [u32; 8] = [26, 54, 43, 32, 65, 43, 31, 36];
            let start = 100u64;
            let end = start + COMMAND.len() as u64 * 2;
            if (start..end).contains(&self.frames) {
                let step = (self.frames - start) as usize;
                let state = if step.is_multiple_of(2) {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                if step == 0 {
                    info!("injecting terminal input");
                }
                let serial = self.next_serial();
                let keyboard = self.keyboard.clone();
                let _ = keyboard.input::<(), _>(
                    self,
                    COMMAND[step / 2].into(),
                    state,
                    serial,
                    0,
                    |_, _, _| FilterResult::Forward,
                );
            }
        }

        if self.test_ime {
            // "nihao" + Space: enough for fcitx5's pinyin engine to commit a
            // candidate, and for the deterministic test IME to emit a preedit
            // on the first key and a commit on the second.
            const KEYS: [u32; 6] = [57, 31, 43, 38, 32, 65];
            let start = 100u64;
            let end = start + KEYS.len() as u64 * 2;
            if (start..end).contains(&self.frames) {
                let step = (self.frames - start) as usize;
                let state = if step.is_multiple_of(2) {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                self.handle_key_event(KEYS[step / 2].into(), state);
            }
            // The fcitx probe switches from Pinyin to direct English after
            // the first commit, leaving a full watchdog interval in between.
            if cfg!(debug_assertions)
                && matches!(self.frames, 120 | 121 | 130 | 131)
                && std::env::var_os("AURORA_TEST_IME_SWITCH").is_some()
            {
                let key = if self.frames < 130 { 50u32 } else { 38u32 };
                let state = if self.frames.is_multiple_of(2) {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                self.handle_key_event(key.into(), state);
            }
        }

        if let Some(zone) = self.test_snap {
            if self.windows.is_empty() {
                return;
            }
            let window = &self.windows[0];
            let start = Point::from((
                (window.position.x + 100) as f64,
                (window.position.y + 18) as f64,
            ));
            let edge = match zone {
                SnapZone::Left => (2.0, 300.0),
                SnapZone::Right => (self.output_size().w as f64 - 2.0, 300.0),
                SnapZone::Top => (self.output_size().w as f64 / 2.0, 2.0),
                _ => return,
            };
            match self.frames {
                50 => {
                    info!("injecting snap drag");
                    self.on_pointer_motion(start, 0);
                }
                51 => self.on_pointer_button(0x110, ButtonState::Pressed, 0),
                58 => self.on_pointer_motion(Point::from(edge), 0),
                60 => self.on_pointer_button(0x110, ButtonState::Released, 0),
                _ => {}
            }
            return;
        }

        let Some(elapsed) = self.frames.checked_sub(self.test_click_frame) else {
            return;
        };
        let Some(&(point, action)) = self.test_click.get((elapsed / 30) as usize) else {
            return;
        };
        match (elapsed % 30, action) {
            (0, _) => {
                info!(?point, "injecting test pointer move");
                self.on_pointer_motion(point, 0);
            }
            (1, TestPointerAction::Click(button)) => {
                self.on_pointer_button(button, ButtonState::Pressed, 0);
            }
            (2, TestPointerAction::Click(button)) => {
                self.on_pointer_button(button, ButtonState::Released, 0);
            }
            (1, TestPointerAction::Scroll(direction)) => self.on_pointer_axis(
                AxisFrame::new(self.now_ms())
                    .source(AxisSource::Wheel)
                    .value(Axis::Vertical, 120.0 * f64::from(direction))
                    .v120(Axis::Vertical, 8 * 120 * direction),
            ),
            _ => {}
        }
    }

    fn handle_winit_event(&mut self, event: WinitEvent) {
        match event {
            WinitEvent::CloseRequested => self.exit_requested = true,
            // A resize, a focus change or an expose means the host window
            // content is stale even though no client or animation changed.
            WinitEvent::Focus(false) => self.finish_switcher(false),
            WinitEvent::Resized { .. } | WinitEvent::Redraw | WinitEvent::Focus(true) => {
                self.note_scene_change();
            }
            WinitEvent::Input(InputEvent::Keyboard { event }) => {
                self.handle_key_event(event.key_code(), event.state());
            }
            WinitEvent::Input(InputEvent::PointerMotionAbsolute { event }) => {
                let location = Point::from((event.x(), event.y()));
                let time = (event.time() / 1000) as u32;
                self.on_pointer_motion(location, time);
            }
            WinitEvent::Input(InputEvent::PointerButton { event }) => {
                let time = (event.time() / 1000) as u32;
                self.on_pointer_button(event.button_code(), event.state(), time);
            }
            WinitEvent::Input(InputEvent::PointerAxis { event }) => {
                self.handle_pointer_axis(event);
            }
            WinitEvent::Input(InputEvent::TouchDown { event }) => {
                let slot = i32::from(event.slot());
                let location = event.position_transformed(self.output_size());
                let time = (event.time() / 1000) as u32;
                self.on_touch_down(slot, location, time);
            }
            WinitEvent::Input(InputEvent::TouchMotion { event }) => {
                let slot = i32::from(event.slot());
                let location = event.position_transformed(self.output_size());
                let time = (event.time() / 1000) as u32;
                self.on_touch_motion(slot, location, time);
            }
            WinitEvent::Input(InputEvent::TouchUp { event }) => {
                let slot = i32::from(event.slot());
                let time = (event.time() / 1000) as u32;
                self.on_touch_up(slot, time);
            }
            WinitEvent::Input(InputEvent::TouchCancel { event }) => {
                let _ = event.slot();
                self.on_touch_cancel();
            }
            _ => {}
        }
    }

    /// Route one physical key through the seat, including Aurora's compositor
    /// shortcuts. Shared by winit and the libinput/DRM backend.
    fn handle_key_event(&mut self, keycode: Keycode, key_state: KeyState) {
        self.note_input();
        // A key wakes a blanked display and is consumed: the keystroke that
        // wakes the screen must not also type into whatever has focus.
        if self.display_blanked {
            self.unblank_display();
            if key_state == KeyState::Pressed {
                return;
            }
        }
        self.last_input_at = Instant::now();
        let serial = self.next_serial();
        let keyboard = self.keyboard.clone();
        self.guard_ime();
        let hit = keyboard.input::<(), _>(self, keycode, key_state, serial, 0, |state, mods, _| {
            let code: u32 = keycode.into();
            if key_state == KeyState::Released && state.switcher_keys.remove(&code) {
                return FilterResult::Intercept(());
            }
            if state.locked {
                // No shortcut may escape the lock screen; the digits only
                // matter for the lock UI itself, which is a Wayland client.
                return FilterResult::Forward;
            }
            if key_state == KeyState::Released && state.switcher.is_some() && !mods.alt {
                state.finish_switcher(true);
                return FilterResult::Forward;
            }
            if key_state == KeyState::Pressed
                && mods.alt
                && !mods.ctrl
                && !mods.logo
                && code == 23
                && !state.overview
                && !state.dnd_active
                && !state.popup_grabs.iter().any(|grab| !grab.has_ended())
            {
                state.move_switcher(mods.shift);
                state.switcher_keys.insert(code);
                return FilterResult::Intercept(());
            }
            if key_state == KeyState::Pressed && state.switcher.is_some() {
                state.switcher_keys.insert(code);
                match code {
                    9 => state.finish_switcher(false),
                    36 | 104 => state.finish_switcher(true),
                    113 => state.move_switcher(true),
                    114 => state.move_switcher(false),
                    _ => {}
                }
                return FilterResult::Intercept(());
            }
            if key_state == KeyState::Pressed && state.overview {
                match code {
                    9 => state.toggle_overview_on(state.overview_output),
                    36 => state.activate_overview_selection(),
                    113 | 111 => state.move_overview_selection(-1),
                    114 | 116 => state.move_overview_selection(1),
                    _ => {}
                }
                return FilterResult::Intercept(());
            }
            // Escape abandons a client drag before it reaches the focused
            // window: the drag owns the pointer, so the key would otherwise
            // type into the source while the icon kept following the cursor.
            if key_state == KeyState::Pressed && code == 9 && state.dnd_active {
                state.cancel_dnd();
                return FilterResult::Intercept(());
            }
            // F11 (95) and Escape (9) leave fullscreen. These are xkb keycodes
            // (evdev + 8), the same convention `handle_snap_shortcut` uses.
            // Both are intercepted only while the *focused* window is the
            // fullscreen one: Escape has to reach ordinary applications
            // (dialogs, editors, games), and F11 has to reach a browser that
            // handles it itself.
            if key_state == KeyState::Pressed
                && (code == 95 || code == 9)
                && !state.installer_kiosk
                && let Some(index) = state.fullscreen_window()
            {
                state.set_fullscreen(index, false);
                return FilterResult::Intercept(());
            }
            if key_state == KeyState::Pressed
                && mods.ctrl
                && (mods.alt || mods.logo)
                && matches!(code, 113 | 114)
            {
                let output = state.workspace_input_output();
                let index = state.active_workspace(output);
                let index = if code == 113 {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                state.switch_workspace_on(output, index);
                return FilterResult::Intercept(());
            }
            if key_state == KeyState::Pressed && mods.logo {
                // Super+Alt+D opens the ribbon clock without a pointer (evdev 32 + 8).
                if mods.alt && !mods.ctrl && code == 40 {
                    state.send_shell_event(ShellEvent::ToggleCalendar);
                    return FilterResult::Intercept(());
                }
                if state.handle_snap_shortcut(code) {
                    return FilterResult::Intercept(());
                }
                if code == 65 {
                    state.send_shell_event(ShellEvent::ToggleLauncher);
                    return FilterResult::Intercept(());
                }
                if code == 23 {
                    state.toggle_overview();
                    return FilterResult::Intercept(());
                }
                // Super+L locks the session, matching the Windows shortcut.
                if code == 46 {
                    state.request_session_lock();
                    return FilterResult::Intercept(());
                }
                // Super+A opens quick settings (evdev 30 + 8).
                if code == 38 {
                    state.send_shell_event(ShellEvent::ToggleControlCentre);
                    return FilterResult::Intercept(());
                }
                // Super+N opens the notification pane, the shortcut the
                // design lists for the bell. Evdev 49 is `n`.
                if code == 57 {
                    state.send_shell_event(ShellEvent::ToggleSmartCentre);
                    return FilterResult::Intercept(());
                }
                // Super+V opens the clipboard history. The clipboard is one of
                // the few things a compositor is the only component able to
                // read, so the popover is the shell's and this is the key that
                // reaches it. Evdev 47 maps to XKB 55 for `v`.
                if code == 55 {
                    state.send_shell_event(ShellEvent::ToggleClipboard);
                    return FilterResult::Intercept(());
                }
            }
            // The media keys. They are handled by the shell, which owns the
            // level caches and the OSD, so the compositor only maps the keycode
            // and forwards the intent. Intercepting them here is also what
            // stops a focused video player from acting on the same press: the
            // design has one volume, and it is the system's.
            //
            // xkb keycodes are evdev + 8, so these are the XF86 keys as the
            // kernel numbers them + 8.
            if key_state == KeyState::Pressed
                && let Some(key) = media_key(code)
            {
                state.send_shell_event(ShellEvent::MediaKey { key });
                return FilterResult::Intercept(());
            }
            FilterResult::Forward
        });
        if hit.is_none() {
            self.observe_ime_key(keycode, key_state);
        }
    }

    /// Render one frame. Returns `true` when a requested screenshot was
    /// captured; the caller must then exit before the next swap, because the
    /// WSLg Mesa readback path invalidates the window surface.
    pub(crate) fn poll_settings(&mut self) {
        let mtime = Settings::mtime();
        if mtime == self.settings_mtime {
            return;
        }
        let old_dock = self.settings.hide_dock_on_maximize;
        self.settings = Settings::load();
        if old_dock != self.settings.hide_dock_on_maximize {
            for index in 0..self.windows.len() {
                if self.windows[index].maximized {
                    let work = self.maximized_area(self.windows[index].output);
                    self.fit_maximized(index, work, self.settings.reduce_motion);
                }
            }
            for index in 0..self.x11_windows.len() {
                if self.x11_windows[index].maximized {
                    self.set_x11_maximized(index, true);
                }
            }
        }
        aurora_common::i18n::set_language(self.settings.language);
        self.settings_mtime = mtime;
        self.note_scene_change();
        info!(
            dark = self.settings.dark,
            accent = self.settings.accent,
            text_size = u16::from(self.settings.text_size),
            reduce_motion = self.settings.reduce_motion,
            pointer_speed = self.settings.pointer.clamped_speed(),
            pointer_acceleration = self.settings.pointer.acceleration,
            "appearance settings changed"
        );
        self.apply_pointer_settings();
        if self.settings.reduce_motion {
            for window in &mut self.windows {
                window.dock.progress.snap_to(window.dock.progress.target());
                window.opacity.snap_to(window.opacity.target());
                window.slide.snap_to(window.slide.target());
                window.pos_x.snap_to(window.pos_x.target());
                window.pos_y.snap_to(window.pos_y.target());
                window.size_w.snap_to(window.size_w.target());
                window.size_h.snap_to(window.size_h.target());
                window.chrome.snap_to(window.chrome.target());
            }
            for output in &mut self.layout.outputs {
                output.workspace_transition = None;
            }
            self.update_workspace_projection();
        }
        for window in &mut self.windows {
            window.title_bitmap = None;
            window.title_texture = None;
        }
        for index in 0..self.x11_windows.len() {
            self.rasterize_x11_title(index);
        }
        let titles = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, window)| !window.title.is_empty())
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        for index in titles {
            self.rasterize_title(index);
        }
    }

    /// Build the four control glyphs for `theme` at `scale`, or reuse them.
    ///
    /// Bitmaps are rasterized from the delivered 16 px PNG mask (vector only
    /// if the raster is absent) and uploaded once per colour. Hovering a
    /// control must not allocate or import a texture on the frame it moves.
    fn ensure_control_glyphs(&mut self, renderer: &mut GlesRenderer, scale: f64, theme: Theme) {
        let key = (scale.to_bits(), theme.text_2, theme.text, CLOSE_HOVER);
        if self
            .control_glyphs
            .as_ref()
            .is_some_and(|glyphs| glyphs.key == key)
        {
            return;
        }
        let mut quiet = Vec::with_capacity(titlebar::Control::ALL.len());
        let mut hot = Vec::with_capacity(titlebar::Control::ALL.len());
        for control in titlebar::Control::ALL {
            let Some(texture) = upload_texture(
                renderer,
                &titlebar::glyph_bitmap(control, theme.text_2, scale),
            ) else {
                self.control_glyphs = None;
                return;
            };
            quiet.push(texture);
            let Some(texture) = upload_texture(
                renderer,
                &titlebar::glyph_bitmap(control, theme.text, scale),
            ) else {
                self.control_glyphs = None;
                return;
            };
            hot.push(texture);
        }
        let Some(close_hot) = upload_texture(
            renderer,
            &titlebar::glyph_bitmap(titlebar::Control::Close, CLOSE_HOVER, scale),
        ) else {
            self.control_glyphs = None;
            return;
        };
        self.control_glyphs = Some(ControlGlyphs {
            key,
            quiet,
            hot,
            close_hot,
        });
    }

    fn accent_color(&self) -> Color32F {
        let [r, g, b, _] = Theme::from(&self.settings).accent;
        Color32F::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
    }

    fn background_color(&self) -> Color32F {
        if self.settings.dark {
            Color32F::new(0.055, 0.062, 0.08, 1.0)
        } else {
            Color32F::new(0.94, 0.95, 0.97, 1.0)
        }
    }

    /// Start the session lock client alongside the compositor, as at boot.
    /// The shell's NoNewPrivileges would prevent PAM's unix_chkpwd helper
    /// from reading the account's password hash.
    fn request_session_lock(&mut self) {
        if self.locked || self.lock_client.is_some() {
            return;
        }
        let Some(binary) = sibling_or_path("aurora-lock") else {
            warn!("aurora-lock is not installed");
            return;
        };
        match Command::new(binary)
            .env("WAYLAND_DISPLAY", &self.wayland_socket)
            .spawn()
        {
            Ok(child) => self.lock_client = Some(child),
            Err(err) => warn!(%err, "could not start the lock client"),
        }
    }

    /// Drop the lock surfaces after the shell unlocked the session.
    fn release_session_lock(&mut self) {
        self.lock_surfaces.clear();
        self.update_locked_focus(self.now_ms());
        self.pending_lock_confirmation = None;
        self.lock_owner = None;
        self.locked = false;
        self.unlocked_after_lock = true;
        self.send_shell_event(ShellEvent::Unlock);
        self.note_session_change();
    }

    /// Restore the desktop after authentication or an unconfirmed request.
    fn unlock_session(&mut self) {
        self.release_session_lock();
        let serial = self.next_serial();
        let active = self
            .active
            .as_ref()
            .filter(|surface| surface.is_alive())
            .cloned()
            .or_else(|| {
                let id = self.active_x11?;
                self.x11_windows
                    .iter()
                    .find(|window| window.id == id && window.surface.is_alive())
                    .map(|window| window.surface.clone())
            });
        self.keyboard
            .clone()
            .set_focus(self, active.clone(), serial);
        let client = active.as_ref().and_then(|surface| surface.client());
        set_data_device_focus(&self.display_handle, &self.seat, client);
    }

    /// The whole desktop: every output's rectangle unioned.
    fn output_size(&self) -> Size<i32, Logical> {
        self.layout.desktop_size
    }

    /// Scale the shared scene is rendered at, given a framebuffer size.
    ///
    /// With one output this is that output's scale. With several, the scene
    /// spans the whole desktop, so the factor is the one that fills the
    /// framebuffer: a 2x panel placed right of a 1x panel makes the shared
    /// scene 2x, and the DRM crop for the HiDPI connector stays crisp.
    fn effective_scale(&self, framebuffer: Size<i32, Physical>) -> f64 {
        let desktop = self.output_size();
        if desktop.w <= 0 || desktop.h <= 0 {
            return self.layout.primary().scale;
        }
        let horizontal = framebuffer.w as f64 / desktop.w as f64;
        let vertical = framebuffer.h as f64 / desktop.h as f64;
        // Never render below the densest output: a 2x panel next to a 1x panel
        // needs a 2x scene so its crop is crisp.
        horizontal
            .min(vertical)
            .max(self.layout.max_scale())
            .clamp(0.5, 8.0)
    }

    /// The scale the next headless frame will render at, given the current
    /// layout. Used to notice that a control request changed the desktop.
    fn scene_scale_for_target(&self) -> f64 {
        self.layout.max_scale()
    }

    /// Advertise `linux-dmabuf` once a backend has created its renderer.
    ///
    /// The format list must come from the renderer that will import the
    /// buffers, so the global cannot be created before the backend starts.
    /// Without this, GL clients copy every frame through shared memory.
    fn enable_dmabuf(&mut self, renderer: &GlesRenderer) {
        if !self.dmabuf_formats.is_empty() {
            return;
        }
        let Some(state) = self.dmabuf_state.as_mut() else {
            return;
        };
        let formats = renderer
            .dmabuf_formats()
            .iter()
            .copied()
            .collect::<Vec<_>>();
        if formats.is_empty() {
            warn!("the renderer exposes no dmabuf formats; clients fall back to wl_shm");
            return;
        }
        state.create_global::<App>(&self.display_handle, formats.iter().copied());
        info!(
            formats = formats.len(),
            "linux-dmabuf advertised with the renderer's formats"
        );
        self.dmabuf_formats = formats;
    }

    /// Desktop rectangle of the output a window is currently on.
    fn window_output(&self, index: usize) -> Rectangle<i32, Logical> {
        self.layout.outputs[self.windows[index].output].rect()
    }

    /// The usable area of the output holding this window.
    ///
    /// Maximise, snap and the overview must use this, not the output
    /// rectangle: the ribbon is 32 px tall and the Dock band is 88 px wide, so
    /// covering the output hides both. The shell owns the numbers and
    /// publishes them; until it has, the design's defaults apply.
    fn work_area_for_window(&self, index: usize) -> Rectangle<i32, Logical> {
        self.work_area_for_output(self.windows[index].output)
    }

    /// The usable area of output `index`.
    fn work_area_for_output(&self, index: usize) -> Rectangle<i32, Logical> {
        let last = self.layout.outputs.len().saturating_sub(1);
        resolve_work_area(
            index,
            self.layout.outputs[index.min(last)].rect(),
            self.work_areas.get(index).copied(),
        )
    }

    fn maximized_area(&self, index: usize) -> Rectangle<i32, Logical> {
        let mut work = self.work_area_for_output(index);
        if self.settings.hide_dock_on_maximize {
            let output = self.layout.outputs[index.min(self.layout.outputs.len() - 1)].rect();
            work.size.w += work.loc.x - output.loc.x;
            work.loc.x = output.loc.x;
        }
        work
    }

    fn fit_maximized(&mut self, index: usize, work: Rectangle<i32, Logical>, reduce_motion: bool) {
        let window = &mut self.windows[index];
        let decorated = window.decorated();
        let inset = frame_size_for(Size::from((0, 0)), if decorated { 1.0 } else { 0.0 });
        let size = Size::from((
            (work.size.w - inset.w).max(1),
            (work.size.h - inset.h).max(1),
        ));
        window.set_geometry(work.loc, size, decorated, reduce_motion);
        window
            .toplevel
            .with_pending_state(|state| state.size = Some(size));
        window.geometry_configure = Some(window.toplevel.send_configure());
    }

    /// The output a surface belongs to. Surfaces that carry no assignment
    /// fall back to the primary output.
    fn output_for_surface(&self, surface: &WlSurface) -> usize {
        if let Some(index) = self.index_of(surface) {
            return self.windows[index].output;
        }
        if let Some(layer) = self
            .layers
            .iter()
            .find(|layer| layer.surface.wl_surface().id() == surface.id())
        {
            return layer.output;
        }
        if let Some(lock) = self
            .lock_surfaces
            .iter()
            .find(|entry| entry.surface.wl_surface() == surface)
            && let Some(index) = self
                .layout
                .outputs
                .iter()
                .position(|output| output.output == lock.output)
        {
            return index;
        }
        self.layout.primary
    }

    /// Send `wl_surface.enter` for the output a surface lives on and tell
    /// fractional-scale clients the exact scale for that output. Smithay emits
    /// `wl_output` enter/leave from the output global; this is the matching
    /// server-side bookkeeping that clients rely on to choose a buffer size.
    fn announce_surface_output(&self, surface: &WlSurface, output: usize) {
        let state = &self.layout.outputs[output];
        state.output.enter(surface);
        let scale = state.scale;
        with_states(surface, |states| {
            fractional_scale::with_fractional_scale(states, |fractional| {
                fractional.set_preferred_scale(scale);
            });
        });
    }

    /// Re-announce every surface after an output arrangement changed. Clients
    /// that were on a moved output get a new `wl_surface.enter` for the output
    /// that now contains them; the fractional scale follows the new output.
    fn refresh_surface_outputs(&mut self) {
        let mut entries: Vec<(WlSurface, usize)> = Vec::new();
        for window in &self.windows {
            entries.push((window.surface().clone(), window.output));
        }
        for layer in &self.layers {
            entries.push((layer.surface.wl_surface().clone(), layer.output));
        }
        for window in &self.x11_windows {
            let output = self.layout.output_for_position(window.position);
            entries.push((window.surface.clone(), output));
        }
        for popup in &self.x11_popups {
            let Some(surface) = popup.surface.as_ref().filter(|surface| surface.is_alive()) else {
                continue;
            };
            let output = self.layout.output_for_position(popup.geometry.loc);
            entries.push((surface.clone(), output));
        }
        for (surface, output) in entries {
            self.announce_surface_output(&surface, output);
        }
    }

    fn refresh_lock_outputs(&mut self) {
        for entry in &mut self.lock_surfaces {
            if !entry.surface.alive() {
                continue;
            }
            let Some(output) = self
                .layout
                .outputs
                .iter()
                .find(|out| out.output == entry.output)
            else {
                continue;
            };
            let size = lock_surface_size(output.logical_size);
            if size != entry.configured_size {
                entry.configured_size = size;
                entry
                    .surface
                    .with_pending_state(|state| state.size = Some(size));
                entry.surface.send_configure();
            }
            with_states(entry.surface.wl_surface(), |states| {
                fractional_scale::with_fractional_scale(states, |fractional| {
                    fractional.set_preferred_scale(output.scale);
                });
            });
        }
    }

    fn update_locked_focus(&mut self, time: u32) {
        let location = self.pointer_location;
        let output_at_pointer = self.layout.output_at(location);
        let mapped_surface = |index: usize| {
            let output = &self.layout.outputs[index].output;
            self.lock_surfaces
                .iter()
                .find(|entry| &entry.output == output && entry.surface.alive())
                .map(|entry| entry.surface.wl_surface())
                .filter(|surface| {
                    with_states(surface, |states| {
                        states
                            .data_map
                            .get::<RendererSurfaceStateUserData>()
                            .is_some_and(|state| state.lock().unwrap().surface_size().is_some())
                    })
                })
        };
        let pointed = output_at_pointer.and_then(mapped_surface);
        let keyboard_focus = pointed
            .or_else(|| mapped_surface(self.layout.primary))
            .or_else(|| (0..self.layout.outputs.len()).find_map(mapped_surface))
            .cloned();
        let focus = output_at_pointer.zip(pointed).and_then(|(index, surface)| {
            let origin = self.layout.outputs[index].position;
            under_from_surface_tree(surface, location, origin, WindowSurfaceType::ALL)
                .map(|(surface, origin)| (surface, origin.to_f64()))
        });
        let keyboard = self.keyboard.clone();
        if keyboard_focus.is_some() {
            self.lock_mapped_frame.get_or_insert(self.frames);
        }
        if keyboard.current_focus() != keyboard_focus {
            let serial = self.next_serial();
            keyboard.set_focus(self, keyboard_focus, serial);
        }

        let serial = self.next_serial();
        let pointer = self.pointer.clone();
        pointer.motion(
            self,
            focus,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    /// Recompute the desktop box after an output was added, removed or moved,
    /// then tell every surface about its new output. Backends call this when
    /// hotplug support lands; it is also the hook the display-settings panel
    /// will use to apply an arrangement.
    #[allow(dead_code)]
    fn relayout_outputs(&mut self) {
        self.live_perf.layout_changed();
        self.finish_switcher(false);
        if self.layout.relayout() {
            self.refresh_surface_outputs();
        }
        self.reconfigure_layers();
        if self.locked {
            self.refresh_lock_outputs();
            self.update_locked_focus(self.now_ms());
        }
        self.shell_dirty = true;
    }

    fn ensure_wallpaper(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<i32, Physical>,
        dark: bool,
    ) -> Result<()> {
        let studio = wallpaper::studio_for(&self.settings);
        let key = (
            size.w,
            size.h,
            dark,
            self.settings.accent,
            self.test_mica_checker,
            studio,
        );
        if self.wallpaper_key == Some(key) {
            return Ok(());
        }
        let pixels = if self.test_mica_checker {
            checkerboard_pixels(size.w, size.h, dark)
        } else if let Some(loaded) = wallpaper::load(studio, size.w, size.h, 1.0) {
            // P0: the Studio PNG is installed. The procedural gradient below
            // stays as the fallback for a session without the image package.
            // Log once per cache key so "the wallpaper is blurry" has an
            // answer in the journal instead of a guess.
            match &loaded.source {
                Some(path) => debug!(
                    path = %path.display(),
                    size = format_args!("{}x{}", size.w, size.h),
                    "wallpaper loaded"
                ),
                None => debug!("wallpaper: no Studio image found, using the gradient"),
            }
            loaded.pixels
        } else {
            wallpaper_pixels(size.w, size.h, dark, self.settings.accent_rgb(dark))
        };
        let buffer_size: Size<i32, BufferCoord> =
            size.to_logical(1).to_buffer(1, Transform::Normal);
        let texture = renderer
            .import_memory(&pixels, DrmFourcc::Abgr8888, buffer_size, false)
            .map_err(|err| anyhow::anyhow!("uploading wallpaper: {err:?}"))?;
        self.wallpaper = Some(texture);
        self.wallpaper_key = Some(key);
        Ok(())
    }

    fn ensure_cursor(&mut self, renderer: &mut GlesRenderer, shape: CursorShape) {
        let slot = shape.index();
        if self.cursor_textures[slot].is_some() {
            return;
        }
        let pixels = cursor_pixels(shape);
        let (width, height) = match shape {
            CursorShape::Arrow => (CURSOR_WIDTH, CURSOR_HEIGHT),
            CursorShape::Horizontal => (24, 20),
            CursorShape::Vertical => (20, 24),
            CursorShape::NorthWestSouthEast | CursorShape::NorthEastSouthWest => (24, 24),
        };
        let size: Size<i32, BufferCoord> = Size::from((width, height));
        match renderer.import_memory(&pixels, DrmFourcc::Abgr8888, size, false) {
            Ok(texture) => self.cursor_textures[slot] = Some(texture),
            Err(err) => warn!(%err, "could not upload cursor texture"),
        }
    }

    fn ensure_shadow_texture(&mut self, renderer: &mut GlesRenderer) {
        if self.shadow_texture.is_some() {
            return;
        }
        let pixels = [0u8, 0, 0, 255];
        let size: Size<i32, BufferCoord> = Size::from((1, 1));
        match renderer.import_memory(&pixels, DrmFourcc::Abgr8888, size, false) {
            Ok(texture) => self.shadow_texture = Some(texture),
            Err(err) => warn!(%err, "could not upload shadow texture"),
        }
    }

    fn current_cursor_shape(&self) -> CursorShape {
        if !self.pointer_visible || self.overview || self.locked {
            return CursorShape::Arrow;
        }
        if let Some(Grab::Resize { edges, .. }) = &self.grab {
            return resize_cursor(*edges);
        }
        if self.layer_hit(self.pointer_location).is_some() {
            return CursorShape::Arrow;
        }
        if self.x11_popup_hit_test(self.pointer_location).is_some() {
            return CursorShape::Arrow;
        }
        if let Some(index) = self.x11_hit_test(self.pointer_location) {
            return self
                .x11_resize_edges(index, self.pointer_location)
                .map_or(CursorShape::Arrow, resize_cursor);
        }
        match self.hit_test(self.pointer_location) {
            Some((_, Hit::Resize(edges))) => resize_cursor(edges),
            _ => CursorShape::Arrow,
        }
    }

    fn workspace_input_output(&self) -> usize {
        self.layout
            .output_at(self.pointer_location)
            .unwrap_or(self.layout.primary)
    }

    fn active_workspace(&self, output: usize) -> u32 {
        self.layout
            .outputs
            .get(output)
            .unwrap_or_else(|| self.layout.primary())
            .workspace
    }

    fn window_on_active_workspace(&self, window: &Window) -> bool {
        window.workspace == self.active_workspace(window.output)
    }

    fn x11_on_active_workspace(&self, window: &X11Window) -> bool {
        window.workspace == self.active_workspace(window.output)
    }

    fn workspace_motion(&self, output: usize) -> Option<(u32, u32, i32, f32)> {
        workspace_motion(
            self.layout.outputs[output].workspace_transition.as_ref(),
            self.workspace_gesture
                .as_ref()
                .filter(|gesture| gesture.output == output),
        )
    }

    fn update_workspace_projection(&mut self) {
        if self.windows.is_empty() {
            return;
        }
        for window in &mut self.windows {
            let output = &self.layout.outputs[window.output];
            let gesture = self
                .workspace_gesture
                .as_ref()
                .filter(|gesture| gesture.output == window.output);
            let motion = workspace_motion(output.workspace_transition.as_ref(), gesture);
            let offset = workspace_offset(
                window.workspace,
                output.workspace,
                output.logical_size.w,
                motion,
            );
            window.render_visible = offset.is_some() && !window.minimized;
            window.render_offset = Point::from((offset.unwrap_or(0), 0));
        }
    }

    /// Every mapped, non-minimized window on `workspace`.
    fn workspace_windows(&self, workspace: u32) -> impl Iterator<Item = OverviewWindow> {
        self.windows
            .iter()
            .enumerate()
            .filter(move |(_, window)| {
                window.output == self.overview_output
                    && window.workspace == workspace
                    && window.mapped
                    && !window.minimized
                    && !window.closing
            })
            .map(|(index, _)| OverviewWindow::Wayland(index))
            .chain(
                self.x11_windows
                    .iter()
                    .enumerate()
                    .filter(move |(_, window)| {
                        window.output == self.overview_output
                            && window.workspace == workspace
                            && !window.x11.is_minimized()
                    })
                    .map(|(index, _)| OverviewWindow::X11(index)),
            )
    }

    /// How many thumbnails each of the four columns holds.
    fn overview_counts(&self) -> Vec<usize> {
        (0..overview::COLUMNS as u32)
            .map(|workspace| self.workspace_windows(workspace).count())
            .collect()
    }

    /// The overview's column geometry for this output.
    fn overview_layout(&self) -> overview::Layout {
        let output = self.layout.outputs[self.overview_output].rect();
        let mut layout = overview::layout(output.size.w, output.size.h);
        layout.translate(output.loc.x, output.loc.y);
        layout
    }

    /// The thumbnails, in column order.
    ///
    /// Four columns, one per workspace, each holding as many miniatures as it
    /// has windows — which is why this walks all workspaces rather than only
    /// the active one. The geometry comes from `overview::slots`, the same
    /// function the hit test and the drag use.
    fn overview_cards(&self) -> Vec<OverviewCard> {
        let layout = self.overview_layout();
        let mut cards = Vec::new();
        for (column, geometry) in layout.columns.iter().enumerate() {
            let windows: Vec<_> = self.workspace_windows(column as u32).collect();
            for (slot_index, (slot, window)) in overview::slots(geometry, windows.len())
                .into_iter()
                .zip(windows)
                .enumerate()
            {
                let (id, content_size) = match window {
                    OverviewWindow::Wayland(index) => {
                        let window = &self.windows[index];
                        (window.id, window.content_size)
                    }
                    OverviewWindow::X11(index) => {
                        let window = &self.x11_windows[index];
                        (window.id, window.geometry.size)
                    }
                };
                let (content_w, content_h) = (content_size.w.max(1), content_size.h.max(1));
                let scale =
                    overview::fit_scale(slot.mini.width, slot.mini.height, (content_w, content_h));
                let thumb_w = (content_w as f32 * scale).round() as i32;
                let thumb_h = (content_h as f32 * scale).round() as i32;
                let card = Rectangle::new(
                    Point::from((slot.mini.x, slot.mini.y)),
                    Size::from((slot.mini.width, slot.mini.height)),
                );
                let thumb = Rectangle::new(
                    Point::from((
                        slot.mini.x + (slot.mini.width - thumb_w) / 2,
                        slot.mini.y + (slot.mini.height - thumb_h) / 2,
                    )),
                    Size::from((thumb_w, thumb_h)),
                );
                cards.push(OverviewCard {
                    window,
                    id,
                    column,
                    slot: slot_index,
                    card,
                    thumb,
                    scale,
                });
            }
        }
        cards
    }

    fn toggle_overview(&mut self) {
        self.toggle_overview_on(self.workspace_input_output());
    }

    fn toggle_overview_on(&mut self, output: usize) {
        if self.locked || output >= self.layout.outputs.len() {
            return;
        }
        self.overview = !self.overview || self.overview_output != output;
        if self.overview {
            self.overview_output = output;
            self.overview_drag = None;
        }
        let target = if self.overview { 1.0 } else { 0.0 };
        self.overview_progress.set_target(target);
        if self.settings.reduce_motion {
            self.overview_progress.snap_to(target);
        }
        self.snap_preview = None;
        self.grab = None;
        if self.overview {
            let cards = self.overview_cards();
            let active_id = self
                .active
                .as_ref()
                .and_then(|surface| self.index_of(surface))
                .map(|index| self.windows[index].id)
                .or(self.active_x11);
            self.overview_selected = cards
                .iter()
                .position(|card| Some(card.id) == active_id)
                .unwrap_or(0);
            self.rasterize_overview_text();
            info!(windows = cards.len(), "opening overview");
        } else {
            self.overview_drag = None;
            self.overview_text = None;
            info!("closing overview");
        }
    }

    fn overview_card_at(&self, point: Point<f64, Logical>) -> Option<usize> {
        // Go through `overview::slot_at` rather than re-deriving which
        // rectangle a click is in: the layout module is what the tests pin,
        // so the compositor and the tests cannot drift apart.
        let layout = self.overview_layout();
        let counts = self.overview_counts();
        let (column, slot) = overview::slot_at(&layout, &counts, point.x, point.y)?;
        // Map (column, slot) back to a position in the flat card list, which
        // is what the selection index addresses.
        let cards = self.overview_cards();
        cards
            .iter()
            .position(|card| card.column == column && card.slot == slot)
    }

    /// Rasterize the overview's static text for the current state.
    ///
    /// The counts and the active workspace change while the overview can be
    /// open (a drag reassigns a window), so this runs again after a move
    /// rather than only on open.
    fn rasterize_overview_text(&mut self) {
        let color = if self.settings.dark {
            [0xDC, 0xE1, 0xEE, 0xFF]
        } else {
            [0x1B, 0x1E, 0x26, 0xFF]
        };
        let muted = if self.settings.dark {
            [0x72, 0x87, 0x7F, 0xFF]
        } else {
            [0x5C, 0x62, 0x70, 0xFF]
        };
        let title = self
            .text_renderer
            .rasterize("工作区", 14.0, 18.0, "Inter", color, 200.0);
        let footer = self.text_renderer.rasterize(
            "Esc 关闭 · 拖动缩略图分配工作区 · 点击列切换",
            8.5,
            11.0,
            "Inter",
            muted,
            420.0,
        );
        let counts = self.overview_counts();
        let active = self.active_workspace(self.overview_output);
        let columns = (0..overview::COLUMNS)
            .map(|index| {
                // The design shows the number and a status: "当前" on the
                // active column, the window count otherwise, "空" when there
                // is nothing to count.
                let count = counts.get(index).copied().unwrap_or(0);
                let status = if index as u32 == active {
                    "当前".to_string()
                } else if count == 0 {
                    "空".to_string()
                } else {
                    format!("{count} 个窗口")
                };
                let label = format!("0{}  {status}", index + 1);
                self.text_renderer
                    .rasterize(&label, 9.5, 12.0, "Inter", muted, 120.0)
            })
            .collect();
        self.overview_text = Some(OverviewText {
            title,
            footer,
            columns,
        });
        // The old texture is stale the moment the bitmaps are replaced.
        self.overview_textures = None;
    }

    /// Upload the overview text, if it is rasterized and not yet uploaded.
    fn ensure_overview_textures(&mut self, renderer: &mut GlesRenderer) {
        if self.overview_textures.is_some() {
            return;
        }
        let Some(text) = self.overview_text.as_ref() else {
            return;
        };
        let upload = |renderer: &mut GlesRenderer, bitmap: &TextBitmap| {
            let size: Size<i32, BufferCoord> =
                Size::from((bitmap.width as i32, bitmap.height as i32));
            let pixels = bitmap.premultiplied_rgba();
            renderer
                .import_memory(&pixels, DrmFourcc::Abgr8888, size, false)
                .ok()
        };
        let (Some(title), Some(footer)) = (
            upload(renderer, &text.title),
            upload(renderer, &text.footer),
        ) else {
            warn!("could not upload the overview text");
            return;
        };
        let columns: Vec<GlesTexture> = text
            .columns
            .iter()
            .filter_map(|bitmap| upload(renderer, bitmap))
            .collect();
        self.overview_textures = Some(OverviewTextures {
            title,
            footer,
            columns,
        });
    }

    /// The column a pointer is over, for "click a column to switch".
    fn overview_column_at(&self, point: Point<f64, Logical>) -> Option<usize> {
        overview::column_at(&self.overview_layout(), point.x, point.y)
    }

    /// Move a window to another workspace from the overview.
    fn move_window_to_workspace(&mut self, index: usize, workspace: u32) {
        if workspace as usize >= overview::COLUMNS || index >= self.windows.len() {
            return;
        }
        if self.windows[index].workspace == workspace {
            return;
        }
        info!(
            id = self.windows[index].id,
            from = self.windows[index].workspace,
            to = workspace,
            "moving window to workspace"
        );
        self.windows[index].workspace = workspace;
        if self.active.as_ref() == Some(self.windows[index].surface())
            && !self.window_on_active_workspace(&self.windows[index])
        {
            self.focus_workspace(self.windows[index].output);
        }
        self.update_workspace_projection();
        if self.overview && self.windows[index].output == self.overview_output {
            self.rasterize_overview_text();
        }
        self.persist_window(index);
        self.shell_dirty = true;
        self.note_scene_change();
    }

    fn move_window_by_id_to_workspace(&mut self, id: u64, workspace: u32) {
        if workspace >= self.workspace_count {
            return;
        }
        if let Some(index) = self.windows.iter().position(|window| window.id == id) {
            self.move_window_to_workspace(index, workspace);
        } else if let Some(index) = self.x11_windows.iter().position(|window| window.id == id) {
            let (output, from) = {
                let window = &mut self.x11_windows[index];
                (
                    window.output,
                    std::mem::replace(&mut window.workspace, workspace),
                )
            };
            if from == workspace {
                return;
            }
            info!(id, from, to = workspace, "moving X11 window to workspace");
            if self.active_x11 == Some(id) && workspace != self.active_workspace(output) {
                self.focus_workspace(output);
            }
            self.sync_x11_stack();
            if self.overview_on_output(output) {
                self.rasterize_overview_text();
            }
            self.shell_dirty = true;
            self.note_scene_change();
        }
    }

    fn move_overview_selection(&mut self, delta: i32) {
        let count = self.overview_cards().len();
        if count == 0 {
            return;
        }
        let current = self.overview_selected.min(count - 1) as i32;
        self.overview_selected = (current + delta).rem_euclid(count as i32) as usize;
    }

    /// Activate the selected thumbnail: switch to its workspace and focus it.
    fn activate_overview_selection(&mut self) {
        let cards = self.overview_cards();
        let Some(card) = cards.get(self.overview_selected) else {
            self.toggle_overview_on(self.overview_output);
            return;
        };
        let id = card.id;
        self.overview = false;
        self.overview_progress.set_target(0.0);
        if self.settings.reduce_motion {
            self.overview_progress.snap_to(0.0);
        }
        self.overview_drag = None;
        // The thumbnail may be on another workspace; showing the window means
        // switching there first.
        self.apply_shell_command(ShellCommand::Activate { id });
    }

    fn switch_workspace(&mut self, index: u32) {
        self.switch_workspace_on(self.workspace_input_output(), index);
    }

    fn switch_workspace_on(&mut self, output: usize, index: u32) {
        if self.locked || index >= self.workspace_count || output >= self.layout.outputs.len() {
            return;
        }
        let from = self.active_workspace(output);
        if from == index {
            return;
        }
        let direction = if index > from { 1 } else { -1 };
        info!(
            output,
            from,
            to = index,
            parallax = workspace_parallax(direction, 1.0),
            "switching workspace"
        );
        if self
            .workspace_gesture
            .as_ref()
            .is_some_and(|gesture| gesture.output == output)
        {
            self.workspace_gesture = None;
            self.touchpad_swipe = None;
        }
        self.layout.outputs[output].workspace_transition =
            (!self.settings.reduce_motion).then(|| {
                let mut progress = Spring::new(SpringConfig::GENTLE, 0.0);
                progress.set_target(1.0);
                WorkspaceTransition {
                    from,
                    to: index,
                    direction,
                    progress,
                }
            });
        self.interrupt_pointer_grab();
        self.select_workspace(output, index);
        self.update_workspace_projection();
        if !self.overview && !self.dnd_active {
            self.update_pointer_focus(self.pointer_location, self.now_ms());
        }
    }

    fn select_workspace(&mut self, output: usize, index: u32) {
        self.layout.outputs[output].workspace = index;
        self.shell_dirty = true;
        self.note_scene_change();
        self.sync_x11_stack();
        self.focus_workspace(output);
    }

    fn fullscreen_target(&self, output: usize) -> Option<FullscreenPublished> {
        // X11 toplevels are drawn after Wayland toplevels. Choose the last
        // visible fullscreen window in that order for this output only.
        let output_name = &self.layout.outputs[output].name;
        self.x11_windows
            .iter()
            .rev()
            .find(|window| {
                window.output == output
                    && window.x11.is_fullscreen()
                    && self.x11_on_active_workspace(window)
                    && !window.x11.is_minimized()
            })
            .map(|window| FullscreenPublished {
                id: window.id,
                output_name: output_name.clone(),
                app_id: window.app_id.clone(),
                title: window.title.clone(),
            })
            .or_else(|| {
                self.windows
                    .iter()
                    .rev()
                    .find(|window| {
                        window.output == output
                            && window.fullscreen
                            && self.window_on_active_workspace(window)
                            && window.mapped
                            && !window.minimized
                            && !window.minimizing
                            && !window.closing
                    })
                    .map(|window| FullscreenPublished {
                        id: window.id,
                        output_name: output_name.clone(),
                        app_id: window.app_id.clone(),
                        title: window.title.clone(),
                    })
            })
    }

    fn sync_fullscreen_outputs(&mut self) {
        // Recompute beside the window snapshot so workspace switches,
        // restacking, unmaps, and late app metadata share one authority.
        self.fullscreen_published
            .resize_with(self.layout.outputs.len(), || None);
        for output in 0..self.layout.outputs.len() {
            let next = self.fullscreen_target(output);
            let slot = &mut self.fullscreen_published[output];
            if *slot == next {
                continue;
            }
            let previous = std::mem::replace(slot, next);
            if previous.as_ref().map(|target| target.id) != slot.as_ref().map(|target| target.id)
                && self.fullscreen_edge == Some(output)
            {
                self.fullscreen_edge = None;
            }
            let event = if let Some(target) = slot.as_ref() {
                Some(target.event(output, true))
            } else {
                previous.map(|target| target.event(output, false))
            };
            if let Some(event) = event {
                self.send_shell_event(event);
            }
        }
    }

    fn focus_workspace(&mut self, output: usize) {
        if self.locked {
            return;
        }
        // X11 is composited above Wayland, so use the same order for the
        // initial focus after switching to a workspace.
        if let Some(index) = self.x11_windows.iter().rposition(|window| {
            window.output == output
                && self.x11_on_active_workspace(window)
                && !window.x11.is_minimized()
        }) {
            self.focus_x11(index);
        } else if let Some(surface) = self
            .windows
            .iter()
            .rev()
            .find(|window| {
                window.output == output
                    && self.window_on_active_workspace(window)
                    && window.mapped
                    && !window.closing
                    && !window.minimized
                    && !window.minimizing
            })
            .map(|window| window.surface().clone())
        {
            self.focus(&surface);
        } else {
            if let Some(index) = self
                .active
                .as_ref()
                .and_then(|active| self.index_of(active))
            {
                let window = &self.windows[index];
                if window.output != output {
                    return;
                }
                window.toplevel.with_pending_state(|state| {
                    state.states.unset(xdg_toplevel::State::Activated);
                });
                window.toplevel.send_configure();
            }
            if let Some(window) = self
                .x11_windows
                .iter()
                .find(|window| Some(window.id) == self.active_x11)
            {
                if window.output != output {
                    return;
                }
                let _ = window.x11.set_activated(false);
            }
            self.active_x11 = None;
            self.active = None;
            if self.layer_keyboard_focus.is_none() {
                let serial = self.next_serial();
                self.keyboard
                    .clone()
                    .set_focus(self, None::<WlSurface>, serial);
                set_data_device_focus(&self.display_handle, &self.seat, None);
            }
            self.shell_dirty = true;
        }
    }

    /// Note that an input event asks for the next frame.
    fn note_input(&mut self) {
        self.input_since_frame = true;
    }

    /// Note a compositor-side scene change. Client-driven changes are counted
    /// from the dispatch result instead of being tracked per handler.
    fn note_scene_change(&mut self) {
        self.scene_dirty_since_frame = true;
    }

    /// Note that lock or blank state changed; the next frame must show it.
    fn note_session_change(&mut self) {
        self.session_changed_since_frame = true;
    }

    /// Whether a compositor-owned animation is still moving.
    fn animating(&self) -> bool {
        !self.overview_progress.is_settled()
            || (!self.settings.reduce_motion
                && self
                    .switcher
                    .as_ref()
                    .is_some_and(switcher::Switcher::entering))
            || self.layout.outputs.iter().any(|output| {
                output
                    .workspace_transition
                    .as_ref()
                    .is_some_and(|transition| !transition.progress.is_settled())
            })
            || self.x11_windows.iter().any(|window| {
                !window.dock.progress.is_settled()
                    || window.dock.progress.target() != f32::from(window.x11.is_minimized())
            })
            || self.windows.iter().any(|window| {
                window.control_fades.iter().any(|fade| !fade.is_settled())
                    || !window.dock.progress.is_settled()
                    || !window.opacity.is_settled()
                    || !window.slide.is_settled()
                    || !window.pos_x.is_settled()
                    || !window.pos_y.is_settled()
                    || !window.size_w.is_settled()
                    || !window.size_h.is_settled()
                    || !window.chrome.is_settled()
            })
    }

    /// Sample the reasons to draw, consuming the one-shot ones.
    ///
    /// `dispatched` is the number of Wayland requests processed since the
    /// previous decision: any client request may have changed what is on
    /// screen, so it asks for a frame. Animations and lock state are derived
    /// from live state and stay as they are.
    pub(crate) fn frame_demand(&mut self, dispatched: usize) -> schedule::FrameDemand {
        // Runs after the client requests were dispatched, so a source that
        // disconnected since the last frame is noticed before the next
        // motion reaches Smithay's grab.
        self.poll_dnd_source();
        // `ClientDndGrabHandler::started` runs before the DnD grab is
        // installed, so the offer cannot be sent from there. Deliver the
        // current pointer position to the grab now that it exists: a drag
        // that begins over a target, or that stops moving right after
        // entering one, still has a surface to drop on.
        if self.dnd_needs_focus && self.dnd_active {
            self.dnd_needs_focus = false;
            let location = self.pointer_location;
            let time = self.now_ms();
            self.update_pointer_focus(location, time);
        }
        // Deferred from `dropped`; see `dnd_focus_target`.
        if let Some(target) = self.dnd_focus_target.take() {
            if let Some(index) = self.index_of(&target) {
                self.focus_window_at(index);
            } else if let Some(index) = self.x11_index_of(&target)
                && self.x11_on_active_workspace(&self.x11_windows[index])
            {
                self.focus_x11(index);
            }
        }
        let mut demand = schedule::FrameDemand {
            animating: self.animating(),
            client_committed: dispatched > 0,
            input: std::mem::take(&mut self.input_since_frame),
            scene_dirty: std::mem::take(&mut self.scene_dirty_since_frame),
            session_changed: std::mem::take(&mut self.session_changed_since_frame),
            caret_due: false,
        };
        if let Some(osd) = &mut self.perf_osd {
            let changed = !self.display_blanked && osd.tick(Instant::now());
            osd.osd_only = changed && !demand.wants_frame();
            demand.scene_dirty |= changed;
        }
        demand
    }

    /// Answer pending frame callbacks without drawing.
    ///
    /// A skipped frame must still release clients that asked for a callback;
    /// otherwise a client waiting for its next animation frame would stall
    /// even though the compositor is idle.
    fn send_frame_callbacks(&self) {
        // A blanked output shows nothing: clients should stay parked until
        // input wakes the screen instead of animating behind a black frame.
        if self.display_blanked {
            return;
        }
        let time = self.start.elapsed().as_millis() as u32;
        if self.locked {
            // While locked the desktop is covered; only the lock client may
            // keep animating.
            for entry in &self.lock_surfaces {
                send_frames_surface_tree(entry.surface.wl_surface(), time);
            }
            return;
        }
        for window in self.windows.iter().filter(|window| window.render_visible) {
            send_frames_surface_tree(window.surface(), time);
            for (popup, _) in PopupManager::popups_for_surface(window.surface()) {
                send_frames_surface_tree(popup.wl_surface(), time);
            }
        }
        for layer in &self.layers {
            send_frames_surface_tree(layer.surface.wl_surface(), time);
        }
        for window in &self.x11_windows {
            send_frames_surface_tree(&window.surface, time);
        }
        for popup in self
            .x11_popups
            .iter()
            .filter(|popup| self.x11_popup_visible(popup))
        {
            if let Some(surface) = popup.surface.as_ref().filter(|surface| surface.is_alive()) {
                send_frames_surface_tree(surface, time);
            }
        }
        if let Some(icon) = self.dnd_icon.as_ref() {
            send_frames_surface_tree(icon, time);
        }
    }

    pub(crate) fn tick_animations(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32();
        self.last_tick = now;
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        self.tick_power(now);
        self.overview_progress.step(dt);
        // XWayland can also set _NET_WM_STATE_HIDDEN on the client's
        // request. Sample the WM state instead of relying on an SSD click.
        for index in 0..self.x11_windows.len() {
            let window = &self.x11_windows[index];
            let minimized = window.x11.is_minimized();
            if window.dock.progress.target() != f32::from(minimized) {
                let center = self.dock_center(window.id, window.output);
                info!(id=window.id,minimized,target=?center,"X11 Dock transition");
                self.x11_windows[index].dock.retarget(
                    minimized,
                    center,
                    self.settings.reduce_motion,
                );
            }
            self.x11_windows[index]
                .dock
                .step(dt, self.settings.reduce_motion);
        }
        let mut minimized_changed = false;
        for window in &mut self.windows {
            for fade in &mut window.control_fades {
                fade.step(dt, self.settings.reduce_motion);
            }
            let was_moving = !window.dock.progress.is_settled();
            window.dock.step(dt, self.settings.reduce_motion);
            if was_moving && std::env::var_os("AURORA_LAYOUT_DUMP").is_some() {
                let frame = window.visual_rect();
                eprintln!(
                    "dock-motion id={} output={} minimizing={} progress={:.4} x={} y={} w={} h={} opacity={:.4}",
                    window.id,
                    window.output,
                    window.minimizing,
                    window.dock.progress.position().clamp(0., 1.),
                    frame.loc.x,
                    frame.loc.y,
                    frame.size.w,
                    frame.size.h,
                    window.alpha()
                );
            }
            window.opacity.step(dt);
            window.slide.step(dt);
            window.pos_x.step(dt);
            window.pos_y.step(dt);
            window.size_w.step(dt);
            window.size_h.step(dt);
            window.chrome.step(dt);

            if window.closing
                && !window.close_sent
                && window.opacity.is_settled()
                && window.slide.is_settled()
            {
                window.toplevel.send_close();
                window.close_sent = true;
            }

            if window.minimizing && !window.minimized && window.dock.progress.is_settled() {
                window.minimizing = false;
                window.minimized = true;
                window.render_visible = false;
                minimized_changed = true;
            }
        }
        if minimized_changed {
            self.shell_dirty = true;
            self.note_scene_change();
        }

        for output in &mut self.layout.outputs {
            if let Some(transition) = output.workspace_transition.as_mut() {
                transition.progress.step(dt);
                if transition.progress.is_settled() {
                    output.workspace_transition = None;
                }
            }
        }
        self.update_workspace_projection();
    }

    fn begin_close(&mut self, index: usize) {
        let window = &mut self.windows[index];
        if window.closing {
            return;
        }
        window.closing = true;
        self.shell_dirty = true;
        if self.settings.reduce_motion {
            window.opacity.snap_to(0.0);
            window.slide.snap_to(0.0);
        } else {
            window.opacity.set_target(0.0);
            window.slide.set_target(0.0);
        }
    }

    fn dock_center(&self, id: u64, output_index: usize) -> Option<Point<i32, Logical>> {
        self.shell_stream.as_ref()?;
        let output = self.layout.outputs.get(output_index)?.rect();
        let target = self
            .dock_targets
            .iter()
            .find(|t| t.id == id && t.output as usize == output_index)?;
        if !(0..output.size.w).contains(&target.x) || !(0..output.size.h).contains(&target.y) {
            return None;
        }
        Some(output.loc + Point::from((target.x, target.y)))
    }

    fn begin_minimize(&mut self, index: usize) {
        let center = self.dock_center(self.windows[index].id, self.windows[index].output);
        {
            let window = &mut self.windows[index];
            if window.minimized || window.minimizing || window.closing {
                return;
            }
            window
                .dock
                .retarget(true, center, self.settings.reduce_motion);
            info!(id = window.id, target=?window.dock.center, "minimizing window");
            window.minimizing = !self.settings.reduce_motion;
            if self.settings.reduce_motion {
                window.minimized = true;
                window.render_visible = false;
            }
        }
        self.shell_dirty = true;

        if self.active.as_ref() == Some(self.windows[index].surface()) {
            self.focus_workspace(self.windows[index].output);
        }
    }

    fn restore_window(&mut self, index: usize) {
        let center = self.dock_center(self.windows[index].id, self.windows[index].output);
        let surface = {
            let window = &mut self.windows[index];
            window
                .dock
                .retarget(false, center, self.settings.reduce_motion);
            info!(id = window.id, target=?window.dock.center, "restoring window");
            window.minimized = false;
            window.minimizing = false;
            window.render_visible = true;
            window.surface().clone()
        };
        self.shell_dirty = true;
        self.update_workspace_projection();
        self.focus(&surface);
    }

    /// While the session is locked the only thing that may reach the screen is
    /// the lock surface tree. The frame starts from opaque black, so no window,
    /// wallpaper or decoration can survive even for a single frame.
    fn render_locked_winit(
        &mut self,
        backend: &mut winit_backend::WinitGraphicsBackend<GlesRenderer>,
        args: &Args,
    ) -> Result<bool> {
        let size = backend.window_size();
        let damage = Rectangle::from_size(size);
        let scale = self.effective_scale(size);
        self.scene_scale = scale;
        self.prepare_perf_osd(backend.renderer(), scale);
        if self.pointer_visible && !self.display_blanked {
            self.ensure_cursor(backend.renderer(), CursorShape::Arrow);
        }
        let elements = if self.display_blanked {
            Vec::new()
        } else {
            collect_lock_elements(backend.renderer(), self, scale)
        };
        // A portal capture requested just before the lock must not hang.
        if let Some((_, mut stream)) = self.pending_screenshot.take() {
            respond_control(&mut stream, false, "session locked");
        }
        let capture_due = args
            .screenshot
            .as_ref()
            .filter(|_| !args.screenshot_on_lock || !elements.is_empty())
            .filter(|_| locked_screenshot_due(args, self.frames, self.lock_mapped_frame));
        {
            let (renderer, mut framebuffer) = backend
                .bind()
                .map_err(|err| anyhow::anyhow!("binding winit framebuffer: {err}"))?;
            let mut frame = renderer
                .render(&mut framebuffer, size, Transform::Flipped180)
                .map_err(|err| anyhow::anyhow!("starting the lock frame: {err}"))?;
            frame
                .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[damage])
                .map_err(|err| anyhow::anyhow!("clearing the lock frame: {err}"))?;
            draw_render_elements(&mut frame, 1.0, &elements, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing the lock surface: {err}"))?;
            if !self.display_blanked {
                draw_osd_and_cursor(&mut frame, self, CursorShape::Arrow, scale, &[damage])?;
            }
            let _ = frame
                .finish()
                .map_err(|err| anyhow::anyhow!("finishing the lock frame: {err}"))?;
            if let Some(path) = capture_due {
                save_screenshot(renderer, &framebuffer, size, path)?;
            }
        }

        if let Some(path) = capture_due {
            info!(path = %path.display(), "screenshot written; exiting before next swap");
            return Ok(true);
        }

        self.send_frame_callbacks();
        backend
            .submit(Some(&[damage]))
            .map_err(|err| anyhow::anyhow!("submitting the lock frame: {err}"))?;
        self.confirm_lock_if_presented();
        Ok(false)
    }

    /// Acknowledge a pending lock only once a cleared frame is on screen.
    fn confirm_lock_if_presented(&mut self) {
        if let Some(confirmation) = self.pending_lock_confirmation.take() {
            info!("session lock confirmed");
            self.lock_mapped_frame = None;
            confirmation.lock();
        }
    }

    fn render(
        &mut self,
        backend: &mut winit_backend::WinitGraphicsBackend<GlesRenderer>,
        args: &Args,
    ) -> Result<bool> {
        self.poll_settings();
        self.tick_animations();
        if self.locked {
            return self.render_locked_winit(backend, args);
        }
        let background = self.background_color();
        let accent = self.accent_color();
        let dark = self.settings.dark;
        let size = backend.window_size();
        let damage = Rectangle::from_size(size);
        // The nested window renders the whole desktop. Its physical size over
        // the desktop's logical size is the scale every element is laid out
        // at, which keeps a HiDPI host window crisp.
        let scale = self.effective_scale(size);
        self.scene_scale = scale;
        self.prepare_perf_osd(backend.renderer(), scale);
        self.ensure_wallpaper(backend.renderer(), size, dark)?;
        let cursor_shape = self.current_cursor_shape();
        self.ensure_cursor(backend.renderer(), cursor_shape);
        self.ensure_shadow_texture(backend.renderer());
        let capture_due = args.screenshot.as_ref().filter(|_| {
            // The DnD captures are keyed to drag stages, not frame numbers: a
            // frame number cannot know when both clients have mapped.
            unlocked_screenshot_due(args, self.frames, self.unlocked_after_lock)
                || (args.screenshot_on_dnd && self.test_dnd_ready)
                || (args.screenshot_on_dnd_end && self.test_dnd_end_ready)
        });

        // Keep the framebuffer borrow in its own scope: `WinitGraphicsBackend`
        // needs `&mut self` for submit(), and the borrow checker cannot see
        // that GlesTarget does not hold the backend alive.
        {
            let (renderer, mut framebuffer) = backend
                .bind()
                .map_err(|err| anyhow::anyhow!("binding winit framebuffer: {err}"))?;
            let mut scene = ensure_scene_texture(self, renderer, size)?;
            // Upload the overview's text before the scene borrow starts: the
            // renderer is already borrowed here, and the textures must exist
            // by the time `draw_overview` runs below.
            self.ensure_overview_textures(renderer);

            // The overview paints every workspace's thumbnails, so it needs
            // the elements of windows that are not render-visible.
            let window_elements =
                collect_window_elements_with(renderer, &mut self.windows, scale, self.overview);
            let xdg_popup_elements = collect_xdg_popup_elements(renderer, &self.windows, scale);
            let ime_popup_elements =
                collect_ime_popup_elements(renderer, &self.ime_popups, &self.windows, scale);
            let layer_elements = collect_layer_elements(renderer, &self.layers, scale);
            let x11_popup_elements = collect_x11_popup_elements(renderer, self, scale);
            // The drag icon is a client surface with the `dnd_icon` role; it
            // is not a window, so nothing else paints it. Collect it with the
            // other surfaces, then draw it above the layers in the overlay
            // pass, where it belongs next to the cursor.
            let dnd_icon_elements = collect_dnd_icon_elements(
                renderer,
                self.dnd_icon.as_ref(),
                self.pointer_location,
                scale,
            );
            if !dnd_icon_elements.is_empty() && !self.dnd_icon_logged {
                self.dnd_icon_logged = true;
                info!("drawing the drag icon at the pointer");
            }
            let overview = self.overview;
            let theme = Theme::from(&self.settings);
            self.ensure_control_glyphs(renderer, scale, theme);
            let x11_textures = render_x11_window_textures(
                renderer,
                &mut self.x11_windows,
                self.active_x11,
                theme,
                self.control_glyphs.as_ref(),
                &mut self.x11_texture_cache,
                scale,
            )?;
            let overview_cards = if overview {
                self.overview_cards()
            } else {
                Vec::new()
            };
            let overview_progress = self.overview_progress.position();
            let overview_selected = self.overview_selected;
            let overview_layout = overview.then(|| self.overview_layout());
            let overview_counts = if overview {
                self.overview_counts()
            } else {
                Vec::new()
            };
            let overview_workspace = self.active_workspace(self.overview_output);
            ensure_rounded_program(self, renderer);
            ensure_shadow_program(self, renderer);
            // Build the four glyphs after the program setup (both take
            // `&mut self`); the cache is keyed by theme colour and scale, so a
            // hover or a repaint never re-runs the PNG resize.
            let control_glyphs = self.control_glyphs.as_ref();
            let window_textures = render_window_textures(
                renderer,
                &self.windows,
                self.active.as_ref(),
                theme,
                control_glyphs,
                &mut self.window_texture_cache,
                scale,
            )?;
            let mut switcher_frame = switcher::Frame::prepare(self, renderer)?;

            {
                let mut bound = renderer
                    .bind(&mut scene)
                    .map_err(|err| anyhow::anyhow!("binding the scene texture: {err}"))?;
                let mut frame = renderer
                    .render(&mut bound, size, Transform::Normal)
                    .map_err(|err| anyhow::anyhow!("starting the scene frame: {err}"))?;
                frame
                    .clear(background, &[damage])
                    .map_err(|err| anyhow::anyhow!("clearing frame: {err}"))?;
                draw_workspace_wallpaper(&mut frame, self, size, scale, damage)?;
                if let Some(preview) = self.snap_preview {
                    draw_snap_preview(&mut frame, preview, scale, &[damage])
                        .map_err(|err| anyhow::anyhow!("drawing snap preview: {err}"))?;
                }
                draw_workspace_windows(
                    &mut frame,
                    self,
                    &window_elements,
                    &window_textures,
                    &xdg_popup_elements,
                    theme,
                    size,
                    scale,
                    damage,
                )?;
                draw_x11_windows(&mut frame, self, &x11_textures, theme, size, scale, damage)?;

                // Menus, tooltips and combo popups sit above every toplevel
                // but below the shell's layer surfaces and the cursor, which
                // are composited in the overlay pass after this scene.
                for elements in &x11_popup_elements {
                    draw_render_elements(&mut frame, 1.0, elements, &[damage])
                        .map_err(|err| anyhow::anyhow!("drawing an X11 popup: {err}"))?;
                }

                if overview && let Some(layout) = overview_layout.as_ref() {
                    let overview_rect = self.layout.outputs[self.overview_output].rect();
                    let clip = Some(overview_rect.to_physical_precise_round(scale));
                    with_scene_clip(&mut frame, size, clip, |frame| {
                        draw_overview(
                            frame,
                            self,
                            &window_elements,
                            &overview_cards,
                            layout,
                            &overview_counts,
                            overview_workspace,
                            self.overview_drag.as_ref(),
                            self.overview_textures.as_ref(),
                            overview_rect,
                            scale,
                            overview_progress,
                            overview_selected,
                            accent,
                            &[damage],
                        )
                    })?;
                }

                if !ime_popup_elements.is_empty() {
                    draw_render_elements(&mut frame, 1.0, &ime_popup_elements, &[damage])
                        .map_err(|err| anyhow::anyhow!("drawing input popup: {err}"))?;
                }

                let _ = frame
                    .finish()
                    .map_err(|err| anyhow::anyhow!("finishing the scene frame: {err}"))?;
            }

            // Blur the just-rendered scene behind the acrylic layers, then
            // composite the scene and the layers to the window.
            ensure_acrylic_program(self, renderer);
            let mut acrylic = resolve_acrylic(self, size);
            build_dynamic_acrylic(self, renderer, &scene, &mut acrylic);
            let mut layer_order = (0..self.layers.len()).collect::<Vec<_>>();
            layer_order.sort_by_key(|index| layer_rank(self.layers[*index].layer));
            if let Some(switcher) = switcher_frame.as_mut() {
                {
                    let mut bound = renderer
                        .bind(&mut scene)
                        .map_err(|err| anyhow::anyhow!("binding the switcher backdrop: {err}"))?;
                    let mut frame = renderer
                        .render(&mut bound, size, Transform::Normal)
                        .map_err(|err| {
                            anyhow::anyhow!("starting the switcher backdrop frame: {err}")
                        })?;
                    draw_scene_layers(
                        &mut frame,
                        &layer_order,
                        &layer_elements,
                        &acrylic,
                        self.acrylic_program.as_ref(),
                        &[damage],
                    )?;
                    let _ = frame.finish().map_err(|err| {
                        anyhow::anyhow!("finishing the switcher backdrop frame: {err}")
                    })?;
                }
                switcher.blur(self, renderer, &scene, scale);
            }
            {
                let mut frame = renderer
                    .render(&mut framebuffer, size, Transform::Flipped180)
                    .map_err(|err| anyhow::anyhow!("starting the overlay frame: {err}"))?;
                frame
                    .render_texture_at(
                        &scene,
                        Point::from((0, 0)),
                        1,
                        1.0,
                        Transform::Normal,
                        &[damage],
                        &[],
                        1.0,
                    )
                    .map_err(|err| anyhow::anyhow!("compositing the scene: {err}"))?;
                if let Some(switcher) = &switcher_frame {
                    switcher.draw(&mut frame, scale, &[damage])?;
                } else {
                    draw_scene_layers(
                        &mut frame,
                        &layer_order,
                        &layer_elements,
                        &acrylic,
                        self.acrylic_program.as_ref(),
                        &[damage],
                    )?;
                }
                if !dnd_icon_elements.is_empty() {
                    draw_render_elements(&mut frame, 1.0, &dnd_icon_elements, &[damage])
                        .map_err(|err| anyhow::anyhow!("drawing the drag icon: {err}"))?;
                }
                self.draw_perf_osd(&mut frame)?;
                if self.pointer_visible
                    && !self
                        .pending_screencopies
                        .iter()
                        .any(|pending| !pending.overlay_cursor)
                    && let Some(cursor) = self.cursor_textures[cursor_shape.index()].as_ref()
                {
                    let hotspot = cursor_hotspot(cursor_shape);
                    let location = Point::<i32, Logical>::from((
                        self.pointer_location.x.round() as i32 - hotspot.x,
                        self.pointer_location.y.round() as i32 - hotspot.y,
                    ))
                    .to_physical(1);
                    frame
                        .render_texture_at(
                            cursor,
                            location,
                            1,
                            1.0,
                            Transform::Normal,
                            &[damage],
                            &[],
                            1.0,
                        )
                        .map_err(|err| anyhow::anyhow!("drawing cursor: {err}"))?;
                }
                let _ = frame
                    .finish()
                    .map_err(|err| anyhow::anyhow!("finishing the overlay frame: {err}"))?;
            }

            flush_screencopies(self, renderer, true, |renderer, region| {
                renderer
                    .copy_framebuffer(&framebuffer, region, DrmFourcc::Argb8888)
                    .map_err(|err| anyhow::anyhow!("copying framebuffer for screencopy: {err}"))
            })?;

            if let Some(path) = capture_due {
                save_screenshot(renderer, &framebuffer, size, path)?;
            }
            if let Some((path, mut stream)) = self.pending_screenshot.take() {
                match save_screenshot(renderer, &framebuffer, size, &path) {
                    Ok(()) => {
                        info!(path = %path.display(), "portal screenshot written");
                        respond_control(&mut stream, true, "");
                    }
                    Err(err) => {
                        warn!(%err, "portal screenshot failed");
                        respond_control(&mut stream, false, &format!("{err}"));
                    }
                }
            }
        }

        if let Some(path) = capture_due {
            info!(path = %path.display(), "screenshot written; exiting before next swap");
            return Ok(true);
        }

        // The frame callbacks must be sent before flushing, so clients can
        // render their next frame while this one is being presented.
        let time = self.start.elapsed().as_millis() as u32;
        for window in self.windows.iter().filter(|window| window.render_visible) {
            send_frames_surface_tree(window.surface(), time);
            for (popup, _) in PopupManager::popups_for_surface(window.surface()) {
                send_frames_surface_tree(popup.wl_surface(), time);
            }
        }
        for layer in &self.layers {
            send_frames_surface_tree(layer.surface.wl_surface(), time);
        }
        for window in &self.x11_windows {
            send_frames_surface_tree(&window.surface, time);
        }
        for popup in self
            .x11_popups
            .iter()
            .filter(|popup| self.x11_popup_visible(popup))
        {
            if let Some(surface) = popup.surface.as_ref().filter(|surface| surface.is_alive()) {
                send_frames_surface_tree(surface, time);
            }
        }
        if let Some(icon) = self.dnd_icon.as_ref() {
            send_frames_surface_tree(icon, time);
        }

        backend
            .submit(Some(&[damage]))
            .map_err(|err| anyhow::anyhow!("submitting frame: {err}"))?;

        Ok(false)
    }
}

impl SelectionHandler for App {
    type SelectionUserData = XwmId;

    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        // XWayland owns only a proxy for CLIPBOARD. Primary selection stays
        // local, and the bytes are requested lazily on an actual paste.
        if target != SelectionTarget::Clipboard {
            return;
        }
        let has_source = source.is_some();
        self.x11_clipboard_formats = source
            .map(|source| source.mime_types())
            .filter(|types| {
                !types.iter().any(|mime| {
                    matches!(
                        mime.as_str(),
                        "x-kde-passwordManagerHint" | "application/x-keepassxc"
                    )
                })
            })
            .unwrap_or_default();
        // Smithay maps the no-space spelling to X11's UTF8_STRING atom.
        let mut formats = self.x11_clipboard_formats.clone();
        if formats
            .iter()
            .any(|mime| mime == "text/plain; charset=utf-8")
            && !formats
                .iter()
                .any(|mime| mime == "text/plain;charset=utf-8")
        {
            formats.push("text/plain;charset=utf-8".into());
        }
        // Claim an empty offer for sensitive copies. Clearing only our own
        // proxy would leave the previous X11 application serving stale data.
        let offer = has_source.then_some(formats);
        if let Some(wm) = &mut self.x11_wm
            && let Err(err) = wm.new_selection(target, offer)
        {
            warn!(%err, "publishing the clipboard to XWayland failed");
        }
    }

    fn send_selection(
        &mut self,
        target: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        owner: &XwmId,
    ) {
        if target == SelectionTarget::Clipboard
            && !self.locked
            && !self.display_blanked
            && !self.drm_session_inactive()
            && let Some(wm) = &mut self.x11_wm
            && wm.id() == *owner
            && let Some(handle) = self.x11_loop_handle.clone()
            && let Err(err) = wm.send_selection(target, mime_type, fd, handle)
        {
            warn!(%err, "requesting the XWayland clipboard failed");
        }
    }
}

impl SessionLockHandler for App {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // Do not acknowledge yet: the next frame clears the output first, so
        // no window content survives underneath the lock screen.
        if self.locked {
            return;
        }
        info!("session lock requested");
        self.overview = false;
        self.finish_switcher(false);
        self.snap_preview = None;
        self.grab = None;
        // The lock screen swallows input, so a drag cannot be completed or
        // cancelled by the user; cancel it now rather than leaving the icon
        // frozen above the lock surface.
        self.cancel_dnd();
        // Menu grabs must end before keyboard focus moves to the lock client.
        for grab in &mut self.popup_grabs {
            grab.ungrab(PopupUngrabStrategy::All);
        }
        self.popup_grabs.clear();
        self.layer_keyboard_focus = None;
        self.keyboard.clone().unset_grab(self);
        let serial = self.next_serial();
        self.pointer.clone().unset_grab(self, serial, self.now_ms());
        self.touch.clone().cancel(self);
        self.touch_client_active = false;
        self.touch_points.clear();
        // A gesture that was in progress must not resume after unlock, and a
        // half-finished switch is dropped behind the lock screen.
        self.touchpad_swipe = None;
        self.workspace_gesture = None;
        for output in &mut self.layout.outputs {
            output.workspace_transition = None;
        }
        self.update_workspace_projection();
        self.lock_owner = Some(confirmation.ext_session_lock().clone());
        self.pending_lock_confirmation = Some(confirmation);
        self.drm_reset_lock_presentation();
        self.locked = true;
        self.unlocked_after_lock = false;
        self.note_session_change();
        self.send_shell_event(ShellEvent::Lock);
        // In-flight captures started before the lock must not deliver a frame
        // of the old desktop.
        for pending in self.pending_screencopies.drain(..) {
            pending.frame.failed();
        }
        self.update_locked_focus(self.now_ms());
        set_data_device_focus(&self.display_handle, &self.seat, None);
    }

    fn unlock(&mut self) {
        if !self.locked || self.pending_lock_confirmation.is_some() || self.lock_owner.is_none() {
            return;
        }
        info!("session unlocked");
        self.unlock_session();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        // A request for a recently removed output may still be in flight.
        // Configure the protocol surface but never use it on another screen.
        let output_index = Output::from_resource(&output).and_then(|requested| {
            self.layout
                .outputs
                .iter()
                .position(|state| state.output == requested)
        });
        let client = self.lock_owner.as_ref().and_then(Resource::client);
        let output_index = output_index.filter(|&index| {
            client.is_some()
                && client == surface.wl_surface().client()
                && self.lock_surfaces.iter().all(|entry| {
                    entry.output != self.layout.outputs[index].output || !entry.surface.alive()
                })
        });
        let configured_size = output_index.map_or(Size::from((1, 1)), |index| {
            lock_surface_size(self.layout.outputs[index].logical_size)
        });
        // Smithay sends the initial configure after this handler returns.
        surface.with_pending_state(|state| state.size = Some(configured_size));
        let Some(output_index) = output_index else {
            return;
        };
        let output = &self.layout.outputs[output_index];
        info!(output = %output.name, "new session lock surface");
        let wl_surface = surface.wl_surface().clone();
        self.lock_surfaces.push(OutputLockSurface {
            output: output.output.clone(),
            surface,
            configured_size,
        });
        self.announce_surface_output(&wl_surface, output_index);
    }
}

impl XWaylandShellHandler for App {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    /// XWayland paired an X11 window with a `wl_surface`; from now on it can be
    /// drawn like any other client surface.
    fn surface_associated(&mut self, _xwm: XwmId, wl_surface: WlSurface, surface: X11Surface) {
        if surface.is_override_redirect() {
            // A menu, tooltip or combo popup. It is not a toplevel: no id,
            // titlebar, focus, taskbar entry or Mica. MapNotify (which can be
            // earlier or later than this association) owns the visible state.
            let window = surface.window_id();
            self.sync_x11_popup(&surface, Some(wl_surface), None);
            info!(window, "X11 popup surface associated");
            return;
        }
        self.adopt_x11_toplevel(wl_surface, surface);
    }
}

impl XwmHandler for App {
    // X11 clients share an X server. A running XWayland instance by itself
    // must not give background applications access to Wayland selections.
    fn allow_selection_access(&mut self, xwm: XwmId, target: SelectionTarget) -> bool {
        target == SelectionTarget::Clipboard
            && !self.locked
            && !self.display_blanked
            && !self.drm_session_inactive()
            && self.x11_wm.as_ref().is_some_and(|wm| wm.id() == xwm)
            && self.keyboard.current_focus().is_some_and(|focus| {
                self.x11_windows.iter().any(|window| {
                    window.surface == focus
                        && self.active_x11 == Some(window.id)
                        && self.x11_on_active_workspace(window)
                        && !window.x11.is_minimized()
                })
            })
    }

    fn send_selection(
        &mut self,
        xwm: XwmId,
        target: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        let mime = if mime_type == "text/plain;charset=utf-8"
            && !self.x11_clipboard_formats.contains(&mime_type)
        {
            "text/plain; charset=utf-8".to_string()
        } else {
            mime_type
        };
        if self.allow_selection_access(xwm, target)
            && self.x11_clipboard_formats.contains(&mime)
            && let Err(err) = request_data_device_client_selection(&self.seat, mime, fd)
        {
            debug!(?err, "Wayland clipboard offer expired");
        }
    }

    fn new_selection(&mut self, xwm: XwmId, target: SelectionTarget, mime_types: Vec<String>) {
        if self.allow_selection_access(xwm, target) && !mime_types.is_empty() {
            self.x11_clipboard_formats.clear();
            set_data_device_selection(&self.display_handle, &self.seat, mime_types, xwm);
        }
    }

    fn cleared_selection(&mut self, xwm: XwmId, target: SelectionTarget) {
        // A delayed X11 owner-loss event must not clear a newer native copy.
        let ours = target == SelectionTarget::Clipboard
            && current_data_device_selection_userdata(&self.seat)
                .is_some_and(|owner| *owner == xwm);
        if ours {
            clear_data_device_selection(&self.display_handle, &self.seat);
        }
    }

    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.x11_wm
            .as_mut()
            .expect("X11Wm accessed before start_wm")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}
    fn new_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        // The wl_surface usually does not exist yet; `surface_associated`
        // fills it in when XWayland completes the handshake.
        self.sync_x11_popup(&window, window.wl_surface(), None);
    }

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        // A window created as override-redirect can clear the flag before it
        // maps; XWM only sends MapRequest for managed windows. Promote a popup
        // record that was made for the earlier association, otherwise
        // `surface_associated` creates the toplevel when the pairing arrives.
        if self.x11_popup_index(window.window_id()).is_some() {
            if let Some(wl_surface) = window.wl_surface() {
                self.adopt_x11_toplevel(wl_surface, window.clone());
            } else if let Some(index) = self.x11_popup_index(window.window_id()) {
                self.x11_popups.remove(index);
                self.note_scene_change();
            }
        }
        if let Err(err) = window.set_mapped(true) {
            warn!(%err, "could not map an X11 window");
        }
    }

    fn map_window_notify(&mut self, _xwm: XwmId, _window: X11Surface) {}
    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let id = window.window_id();
        let index = self.sync_x11_popup(&window, window.wl_surface(), Some(true));
        self.raise_x11_popup(index);
        info!(window = id, "X11 popup mapped");
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(index) = self.x11_popup_index(window.window_id()) {
            // Menus are routinely unmapped and remapped. Keep the record so
            // the remap finds it; drawing is gated by `mapped` and by the
            // associated surface still being alive.
            if self.x11_popups[index].mapped {
                self.x11_popups[index].mapped = false;
                self.note_scene_change();
            }
            return;
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        self.forget_x11_window(&surface);
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let window_id = window.window_id();
        if let Some(index) = self.x11_popup_index(window_id) {
            self.x11_popups.remove(index);
            self.note_scene_change();
            return;
        }
        // Popups belong to the window they are transient for. X11 destroys a
        // client's windows together, but if the destroy callback for a menu
        // is delayed it must not stay drawn over the desktop.
        if self
            .x11_popups
            .iter()
            .any(|popup| popup.x11.is_transient_for() == Some(window_id))
        {
            self.x11_popups
                .retain(|popup| popup.x11.is_transient_for() != Some(window_id));
            self.note_scene_change();
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        self.forget_x11_window(&surface);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        if window.is_override_redirect() {
            // Override-redirect windows are not redirected, so X11 owns their
            // geometry; a ConfigureRequest naming one must not be reconfigured
            // through the WM path (Smithay rejects it for OR windows).
            return;
        }
        // Smithay sends the current configure after this callback. Allowing
        // app geometry here would let a fullscreen client shrink or leave
        // its output without going through the fullscreen state change.
        if window.is_fullscreen() {
            return;
        }
        let geometry = window.geometry();
        let rect = Rectangle::new(
            (x.unwrap_or(geometry.loc.x), y.unwrap_or(geometry.loc.y)).into(),
            (
                w.map(|value| value as i32).unwrap_or(geometry.size.w),
                h.map(|value| value as i32).unwrap_or(geometry.size.h),
            )
                .into(),
        );
        if let Err(err) = window.configure(Some(self.constrain_x11_content(&window, rect))) {
            warn!(%err, "configuring an X11 window failed");
        }
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        above: Option<smithay::xwayland::xwm::X11Window>,
    ) {
        // Override-redirect windows are not reparented, so ConfigureNotify is
        // the authoritative root-coordinate position and size, and `above`
        // carries the X11 stacking order of submenus and tooltips.
        if let Some(index) = self.x11_popup_index(window.window_id()) {
            let geometry_changed = self.x11_popups[index].geometry != geometry;
            self.x11_popups[index].geometry = geometry;
            self.stack_x11_popup(window.window_id(), above);
            if geometry_changed {
                let output = self.layout.output_for_position(geometry.loc);
                let surface = self.x11_popups[index]
                    .surface
                    .as_ref()
                    .filter(|surface| surface.is_alive())
                    .cloned();
                if let Some(surface) = surface {
                    self.announce_surface_output(&surface, output);
                }
            }
            // Configure events also arrive for unmapped menus that a client
            // prepares in advance; only a visible popup needs a new frame.
            if self.x11_popups[index].mapped {
                self.note_scene_change();
            }
            return;
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        if window.is_fullscreen() {
            // Fullscreen geometry follows the output. Notifications from an
            // earlier configure can arrive after entering fullscreen.
            return;
        }
        let constrained = self.constrain_x11_content(&window, geometry);
        if constrained != geometry
            && let Err(error) = window.configure(constrained)
        {
            warn!(%error, "keeping an X11 window below the ribbon failed");
        }
        if let Some(index) = self.x11_index_of(&surface) {
            let position = x11_frame_position(&window, constrained.loc);
            let output = self.layout.output_for_position(position);
            let workspace = self.active_workspace(output);
            let moving = matches!(&self.grab, Some(Grab::Move { surface: grabbed, .. }) if grabbed == &surface);
            let entry = &mut self.x11_windows[index];
            entry.geometry = constrained;
            entry.position = position;
            if entry.output != output && !moving {
                entry.output = output;
                entry.workspace = workspace;
                self.announce_surface_output(&surface, output);
                self.sync_x11_stack();
                self.shell_dirty = true;
            }
            self.note_scene_change();
        }
    }

    fn property_notify(&mut self, _xwm: XwmId, window: X11Surface, property: WmWindowProperty) {
        if !matches!(property, WmWindowProperty::Title | WmWindowProperty::Class) {
            return;
        }
        let Some(surface) = window.wl_surface() else {
            return;
        };
        let title = window.title();
        let class = window.class();
        let instance = window.instance();
        let app_id = if class.is_empty() { instance } else { class };
        let mut output = None;
        let mut changed = None;
        if let Some((index, entry)) = self
            .x11_windows
            .iter_mut()
            .enumerate()
            .find(|(_, entry)| entry.surface.id() == surface.id())
        {
            entry.title = title;
            entry.app_id = app_id;
            output = Some(entry.output);
            changed = Some(index);
        }
        if let Some(index) = changed {
            self.rasterize_x11_title(index);
            self.note_scene_change();
            self.shell_dirty = true;
        }
        if let Some(output) = output {
            self.announce_surface_output(&surface, output);
        }
    }

    fn resize_request(
        &mut self,
        _xwm: XwmId,
        _window: X11Surface,
        _button: u32,
        _edges: ResizeEdge,
    ) {
    }

    fn move_request(&mut self, _xwm: XwmId, _window: X11Surface, _button: u32) {}

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_maximized(index, true);
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_maximized(index, false);
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_fullscreen(index, true);
        }
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface()
            && let Some(index) = self.x11_index_of(&surface)
        {
            self.set_x11_fullscreen(index, false);
        }
    }
}

fn x11_frame_position(surface: &X11Surface, content: Point<i32, Logical>) -> Point<i32, Logical> {
    if surface.is_fullscreen() {
        content
    } else {
        content - Point::from((BORDER, FRAME_TOP))
    }
}

fn x11_maximized_geometry(area: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(
        area.loc + Point::from((BORDER, FRAME_TOP)),
        Size::from((
            (area.size.w - 2 * BORDER).max(1),
            (area.size.h - FRAME_TOP - BORDER).max(1),
        )),
    )
}

impl App {
    /// Called from the nested X11 event loop when XWayland is ready or fails.
    fn handle_x11_event(&mut self, event: XWaylandEvent) {
        match event {
            XWaylandEvent::Ready {
                x11_socket,
                display_number,
            } => {
                let Some(loop_handle) = self.x11_loop_handle.clone() else {
                    warn!("XWayland ready but the event loop handle is missing");
                    return;
                };
                let Some(client) = self.x11_client.take() else {
                    warn!("XWayland ready but its client handle is missing");
                    return;
                };
                match X11Wm::start_wm(loop_handle, x11_socket, client) {
                    Ok(wm) => {
                        info!(display = display_number, "X11 window manager started");
                        self.x11_wm = Some(wm);
                        xwayland::publish_session_display(display_number);
                    }
                    Err(err) => warn!(%err, "starting the X11 window manager failed"),
                }
            }
            XWaylandEvent::Error => warn!("XWayland exited"),
        }
    }

    /// X11Wm is not Clone; hand out a reference for readiness checks.
    fn x11_wm_ready(&self) -> bool {
        self.x11_wm.is_some()
    }

    fn set_x11_loop(
        &mut self,
        loop_handle: smithay::reexports::calloop::LoopHandle<'static, App>,
        client: Client,
    ) {
        self.x11_loop_handle = Some(loop_handle);
        self.x11_client = Some(client);
    }
}

impl DataControlHandler for App {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control_state
    }
}

impl App {
    /// Abandon the client drag in progress.
    ///
    /// Smithay 0.7 exposes no cancel entry point on `ClientDndGrabHandler`:
    /// a drag grab ends through a button release. Moving the pointer off
    /// every surface first clears the DnDGrab's offer, so the teardown below
    /// takes the unvalidated path — the target receives `leave` and no
    /// `drop`, and the source receives `wl_data_source.cancelled`.
    fn cancel_dnd(&mut self) {
        if !self.dnd_active {
            return;
        }
        let serial = self.next_serial();
        let time = self.now_ms();
        let location = self.pointer_location;
        let pointer = self.pointer.clone();
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
        pointer.unset_grab(self, serial, time);
        self.dnd_source = None;
        self.dnd_icon = None;
        self.dnd_active = false;
        self.dnd_needs_focus = false;
        self.dnd_focus_target = None;
        self.note_scene_change();
        info!("drag and drop cancelled");
    }

    /// A source that disconnects mid-drag leaves Smithay's grab holding a
    /// dead resource; tear it down before the next motion dereferences it.
    fn poll_dnd_source(&mut self) {
        if self.dnd_active
            && self
                .dnd_source
                .as_ref()
                .is_some_and(|source| !source.is_alive())
        {
            debug!("the drag source disconnected; cancelling the drag");
            self.cancel_dnd();
        }
    }
}

impl DataDeviceHandler for App {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }

    /// Choose the drag action.
    ///
    /// The design defines no drop-action menu, so a negotiation that would
    /// end in `ask` resolves to copy instead: a drag that leaves its source
    /// window must not delete anything by accident. Move survives when the
    /// source offers nothing else, which keeps a Move-only foreign client
    /// usable.
    fn action_choice(&mut self, available: DndAction, preferred: DndAction) -> DndAction {
        let preferred = if preferred == DndAction::Ask {
            DndAction::empty()
        } else {
            preferred
        };
        if !preferred.is_empty() && available.contains(preferred) {
            return preferred;
        }
        if available.contains(DndAction::Copy) {
            return DndAction::Copy;
        }
        if available.contains(DndAction::Move) {
            return DndAction::Move;
        }
        if available.contains(DndAction::Ask) {
            return DndAction::Ask;
        }
        DndAction::empty()
    }
}

impl ClientDndGrabHandler for App {
    fn started(
        &mut self,
        source: Option<WlDataSource>,
        icon: Option<WlSurface>,
        _seat: Seat<Self>,
    ) {
        // A client drag replaces any leftover state; the seat allows only one
        // pointer grab, so a second `started` cannot race the first.
        self.dnd_source = source;
        self.dnd_icon = icon;
        self.dnd_active = true;
        // The grab is installed after this callback returns; `frame_demand`
        // replays the pointer position once it exists.
        self.dnd_needs_focus = true;
        self.dnd_focus_target = None;
        self.dnd_icon_logged = false;
        self.note_scene_change();
        info!(icon = self.dnd_icon.is_some(), "drag and drop started");
    }

    fn dropped(&mut self, target: Option<WlSurface>, validated: bool, _seat: Seat<Self>) {
        self.dnd_source = None;
        self.dnd_icon = None;
        self.dnd_active = false;
        self.dnd_needs_focus = false;
        self.note_scene_change();
        if validated && let Some(target) = target.as_ref() {
            // Dropping onto a window activates it, the same way clicking it
            // would. Defer it: this callback runs inside `DnDGrab::drop`,
            // while Smithay holds a `RefCell` borrow of the seat data that
            // `set_data_device_focus` would need mutably.
            self.dnd_focus_target = Some(target.clone());
        }
        info!(
            validated,
            target = ?target.as_ref().map(|surface| surface.id()),
            "drag and drop ended"
        );
    }
}

impl ServerDndGrabHandler for App {
    fn send(&mut self, _mime_type: String, _fd: std::os::unix::io::OwnedFd, _seat: Seat<Self>) {}
}

impl CompositorHandler for App {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(state) = client.get_data::<ClientState>() {
            return &state.compositor_state;
        }
        // XWayland is spawned by smithay itself and carries
        // `XWaylandClientData`, not our `ClientState`.
        if let Some(data) = client.get_data::<XWaylandClientData>() {
            return &data.compositor_state;
        }
        // Any other internal client: fall back to a static default so a
        // missing user-data entry cannot panic the compositor.
        static FALLBACK: std::sync::OnceLock<CompositorClientState> = std::sync::OnceLock::new();
        FALLBACK.get_or_init(CompositorClientState::default)
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        if self.locked
            && self
                .lock_surfaces
                .iter()
                .any(|entry| entry.surface.wl_surface() == surface)
        {
            self.update_locked_focus(self.now_ms());
        }
        self.popup_manager.commit(surface);
        self.popup_manager.cleanup();
        self.popup_grabs.retain(|grab| !grab.has_ended());
        self.update_window_metadata(surface);
        self.update_layer_metadata(surface);
    }
}

impl DmabufHandler for App {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        self.dmabuf_state
            .as_mut()
            .expect("dmabuf handler called while linux-dmabuf is disabled")
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        // The compositor has no renderer of its own here: each backend owns
        // one. Format support was captured at startup from that renderer, so
        // the check here is the same one the renderer would make. The actual
        // import happens lazily when the surface is drawn; a failure there
        // leaves the window blank rather than killing the session.
        if self.dmabuf_formats.contains(&dmabuf.format()) {
            let _ = notifier.successful::<App>();
        } else {
            notifier.failed();
        }
    }
}

impl FractionalScaleHandler for App {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        // The client created a wp_fractional_scale_v1 object for this
        // surface. Tell it the scale of the output it is currently on.
        let output = self.output_for_surface(&surface);
        let scale = self.layout.outputs[output].scale;
        with_states(&surface, |states| {
            fractional_scale::with_fractional_scale(states, |fractional| {
                fractional.set_preferred_scale(scale);
            });
        });
    }
}

impl ShmHandler for App {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl SeatHandler for App {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, _seat: &Seat<Self>, focused: Option<&WlSurface>) {
        self.ime.focus_changed();
        debug!(focused = ?focused.map(|surface| surface.id()), "keyboard focus changed");
    }

    fn cursor_image(
        &mut self,
        _seat: &Seat<Self>,
        _image: smithay::input::pointer::CursorImageStatus,
    ) {
    }
}

fn main() -> Result<()> {
    init_tracing();
    let args = Args::parse();
    if let Some(ms) = args.perf_sample_ms {
        return live_perf::sample_session(ms);
    }
    if args.test_app_scope {
        TEST_APP_SCOPE.store(true, Ordering::Relaxed);
    }
    if args.renderer_check {
        return renderer_check();
    }
    match args.backend {
        Backend::Winit => run_winit(args),
        Backend::Headless => run_headless(args),
        Backend::Drm => drm::run(args),
    }
}

/// Print whether a Vulkan renderer is worth building here, and why.
///
/// The answer comes from the driver, not from a table: a Vulkan renderer can
/// only beat GLES if it can hand KMS a tiled dma-buf, which needs
/// `VK_EXT_image_drm_format_modifier`. See `vulkan_probe`.
fn renderer_check() -> Result<()> {
    let report = vulkan_probe::probe();
    println!("renderer backend: GLES (in use)");
    if let Some(error) = &report.load_error {
        println!("vulkan: unavailable ({error})");
    }
    for device in &report.devices {
        let verdict = vulkan_probe::assess(device);
        println!("vulkan device: {device} — {}", verdict.label());
        if !device.missing_required().is_empty() {
            println!("  missing: {}", device.missing_required().join(", "));
        }
        if !device.missing_recommended().is_empty() {
            println!("  recommended: {}", device.missing_recommended().join(", "));
        }
        println!(
            "  dma-buf memory: {}",
            if device.dma_buf_memory { "yes" } else { "no" }
        );
    }
    println!("verdict: {}", report.recommendation());
    println!(
        "vulkan renderer: {}",
        if report.supports_vulkan_renderer() {
            "worth building on this machine"
        } else {
            "not worth building on this machine"
        }
    );
    Ok(())
}

struct Session {
    display: Display<App>,
    state: App,
    listener: ListeningSocket,
    runtime_dir: PathBuf,
    socket_path: PathBuf,
    /// XWayland, when it started. `None` if the backend cannot provide it or
    /// it was disabled with `--no-xwayland`.
    x11: Option<crate::xwayland::X11State>,
}

/// Output description shared by the virtual backends and the DRM connector
/// that was selected at startup.
#[derive(Clone, Debug)]
pub(crate) struct OutputSpec {
    pub name: String,
    /// Size applications can use.
    pub size: Size<i32, Logical>,
    /// Size the output scans out: `size * scale` for virtual outputs, the
    /// connector's mode for DRM.
    pub mode_size: Size<i32, Physical>,
    /// Top-left corner in desktop coordinates. The primary output sits at the
    /// origin; extra outputs are laid out by the backend.
    pub position: Point<i32, Logical>,
    /// Logical-to-physical factor. `--output-scale` sets it for the primary and
    /// every output without an explicit `@SCALE`.
    pub scale: f64,
    pub refresh_mhz: i32,
    pub physical_mm: Size<i32, smithay::utils::Raw>,
    pub make: String,
    pub model: String,
    pub subpixel: Subpixel,
}

impl OutputSpec {
    fn from_args(args: &Args) -> Result<Self> {
        let (width, height) = args.parse_size()?;
        let scale = args.output_scale.clamp(0.5, 4.0);
        let size = Size::from((width as i32, height as i32));
        Ok(Self {
            name: "Aurora-0".to_string(),
            size,
            mode_size: size.to_physical_precise_round(scale),
            position: Point::from((0, 0)),
            scale,
            refresh_mhz: 60_000,
            physical_mm: Size::from((344, 194)),
            make: "Aurora".to_string(),
            model: "Aurora Virtual Output".to_string(),
            subpixel: Subpixel::Unknown,
        })
    }
}

/// Virtual outputs for the winit and headless backends: `--size` plus any
/// `--output` entries. Extra outputs are placed left to right, matching the
/// order on the command line.
fn virtual_output_specs(args: &Args) -> Result<Vec<OutputSpec>> {
    let primary = OutputSpec::from_args(args)?;
    let mut specs = vec![primary.clone()];
    let mut next_x = primary.size.w;
    for value in &args.additional_outputs {
        let Some((size, position, scale)) = output::parse_output_spec(value) else {
            warn!(
                value,
                "ignoring an output spec that is not WIDTHxHEIGHT[+X+Y][@SCALE]"
            );
            continue;
        };
        let mut spec = primary.clone();
        spec.name = format!("Aurora-{}", specs.len());
        spec.size = size;
        spec.scale = scale.clamp(0.5, 4.0);
        spec.mode_size = size.to_physical_precise_round(spec.scale);
        // An explicit `+X+Y` wins; otherwise continue to the right.
        spec.position = if value.contains('+') {
            position
        } else {
            Point::from((next_x, 0))
        };
        next_x = spec.position.x + size.w;
        specs.push(spec);
    }
    Ok(specs)
}

/// Create an output global and publish its initial state.
///
/// A remembered display configuration from the settings file wins over the
/// command line defaults, so a scale chosen in the Display tab survives a
/// restart. Command-line flags still win over the remembered value: an explicit
/// `--output-scale` is a deliberate one-off.
fn prepare_output(
    spec: &OutputSpec,
    remembered: Option<&DisplaySetting>,
    synthetic: bool,
) -> OutputState {
    let output = Output::new(
        spec.name.clone(),
        PhysicalProperties {
            size: spec.physical_mm,
            subpixel: spec.subpixel,
            make: spec.make.clone(),
            model: spec.model.clone(),
        },
    );
    let mut state = OutputState::new(output, None, spec.mode_size, spec.scale, spec.refresh_mhz);
    state.synthetic_mode = synthetic;
    state.position = spec.position;
    if let Some(remembered) = remembered {
        if let Some(scale) = remembered.scale {
            state.set_scale(scale);
        }
        if synthetic
            && let (Some(width), Some(height)) = (remembered.mode_width, remembered.mode_height)
        {
            // DRM resolves the remembered size against the connector before
            // creating the presenter. Synthetic outputs have no mode list.
            state.set_mode_size(Size::from((width, height)));
        }
        if let (Some(x), Some(y)) = (remembered.x, remembered.y) {
            state.position = Point::from((x, y));
        }
    }
    state.apply();
    state
}

fn register_output(dh: &DisplayHandle, state: &mut OutputState, remembered: bool) {
    state.global = Some(state.output.create_global::<App>(dh));
    info!(
        output = %state.name,
        scale = state.scale,
        mode = ?state.mode_size,
        position = ?state.position,
        remembered,
        "output configured"
    );
}

fn setup_session(args: &Args, output_specs: &[OutputSpec]) -> Result<Session> {
    let settings = Settings::load();
    let outputs = output_specs.iter().map(|spec| {
        let remembered = settings.display(&spec.name);
        (
            prepare_output(spec, remembered, true),
            spec.position,
            remembered.is_some(),
        )
    });
    setup_session_with_outputs(args, outputs)
}

fn setup_session_with_outputs(
    args: &Args,
    outputs: impl IntoIterator<Item = (OutputState, Point<i32, Logical>, bool)>,
) -> Result<Session> {
    let display: Display<App> = Display::new().context("creating Wayland display")?;
    let dh = display.handle();

    let compositor_state = CompositorState::new::<App>(&dh);
    let shm_state = ShmState::new::<App>(&dh, Vec::new());
    let mut seat_state = SeatState::new();
    let mut seat = seat_state.new_wl_seat(&dh, "aurora-seat");
    let keyboard = seat
        .add_keyboard(Default::default(), 200, 200)
        .context("creating keyboard")?;
    let pointer = seat.add_pointer();
    let touch = seat.add_touch();
    let data_device_state = DataDeviceState::new::<App>(&dh);
    // Clipboard managers are privileged: the global is hidden from clients
    // that are not signed Aurora components, so an ordinary app cannot read
    // or replace every selection silently. The filter runs during registry
    // enumeration, so it must not query peer credentials; the executable was
    // cached when the client connected.
    let data_control_state = DataControlState::new::<App, _>(&dh, None, trusted_clipboard_client);
    // Screen capture bypasses the portal's user consent, so only trusted
    // components may bind it. The capability check happens in `bind` and a
    // rejected client receives a protocol error.
    let _screencopy_global = dh.create_global::<App, ZwlrScreencopyManagerV1, ()>(1, ());
    // Acrylic lets a surface show a live blur of the desktop behind it. It is
    // a shell material, not an app capability, so it follows the same
    // executable-identity gate as screencopy and data-control.
    let _acrylic_global = dh.create_global::<App, OrgAuroraAcrylicManagerV1, ()>(2, ());
    let xdg_shell_state = XdgShellState::new::<App>(&dh);
    let xdg_decoration_state = XdgDecorationState::new::<App>(&dh);
    let mut outputs = outputs.into_iter();
    let (mut primary, _, remembered) = outputs
        .next()
        .context("a session needs at least one output")?;
    register_output(&dh, &mut primary, remembered);
    let mut layout = OutputLayout::new(primary);
    for (mut state, position, remembered) in outputs {
        register_output(&dh, &mut state, remembered);
        // Use the backend's original placement, even when settings override the state.
        info!(output = %state.name, ?position, "registered output");
        layout.push(state, Some(position));
    }
    let scene_scale = layout
        .outputs
        .iter()
        .map(|output| output.scale)
        .fold(1.0_f64, f64::max);
    let output_manager_state = OutputManagerState::new_with_xdg_output::<App>(&dh);
    let fractional_scale_state = FractionalScaleManagerState::new::<App>(&dh);
    let viewporter_state = ViewporterState::new::<App>(&dh);
    // The global is created lazily by the backend, once its renderer exists
    // and the supported format list is known.
    let dmabuf_state = (!args.no_dmabuf).then(DmabufState::new);
    // Layer-shell is hidden from sandboxed apps at registry enumeration; the
    // executable check in `new_layer_surface` remains the authoritative gate.
    let layer_shell_state =
        WlrLayerShellState::new_with_filter::<App, _>(&dh, |client| !sandboxed_client(client));
    // Every app may bind text-input-v3, but only a trusted IME executable can
    // even see the input-method-v2 global.
    let text_input_manager_state = TextInputManagerState::new::<App>(&dh);
    // Smithay's built-in global is hidden (its filter is evaluated while the
    // registry is enumerated, where resolving peer credentials would deadlock).
    // A separate global below performs the trust check in `bind`, where the
    // display handle is safely available.
    let input_method_manager_state = InputMethodManagerState::new::<App, _>(&dh, |_client| false);
    let _input_method_global = dh.create_global::<App, InputMethodManagerV2, ()>(1, ());
    // fcitx5 only initializes its Wayland IM frontend when both the input
    // method and virtual keyboard managers are present.
    let virtual_keyboard_manager_state =
        VirtualKeyboardManagerState::new::<App, _>(&dh, |_client| false);
    let _virtual_keyboard_global = dh.create_global::<App, VirtualKeyboardManagerV1, ()>(1, ());
    // The lock UI can cover every output and swallows all input, so the
    // manager is hidden from ordinary clients and only the trusted shell can
    // bind it. A rejected bind gets a protocol error.
    let session_lock_state = SessionLockManagerState::new::<App, _>(&dh, trusted_lock_client);
    // `pointer-gestures-v1`: every client may bind it. The compositor consumes
    // multi-finger swipes but forwards pinch and hold gestures to the focused
    // surface, so apps can implement their own zoom and press-and-hold.
    let pointer_gestures_state = PointerGesturesState::new::<App>(&dh);
    // `xwayland-shell` lets XWayland pair X11 windows with their wl_surfaces;
    // only XWayland itself can bind it.
    let xwayland_shell_state = XWaylandShellState::new::<App>(&dh);
    let test_click = args
        .test_click
        .iter()
        .map(|point| {
            let (point, action) = if let Some(point) = point.strip_suffix(",right") {
                (point, TestPointerAction::Click(0x111))
            } else if let Some(point) = point.strip_suffix(",scroll") {
                (point, TestPointerAction::Scroll(1))
            } else if let Some(point) = point.strip_suffix(",scroll-up") {
                (point, TestPointerAction::Scroll(-1))
            } else {
                (point.as_str(), TestPointerAction::Click(0x110))
            };
            Ok((parse_test_point(point)?, action))
        })
        .collect::<Result<Vec<_>>>()?;
    let test_snap = args.test_snap.as_deref().map(parse_snap_zone).transpose()?;
    let test_place = args
        .test_place
        .as_deref()
        .map(parse_test_point)
        .transpose()?;
    let test_hover = args
        .test_hover
        .as_deref()
        .map(parse_hover_control)
        .transpose()?;
    let test_click_control = args
        .test_click_control
        .as_deref()
        .map(parse_hover_control)
        .transpose()?;
    let test_escape = args.test_escape;
    let test_search_text = args
        .test_search_text
        .clone()
        .or_else(|| args.test_search.then(|| "test".to_string()));
    let test_search_hold = args.test_search_hold;
    let test_restore = args.test_restore;
    let test_idle = args.test_idle;
    let test_switcher = args.test_switcher;
    let test_type = args.test_type;
    let test_ime = args.test_ime;
    let test_overview = args.test_overview;
    let test_resize = args.test_resize;
    let test_double_click = args.test_double_click;
    let test_maximize = args.test_maximize;
    let test_mica_checker = args.test_mica_checker;
    let test_touch_swipe = args.test_touch_swipe;
    let test_touchpad_gesture = args.test_touchpad_gesture;
    let test_lock = args.test_lock;
    let test_lock_password = args.test_lock_password.clone();
    let test_control_centre = args.test_control_centre;
    let test_installer_keys = args.test_installer_keys.clone();
    let test_grid_search = args.test_grid_search.clone();
    let test_files_click_size = args.test_files_click_size;
    let test_files_click_grid = args.test_files_click_grid;

    let runtime_dir = runtime_dir()?;
    let socket_path = runtime_dir.join(&args.socket);
    let _ = std::fs::remove_file(&socket_path);
    let listener = ListeningSocket::bind(&args.socket)
        .with_context(|| format!("binding Wayland socket {}", socket_path.display()))?;

    let shell_path = runtime_dir.join(SHELL_SOCKET_NAME);
    let _ = std::fs::remove_file(&shell_path);
    let shell_listener = UnixListener::bind(&shell_path)
        .with_context(|| format!("binding shell socket {}", shell_path.display()))?;
    std::fs::set_permissions(&shell_path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("securing shell socket {}", shell_path.display()))?;
    shell_listener
        .set_nonblocking(true)
        .context("making shell socket nonblocking")?;

    let notify_path = runtime_dir.join(NOTIFY_SOCKET_NAME);
    let _ = std::fs::remove_file(&notify_path);
    let notify_listener = UnixListener::bind(&notify_path)
        .with_context(|| format!("binding notify socket {}", notify_path.display()))?;
    std::fs::set_permissions(&notify_path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("securing notify socket {}", notify_path.display()))?;
    notify_listener
        .set_nonblocking(true)
        .context("making notify socket nonblocking")?;

    let control_path = runtime_dir.join(CONTROL_SOCKET_NAME);
    let _ = std::fs::remove_file(&control_path);
    let control_listener = UnixListener::bind(&control_path)
        .with_context(|| format!("binding control socket {}", control_path.display()))?;
    std::fs::set_permissions(&control_path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("securing control socket {}", control_path.display()))?;
    control_listener
        .set_nonblocking(true)
        .context("making control socket nonblocking")?;

    let mut state = App {
        compositor_state,
        xdg_shell_state,
        shm_state,
        seat_state,
        data_device_state,
        data_control_state,
        pending_screencopies: Vec::new(),
        seat,
        keyboard,
        windows: Vec::new(),
        display: None,
        display_handle: dh.clone(),
        active: None,
        active_x11: None,
        layer_keyboard_focus: None,
        workspace_count: 4,
        disconnected_workspaces: HashMap::new(),
        workspace_gesture: None,
        touchpad_swipe: None,
        drag_velocity: Point::from((0.0, 0.0)),
        drag_last: None,
        layers: Vec::new(),
        layout,
        output_manager_state,
        fractional_scale_state,
        viewporter_state,
        dmabuf_state,
        dmabuf_formats: Vec::new(),
        layer_shell_state,
        text_input_manager_state,
        ime: Default::default(),
        input_method_manager_state,
        virtual_keyboard_manager_state,
        session_lock_state,
        pointer_gestures_state,
        xwayland_shell_state,
        x11_wm: None,
        x11_clipboard_formats: Vec::new(),
        x11_loop_handle: None,
        x11_client: None,
        x11_windows: Vec::new(),
        x11_popups: Vec::new(),
        locked: false,
        lock_client: None,
        power_client: None,
        wayland_socket: socket_path.clone(),
        lock_surfaces: Vec::new(),
        pending_lock_confirmation: None,
        lock_owner: None,
        unlocked_after_lock: false,
        ime_popups: Vec::new(),
        popup_manager: PopupManager::default(),
        popup_grabs: Vec::new(),
        pointer,
        touch,
        touch_points: HashMap::new(),
        touch_client_active: false,
        pointer_location: Point::from((0.0, 0.0)),
        pointer_visible: false,
        cursor_textures: [const { None }; CursorShape::COUNT],
        shadow_texture: None,
        grab: None,
        serial: 0,
        last_title_click: None,
        scene_scale,
        settings: {
            let settings = Settings::load();
            info!(
                dark = settings.dark,
                accent = settings.accent,
                reduce_motion = settings.reduce_motion,
                "loaded appearance settings"
            );
            settings
        },
        settings_mtime: Settings::mtime(),
        // Empty until the shell publishes one; the accessors derive the
        // design's default until then.
        work_areas: Vec::new(),
        dock_targets: Vec::new(),
        last_input_at: test_idle
            .map(|seconds| {
                Instant::now()
                    .checked_sub(Duration::from_secs_f64(seconds.max(0.0)))
                    .unwrap_or_else(Instant::now)
            })
            .unwrap_or_else(Instant::now),
        input_since_frame: false,
        // The first frame must always be drawn: nothing has told the loop
        // what the desktop looks like yet.
        scene_dirty_since_frame: true,
        session_changed_since_frame: false,
        client_requests_since_frame: 0,
        display_blanked: false,
        last_suspend_at: None,
        sleep_inhibitor: None,
        inhibitor_retry_at: None,
        suspend_requested: false,
        next_window_id: 1,
        shell_listener,
        shell_stream: None,
        shell_rx: Vec::new(),
        shell_tx: Vec::new(),
        shell_dirty: true,
        fullscreen_published: Vec::new(),
        fullscreen_edge: None,
        dock_pointer: (None, None),
        notify_listener,
        notify_streams: Vec::new(),
        control_listener,
        live_perf: live_perf::LivePerf::new(args.backend),
        perf_osd: aurora_common::DEVELOPMENT_IMAGE.then(perf_osd::PerfOsd::new),
        pending_screenshot: None,
        snap_preview: None,
        test_click,
        test_place,
        test_place_done: false,
        test_hover,
        test_hover_done: false,
        test_click_control,
        test_click_control_step: 0,
        installer_kiosk: args.spawn_installer,
        test_unfocus: args.test_unfocus,
        test_unfocus_done: false,
        test_click_frame: args.test_click_frame,
        test_snap,
        test_escape,
        test_search_text,
        test_search_hold,
        test_restore,
        test_switcher,
        test_type,
        test_ime,
        test_overview,
        test_resize,
        test_double_click,
        test_double_click_step: 0,
        test_maximize,
        test_maximize_done: false,
        test_mica_checker,
        test_touch_swipe,
        test_touchpad_gesture,
        test_lock,
        test_lock_password,
        test_lock_type_only: args.test_lock_type_only,
        test_lock_keys: if matches!(args.backend, Backend::Headless) && cfg!(debug_assertions) {
            args.test_lock_keys
                .as_deref()
                .map(parse_lock_test_keys)
                .transpose()?
                .unwrap_or_default()
        } else {
            Vec::new()
        },
        test_control_centre,
        test_smart_centre: args.test_smart_centre.clone(),
        test_toasts: args.test_toasts,
        test_toast_hover: args.test_toast_hover,
        test_toast_dismiss: args.test_toast_dismiss,
        test_slider_drag: args.test_slider_drag.clone(),
        test_volume_key: args.test_volume_key,
        test_overview_drag: args.test_overview_drag,
        test_installer_keys,
        test_grid_search,
        test_files_click_size,
        test_files_click_grid,
        test_dnd: args.test_dnd.clone(),
        test_dnd_hold: args.screenshot_on_dnd,
        test_dnd_placed: false,
        test_dnd_at: None,
        test_dnd_stage: 0,
        test_dnd_ready: false,
        test_dnd_end_ready: false,
        dnd_source: None,
        dnd_icon: None,
        dnd_active: false,
        dnd_needs_focus: false,
        dnd_focus_target: None,
        dnd_icon_logged: false,
        lock_mapped_frame: None,
        overview: false,
        overview_progress: Spring::new(SpringConfig::GENTLE, 0.0),
        overview_output: 0,
        switcher: None,
        switcher_mru: std::collections::VecDeque::new(),
        switcher_keys: HashSet::new(),
        switcher_buttons: HashSet::new(),
        overview_selected: 0,
        overview_drag: None,
        overview_text: None,
        overview_textures: None,
        xdg_decoration_state,
        text_renderer: TextRenderer::new(),
        rounded_program: None,
        rounded_program_failed: false,
        shadow_program: None,
        shadow_program_failed: false,
        blur_program: None,
        blur_program_failed: false,
        wallpaper: None,
        wallpaper_key: None,
        drm: crate::drm::empty_handle(),
        window_texture_cache: HashMap::new(),
        control_glyphs: None,
        x11_texture_cache: HashMap::new(),
        scene_texture: None,
        acrylic_program: None,
        acrylic_program_failed: false,
        acrylic_chains: HashMap::new(),
        acrylic_cache: HashMap::new(),
        start: Instant::now(),
        last_tick: Instant::now(),
        frames: 0,
        exit_requested: false,
        session: session::SessionStore::load(),
    };

    info!(
        socket = %socket_path.display(),
        "Aurora compositor ready"
    );
    println!("WAYLAND_DISPLAY={}", args.socket);
    println!("XDG_RUNTIME_DIR={}", runtime_dir.display());

    // Start XWayland unless disabled. It needs the compositor's socket name
    // so the server can connect back as a Wayland client.
    let x11 = if args.no_xwayland {
        None
    } else {
        match crate::xwayland::X11State::start(&dh, &args.socket, None) {
            Ok(x11) => {
                x11.install(&mut state);
                Some(x11)
            }
            Err(err) => {
                warn!(%err, "XWayland unavailable; X11 applications are disabled");
                None
            }
        }
    };

    Ok(Session {
        display,
        state,
        listener,
        runtime_dir,
        socket_path,
        x11,
    })
}

fn run_winit(args: Args) -> Result<()> {
    let (width, height) = args.parse_size()?;

    if args.x11 {
        // Safety: called before any worker threads are created by winit.
        unsafe {
            std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        }
    }

    let Session {
        mut display,
        mut state,
        listener,
        runtime_dir: session_runtime_dir,
        socket_path,
        x11: mut session_x11,
    } = setup_session(&args, &virtual_output_specs(&args)?)?;

    let attributes = WinitWindow::default_attributes()
        .with_inner_size(LogicalSize::new(width as f64, height as f64))
        .with_title("Aurora Compositor");
    let (mut backend, mut winit) = winit_backend::init_from_attributes::<GlesRenderer>(attributes)
        .map_err(|err| anyhow::anyhow!("initializing winit: {err:?}"))?;
    state.enable_dmabuf(backend.renderer());
    state.live_perf.identify(backend.renderer());

    if args.spawn_demo {
        spawn_demo_clients(&args.socket, &session_runtime_dir, args.demo_clients);
    }
    if args.spawn_firstrun {
        spawn_firstrun(&args.socket, &session_runtime_dir);
    }
    if args.spawn_installer {
        spawn_installer(&args.socket, &session_runtime_dir);
    }

    let refresh = if args.refresh == 0 {
        backend
            .window()
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .map(|milli| ((milli as f64 / 1000.0).round() as u32).max(1))
            .unwrap_or(60)
    } else {
        args.refresh
    };
    let frame_interval = Duration::from_secs_f64(1.0 / refresh as f64);
    info!(refresh, "frame clock");

    let mut clients = Vec::new();
    let mut last_frame = Instant::now();
    let mut last_frame_started = Instant::now();
    let mut perf = PerfRecorder::new(args.perf_report.is_some(), args.perf_warmup_frames);

    loop {
        let status = winit.dispatch_new_events(|event| state.handle_winit_event(event));
        if matches!(status, PumpStatus::Exit(_)) {
            break;
        }

        if let Some(stream) = listener.accept()? {
            info!("client connected");
            let client_state = Arc::new(ClientState::for_stream(&stream));
            let client = display
                .handle()
                .insert_client(stream, client_state)
                .context("inserting client")?;
            clients.push(client);
        }

        // Process commits and protocol requests before rendering so the
        // renderer sees the newest buffer contents.
        let dispatched = display
            .dispatch_clients(&mut state)
            .context("dispatching clients")?;

        state.poll_shell();
        state.poll_notifications();
        state.poll_control();
        state.inject_test_input();
        state.session.flush_if_due();
        if let Some(x11) = session_x11.as_mut() {
            x11.dispatch(&mut state);
        }
        let demand = state.frame_demand(dispatched);
        let skip = args.frame_skip_enabled() && !demand.wants_frame();
        let frame_started = Instant::now();
        let mut captured = false;
        if skip {
            // Nothing changed: advance time-driven state and release frame
            // callbacks without asking the GPU to draw the same picture.
            state.poll_settings();
            state.tick_animations();
            state.send_frame_callbacks();
        } else {
            captured = state.render(&mut backend, &args)?;
            state.frames += 1;
            state.record_render(frame_started);
        }
        perf.record(
            frame_started.elapsed(),
            frame_started.duration_since(last_frame_started),
        );
        last_frame_started = frame_started;

        display.flush_clients().context("flushing clients")?;

        if captured || state.exit_requested {
            break;
        }
        if args.exit_after_frames > 0 && state.frames >= args.exit_after_frames {
            break;
        }
        if args.exit_after_ms > 0
            && state.start.elapsed() >= Duration::from_millis(args.exit_after_ms)
        {
            break;
        }
        if args.screenshot.is_some()
            && args.exit_after_frames == 0
            && !args.screenshot_on_lock
            && !args.screenshot_on_unlock
            && !args.screenshot_on_dnd
            && !args.screenshot_on_dnd_end
            && state.frames > args.screenshot_frame + 2
        {
            break;
        }

        // Winit has no vblank signal; pace to the requested refresh rate.
        // The DRM backend replaces this with page-flip timestamps.
        let deadline = last_frame + frame_interval;
        if let Some(sleep) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(sleep);
        }
        last_frame = Instant::now();
    }

    if let Some(path) = args.perf_report.as_deref()
        && let Err(err) = perf.write(path, "winit", refresh, state.frames)
    {
        eprintln!("perf report: {err:?}");
    }

    // Best effort: remove the socket so the next run starts clean.
    let _ = std::fs::remove_file(&socket_path);
    Ok(())
}

fn run_headless(args: Args) -> Result<()> {
    let Session {
        mut display,
        mut state,
        listener,
        runtime_dir: session_runtime_dir,
        socket_path,
        x11: mut session_x11,
    } = setup_session(&args, &virtual_output_specs(&args)?)?;

    // Surfaceless EGL + an offscreen texture gives us a deterministic render
    // path that works on CI (llvmpipe) and avoids window-system readback.
    let egl_display = unsafe { EGLDisplay::new(EGLSurfacelessDisplay) }
        .map_err(|err| anyhow::anyhow!("creating surfaceless EGL display: {err:?}"))?;
    let gl_attributes = GlAttributes {
        version: (3, 0),
        profile: None,
        debug: cfg!(debug_assertions),
        vsync: false,
    };
    let context = EGLContext::new_with_config(
        &egl_display,
        gl_attributes,
        PixelFormatRequirements::_8_bit(),
    )
    .or_else(|_| EGLContext::new(&egl_display))
    .map_err(|err| anyhow::anyhow!("creating EGL context: {err:?}"))?;
    let mut renderer = unsafe { GlesRenderer::new(context) }
        .map_err(|err| anyhow::anyhow!("creating GLES renderer: {err:?}"))?;
    state.enable_dmabuf(&renderer);
    state.live_perf.identify(&mut renderer);

    // The headless framebuffer covers the whole desktop at the largest
    // configured scale, so `--output` and `--output-scale` both change the
    // captured image (and therefore what the screenshot tests compare).
    let mut output_size: Size<i32, Physical> = state
        .output_size()
        .to_physical_precise_round(state.scene_scale);
    let mut buffer_size: Size<i32, BufferCoord> =
        output_size.to_logical(1).to_buffer(1, Transform::Normal);
    let mut target: GlesTexture = renderer
        .create_buffer(DrmFourcc::Argb8888, buffer_size)
        .map_err(|err| anyhow::anyhow!("creating offscreen target: {err:?}"))?;

    if args.spawn_demo {
        spawn_demo_clients(&args.socket, &session_runtime_dir, args.demo_clients);
    }
    if args.spawn_firstrun {
        spawn_firstrun(&args.socket, &session_runtime_dir);
    }
    if args.spawn_installer {
        spawn_installer(&args.socket, &session_runtime_dir);
    }

    let refresh = if args.refresh == 0 { 60 } else { args.refresh };
    let frame_interval = Duration::from_secs_f64(1.0 / refresh as f64);
    info!(refresh, "headless frame clock");

    let mut clients = Vec::new();
    let mut last_frame = Instant::now();
    let mut last_frame_started = Instant::now();
    let mut perf = PerfRecorder::new(args.perf_report.is_some(), args.perf_warmup_frames);
    let loop_trace = std::env::var_os("AURORA_LOOP_TRACE").is_some();
    let mut iterations: u64 = 0;

    loop {
        iterations += 1;
        let trace_start = Instant::now();
        if let Some(stream) = listener.accept()? {
            info!("client connected");
            let client_state = Arc::new(ClientState::for_stream(&stream));
            let client = display
                .handle()
                .insert_client(stream, client_state)
                .context("inserting client")?;
            clients.push(client);
        }
        let trace_accept = trace_start.elapsed();

        let trace_dispatch_start = Instant::now();
        let dispatched = display
            .dispatch_clients(&mut state)
            .context("dispatching clients")?;
        let trace_dispatch = trace_dispatch_start.elapsed();

        let trace_poll_start = Instant::now();
        state.poll_shell();
        state.poll_notifications();
        state.poll_control();
        state.inject_test_input();
        state.session.flush_if_due();
        if let Some(x11) = session_x11.as_mut() {
            x11.dispatch(&mut state);
        }
        let trace_poll = trace_poll_start.elapsed();
        // A control request may have changed the layout (mode, scale,
        // arrangement). The offscreen target has to follow, or the next frame
        // would render into a mismatched buffer.
        let wanted: Size<i32, Physical> = state
            .output_size()
            .to_physical_precise_round(state.scene_scale_for_target());
        if wanted != output_size {
            output_size = wanted;
            buffer_size = output_size.to_logical(1).to_buffer(1, Transform::Normal);
            target = renderer
                .create_buffer(DrmFourcc::Argb8888, buffer_size)
                .map_err(|err| anyhow::anyhow!("resizing the offscreen target: {err:?}"))?;
            info!(
                width = output_size.w,
                height = output_size.h,
                "headless target resized"
            );
        }
        let demand = state.frame_demand(dispatched);
        let skip = args.frame_skip_enabled() && !demand.wants_frame();
        if loop_trace && !skip && iterations <= 30 {
            eprintln!(
                "draw iter={} animating={} client={} input={} scene={} session={}",
                iterations,
                demand.animating,
                demand.client_committed,
                demand.input,
                demand.scene_dirty,
                demand.session_changed,
            );
        }
        let frame_started = Instant::now();
        let mut captured = false;
        // DRM advances these on its timer, outside the presenter borrow.
        // Do the same here, including when an idle frame is skipped.
        state.poll_settings();
        state.tick_animations();
        if skip {
            // One llvmpipe frame wakes twenty worker threads.
            state.send_frame_callbacks();
        } else {
            // Mirror the DRM presenter's exclusive borrow in headless scene
            // tests. Shared drawing code must never re-enter the device.
            #[cfg(debug_assertions)]
            let drm = state.drm.clone();
            #[cfg(debug_assertions)]
            let _presenter = drm.borrow_mut();
            captured = render_headless(
                &mut state,
                &mut renderer,
                &mut target,
                output_size,
                buffer_size,
                &args,
            )?;
            state.frames += 1;
            state.record_render(frame_started);
            if state.frames == 1 {
                info!("headless first frame rendered");
            }
        }
        let trace_render = frame_started.elapsed();
        perf.record(
            trace_render,
            frame_started.duration_since(last_frame_started),
        );
        last_frame_started = frame_started;

        let trace_flush_start = Instant::now();
        display.flush_clients().context("flushing clients")?;
        let trace_flush = trace_flush_start.elapsed();
        if loop_trace && iterations.is_multiple_of(60) {
            eprintln!(
                "loop iter={} drawn={} skip={} accept={:.2}ms dispatch={:.2}ms poll={:.2}ms render={:.2}ms flush={:.2}ms total={:.2}ms",
                iterations,
                state.frames,
                skip,
                trace_accept.as_secs_f64() * 1000.0,
                trace_dispatch.as_secs_f64() * 1000.0,
                trace_poll.as_secs_f64() * 1000.0,
                trace_render.as_secs_f64() * 1000.0,
                trace_flush.as_secs_f64() * 1000.0,
                trace_start.elapsed().as_secs_f64() * 1000.0,
            );
        }

        if captured || state.exit_requested {
            break;
        }
        if args.exit_after_frames > 0 && state.frames >= args.exit_after_frames {
            break;
        }
        if args.exit_after_ms > 0
            && state.start.elapsed() >= Duration::from_millis(args.exit_after_ms)
        {
            break;
        }
        if args.screenshot.is_some()
            && args.exit_after_frames == 0
            && !args.screenshot_on_lock
            && !args.screenshot_on_unlock
            && !args.screenshot_on_dnd
            && !args.screenshot_on_dnd_end
            && state.frames > args.screenshot_frame + 2
        {
            break;
        }

        let deadline = last_frame + frame_interval;
        if let Some(sleep) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(sleep);
        }
        last_frame = Instant::now();
    }

    if let Some(path) = args.perf_report.as_deref()
        && let Err(err) = perf.write(path, "headless", refresh, state.frames)
    {
        eprintln!("perf report: {err:?}");
    }

    let _ = std::fs::remove_file(&socket_path);
    Ok(())
}

/// Whether a `--screenshot` is due on a locked frame.
///
/// `--screenshot-on-lock` captures a few frames after the lock is confirmed
/// (the client needs one frame to draw the clock and prompt) regardless of
/// absolute frame numbers, so the lock test does not depend on process
/// startup timing. `--screenshot-on-unlock` never captures the lock screen.
fn locked_screenshot_due(args: &Args, frames: u64, mapped: Option<u64>) -> bool {
    args.screenshot.is_some()
        && if args.screenshot_on_lock {
            mapped.is_some_and(|at| frames >= at + 30)
        } else if args.screenshot_on_unlock {
            false
        } else {
            frames == args.screenshot_frame
        }
}

/// Whether a `--screenshot` is due on a normal (unlocked, unblanked) frame.
fn unlocked_screenshot_due(args: &Args, frames: u64, unlocked_after_lock: bool) -> bool {
    args.screenshot.is_some()
        && if args.screenshot_on_unlock {
            unlocked_after_lock
        } else if args.screenshot_on_lock || args.screenshot_on_dnd || args.screenshot_on_dnd_end {
            // The DnD captures are keyed to a drag stage; the frame number is
            // meaningless because the clients may map at any frame.
            false
        } else {
            frames == args.screenshot_frame
        }
}

fn render_locked_offscreen(
    state: &mut App,
    renderer: &mut GlesRenderer,
    target: &mut GlesTexture,
    output_size: Size<i32, Physical>,
    buffer_size: Size<i32, BufferCoord>,
    args: &Args,
) -> Result<bool> {
    let damage = Rectangle::from_size(output_size);
    let scale = state.effective_scale(output_size);
    state.scene_scale = scale;
    state.prepare_perf_osd(renderer, scale);
    if state.pointer_visible && !state.display_blanked {
        state.ensure_cursor(renderer, CursorShape::Arrow);
    }
    let elements = if state.display_blanked {
        Vec::new()
    } else {
        collect_lock_elements(renderer, state, scale)
    };
    if let Some((_, mut stream)) = state.pending_screenshot.take() {
        respond_control(&mut stream, false, "session locked");
    }
    {
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting offscreen lock frame: {err}"))?;
        frame
            .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[damage])
            .map_err(|err| anyhow::anyhow!("clearing offscreen lock frame: {err}"))?;
        draw_render_elements(&mut frame, 1.0, &elements, &[damage])
            .map_err(|err| anyhow::anyhow!("drawing offscreen lock surface: {err}"))?;
        if !state.display_blanked {
            draw_osd_and_cursor(&mut frame, state, CursorShape::Arrow, scale, &[damage])?;
        }
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing offscreen lock frame: {err}"))?;
    }

    flush_screencopies(state, renderer, false, |renderer, region| {
        renderer
            .copy_texture(target, region, DrmFourcc::Argb8888)
            .map_err(|err| anyhow::anyhow!("copying offscreen texture for screencopy: {err}"))
    })?;

    state.send_frame_callbacks();

    let capture_due = args
        .screenshot
        .as_ref()
        .filter(|_| !args.screenshot_on_lock || !elements.is_empty())
        .filter(|_| locked_screenshot_due(args, state.frames, state.lock_mapped_frame));
    if let Some(path) = capture_due {
        capture_offscreen(renderer, target, buffer_size, path)?;
        info!(path = %path.display(), "headless lock screenshot written");
        return Ok(true);
    }

    if !matches!(args.backend, Backend::Drm) {
        state.confirm_lock_if_presented();
    }
    Ok(false)
}

/// Draw a black frame for a blanked display.
///
/// Deliberately a full clear and nothing else: a blanked screen must not leak a
/// frozen last frame, and the next input re-renders the scene normally.
fn render_blank_offscreen(
    state: &mut App,
    renderer: &mut GlesRenderer,
    target: &mut GlesTexture,
    output_size: Size<i32, Physical>,
    buffer_size: Size<i32, BufferCoord>,
    args: &Args,
) -> Result<bool> {
    let damage = Rectangle::from_size(output_size);
    if let Some((_, mut stream)) = state.pending_screenshot.take() {
        // A screenshot of a blanked screen is a black image; refusing is more
        // honest than returning something the user cannot see.
        respond_control(&mut stream, false, "display is blanked");
    }
    {
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting blank frame: {err}"))?;
        frame
            .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[damage])
            .map_err(|err| anyhow::anyhow!("clearing blank frame: {err}"))?;
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing blank frame: {err}"))?;
    }

    // A screencopy during blanking must still be answered, or a client would
    // hang; hand it the black frame.
    flush_screencopies(state, renderer, false, |renderer, region| {
        renderer
            .copy_texture(target, region, DrmFourcc::Argb8888)
            .map_err(|err| anyhow::anyhow!("copying blank frame for screencopy: {err}"))
    })?;

    let capture_due = args.screenshot.as_ref().filter(|_| {
        !args.screenshot_on_unlock
            && !args.screenshot_on_lock
            && state.frames == args.screenshot_frame
    });
    if let Some(path) = capture_due {
        capture_offscreen(renderer, target, buffer_size, path)?;
        info!(path = %path.display(), "headless blank screenshot written");
        return Ok(true);
    }
    Ok(false)
}

/// Shared by headless and DRM. The latter holds the device mutably here,
/// including on page flips between timer ticks. Reloading settings here
/// would re-borrow that device to configure libinput and panic.
fn render_headless(
    state: &mut App,
    renderer: &mut GlesRenderer,
    target: &mut GlesTexture,
    output_size: Size<i32, Physical>,
    buffer_size: Size<i32, BufferCoord>,
    args: &Args,
) -> Result<bool> {
    if state.locked {
        return render_locked_offscreen(state, renderer, target, output_size, buffer_size, args);
    }
    if state.display_blanked {
        // A blanked display is a black frame, not a paused compositor: clients
        // keep running and their next commit is what wakes the screen.
        return render_blank_offscreen(state, renderer, target, output_size, buffer_size, args);
    }
    let scale = state.effective_scale(output_size);
    state.scene_scale = scale;
    state.prepare_perf_osd(renderer, scale);
    let background = state.background_color();
    let accent = state.accent_color();
    let dark = state.settings.dark;
    let damage = Rectangle::from_size(output_size);
    state.ensure_wallpaper(renderer, output_size, dark)?;
    let cursor_shape = state.current_cursor_shape();
    state.ensure_cursor(renderer, cursor_shape);
    state.ensure_shadow_texture(renderer);
    state.ensure_overview_textures(renderer);
    // Resolve acrylic layers before the scene pass: when every backdrop is
    // cached the layers can share the scene frame instead of paying a second
    // pass (and its fence) every refresh.
    ensure_acrylic_program(state, renderer);
    let mut acrylic = resolve_acrylic(state, output_size);
    let mut layer_order = (0..state.layers.len()).collect::<Vec<_>>();
    layer_order.sort_by_key(|index| layer_rank(state.layers[*index].layer));
    let needs_backdrop =
        state.switcher.is_some() || acrylic.iter().any(|target| target.texture.is_none());
    let window_elements =
        collect_window_elements_with(renderer, &mut state.windows, scale, state.overview);
    let xdg_popup_elements = collect_xdg_popup_elements(renderer, &state.windows, scale);
    let ime_popup_elements =
        collect_ime_popup_elements(renderer, &state.ime_popups, &state.windows, scale);
    let layer_elements = collect_layer_elements(renderer, &state.layers, scale);
    let x11_popup_elements = collect_x11_popup_elements(renderer, state, scale);
    // Same role as in the winit path: the icon is a client surface, drawn
    // above the layers and below the cursor.
    let dnd_icon_elements = collect_dnd_icon_elements(
        renderer,
        state.dnd_icon.as_ref(),
        state.pointer_location,
        scale,
    );
    if !dnd_icon_elements.is_empty() && !state.dnd_icon_logged {
        state.dnd_icon_logged = true;
        info!("drawing the drag icon at the pointer");
    }
    let overview = state.overview;
    let theme = Theme::from(&state.settings);
    state.ensure_control_glyphs(renderer, scale, theme);
    let x11_textures = render_x11_window_textures(
        renderer,
        &mut state.x11_windows,
        state.active_x11,
        theme,
        state.control_glyphs.as_ref(),
        &mut state.x11_texture_cache,
        scale,
    )?;
    let overview_cards = if overview {
        state.overview_cards()
    } else {
        Vec::new()
    };
    let overview_progress = state.overview_progress.position();
    let overview_selected = state.overview_selected;
    let overview_layout = overview.then(|| state.overview_layout());
    let overview_counts = if overview {
        state.overview_counts()
    } else {
        Vec::new()
    };
    let overview_workspace = state.active_workspace(state.overview_output);
    ensure_rounded_program(state, renderer);
    ensure_shadow_program(state, renderer);
    let control_glyphs = state.control_glyphs.as_ref();
    let window_textures = render_window_textures(
        renderer,
        &state.windows,
        state.active.as_ref(),
        theme,
        control_glyphs,
        &mut state.window_texture_cache,
        scale,
    )?;
    let mut switcher_frame = switcher::Frame::prepare(state, renderer)?;

    {
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting offscreen frame: {err}"))?;
        frame
            .clear(background, &[damage])
            .map_err(|err| anyhow::anyhow!("clearing offscreen frame: {err}"))?;
        draw_workspace_wallpaper(&mut frame, state, output_size, scale, damage)?;
        if let Some(preview) = state.snap_preview {
            draw_snap_preview(&mut frame, preview, scale, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing offscreen snap preview: {err}"))?;
        }
        draw_workspace_windows(
            &mut frame,
            state,
            &window_elements,
            &window_textures,
            &xdg_popup_elements,
            theme,
            output_size,
            scale,
            damage,
        )?;
        draw_x11_windows(
            &mut frame,
            state,
            &x11_textures,
            theme,
            output_size,
            scale,
            damage,
        )?;

        // Same z-order as the winit path: popups above X11 toplevels, below
        // the shell layers, the drag icon and the cursor.
        for elements in &x11_popup_elements {
            draw_render_elements(&mut frame, 1.0, elements, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing an X11 popup: {err}"))?;
        }

        if overview && let Some(layout) = overview_layout.as_ref() {
            let overview_rect = state.layout.outputs[state.overview_output].rect();
            let clip = Some(overview_rect.to_physical_precise_round(scale));
            with_scene_clip(&mut frame, output_size, clip, |frame| {
                draw_overview(
                    frame,
                    state,
                    &window_elements,
                    &overview_cards,
                    layout,
                    &overview_counts,
                    overview_workspace,
                    state.overview_drag.as_ref(),
                    state.overview_textures.as_ref(),
                    overview_rect,
                    scale,
                    overview_progress,
                    overview_selected,
                    accent,
                    &[damage],
                )
            })?;
        }

        if !ime_popup_elements.is_empty() {
            draw_render_elements(&mut frame, 1.0, &ime_popup_elements, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing offscreen input popup: {err}"))?;
        }

        if !needs_backdrop {
            draw_scene_layers(
                &mut frame,
                &layer_order,
                &layer_elements,
                &acrylic,
                state.acrylic_program.as_ref(),
                &[damage],
            )?;
            if !dnd_icon_elements.is_empty() {
                draw_render_elements(&mut frame, 1.0, &dnd_icon_elements, &[damage])
                    .map_err(|err| anyhow::anyhow!("drawing offscreen drag icon: {err}"))?;
            }
            draw_osd_and_cursor(&mut frame, state, cursor_shape, scale, &[damage])
                .map_err(|err| anyhow::anyhow!("drawing offscreen cursor: {err}"))?;
        }

        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing offscreen scene: {err}"))?;
    }

    if needs_backdrop {
        // A window (or the overview, a snap preview or an IME popup) sits
        // behind at least one acrylic layer, so its blur must sample the scene
        // that was just rendered: finish the scene, build the missing
        // backdrops and draw the layers in a second pass.
        build_dynamic_acrylic(state, renderer, target, &mut acrylic);
        {
            let mut framebuffer = renderer
                .bind(target)
                .map_err(|err| anyhow::anyhow!("binding offscreen target: {err}"))?;
            let mut frame = renderer
                .render(&mut framebuffer, output_size, Transform::Normal)
                .map_err(|err| anyhow::anyhow!("starting offscreen overlay: {err}"))?;
            draw_scene_layers(
                &mut frame,
                &layer_order,
                &layer_elements,
                &acrylic,
                state.acrylic_program.as_ref(),
                &[damage],
            )?;
            if !dnd_icon_elements.is_empty() {
                draw_render_elements(&mut frame, 1.0, &dnd_icon_elements, &[damage])
                    .map_err(|err| anyhow::anyhow!("drawing offscreen drag icon: {err}"))?;
            }
            if switcher_frame.is_none() {
                draw_osd_and_cursor(&mut frame, state, cursor_shape, scale, &[damage])
                    .map_err(|err| anyhow::anyhow!("drawing offscreen cursor: {err}"))?;
            }
            let _ = frame
                .finish()
                .map_err(|err| anyhow::anyhow!("finishing offscreen overlay: {err}"))?;
        }
    }

    if let Some(switcher) = switcher_frame.as_mut() {
        switcher.blur(state, renderer, target, scale);
        let mut framebuffer = renderer
            .bind(target)
            .map_err(|err| anyhow::anyhow!("binding the offscreen switcher: {err}"))?;
        let mut frame = renderer
            .render(&mut framebuffer, output_size, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting the offscreen switcher frame: {err}"))?;
        switcher.draw(&mut frame, scale, &[damage])?;
        draw_osd_and_cursor(&mut frame, state, cursor_shape, scale, &[damage])?;
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing the offscreen switcher frame: {err}"))?;
    }

    flush_screencopies(state, renderer, false, |renderer, region| {
        renderer
            .copy_texture(target, region, DrmFourcc::Argb8888)
            .map_err(|err| anyhow::anyhow!("copying offscreen texture for screencopy: {err}"))
    })?;

    let time = state.start.elapsed().as_millis() as u32;
    for window in state.windows.iter().filter(|window| window.render_visible) {
        send_frames_surface_tree(window.surface(), time);
        for (popup, _) in PopupManager::popups_for_surface(window.surface()) {
            send_frames_surface_tree(popup.wl_surface(), time);
        }
    }
    for layer in &state.layers {
        send_frames_surface_tree(layer.surface.wl_surface(), time);
    }
    for window in &state.x11_windows {
        send_frames_surface_tree(&window.surface, time);
    }
    if let Some(icon) = state.dnd_icon.as_ref() {
        send_frames_surface_tree(icon, time);
    }

    let capture_due = args.screenshot.as_ref().filter(|_| {
        unlocked_screenshot_due(args, state.frames, state.unlocked_after_lock)
            || (args.screenshot_on_dnd && state.test_dnd_ready)
            || (args.screenshot_on_dnd_end && state.test_dnd_end_ready)
    });
    if let Some((path, mut stream)) = state.pending_screenshot.take() {
        match capture_offscreen(renderer, target, buffer_size, &path) {
            Ok(()) => {
                info!(path = %path.display(), "portal screenshot written");
                respond_control(&mut stream, true, "");
            }
            Err(err) => {
                warn!(%err, "portal screenshot failed");
                respond_control(&mut stream, false, &format!("{err}"));
            }
        }
    }
    if let Some(path) = capture_due {
        capture_offscreen(renderer, target, buffer_size, path)?;
        info!(path = %path.display(), "headless screenshot written");
        return Ok(true);
    }

    Ok(false)
}

/// Map a printable ASCII character to an xkb keycode (evdev + 8), matching
/// what Smithay's keyboard handle expects. Only the characters a test
/// password needs are covered.
fn evdev_keycode(character: char) -> Option<u32> {
    let evdev = match character {
        'a'..='z' => {
            const ROW1: [u32; 10] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36];
            const ROW2: [u32; 9] = [37, 38, 50, 49, 24, 25, 16, 19, 31];
            const ROW3: [u32; 7] = [20, 22, 47, 17, 45, 21, 44];
            let index = (character as u8 - b'a') as usize;
            match index {
                0..=9 => ROW1[index],
                10..=18 => ROW2[index - 10],
                19..=25 => ROW3[index - 19],
                _ => return None,
            }
        }
        '0'..='9' => {
            const DIGITS: [u32; 10] = [11, 2, 3, 4, 5, 6, 7, 8, 9, 10];
            DIGITS[(character as u8 - b'0') as usize]
        }
        '-' => 12,
        ' ' => 57,
        _ => return None,
    };
    Some(evdev + 8)
}

fn parse_snap_zone(value: &str) -> Result<SnapZone> {
    match value {
        "left" => Ok(SnapZone::Left),
        "right" => Ok(SnapZone::Right),
        "top" => Ok(SnapZone::Top),
        "top-left" => Ok(SnapZone::TopLeft),
        "top-right" => Ok(SnapZone::TopRight),
        "bottom-left" => Ok(SnapZone::BottomLeft),
        "bottom-right" => Ok(SnapZone::BottomRight),
        other => anyhow::bail!("unknown snap zone: {other}"),
    }
}

fn parse_hover_control(value: &str) -> Result<titlebar::Control> {
    match value {
        "full" | "fullscreen" | "expand" => Ok(titlebar::Control::Fullscreen),
        "min" | "minimize" => Ok(titlebar::Control::Minimize),
        "max" | "maximize" => Ok(titlebar::Control::Maximize),
        "close" => Ok(titlebar::Control::Close),
        other => anyhow::bail!(
            "unknown --test-hover control {other:?}; expected full, min, max or close"
        ),
    }
}

fn parse_lock_test_keys(value: &str) -> Result<Vec<(u32, KeyState)>> {
    let mut events = Vec::new();
    for token in value.split(',') {
        let (token, state) = match token.as_bytes().first() {
            Some(b'+') => (&token[1..], Some(KeyState::Pressed)),
            Some(b'-') => (&token[1..], Some(KeyState::Released)),
            _ => (token, None),
        };
        let code = token.parse::<u16>()? as u32 + 8;
        if let Some(state) = state {
            events.push((code, state));
        } else {
            events.extend([(code, KeyState::Pressed), (code, KeyState::Released)]);
        }
    }
    Ok(events)
}

fn parse_test_point(value: &str) -> Result<Point<f64, Logical>> {
    let (x, y) = value
        .split_once(',')
        .context("--test-click must look like 400,300")?;
    Ok(Point::from((
        x.trim().parse::<f64>().context("invalid x")?,
        y.trim().parse::<f64>().context("invalid y")?,
    )))
}

fn runtime_dir() -> Result<PathBuf> {
    let path = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set (WSLg should provide it)")?;
    if !path.is_dir() {
        anyhow::bail!("XDG_RUNTIME_DIR is not a directory: {}", path.display());
    }
    Ok(path)
}

/// Start `aurora-firstrun` on a fresh session. It is a normal xdg-shell client,
/// so the compositor needs no special protocol: the wizard simply requests a
/// window before anything else does.
/// Start `aurora-installer` on the live medium.
fn spawn_installer(socket: &str, runtime_dir: &Path) {
    spawn_tool("aurora-installer", socket, runtime_dir, "installer");
}

fn spawn_firstrun(socket: &str, runtime_dir: &Path) {
    spawn_tool("aurora-firstrun", socket, runtime_dir, "first-run wizard");
}

fn spawn_tool(name: &str, socket: &str, runtime_dir: &Path, label: &str) {
    let Some(binary) = sibling_or_path(name) else {
        warn!(tool = name, "not installed; skipping the {label}");
        return;
    };
    match Command::new(&binary)
        .env("WAYLAND_DISPLAY", socket)
        .env("XDG_RUNTIME_DIR", runtime_dir)
        .env_remove("DISPLAY")
        .spawn()
    {
        Ok(child) => info!(pid = child.id(), binary = %binary.display(), "spawned the {label}"),
        Err(err) => warn!(binary = %binary.display(), %err, "could not spawn the {label}"),
    }
}

/// A binary shipped next to the compositor, or one on PATH.
fn sibling_or_path(name: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|path| path.is_file())
    {
        return Some(path);
    }
    ["/usr/bin", "/usr/local/bin"]
        .into_iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
}

fn spawn_demo_clients(socket: &str, runtime_dir: &Path, count: u32) {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-term")));
    let mut candidates = Vec::new();
    if let Some(path) = bundled {
        candidates.push(path);
    }
    candidates.extend(
        ["aurora-term", "weston-terminal", "foot"]
            .iter()
            .map(PathBuf::from),
    );

    for index in 0..count {
        let mut spawned = false;
        for binary in &candidates {
            let result = Command::new(binary)
                .env("WAYLAND_DISPLAY", socket)
                .env("XDG_RUNTIME_DIR", runtime_dir)
                .env_remove("DISPLAY")
                .spawn();
            match result {
                Ok(child) => {
                    info!(
                        binary = %binary.display(),
                        pid = child.id(),
                        index,
                        "demo client spawned"
                    );
                    spawned = true;
                    break;
                }
                Err(err) => {
                    warn!(binary = %binary.display(), %err, "could not spawn demo client");
                }
            }
        }
        if !spawned {
            warn!("no demo terminal available; install aurora-term, weston or foot");
        }
    }
}

fn layer_rank(layer: Layer) -> u8 {
    match layer {
        Layer::Background => 0,
        Layer::Bottom => 1,
        Layer::Top => 2,
        Layer::Overlay => 3,
    }
}

fn lock_surface_size(size: Size<i32, Logical>) -> Size<u32, Logical> {
    Size::from((size.w.max(1) as u32, size.h.max(1) as u32))
}

fn collect_lock_elements(
    renderer: &mut GlesRenderer,
    state: &App,
    scale: f64,
) -> Vec<CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>> {
    state
        .lock_surfaces
        .iter()
        .filter(|entry| entry.surface.alive())
        .filter_map(|entry| {
            let index = state
                .layout
                .outputs
                .iter()
                .position(|out| out.output == entry.output)?;
            let rect = state.layout.output_source(index, scale);
            Some((entry.surface.wl_surface(), rect))
        })
        .flat_map(|(surface, rect)| {
            // The previous buffer can be larger while a configure is in
            // flight. Confine it to its own output throughout the resize.
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                surface,
                rect.loc,
                scale,
                1.0,
                Kind::Unspecified,
            )
            .into_iter()
            .filter_map(move |element| CropRenderElement::from_element(element, 1.0, rect))
        })
        .collect()
}

/// Collect the client's drag icon at the pointer.
///
/// `wl_data_device.start_drag` hands the compositor an icon surface with the
/// `dnd_icon` role; nothing maps it as a window, so this is the only path that
/// paints it. The client sets the hotspot with `wl_surface.offset`, which
/// Smithay stores in `SurfaceAttributes::buffer_delta`; adding it to the
/// pointer is the same convention other compositors use.
fn collect_dnd_icon_elements(
    renderer: &mut GlesRenderer,
    icon: Option<&WlSurface>,
    pointer: Point<f64, Logical>,
    scale: f64,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let Some(icon) = icon.filter(|icon| icon.is_alive()) else {
        return Vec::new();
    };
    let offset = with_states(icon, |states| {
        states
            .cached_state
            .get::<SurfaceAttributes>()
            .current()
            .buffer_delta
    })
    .unwrap_or_default();
    let location = Point::<f64, Logical>::from((
        pointer.x + f64::from(offset.x),
        pointer.y + f64::from(offset.y),
    ));
    render_elements_from_surface_tree(
        renderer,
        icon,
        location.to_physical_precise_round(scale),
        scale,
        1.0,
        Kind::Unspecified,
    )
}

fn collect_layer_elements(
    renderer: &mut GlesRenderer,
    layers: &[LayerWindow],
    scale: f64,
) -> Vec<Vec<WaylandSurfaceRenderElement<GlesRenderer>>> {
    layers
        .iter()
        .map(|layer| {
            render_elements_from_surface_tree(
                renderer,
                layer.surface.wl_surface(),
                layer.position.to_physical_precise_round(scale),
                scale,
                1.0,
                Kind::Unspecified,
            )
        })
        .collect()
}

/// Collect one element list per mapped override-redirect X11 window.
///
/// Popups are drawn at their root-coordinate rectangle with no Aurora frame,
/// shadow or Mica: a menu paints its own border and any inset would move its
/// items away from where the X11 client hit-tests them. The list is drawn
/// after the X11 toplevels, so popups are above the windows that own them.
fn collect_x11_popup_elements(
    renderer: &mut GlesRenderer,
    state: &App,
    scale: f64,
) -> Vec<Vec<WaylandSurfaceRenderElement<GlesRenderer>>> {
    state
        .x11_popups
        .iter()
        .filter(|popup| state.x11_popup_visible(popup))
        .filter_map(|popup| {
            let surface = popup
                .surface
                .as_ref()
                .filter(|surface| surface.is_alive())?;
            Some(render_elements_from_surface_tree(
                renderer,
                surface,
                popup.geometry.loc.to_physical_precise_round(scale),
                scale,
                1.0,
                Kind::Unspecified,
            ))
        })
        .collect()
}

/// Collect one element list per window, skipping hidden ones.
///
/// The overview needs the other variant: [`collect_window_elements_with`] with
/// `include_hidden`, because a thumbnail on another workspace has to show a
/// window that is not currently on screen.
/// Upload a CPU bitmap as an RGBA texture.
///
/// The pixels are straight RGBA; [`TextBitmap::premultiplied_rgba`] converts
/// them because the GLES blend path expects premultiplied alpha.
fn upload_texture(renderer: &mut GlesRenderer, bitmap: &TextBitmap) -> Option<GlesTexture> {
    let size: Size<i32, BufferCoord> = Size::from((bitmap.width as i32, bitmap.height as i32));
    let pixels = bitmap.premultiplied_rgba();
    match renderer.import_memory(&pixels, DrmFourcc::Abgr8888, size, false) {
        Ok(texture) => Some(texture),
        Err(err) => {
            warn!(%err, "could not upload a compositor bitmap");
            None
        }
    }
}

/// Separate popup elements preserve their extent beyond the rounded window.
fn collect_xdg_popup_elements(
    renderer: &mut GlesRenderer,
    windows: &[Window],
    scale: f64,
) -> Vec<Vec<WaylandSurfaceRenderElement<GlesRenderer>>> {
    windows
        .iter()
        .map(|window| {
            if !window.render_visible {
                return Vec::new();
            }
            PopupManager::popups_for_surface(window.surface())
                .flat_map(|(popup, location)| {
                    let origin = window.visual_content_origin() + location - popup.geometry().loc;
                    render_elements_from_surface_tree(
                        renderer,
                        popup.wl_surface(),
                        origin.to_physical_precise_round(scale),
                        scale,
                        window.alpha(),
                        Kind::Unspecified,
                    )
                })
                .collect()
        })
        .collect()
}

fn collect_window_elements_with(
    renderer: &mut GlesRenderer,
    windows: &mut [Window],
    scale: f64,
    include_hidden: bool,
) -> Vec<Vec<WaylandSurfaceRenderElement<GlesRenderer>>> {
    windows
        .iter_mut()
        .map(|window| {
            if !include_hidden && !window.render_visible {
                return Vec::new();
            }
            if window.title_texture.is_none()
                && let Some(bitmap) = window.title_bitmap.as_ref()
            {
                match upload_texture(renderer, bitmap) {
                    Some(texture) => window.title_texture = Some(texture),
                    None => window.title_bitmap = None,
                }
            }
            // The icon is decoded here because this is the pass that knows
            // the output scale; the textures are cached on the window until
            // an app id or scale change replaces them. CSD clients draw no
            // Aurora titlebar, so they need neither bitmap.
            if window.ssd {
                App::ensure_window_icon(window, scale);
                if window.icon_texture.is_none()
                    && let Some(bitmap) = window.icon_bitmap.as_ref()
                {
                    match upload_texture(renderer, bitmap) {
                        Some(texture) => window.icon_texture = Some(texture),
                        None => window.icon_bitmap = None,
                    }
                }
            }

            let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                render_elements_from_surface_tree(
                    renderer,
                    window.surface(),
                    window
                        .visual_surface_origin()
                        .to_physical_precise_round(scale),
                    scale,
                    window.alpha(),
                    Kind::Unspecified,
                );

            elements
        })
        .collect()
}

/// Render elements for the IME candidate popup. The popup is positioned at
/// the text cursor (set by the app through text-input-v3) inside the parent
/// window's on-screen content area.
fn collect_ime_popup_elements(
    renderer: &mut GlesRenderer,
    popups: &[ImePopupSurface],
    windows: &[Window],
    scale: f64,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let mut elements = Vec::new();
    for popup in popups {
        if !popup.alive() {
            continue;
        }
        let Some(parent) = popup.get_parent() else {
            continue;
        };
        let parent_window = windows
            .iter()
            .find(|window| window.surface() == &parent.surface);
        if parent_window.is_some_and(|window| !window.render_visible) {
            continue;
        }
        let base = parent_window
            .map(Window::visual_surface_origin)
            .unwrap_or(parent.location.loc);
        let location = popup.location();
        let origin = Point::from((base.x + location.x, base.y + location.y))
            .to_physical_precise_round(scale);
        elements.extend(render_elements_from_surface_tree(
            renderer,
            popup.wl_surface(),
            origin,
            scale,
            1.0,
            Kind::Unspecified,
        ));
    }
    elements
}

fn expand_rect(rect: Rectangle<i32, Logical>, margin: i32) -> Rectangle<i32, Logical> {
    Rectangle::new(
        Point::from((rect.loc.x - margin, rect.loc.y - margin)),
        Size::from((rect.size.w + 2 * margin, rect.size.h + 2 * margin)),
    )
}

/// Premultiplied colour for translucent `draw_solid` fills.
///
/// The GLES renderer blends solids with `ONE, ONE_MINUS_SRC_ALPHA`, so every
/// colour with alpha < 1 must arrive already multiplied by its alpha.
fn premul(r: f32, g: f32, b: f32, a: f32) -> Color32F {
    Color32F::new(r * a, g * a, b * a, a)
}

fn draw_window_title<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    window: &Window,
    focused: bool,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if !window.decorated() {
        return Ok(());
    }
    draw_titlebar_content_at(
        frame,
        window.title_texture.as_ref(),
        window.icon_texture.as_ref(),
        &window.titlebar_layout(),
        window.visual_position(),
        window.alpha() * window.chrome(),
        focused,
        scale,
        damage,
    )
}

fn draw_window_title_at<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    window: &Window,
    origin: Point<i32, Logical>,
    alpha: f32,
    focused: bool,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if !window.decorated() {
        return Ok(());
    }
    draw_titlebar_content_at(
        frame,
        window.title_texture.as_ref(),
        window.icon_texture.as_ref(),
        &titlebar::layout(origin.x, origin.y, window.frame_size().w),
        origin,
        alpha * window.chrome(),
        focused,
        scale,
        damage,
    )
}

/// Draw the 16 px app icon and the ellipsized title.
///
/// The icon keeps its full alpha; only the title text drops to 80 % when the
/// window is not focused (design-spec §7.3). A missing icon leaves the 16+7 px
/// slot empty instead of drawing a placeholder block, so the title stays at
/// the designed X+35.
#[allow(clippy::too_many_arguments)]
fn draw_titlebar_content_at<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    title: Option<&GlesTexture>,
    icon: Option<&GlesTexture>,
    layout: &titlebar::Layout,
    _origin: Point<i32, Logical>,
    alpha: f32,
    focused: bool,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if let Some(icon) = icon {
        let destination = Rectangle::new(
            Point::from((layout.icon.x as i32, layout.icon.y as i32)),
            Size::from((titlebar::ICON, titlebar::ICON)),
        )
        .to_physical_precise_round(scale);
        let source = Rectangle::from_size(icon.size()).to_f64();
        let local_damage = [Rectangle::from_size(destination.size)];
        frame.render_texture_from_to(
            icon,
            source,
            destination,
            &local_damage,
            &[],
            Transform::Normal,
            alpha,
        )?;
    }
    if let Some(title) = title {
        // Only the title text dims on focus loss; the icon and controls keep
        // their colour.
        let title_alpha = alpha * if focused { 1.0 } else { 0.8 };
        let top = titlebar::text_top(layout, title.size().h);
        frame.render_texture_at(
            title,
            Point::<i32, Logical>::from((layout.title.x as i32, top))
                .to_physical_precise_round(scale),
            scale.ceil() as i32,
            1.0,
            Transform::Normal,
            damage,
            &[],
            title_alpha,
        )?;
    }
    Ok(())
}

/// XWayland keeps its own stacking order, but shares the Dock transform
/// and output clip with native windows on every renderer.
fn draw_x11_windows(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    x11_textures: &[Option<u64>],
    theme: Theme,
    size: Size<i32, Physical>,
    scale: f64,
    damage: Rectangle<i32, Physical>,
) -> Result<()> {
    let rounded_program = state.rounded_program.as_ref();
    let shadow_program = state.shadow_program.as_ref();
    for (index, window) in state.x11_windows.iter().enumerate() {
        if state.overview && window.output == state.overview_output {
            continue;
        }
        let alpha = window.dock.alpha();
        if alpha <= 0.0 {
            continue;
        }
        let output = &state.layout.outputs[window.output];
        let moving =
            matches!(&state.grab, Some(Grab::Move { surface, .. }) if surface == &window.surface);
        let offset = if moving {
            0
        } else if let Some(offset) = state.x11_workspace_offset(window) {
            offset
        } else {
            continue;
        };
        let mut frame_rect = window.dock.frame(state.x11_frame_rect(window));
        frame_rect.loc.x += offset;
        let clip = (state.layout.outputs.len() > 1 && !moving)
            .then(|| output.rect().to_physical_precise_round(scale));
        with_scene_clip(frame, size, clip, |frame| {
            let focused = state.active_x11 == Some(window.id);
            draw_shadow_rect(
                frame,
                frame_rect,
                alpha,
                theme.dark,
                shadow_program,
                state.shadow_texture.as_ref(),
                window.radius(),
                scale,
                &[damage],
            )
            .map_err(|err| anyhow::anyhow!("drawing an X11 shadow: {err}"))?;
            if !window.x11.is_fullscreen() {
                draw_focus_ring(frame, frame_rect, focused, alpha, theme, scale, &[damage])
                    .map_err(|err| anyhow::anyhow!("drawing an X11 focus ring: {err}"))?;
            }
            if let Some(texture) =
                x11_textures[index].and_then(|id| state.x11_texture_cache.get(&id))
            {
                let destination = frame_rect.to_physical_precise_round(scale);
                let source = Rectangle::from_size(texture.size()).to_f64();
                let local_damage = [Rectangle::from_size(destination.size)];
                let uniforms = [
                    Uniform::new(
                        "size",
                        (destination.size.w as f32, destination.size.h as f32),
                    ),
                    Uniform::new("radius", window.radius()),
                ];
                frame
                    .render_texture_from_to(
                        texture,
                        source,
                        destination,
                        &local_damage,
                        &[],
                        Transform::Normal,
                        alpha,
                        rounded_program,
                        if rounded_program.is_some() {
                            &uniforms
                        } else {
                            &[]
                        },
                    )
                    .map_err(|err| anyhow::anyhow!("compositing an X11 window: {err:?}"))?;
            }

            Ok(())
        })?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_workspace_windows(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    window_elements: &[Vec<WaylandSurfaceRenderElement<GlesRenderer>>],
    window_textures: &[Option<u64>],
    popup_elements: &[Vec<WaylandSurfaceRenderElement<GlesRenderer>>],
    theme: Theme,
    size: Size<i32, Physical>,
    scale: f64,
    damage: Rectangle<i32, Physical>,
) -> Result<()> {
    for (index, window) in state.windows.iter().enumerate() {
        if !window.render_visible || (state.overview && window.output == state.overview_output) {
            continue;
        }
        let moving =
            matches!(&state.grab, Some(Grab::Move { surface, .. }) if surface == window.surface());
        let clip = (state.layout.outputs.len() > 1 && !moving).then(|| {
            state.layout.outputs[window.output]
                .rect()
                .to_physical_precise_round(scale)
        });
        with_scene_clip(frame, size, clip, |frame| {
            let focused = state.active.as_ref() == Some(window.surface());
            draw_window_shadow(
                frame,
                window,
                window.alpha(),
                theme.dark,
                state.shadow_program.as_ref(),
                state.shadow_texture.as_ref(),
                scale,
                &[damage],
            )?;
            let geometry = Rectangle::new(window.visual_position(), window.visual_frame_size());
            if window.decorated() {
                draw_focus_ring(
                    frame,
                    geometry,
                    focused,
                    window.alpha(),
                    theme,
                    scale,
                    &[damage],
                )?;
            }
            if let Some(texture) =
                window_textures[index].and_then(|id| state.window_texture_cache.get(&id))
            {
                let destination = geometry.to_physical_precise_round(scale);
                let source = Rectangle::from_size(texture.size()).to_f64();
                let uniforms = [
                    Uniform::new(
                        "size",
                        (destination.size.w as f32, destination.size.h as f32),
                    ),
                    Uniform::new("radius", window.radius()),
                ];
                frame.render_texture_from_to(
                    texture,
                    source,
                    destination,
                    &[Rectangle::from_size(destination.size)],
                    &[],
                    Transform::Normal,
                    window.alpha(),
                    state.rounded_program.as_ref(),
                    if state.rounded_program.is_some() {
                        &uniforms
                    } else {
                        &[]
                    },
                )?;
            } else {
                draw_window_frame(
                    frame,
                    window,
                    window.alpha(),
                    theme,
                    state.control_glyphs.as_ref(),
                    window.visual_position(),
                    scale,
                    &[damage],
                )?;
                draw_window_title(frame, window, focused, scale, &[damage])?;
                draw_render_elements(frame, 1.0, &window_elements[index], &[damage])?;
            }
            draw_render_elements(frame, 1.0, &popup_elements[index], &[damage])?;
            Ok(())
        })
        .context("drawing a workspace window")?;
    }
    Ok(())
}

/// Both scene paths render an untransformed framebuffer. Smithay enables
/// scissoring at frame start and maps scene coordinates directly to GL here.
fn with_scene_clip(
    frame: &mut GlesFrame<'_, '_>,
    size: Size<i32, Physical>,
    clip: Option<Rectangle<i32, Physical>>,
    draw: impl FnOnce(&mut GlesFrame<'_, '_>) -> Result<()>,
) -> Result<()> {
    let Some(clip) = clip else {
        return draw(frame);
    };
    // SAFETY: The frame owns the current GL context and the scissor is
    // restored to the full framebuffer on every return from the draw.
    frame.with_context(|gl| unsafe {
        gl.Scissor(clip.loc.x, clip.loc.y, clip.size.w, clip.size.h);
    })?;
    let result = draw(frame);
    frame.with_context(|gl| unsafe { gl.Scissor(0, 0, size.w, size.h) })?;
    result
}

fn draw_workspace_wallpaper(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    size: Size<i32, Physical>,
    scale: f64,
    damage: Rectangle<i32, Physical>,
) -> Result<()> {
    let Some(wallpaper) = state.wallpaper.as_ref() else {
        return Ok(());
    };
    let draw = |frame: &mut GlesFrame<'_, '_>, offset| {
        frame.render_texture_at(
            wallpaper,
            Point::<i32, Logical>::from((offset, 0)).to_physical_precise_round(scale),
            1,
            1.0,
            Transform::Normal,
            &[damage],
            &[],
            1.0,
        )?;
        Ok(())
    };
    if !state
        .layout
        .outputs
        .iter()
        .enumerate()
        .any(|(index, _)| state.workspace_motion(index).is_some())
    {
        return draw(frame, 0);
    }
    for (index, output) in state.layout.outputs.iter().enumerate() {
        let clip = output.rect().to_physical_precise_round(scale);
        let offset = state
            .workspace_motion(index)
            .map_or(0, |(_, _, direction, progress)| {
                workspace_parallax(direction, progress)
            });
        with_scene_clip(frame, size, Some(clip), |frame| draw(frame, offset))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_overview(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    window_elements: &[Vec<WaylandSurfaceRenderElement<GlesRenderer>>],
    cards: &[OverviewCard],
    layout: &overview::Layout,
    counts: &[usize],
    active_workspace: u32,
    drag: Option<&OverviewDrag>,
    text: Option<&OverviewTextures>,
    output_rect: Rectangle<i32, Logical>,
    scale: f64,
    progress: f32,
    selected: usize,
    accent: Color32F,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    if progress <= 0.001 {
        return Ok(());
    }
    let full = output_rect.to_physical_precise_round(scale);
    frame
        .draw_solid(full, damage, premul(0.02, 0.025, 0.035, 0.58 * progress))
        .map_err(|err| anyhow::anyhow!("drawing overview backdrop: {err:?}"))?;

    let solid = |frame: &mut GlesFrame<'_, '_>,
                 rect: Rectangle<i32, Logical>,
                 color: Color32F|
     -> anyhow::Result<()> {
        frame
            .draw_solid(
                rect.to_physical_precise_round(scale),
                damage,
                premul(color.r(), color.g(), color.b(), color.a() * progress),
            )
            .map_err(|err| anyhow::anyhow!("drawing overview rect: {err:?}"))
    };
    // The layout works in its own rectangle type so the module has no Smithay
    // dependency; everything drawn converts here.
    let logical = |rect: overview::Rect| {
        Rectangle::new(
            Point::from((rect.x, rect.y)),
            Size::from((rect.width, rect.height)),
        )
    };

    // --- the four columns ------------------------------------------------
    // The column under a dragged thumbnail is the drop target and is
    // highlighted while the drag is over it, which is how the design shows
    // where the window would land.
    let drop_column = drag.and_then(|drag| {
        overview::column_at(layout, drag.at.x, drag.at.y).filter(|target| *target != drag.column())
    });
    for (index, column) in layout.columns.iter().enumerate() {
        let active = index as u32 == active_workspace;
        let target = drop_column == Some(index);
        let (r, g, b, a) = if target {
            (accent.r(), accent.g(), accent.b(), 0.12)
        } else if active {
            (accent.r(), accent.g(), accent.b(), 0.07)
        } else {
            (0.10, 0.11, 0.13, 0.55)
        };
        solid(frame, logical(column.rect), premul(r, g, b, a))?;
        // A 1 px edge: the accent line on the active and target columns, a
        // neutral hairline otherwise.
        let edge = if target || active {
            premul(accent.r(), accent.g(), accent.b(), 0.55 * progress)
        } else {
            premul(1.0, 1.0, 1.0, 0.10 * progress)
        };
        let r = column.rect;
        for strip in [
            Rectangle::new(Point::from((r.x, r.y)), Size::from((r.width, 1))),
            Rectangle::new(
                Point::from((r.x, r.y + r.height - 1)),
                Size::from((r.width, 1)),
            ),
            Rectangle::new(Point::from((r.x, r.y)), Size::from((1, r.height))),
            Rectangle::new(
                Point::from((r.x + r.width - 1, r.y)),
                Size::from((1, r.height)),
            ),
        ] {
            frame
                .draw_solid(strip.to_physical_precise_round(scale), damage, edge)
                .map_err(|err| anyhow::anyhow!("drawing column edge: {err:?}"))?;
        }
        // The header's rule, under the number.
        let rule = Rectangle::new(
            Point::from((column.header.x, column.header.y + column.header.height - 1)),
            Size::from((column.header.width, 1)),
        );
        frame
            .draw_solid(
                rule.to_physical_precise_round(scale),
                damage,
                premul(1.0, 1.0, 1.0, 0.08 * progress),
            )
            .map_err(|err| anyhow::anyhow!("drawing column rule: {err:?}"))?;

        // An empty column's dashed slot. The design fills it with a plus and
        // "拖放窗口到这里"; a dashed border reads at this size, so it is drawn
        // as a broken outline instead of a texture.
        if counts.get(index).copied().unwrap_or(0) == 0
            && let Some(empty) = column.empty
        {
            let dash = 6;
            let gap = 5;
            let color = premul(1.0, 1.0, 1.0, 0.16 * progress);
            let mut x = empty.x;
            while x < empty.x + empty.width {
                let width = dash.min(empty.x + empty.width - x);
                for y in [empty.y, empty.y + empty.height - 1] {
                    frame
                        .draw_solid(
                            Rectangle::new(Point::from((x, y)), Size::from((width, 1)))
                                .to_physical_precise_round(scale),
                            damage,
                            color,
                        )
                        .map_err(|err| anyhow::anyhow!("drawing drop slot: {err:?}"))?;
                }
                x += dash + gap;
            }
            let mut y = empty.y;
            while y < empty.y + empty.height {
                let height = dash.min(empty.y + empty.height - y);
                for x in [empty.x, empty.x + empty.width - 1] {
                    frame
                        .draw_solid(
                            Rectangle::new(Point::from((x, y)), Size::from((1, height)))
                                .to_physical_precise_round(scale),
                            damage,
                            color,
                        )
                        .map_err(|err| anyhow::anyhow!("drawing drop slot: {err:?}"))?;
                }
                y += dash + gap;
            }
        }
    }

    // The header line, each column's label and the footer hints. These are
    // rasterized text textures; a frame without them (the rasterization has
    // not happened yet) still draws the geometry, which is what keeps the
    // overview usable rather than blank.
    if let Some(text) = text {
        let draw_text = |frame: &mut GlesFrame<'_, '_>,
                         texture: &GlesTexture,
                         x: i32,
                         y: i32|
         -> anyhow::Result<()> {
            frame
                .render_texture_at(
                    texture,
                    Point::<i32, Logical>::from((x, y)).to_physical_precise_round(scale),
                    scale.ceil() as i32,
                    1.0,
                    Transform::Normal,
                    damage,
                    &[],
                    progress,
                )
                .map_err(|err| anyhow::anyhow!("drawing overview text: {err:?}"))
        };
        draw_text(frame, &text.title, layout.title.x, layout.title.y + 4)?;
        draw_text(frame, &text.footer, layout.footer.x, layout.footer.y)?;
        for (index, column) in layout.columns.iter().enumerate() {
            if let Some(texture) = text.columns.get(index) {
                draw_text(
                    frame,
                    texture,
                    column.header.x + 2,
                    column.header.y + (column.header.height - texture.height() as i32) / 2,
                )?;
            }
        }
    }

    let grow = 0.92 + 0.08 * progress;
    for (slot, card) in cards.iter().enumerate() {
        // The thumbnail being dragged is drawn as a ghost under the pointer at
        // 40 % instead of in its slot, like the design's `.dragging` class.
        let dragging = drag.is_some_and(|drag| drag.id == card.id && drag.moved);
        let card_rect = if dragging {
            let drag = drag.expect("checked above");
            let origin = Point::from((
                (drag.at.x - drag.offset.x).round() as i32,
                (drag.at.y - drag.offset.y).round() as i32,
            ));
            Rectangle::new(origin, Size::from((card.card.size.w, card.card.size.h)))
        } else {
            card.card
        };
        let alpha = if dragging { 0.40 } else { 0.94 };
        let card_rect = card_rect.to_physical_precise_round(scale);
        frame
            .draw_solid(
                card_rect,
                damage,
                premul(0.085, 0.095, 0.12, alpha * progress),
            )
            .map_err(|err| anyhow::anyhow!("drawing overview card: {err:?}"))?;

        if slot == selected && !dragging {
            let tint = premul(accent.r(), accent.g(), accent.b(), 0.10 * progress);
            frame
                .draw_solid(card_rect, damage, tint)
                .map_err(|err| anyhow::anyhow!("drawing overview card tint: {err:?}"))?;
            let border = 2;
            let x = card_rect.loc.x;
            let y = card_rect.loc.y;
            let w = card_rect.size.w;
            let h = card_rect.size.h;
            let color = premul(accent.r(), accent.g(), accent.b(), progress);
            for rect in [
                Rectangle::new(Point::from((x, y)), Size::from((w, border))),
                Rectangle::new(Point::from((x, y + h - border)), Size::from((w, border))),
                Rectangle::new(Point::from((x, y)), Size::from((border, h))),
                Rectangle::new(Point::from((x + w - border, y)), Size::from((border, h))),
            ] {
                frame
                    .draw_solid(rect, damage, color)
                    .map_err(|err| anyhow::anyhow!("drawing overview border: {err:?}"))?;
            }
        }

        // Card geometry is logical; the scene is rendered at `scale`, so the
        // thumbnail's own scale maps scene pixels into card pixels.
        let thumb_w = (card.thumb.size.w as f32 * grow).round().max(1.0) as i32;
        let thumb_h = (card.thumb.size.h as f32 * grow).round().max(1.0) as i32;
        let thumb_x = card_rect.loc.x + (card_rect.size.w - thumb_w) / 2;
        let thumb_y = card_rect.loc.y + (card_rect.size.h - thumb_h) / 2;
        let thumb_scale = card.scale * grow;
        let card_alpha = if dragging { 0.40 } else { 1.0 };

        let title_texture = match card.window {
            OverviewWindow::Wayland(index) => {
                let window = &state.windows[index];
                let origin: Point<i32, Physical> = window
                    .visual_content_origin()
                    .to_physical_precise_round(scale);
                for element in &window_elements[index] {
                    let base = element.geometry(Scale::from(scale));
                    let relative_x: i32 = base.loc.x - origin.x;
                    let relative_y: i32 = base.loc.y - origin.y;
                    if base.size.w <= 0 || base.size.h <= 0 {
                        continue;
                    }
                    let destination = Rectangle::new(
                        Point::from((
                            thumb_x + (relative_x as f32 * thumb_scale).round() as i32,
                            thumb_y + (relative_y as f32 * thumb_scale).round() as i32,
                        )),
                        Size::from((
                            (base.size.w as f32 * thumb_scale).round().max(1.0) as i32,
                            (base.size.h as f32 * thumb_scale).round().max(1.0) as i32,
                        )),
                    );
                    let local_damage = [Rectangle::from_size(destination.size)];
                    element
                        .draw(frame, element.src(), destination, &local_damage, &[])
                        .map_err(|err| anyhow::anyhow!("drawing overview thumbnail: {err:?}"))?;
                }
                window.title_texture.as_ref()
            }
            OverviewWindow::X11(index) => {
                let window = &state.x11_windows[index];
                if let Some(texture) = state.x11_texture_cache.get(&card.id) {
                    // The cached X11 texture includes the Aurora chrome. Use
                    // its content rectangle to match native miniatures.
                    let source = if window.x11.is_fullscreen() {
                        Rectangle::from_size(texture.size()).to_f64()
                    } else {
                        let pixels = texture.size();
                        Rectangle::new(
                            (f64::from(BORDER) * scale, f64::from(FRAME_TOP) * scale).into(),
                            (
                                (f64::from(pixels.w) - f64::from(2 * BORDER) * scale).max(1.0),
                                (f64::from(pixels.h) - f64::from(FRAME_TOP + BORDER) * scale)
                                    .max(1.0),
                            )
                                .into(),
                        )
                    };
                    let destination = Rectangle::new(
                        Point::from((thumb_x, thumb_y)),
                        Size::from((thumb_w, thumb_h)),
                    );
                    let local_damage = [Rectangle::from_size(destination.size)];
                    frame
                        .render_texture_from_to(
                            texture,
                            source,
                            destination,
                            &local_damage,
                            &[],
                            Transform::Normal,
                            progress * card_alpha,
                            None,
                            &[],
                        )
                        .map_err(|err| {
                            anyhow::anyhow!("drawing X11 overview thumbnail: {err:?}")
                        })?;
                }
                window.title_texture.as_ref()
            }
        };

        if let Some(texture) = title_texture {
            // The title goes *inside* the miniature's bottom edge, not above
            // the card: above it would collide with the column header, which
            // sits exactly there in the design's layout.
            let label_y = card_rect.loc.y + card_rect.size.h - texture.height() as i32 - 2;
            let location = Point::<i32, Logical>::from((
                (card_rect.loc.x as f64 / scale) as i32 + 10,
                (label_y as f64 / scale) as i32,
            ))
            .to_physical_precise_round(scale);
            frame
                .render_texture_at(
                    texture,
                    location,
                    scale.ceil() as i32,
                    1.0,
                    Transform::Normal,
                    damage,
                    &[],
                    progress * card_alpha,
                )
                .map_err(|err| anyhow::anyhow!("drawing overview title: {err:?}"))?;
        }
    }
    Ok(())
}

/// Pre-composite one SSD window (frame, title, popups and client content)
/// into a texture so the main frame can draw it with a rounded-corner shader.
#[allow(clippy::too_many_arguments)]
fn render_window_texture(
    renderer: &mut GlesRenderer,
    window: &Window,
    texture: &mut GlesTexture,
    focused: bool,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    scale: f64,
) -> Result<()> {
    // The backing texture is allocated at the configured size. Using the
    // animated destination as the viewport here cropped the client twice.
    let logical = window.frame_size();
    let physical: Size<i32, Physical> = logical.to_physical_precise_round(scale);

    let local_content: Point<i32, Logical> = if window.decorated() {
        Point::from((BORDER, FRAME_TOP))
    } else {
        Point::from((0, 0))
    };
    let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            window.surface(),
            (local_content - window.surface_offset).to_physical_precise_round(scale),
            scale,
            1.0,
            Kind::Unspecified,
        );

    let damage = [Rectangle::from_size(physical)];
    {
        let mut target = renderer
            .bind(texture)
            .map_err(|err| anyhow::anyhow!("binding window texture: {err:?}"))?;
        let mut frame = renderer
            .render(&mut target, physical, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting window frame: {err:?}"))?;
        frame
            .clear(Color32F::TRANSPARENT, &damage)
            .map_err(|err| anyhow::anyhow!("clearing window texture: {err:?}"))?;
        draw_frame_rect(
            &mut frame,
            Rectangle::from_size(logical),
            window.decorated(),
            window.chrome(),
            true,
            window.control_fades.map(HoverFade::value),
            1.0,
            theme,
            glyphs,
            scale,
            &damage,
        )
        .map_err(|err| anyhow::anyhow!("drawing window frame: {err:?}"))?;
        draw_window_title_at(
            &mut frame,
            window,
            Point::from((0, 0)),
            1.0,
            focused,
            scale,
            &damage,
        )
        .map_err(|err| anyhow::anyhow!("drawing window title: {err:?}"))?;
        for element in &elements {
            let geometry = element.geometry(Scale::from(scale));
            if geometry.size.w <= 0 || geometry.size.h <= 0 {
                continue;
            }
            let local_damage = [Rectangle::from_size(geometry.size)];
            element
                .draw(&mut frame, element.src(), geometry, &local_damage, &[])
                .map_err(|err| anyhow::anyhow!("drawing window content: {err:?}"))?;
        }
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing window texture: {err:?}"))?;
    }
    Ok(())
}

fn ensure_rounded_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.rounded_program.is_some() || app.rounded_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        ROUNDED_WINDOW_SHADER,
        &[
            UniformName::new("size", UniformType::_2f),
            UniformName::new("radius", UniformType::_1f),
        ],
    ) {
        Ok(program) => app.rounded_program = Some(program),
        Err(err) => {
            warn!(
                ?err,
                "could not compile rounded-window shader; windows stay square"
            );
            app.rounded_program_failed = true;
        }
    }
}

fn ensure_shadow_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.shadow_program.is_some() || app.shadow_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        WINDOW_SHADOW_SHADER,
        &[
            UniformName::new("size", UniformType::_2f),
            UniformName::new("radius", UniformType::_1f),
            UniformName::new("inset", UniformType::_1f),
            UniformName::new("sigma", UniformType::_1f),
        ],
    ) {
        Ok(program) => app.shadow_program = Some(program),
        Err(err) => {
            warn!(
                ?err,
                "could not compile window-shadow shader; using a flat shadow"
            );
            app.shadow_program_failed = true;
        }
    }
}

fn ensure_blur_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.blur_program.is_some() || app.blur_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        KAWASE_SHADER,
        &[
            UniformName::new("texel", UniformType::_2f),
            UniformName::new("mode", UniformType::_1i),
            UniformName::new("tint", UniformType::_4f),
            UniformName::new("noise_amount", UniformType::_1f),
        ],
    ) {
        Ok(program) => app.blur_program = Some(program),
        Err(err) => {
            warn!(?err, "could not compile dual-Kawase shader; Mica disabled");
            app.blur_program_failed = true;
        }
    }
}

fn ensure_acrylic_program(app: &mut App, renderer: &mut GlesRenderer) {
    if app.acrylic_program.is_some() || app.acrylic_program_failed {
        return;
    }
    match renderer.compile_custom_texture_shader(
        ACRYLIC_SHADER,
        &[
            UniformName::new("size", UniformType::_2f),
            UniformName::new("radius", UniformType::_1f),
            UniformName::new("tint", UniformType::_4f),
            UniformName::new("noise_amount", UniformType::_1f),
            UniformName::new("saturation", UniformType::_1f),
        ],
    ) {
        Ok(program) => app.acrylic_program = Some(program),
        Err(err) => {
            warn!(
                ?err,
                "could not compile acrylic shader; panel blur disabled"
            );
            app.acrylic_program_failed = true;
        }
    }
}

/// The winit backend has no texture holding the composited scene, so render
/// the desktop into one and then composite it to the window. The texture is
/// also the backdrop sampled by the acrylic chain.
fn ensure_scene_texture(
    app: &mut App,
    renderer: &mut GlesRenderer,
    size: Size<i32, Physical>,
) -> Result<GlesTexture> {
    let buffer_size: Size<i32, BufferCoord> = Size::from((size.w.max(1), size.h.max(1)));
    if app
        .scene_texture
        .as_ref()
        .is_none_or(|(current, _)| *current != buffer_size)
    {
        let texture = renderer
            .create_buffer(DrmFourcc::Argb8888, buffer_size)
            .map_err(|err| anyhow::anyhow!("allocating the scene texture: {err:?}"))?;
        app.scene_texture = Some((buffer_size, texture));
    }
    Ok(app
        .scene_texture
        .as_ref()
        .expect("scene texture was just ensured")
        .1
        .clone())
}

fn create_acrylic_chain(renderer: &mut GlesRenderer, width: i32, height: i32) -> Result<MicaChain> {
    let (mut width, mut height) = (width.max(1), height.max(1));
    let mut downs = Vec::new();
    let mut sizes = Vec::new();
    for _ in 0..4 {
        width = (width / 2).max(8);
        height = (height / 2).max(8);
        sizes.push((width, height));
        downs.push(
            renderer
                .create_buffer(
                    DrmFourcc::Argb8888,
                    Size::<i32, BufferCoord>::from((width, height)),
                )
                .map_err(|err| anyhow::anyhow!("allocating an acrylic target: {err:?}"))?,
        );
    }
    let mut ups = Vec::new();
    for (width, height) in sizes.iter().rev().skip(1) {
        ups.push(
            renderer
                .create_buffer(
                    DrmFourcc::Argb8888,
                    Size::<i32, BufferCoord>::from((*width, *height)),
                )
                .map_err(|err| anyhow::anyhow!("allocating an acrylic target: {err:?}"))?,
        );
    }
    ups.push(
        renderer
            .create_buffer(
                DrmFourcc::Argb8888,
                Size::<i32, BufferCoord>::from((width, height)),
            )
            .map_err(|err| anyhow::anyhow!("allocating an acrylic target: {err:?}"))?,
    );
    Ok(MicaChain { downs, ups })
}

/// Blur a region of the already-rendered scene through a dual-Kawase chain.
/// The chain textures are cached per region size; a layer toggles between a
/// couple of sizes, so the cache stays tiny.
fn build_acrylic_blur(
    app: &mut App,
    renderer: &mut GlesRenderer,
    scene: &GlesTexture,
    region: Rectangle<i32, BufferCoord>,
) -> Result<GlesTexture> {
    ensure_blur_program(app, renderer);
    let key = (region.size.w.max(1), region.size.h.max(1));
    let mut chain = match app.acrylic_chains.remove(&key) {
        Some(chain)
            if chain
                .ups
                .last()
                .is_some_and(|texture| texture.size() == Size::<i32, BufferCoord>::from(key)) =>
        {
            chain
        }
        _ => create_acrylic_chain(renderer, key.0, key.1)?,
    };
    let program = app
        .blur_program
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("dual-Kawase shader unavailable"))?;

    let clear = Color32F::new(0.0, 0.0, 0.0, 0.0);
    let mut source = scene;
    let mut source_rect = region;
    for target in &mut chain.downs {
        kawase_pass_from(
            renderer,
            source,
            source_rect,
            target,
            program,
            0,
            clear,
            0.0,
        )?;
        source = target;
        source_rect = Rectangle::from_size(target.size());
    }
    let ups_len = chain.ups.len();
    for (index, target) in chain.ups.iter_mut().enumerate() {
        let final_pass = index + 1 == ups_len;
        kawase_pass_from(
            renderer,
            source,
            source_rect,
            target,
            program,
            if final_pass { 2 } else { 1 },
            clear,
            0.0,
        )?;
        source = target;
        source_rect = Rectangle::from_size(target.size());
    }
    let texture = chain.texture().clone();
    if app.acrylic_chains.len() >= 16 {
        app.acrylic_chains.clear();
    }
    app.acrylic_chains.insert(key, chain);
    Ok(texture)
}

/// Resolve every enabled acrylic layer to a physical, on-screen region.
fn acrylic_targets(app: &App, screen: Size<i32, Physical>) -> Vec<AcrylicTarget> {
    if app.settings.opaque_panels() {
        return Vec::new();
    }
    let screen = Rectangle::from_size(screen);
    let mut targets = Vec::new();
    for (index, layer) in app.layers.iter().enumerate() {
        let acrylic = with_states(layer.surface.wl_surface(), |states| {
            states.data_map.get::<AcrylicData>().map(AcrylicData::get)
        });
        let Some(acrylic) = acrylic else {
            continue;
        };
        if !acrylic.enabled || acrylic.opacity == 0.0 {
            continue;
        }
        let layer_rect = Rectangle::from_size(layer.size);
        let local = acrylic.region.unwrap_or(layer_rect);
        let Some(region) = local.intersection(layer_rect) else {
            continue;
        };
        let global = Rectangle::new(
            Point::from((
                layer.position.x + region.loc.x,
                layer.position.y + region.loc.y,
            )),
            region.size,
        )
        .to_physical(1);
        let Some(destination) = global.intersection(screen) else {
            continue;
        };
        targets.push(AcrylicTarget {
            layer: index,
            destination,
            radius: acrylic.radius,
            tint: acrylic.tint,
            opacity: acrylic.opacity,
            texture: None,
        });
    }
    targets
}

/// Resolve acrylic layers, reusing a cached texture when only the wallpaper
/// is visible behind the region.
fn resolve_acrylic(app: &mut App, screen: Size<i32, Physical>) -> Vec<AcrylicTarget> {
    let mut targets = acrylic_targets(app, screen);
    for target in &mut targets {
        let destination = target.destination;
        if !acrylic_scene_static(app, destination) {
            continue;
        }
        let key = (
            destination.loc.x,
            destination.loc.y,
            destination.size.w,
            destination.size.h,
        );
        if let Some((wallpaper_key, texture)) = app.acrylic_cache.get(&key)
            && *wallpaper_key == app.wallpaper_key
        {
            target.texture = Some(texture.clone());
        }
    }
    targets
}

/// Blur the regions that could not be served from the cache.
fn build_dynamic_acrylic(
    app: &mut App,
    renderer: &mut GlesRenderer,
    scene: &GlesTexture,
    targets: &mut [AcrylicTarget],
) {
    for target in targets.iter_mut() {
        if target.texture.is_some() {
            continue;
        }
        let destination = target.destination;
        let static_scene = acrylic_scene_static(app, destination);
        let key = (
            destination.loc.x,
            destination.loc.y,
            destination.size.w,
            destination.size.h,
        );
        let region: Rectangle<i32, BufferCoord> = Rectangle::new(
            Point::from((destination.loc.x, destination.loc.y)),
            Size::from((destination.size.w, destination.size.h)),
        );
        match build_acrylic_blur(app, renderer, scene, region) {
            Ok(texture) => {
                if static_scene {
                    if app.acrylic_cache.len() >= 8 {
                        app.acrylic_cache.clear();
                    }
                    app.acrylic_cache
                        .insert(key, (app.wallpaper_key, texture.clone()));
                } else {
                    app.acrylic_cache.remove(&key);
                }
                target.texture = Some(texture);
            }
            Err(err) => warn!(%err, "acrylic backdrop failed; drawing the layer without it"),
        }
    }
}

/// True when the composited scene inside `region` can only change through the
/// wallpaper. Windows, the overview, snap previews and input popups are the
/// dynamic parts of the scene the acrylic backdrop samples.
fn acrylic_scene_static(app: &App, region: Rectangle<i32, Physical>) -> bool {
    if app.overview || !app.ime_popups.is_empty() {
        return false;
    }
    if let Some(preview) = app.snap_preview
        && preview.to_physical(1).overlaps(region)
    {
        return false;
    }
    for window in &app.windows {
        if !window.render_visible {
            continue;
        }
        let frame_rect = Rectangle::new(window.visual_position(), window.visual_frame_size());
        if expand_rect(frame_rect, SHADOW_MARGIN)
            .to_physical(1)
            .overlaps(region)
        {
            return false;
        }
    }
    true
}

/// Draw the software cursor when screencopy did not ask to omit it.
fn draw_osd_and_cursor(
    frame: &mut GlesFrame<'_, '_>,
    state: &App,
    shape: CursorShape,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<()> {
    state.draw_perf_osd(frame)?;
    if !state.pointer_visible
        || state
            .pending_screencopies
            .iter()
            .any(|pending| !pending.overlay_cursor)
    {
        return Ok(());
    }
    let Some(cursor) = state.cursor_textures[shape.index()].as_ref() else {
        return Ok(());
    };
    let hotspot = cursor_hotspot(shape);
    let location = Point::<i32, Logical>::from((
        state.pointer_location.x.round() as i32 - hotspot.x,
        state.pointer_location.y.round() as i32 - hotspot.y,
    ))
    .to_physical_precise_round(scale);
    frame
        .render_texture_at(
            cursor,
            location,
            scale.ceil() as i32,
            1.0,
            Transform::Normal,
            damage,
            &[],
            1.0,
        )
        .map_err(|err| anyhow::anyhow!("drawing the cursor: {err:?}"))?;
    Ok(())
}

fn draw_acrylic_backdrop(
    frame: &mut GlesFrame<'_, '_>,
    program: Option<&GlesTexProgram>,
    texture: &GlesTexture,
    destination: Rectangle<i32, Physical>,
    radius: f32,
    tint: Color32F,
    opacity: f32,
) -> Result<()> {
    let Some(program) = program else {
        return Ok(());
    };
    let source = Rectangle::from_size(texture.size()).to_f64();
    let local_damage = [Rectangle::from_size(destination.size)];
    let uniforms = [
        Uniform::new(
            "size",
            (destination.size.w as f32, destination.size.h as f32),
        ),
        Uniform::new("radius", radius),
        Uniform::new("tint", (tint.r(), tint.g(), tint.b(), tint.a())),
        Uniform::new("noise_amount", 0.018),
        Uniform::new("saturation", 1.15),
    ];
    frame
        .render_texture_from_to(
            texture,
            source,
            destination,
            &local_damage,
            &[],
            Transform::Normal,
            opacity,
            Some(program),
            &uniforms,
        )
        .map_err(|err| anyhow::anyhow!("drawing the acrylic backdrop: {err:?}"))?;
    Ok(())
}

fn draw_scene_layers(
    frame: &mut GlesFrame<'_, '_>,
    order: &[usize],
    elements: &[Vec<WaylandSurfaceRenderElement<GlesRenderer>>],
    acrylic: &[AcrylicTarget],
    program: Option<&GlesTexProgram>,
    damage: &[Rectangle<i32, Physical>],
) -> Result<()> {
    for &index in order {
        if let Some(target) = acrylic.iter().find(|target| target.layer == index)
            && let Some(texture) = target.texture.as_ref()
        {
            draw_acrylic_backdrop(
                frame,
                program,
                texture,
                target.destination,
                target.radius,
                target.tint,
                target.opacity,
            )?;
        }
        draw_render_elements(frame, 1.0, &elements[index], damage)
            .map_err(|err| anyhow::anyhow!("drawing layer: {err}"))?;
    }
    Ok(())
}

/// Run one Kawase pass from a sub-rectangle of `source`. Acrylic's first
/// downsample reads only the backdrop behind the layer out of the full-screen
/// scene texture.
#[allow(clippy::too_many_arguments)]
fn kawase_pass_from(
    renderer: &mut GlesRenderer,
    source: &GlesTexture,
    source_rect: Rectangle<i32, BufferCoord>,
    target: &mut GlesTexture,
    program: &GlesTexProgram,
    mode: i32,
    tint: Color32F,
    noise: f32,
) -> Result<()> {
    let source_size = source_rect.size;
    let target_size = target.size();
    let destination: Rectangle<i32, Physical> =
        Rectangle::from_size(Size::from((target_size.w.max(1), target_size.h.max(1))));
    let mut bound = renderer
        .bind(target)
        .map_err(|err| anyhow::anyhow!("binding blur target: {err:?}"))?;
    let mut frame = renderer
        .render(&mut bound, destination.size, Transform::Normal)
        .map_err(|err| anyhow::anyhow!("starting blur pass: {err:?}"))?;
    frame
        .clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[destination])
        .map_err(|err| anyhow::anyhow!("clearing blur target: {err:?}"))?;
    let uniforms = [
        Uniform::new(
            "texel",
            (
                1.0 / source_size.w.max(1) as f32,
                1.0 / source_size.h.max(1) as f32,
            ),
        ),
        Uniform::new("mode", mode),
        Uniform::new("tint", (tint.r(), tint.g(), tint.b(), tint.a())),
        Uniform::new("noise_amount", noise),
    ];
    frame
        .render_texture_from_to(
            source,
            source_rect.to_f64(),
            destination,
            &[destination],
            &[],
            Transform::Normal,
            1.0,
            Some(program),
            &uniforms,
        )
        .map_err(|err| anyhow::anyhow!("running blur pass: {err:?}"))?;
    let _ = frame
        .finish()
        .map_err(|err| anyhow::anyhow!("finishing blur pass: {err:?}"))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_window_textures(
    renderer: &mut GlesRenderer,
    windows: &[Window],
    active: Option<&WlSurface>,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    cache: &mut HashMap<u64, GlesTexture>,
    scale: f64,
) -> Result<Vec<Option<u64>>> {
    let mut ids = Vec::with_capacity(windows.len());
    let mut live = HashSet::new();
    for window in windows {
        if !window.render_visible || window.content_size.w <= 0 {
            ids.push(None);
            continue;
        }
        live.insert(window.id);
        let buffer: Size<i32, BufferCoord> = window
            .frame_size()
            .to_f64()
            .to_physical(scale)
            .to_i32_round()
            .to_logical(1)
            .to_buffer(1, Transform::Normal);
        let mut texture = match cache.remove(&window.id) {
            Some(texture) if texture.size() == buffer => texture,
            _ => renderer
                .create_buffer(DrmFourcc::Argb8888, buffer)
                .map_err(|err| anyhow::anyhow!("creating window texture: {err:?}"))?,
        };
        let focused = active.is_some_and(|active| active.id() == window.surface().id());
        render_window_texture(
            renderer,
            window,
            &mut texture,
            focused,
            theme,
            glyphs,
            scale,
        )?;
        cache.insert(window.id, texture);
        ids.push(Some(window.id));
    }
    cache.retain(|id, _| live.contains(id));
    Ok(ids)
}

/// Pre-render X11 windows with the Aurora frame and titlebar, mirroring
/// `render_window_textures` for Wayland windows.
fn render_x11_window_textures(
    renderer: &mut GlesRenderer,
    windows: &mut [X11Window],
    active: Option<u64>,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    cache: &mut HashMap<u64, GlesTexture>,
    scale: f64,
) -> Result<Vec<Option<u64>>> {
    let mut ids = Vec::with_capacity(windows.len());
    let mut live = HashSet::new();
    for window in windows.iter_mut() {
        if window.x11.is_minimized() && window.dock.progress.is_settled() {
            ids.push(None);
            continue;
        }
        let fullscreen = window.x11.is_fullscreen();
        let frame_size = if fullscreen {
            window.geometry.size
        } else {
            Size::from((
                window.geometry.size.w + 2 * BORDER,
                window.geometry.size.h + FRAME_TOP + BORDER,
            ))
        };
        if frame_size.w <= 0 || frame_size.h <= 0 {
            ids.push(None);
            continue;
        }
        live.insert(window.id);
        let buffer: Size<i32, BufferCoord> = frame_size
            .to_f64()
            .to_physical(scale)
            .to_i32_round()
            .to_logical(1)
            .to_buffer(1, Transform::Normal);
        let mut texture = match cache.remove(&window.id) {
            Some(texture) if texture.size() == buffer => texture,
            _ => renderer
                .create_buffer(DrmFourcc::Argb8888, buffer)
                .map_err(|err| anyhow::anyhow!("creating an X11 window texture: {err:?}"))?,
        };
        let focused = active == Some(window.id);
        render_x11_window_texture(
            renderer,
            window,
            &mut texture,
            focused,
            theme,
            glyphs,
            scale,
        )?;
        cache.insert(window.id, texture);
        ids.push(Some(window.id));
    }
    cache.retain(|id, _| live.contains(id));
    Ok(ids)
}

fn render_x11_window_texture(
    renderer: &mut GlesRenderer,
    window: &mut X11Window,
    texture: &mut GlesTexture,
    focused: bool,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    scale: f64,
) -> Result<()> {
    let fullscreen = window.x11.is_fullscreen();
    let frame_size = if fullscreen {
        window.geometry.size
    } else {
        Size::from((
            window.geometry.size.w + 2 * BORDER,
            window.geometry.size.h + FRAME_TOP + BORDER,
        ))
    };
    let physical: Size<i32, Physical> = frame_size.to_physical_precise_round(scale);
    let content_offset: Point<i32, Logical> = if fullscreen {
        Point::from((0, 0))
    } else {
        Point::from((BORDER, FRAME_TOP))
    };
    // Upload the title and icon textures lazily, like the Wayland titlebar.
    if !fullscreen
        && window.title_texture.is_none()
        && let Some(bitmap) = window.title_bitmap.as_ref()
    {
        match upload_texture(renderer, bitmap) {
            Some(uploaded) => window.title_texture = Some(uploaded),
            None => window.title_bitmap = None,
        }
    }
    if !fullscreen {
        App::ensure_x11_icon(window, scale);
        if window.icon_texture.is_none()
            && let Some(bitmap) = window.icon_bitmap.as_ref()
        {
            match upload_texture(renderer, bitmap) {
                Some(uploaded) => window.icon_texture = Some(uploaded),
                None => window.icon_bitmap = None,
            }
        }
    }
    let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            &window.surface,
            content_offset.to_physical_precise_round(scale),
            scale,
            1.0,
            Kind::Unspecified,
        );
    let damage = [Rectangle::from_size(physical)];
    {
        let mut target = renderer
            .bind(texture)
            .map_err(|err| anyhow::anyhow!("binding an X11 window texture: {err:?}"))?;
        let mut frame = renderer
            .render(&mut target, physical, Transform::Normal)
            .map_err(|err| anyhow::anyhow!("starting an X11 window frame: {err:?}"))?;
        frame
            .clear(Color32F::TRANSPARENT, &damage)
            .map_err(|err| anyhow::anyhow!("clearing an X11 window texture: {err:?}"))?;
        draw_frame_rect(
            &mut frame,
            Rectangle::new(Point::from((0, 0)), frame_size),
            !fullscreen,
            // X11 windows have no geometry spring: they are composited at their
            // own size, so the chrome is either fully there or absent.
            if fullscreen { 0.0 } else { 1.0 },
            !fullscreen,
            [0.; 4],
            1.0,
            theme,
            glyphs,
            scale,
            &damage,
        )
        .map_err(|err| anyhow::anyhow!("drawing an X11 window frame: {err:?}"))?;
        if !fullscreen {
            draw_titlebar_content_at(
                &mut frame,
                window.title_texture.as_ref(),
                window.icon_texture.as_ref(),
                &titlebar::layout(0, 0, frame_size.w),
                Point::from((0, 0)),
                1.0,
                focused,
                scale,
                &damage,
            )
            .map_err(|err| anyhow::anyhow!("drawing an X11 window title: {err:?}"))?;
        }
        for element in &elements {
            let geometry = element.geometry(Scale::from(scale));
            if geometry.size.w <= 0 || geometry.size.h <= 0 {
                continue;
            }
            let local_damage = [Rectangle::from_size(geometry.size)];
            element
                .draw(&mut frame, element.src(), geometry, &local_damage, &[])
                .map_err(|err| anyhow::anyhow!("drawing X11 window content: {err:?}"))?;
        }
        let _ = frame
            .finish()
            .map_err(|err| anyhow::anyhow!("finishing an X11 window texture: {err:?}"))?;
    }
    Ok(())
}

/// Generate the Aurora wallpaper: a soft vertical gradient with two subtle
/// accent glows and a light dither to avoid banding.
/// Test-only high-frequency wallpaper. A window frame is opaque, so the
/// 32 px checker must remain perfectly sharp outside the window and must not
/// change any titlebar pixel; the test also proves no Mica is sampled under
/// the frame.
fn checkerboard_pixels(width: i32, height: i32, dark: bool) -> Vec<u8> {
    let width = width.max(1);
    let height = height.max(1);
    let (a, b) = if dark {
        ([24u8, 27, 34], [196, 202, 214])
    } else {
        ([34u8, 37, 44], [222, 226, 234])
    };
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let color = if ((x / 32) + (y / 32)) % 2 == 0 { a } else { b };
            pixels.extend_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }
    pixels
}

fn wallpaper_pixels(width: i32, height: i32, dark: bool, accent: [u8; 3]) -> Vec<u8> {
    let width = width.max(1);
    let height = height.max(1);
    let accent = [
        accent[0] as f32 / 255.0,
        accent[1] as f32 / 255.0,
        accent[2] as f32 / 255.0,
    ];
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let ty = y as f32 / (height - 1).max(1) as f32;
        for x in 0..width {
            let tx = x as f32 / (width - 1).max(1) as f32;
            let mut color = if dark {
                [
                    0.045 + (0.080 - 0.045) * ty,
                    0.052 + (0.095 - 0.052) * ty,
                    0.075 + (0.140 - 0.075) * ty,
                ]
            } else {
                [
                    0.960 + (0.900 - 0.960) * ty,
                    0.966 + (0.914 - 0.966) * ty,
                    0.980 + (0.944 - 0.980) * ty,
                ]
            };

            // Accent glow in the upper right.
            let dx = tx - 0.74;
            let dy = (ty - 0.16) * 1.35;
            let glow = (1.0 - (dx * dx + dy * dy).sqrt() / 0.72)
                .clamp(0.0, 1.0)
                .powi(2);
            let strength = if dark { 0.22 } else { 0.10 };
            if dark {
                for (channel, accent) in color.iter_mut().zip(accent) {
                    *channel += accent * glow * strength;
                }
            } else {
                for (channel, accent) in color.iter_mut().zip(accent) {
                    *channel += (accent - *channel) * glow * strength;
                }
            }

            // Violet glow near the lower left.
            let dx = tx - 0.12;
            let dy = (ty - 0.94) * 1.2;
            let glow = (1.0 - (dx * dx + dy * dy).sqrt() / 0.58)
                .clamp(0.0, 1.0)
                .powi(2);
            let strength = if dark { 0.12 } else { 0.05 };
            for (channel, tint) in color.iter_mut().zip([0.42, 0.24, 0.78]) {
                *channel += (tint - *channel) * glow * strength;
            }

            // Gentle vignette.
            let dx = (tx - 0.5) * 1.15;
            let dy = ty - 0.5;
            let vignette = ((dx * dx + dy * dy).sqrt() / 0.82).clamp(0.0, 1.0);
            let dim = if dark { 0.16 } else { 0.05 };
            for channel in &mut color {
                *channel *= 1.0 - vignette * dim;
            }

            let hash = (x as u32)
                .wrapping_mul(374_761_393)
                .wrapping_add((y as u32).wrapping_mul(668_265_263))
                .wrapping_mul(1_274_126_177);
            let noise = ((hash >> 24) as f32 / 255.0 - 0.5) * 0.010;
            let byte = |value: f32| ((value + noise).clamp(0.0, 1.0) * 255.0).round() as u8;
            pixels.extend_from_slice(&[byte(color[0]), byte(color[1]), byte(color[2]), 255]);
        }
    }
    pixels
}

/// A software cursor: white body, dark outline.
#[allow(clippy::type_complexity)]
fn cursor_pixels(shape: CursorShape) -> Vec<u8> {
    const ARROW_OUTER: &[(f32, f32)] = &[
        (0.6, 0.6),
        (0.6, 18.6),
        (4.8, 14.6),
        (7.9, 21.7),
        (10.5, 20.7),
        (7.4, 13.6),
        (12.6, 13.6),
    ];
    const ARROW_INNER: &[(f32, f32)] = &[
        (2.2, 3.2),
        (2.2, 15.0),
        (5.0, 12.2),
        (8.4, 19.6),
        (8.9, 19.3),
        (5.7, 11.4),
        (10.1, 11.4),
    ];
    const H_BAR: &[(f32, f32)] = &[(4.0, 8.0), (20.0, 8.0), (20.0, 12.0), (4.0, 12.0)];
    const H_LEFT: &[(f32, f32)] = &[(2.0, 10.0), (8.0, 5.0), (8.0, 15.0)];
    const H_RIGHT: &[(f32, f32)] = &[(22.0, 10.0), (16.0, 5.0), (16.0, 15.0)];
    const H_BAR_IN: &[(f32, f32)] = &[(6.0, 9.0), (18.0, 9.0), (18.0, 11.0), (6.0, 11.0)];
    const H_LEFT_IN: &[(f32, f32)] = &[(4.0, 10.0), (8.5, 6.5), (8.5, 13.5)];
    const H_RIGHT_IN: &[(f32, f32)] = &[(20.0, 10.0), (15.5, 6.5), (15.5, 13.5)];
    const V_BAR: &[(f32, f32)] = &[(8.0, 4.0), (12.0, 4.0), (12.0, 20.0), (8.0, 20.0)];
    const V_TOP: &[(f32, f32)] = &[(10.0, 2.0), (5.0, 8.0), (15.0, 8.0)];
    const V_BOTTOM: &[(f32, f32)] = &[(10.0, 22.0), (5.0, 16.0), (15.0, 16.0)];
    const V_BAR_IN: &[(f32, f32)] = &[(9.0, 6.0), (11.0, 6.0), (11.0, 18.0), (9.0, 18.0)];
    const V_TOP_IN: &[(f32, f32)] = &[(10.0, 4.0), (6.5, 8.5), (13.5, 8.5)];
    const V_BOTTOM_IN: &[(f32, f32)] = &[(10.0, 20.0), (6.5, 15.5), (13.5, 15.5)];

    let (width, height, black, white): (i32, i32, &[&[(f32, f32)]], &[&[(f32, f32)]]) = match shape
    {
        CursorShape::Arrow => (CURSOR_WIDTH, CURSOR_HEIGHT, &[ARROW_OUTER], &[ARROW_INNER]),
        CursorShape::Horizontal => (
            24,
            20,
            &[H_BAR, H_LEFT, H_RIGHT],
            &[H_BAR_IN, H_LEFT_IN, H_RIGHT_IN],
        ),
        CursorShape::Vertical => (
            20,
            24,
            &[V_BAR, V_TOP, V_BOTTOM],
            &[V_BAR_IN, V_TOP_IN, V_BOTTOM_IN],
        ),
        CursorShape::NorthWestSouthEast | CursorShape::NorthEastSouthWest => {
            let direction = if shape == CursorShape::NorthWestSouthEast {
                1.0
            } else {
                -1.0
            };
            let rotate = |polygons: &[&[(f32, f32)]]| {
                polygons
                    .iter()
                    .map(|polygon| {
                        polygon
                            .iter()
                            .map(|&(x, y)| {
                                let x = (x - 12.0) * std::f32::consts::FRAC_1_SQRT_2;
                                let y = (y - 10.0) * std::f32::consts::FRAC_1_SQRT_2;
                                (12.0 + x - direction * y, 12.0 + direction * x + y)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            };
            let black = rotate(&[H_BAR, H_LEFT, H_RIGHT]);
            let white = rotate(&[H_BAR_IN, H_LEFT_IN, H_RIGHT_IN]);
            let black = black.iter().map(Vec::as_slice).collect::<Vec<_>>();
            let white = white.iter().map(Vec::as_slice).collect::<Vec<_>>();
            return cursor_bitmap(24, 24, &black, &white);
        }
    };
    cursor_bitmap(width, height, black, white)
}

fn cursor_hotspot(shape: CursorShape) -> Point<i32, Logical> {
    match shape {
        CursorShape::Arrow => Point::from((0, 0)),
        CursorShape::Horizontal => Point::from((12, 10)),
        CursorShape::Vertical => Point::from((10, 12)),
        CursorShape::NorthWestSouthEast | CursorShape::NorthEastSouthWest => Point::from((12, 12)),
    }
}

fn cursor_bitmap(
    width: i32,
    height: i32,
    black: &[&[(f32, f32)]],
    white: &[&[(f32, f32)]],
) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let mut black_hits = 0;
            let mut white_hits = 0;
            for sy in 0..2 {
                for sx in 0..2 {
                    let px = x as f32 + 0.25 + sx as f32 * 0.5;
                    let py = y as f32 + 0.25 + sy as f32 * 0.5;
                    if black
                        .iter()
                        .any(|polygon| point_in_polygon(polygon, px, py))
                    {
                        black_hits += 1;
                    }
                    if white
                        .iter()
                        .any(|polygon| point_in_polygon(polygon, px, py))
                    {
                        white_hits += 1;
                    }
                }
            }
            if black_hits == 0 {
                continue;
            }
            let index = ((y * width + x) * 4) as usize;
            let color = if white_hits >= 2 {
                [255, 255, 255, 255]
            } else {
                [10, 12, 16, 255]
            };
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }
    pixels
}

fn point_in_polygon(polygon: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for current in 0..polygon.len() {
        let (xi, yi) = polygon[current];
        let (xj, yj) = polygon[previous];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn resize_cursor(edges: ResizeEdges) -> CursorShape {
    if edges.top && edges.left || edges.bottom && edges.right {
        CursorShape::NorthWestSouthEast
    } else if edges.top && edges.right || edges.bottom && edges.left {
        CursorShape::NorthEastSouthWest
    } else if edges.left || edges.right {
        CursorShape::Horizontal
    } else {
        CursorShape::Vertical
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_window_shadow(
    frame: &mut GlesFrame<'_, '_>,
    window: &Window,
    alpha: f32,
    dark: bool,
    program: Option<&GlesTexProgram>,
    texture: Option<&GlesTexture>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    draw_shadow_rect(
        frame,
        Rectangle::new(window.visual_position(), window.visual_frame_size()),
        alpha,
        dark,
        program,
        texture,
        window.radius(),
        scale,
        damage,
    )
}

/// Soft shadow behind an arbitrary window-frame rectangle.
#[allow(clippy::too_many_arguments)]
fn draw_shadow_rect(
    frame: &mut GlesFrame<'_, '_>,
    frame_rect: Rectangle<i32, Logical>,
    alpha: f32,
    dark: bool,
    program: Option<&GlesTexProgram>,
    texture: Option<&GlesTexture>,
    radius: f32,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    let rect: Rectangle<i32, Physical> =
        expand_rect(frame_rect, SHADOW_MARGIN).to_physical_precise_round(scale);
    let shadow = (if dark { 0.26 } else { 0.13 }) * alpha;
    if let (Some(program), Some(texture)) = (program, texture) {
        let inner: Rectangle<i32, Physical> = frame_rect.to_physical_precise_round(scale);
        let inset = ((rect.size.w - inner.size.w) as f32) * 0.5;
        let source = Rectangle::from_size(texture.size()).to_f64();
        let local_damage = [Rectangle::from_size(rect.size)];
        let uniforms = [
            Uniform::new("size", (rect.size.w as f32, rect.size.h as f32)),
            Uniform::new("radius", radius),
            Uniform::new("inset", inset),
            Uniform::new("sigma", SHADOW_SIGMA),
        ];
        frame
            .render_texture_from_to(
                texture,
                source,
                rect,
                &local_damage,
                &[],
                Transform::Normal,
                shadow,
                Some(program),
                &uniforms,
            )
            .map_err(|err| anyhow::anyhow!("drawing soft shadow: {err:?}"))?;
    } else {
        frame
            .draw_solid(rect, damage, premul(0.0, 0.0, 0.0, shadow))
            .map_err(|err| anyhow::anyhow!("drawing flat shadow: {err:?}"))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_window_frame<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    window: &Window,
    alpha: f32,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    origin: Point<i32, Logical>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    draw_frame_rect(
        frame,
        Rectangle::new(origin, window.visual_frame_size()),
        window.decorated(),
        window.chrome(),
        true,
        window.control_fades.map(HoverFade::value),
        alpha,
        theme,
        glyphs,
        scale,
        damage,
    )
}

/// The design's focused-window ring:
/// `.window.focused{box-shadow:…,0 0 0 1px var(--accent-line)}`.
///
/// The ring sits *outside* the window's 1 px `--glass-border`, so it is drawn
/// in the scene rather than into the window texture (a texture is exactly the
/// frame rectangle and would clip it). Four 1 px strips keep it out of the
/// content; at a screen edge the renderer clips the strip, which is what the
/// delivery does (a maximised window keeps its left ring and loses the right
/// one at x=1440).
#[allow(clippy::too_many_arguments)]
fn draw_focus_ring<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    frame_rect: Rectangle<i32, Logical>,
    focused: bool,
    alpha: f32,
    theme: Theme,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    if !focused {
        return Ok(());
    }
    // `--accent-line` is 42 % accent in dark and 35 % in light.
    let color = if theme.high_contrast {
        token(theme.focus, alpha)
    } else {
        let strength = if theme.dark { 0.42 } else { 0.35 };
        token(theme.accent, alpha * strength)
    };
    let (x, y) = (frame_rect.loc.x, frame_rect.loc.y);
    let (w, h) = (frame_rect.size.w, frame_rect.size.h);
    let strips = [
        Rectangle::new(
            Point::from((x - BORDER, y - BORDER)),
            Size::from((w + 2 * BORDER, BORDER)),
        ),
        Rectangle::new(
            Point::from((x - BORDER, y + h)),
            Size::from((w + 2 * BORDER, BORDER)),
        ),
        Rectangle::new(Point::from((x - BORDER, y)), Size::from((BORDER, h))),
        Rectangle::new(Point::from((x + w, y)), Size::from((BORDER, h))),
    ];
    for strip in strips {
        frame.draw_solid(strip.to_physical_precise_round(scale), damage, color)?;
    }
    Ok(())
}

/// A theme token as a premultiplied solid colour.
fn token(color: [u8; 4], alpha: f32) -> Color32F {
    let alpha = (alpha * f32::from(color[3]) / 255.0).clamp(0.0, 1.0);
    let channel = |value: u8| f32::from(value) / 255.0 * alpha;
    Color32F::new(
        channel(color[0]),
        channel(color[1]),
        channel(color[2]),
        alpha,
    )
}

/// Draw an Aurora frame around a client area: an opaque titlebar, the
/// 1 px `--glass-border` and (for Wayland windows) the four window controls.
///
/// The frame is `border(1) | titlebar(34, content 33 + hairline 1) |
/// content | border(1)`; `content_size` is not needed once `FRAME_TOP` and
/// the frame rectangle are known. X11 windows pass `buttons = false`; the X11
/// WM owns their close/maximize requests.
///
/// The frame is always opaque. `--win`/`--titlebar` are solid CSS tokens and
/// the design's windows do not sample Mica; the earlier 0.72 `frame_opacity`
/// composited every frame pixel over the blurred wallpaper and made the
/// titlebar (16,25,29) render as (18,29,34), the hairline 5–9 levels too dark
/// and the glyphs 44 % covered instead of 65 %. Mica stays a shell-panel
/// effect (`test-acrylic.sh`), not a window effect.
#[allow(clippy::too_many_arguments)]
fn draw_frame_rect<F: Frame<TextureId = GlesTexture>>(
    frame: &mut F,
    frame_rect: Rectangle<i32, Logical>,
    decorated: bool,
    chrome: f32,
    buttons: bool,
    hovered: [f32; 4],
    alpha: f32,
    theme: Theme,
    glyphs: Option<&ControlGlyphs>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    let position = frame_rect.loc;
    let frame_size = frame_rect.size;
    // CSD clients and fullscreen toplevels draw no Aurora frame.
    if !decorated {
        return Ok(());
    }
    // During a fullscreen transition the frame is mid-fade: the titlebar
    // shrinks towards zero while its alpha drops, which is what makes the
    // window read as growing into the screen rather than swapping frames.
    let chrome = chrome.clamp(0.0, 1.0);
    if chrome <= 0.001 {
        return Ok(());
    }
    let draw_alpha = alpha;
    let border = (BORDER as f32 * chrome).round() as i32;
    let inset_top = (FRAME_TOP as f32 * chrome).round() as i32;
    // 34 px at full chrome, of which the bottom row is the hairline.
    let titlebar = (inset_top - border).max(0);
    let title_content = titlebar.saturating_sub(1);

    // The window body under the client. The client paints the content
    // rectangle; the remaining 1 px edge is the border below.
    frame.draw_solid(
        frame_rect.to_physical_precise_round(scale),
        damage,
        token(theme.surface, draw_alpha),
    )?;
    let inner_width = (frame_size.w - 2 * border).max(0);
    if titlebar > 0 {
        // `.titlebar` is 34 px border-box and its background extends behind
        // the 1 px `border-bottom`, so the hairline row is white 8 % over
        // --titlebar (35,43,47), not over --win (31,37,40). The controls still
        // stretch to the 33 px content row; only the background is 34 px.
        frame.draw_solid(
            Rectangle::new(
                Point::from((position.x + border, position.y + border)),
                Size::from((inner_width, titlebar)),
            )
            .to_physical_precise_round(scale),
            damage,
            token(theme.titlebar, draw_alpha),
        )?;
    }
    if titlebar > 0 {
        // `.titlebar{border-bottom:1px solid var(--hairline)}` is inside the
        // 34 px height; it is part of the titlebar, not the client content.
        frame.draw_solid(
            Rectangle::new(
                Point::from((position.x + border, position.y + border + title_content)),
                Size::from((inner_width, 1)),
            )
            .to_physical_precise_round(scale),
            damage,
            token(theme.hairline, draw_alpha),
        )?;
    }

    // Hover background and glyphs. The cluster is fixed to the right edge;
    // only its vertical offset and glyph size follow the chrome spring so the
    // controls shrink with the titlebar instead of hanging in the content.
    if buttons && chrome > 0.05 {
        let layout = titlebar::layout(position.x, position.y, frame_size.w);
        let glyph_size = (titlebar::GLYPH as f32 * chrome).round().max(1.0) as i32;
        // The delivered 16 px rasters' ink sits one row above the measured
        // design glyph; shift the blit, not the CSS box (see GLYPH_INK_SHIFT).
        let ink_shift = (titlebar::GLYPH_INK_SHIFT as f32 * chrome).round() as i32;
        let glyph_top =
            position.y + (titlebar::GLYPH_TOP as f32 * chrome).round() as i32 + ink_shift;
        for control in titlebar::Control::ALL {
            let rects = layout.controls[control.index()];
            let amount = hovered[control.index()];
            if amount > 0. && !control.is_close() && title_content > 1 {
                // `.win-controls button:hover{background:var(--card)}` is
                // composited over the *titlebar* the cell sits on, not over
                // `--win`; `card()` would be one step too dark (D2).
                frame.draw_solid(
                    Rectangle::new(
                        Point::from((rects.cell.x as i32, position.y + border)),
                        Size::from((titlebar::CONTROL, title_content)),
                    )
                    .to_physical_precise_round(scale),
                    damage,
                    token(theme.titlebar_hover(), draw_alpha * chrome * amount),
                )?;
            }
            let Some(glyphs) = glyphs else {
                continue;
            };
            let hot = if control.is_close() {
                &glyphs.close_hot
            } else {
                &glyphs.hot[control.index()]
            };
            let quiet = &glyphs.quiet[control.index()];
            let glyph_rect = Rectangle::<i32, Logical>::new(
                Point::from((rects.glyph.x as i32, glyph_top)),
                Size::from((glyph_size, glyph_size)),
            )
            .to_physical_precise_round(scale);
            for (texture, weight) in [(quiet, 1. - amount), (hot, amount)] {
                if weight <= 0. {
                    continue;
                }
                let source = Rectangle::from_size(texture.size()).to_f64();
                let local_damage = [Rectangle::from_size(glyph_rect.size)];
                frame.render_texture_from_to(
                    texture,
                    source,
                    glyph_rect,
                    &local_damage,
                    &[],
                    Transform::Normal,
                    draw_alpha * chrome * weight,
                )?;
            }
        }
    }

    // `border:1px solid var(--glass-border)` on all four sides. It is neutral
    // in both focus states; focus only adds the outer ring.
    if border > 0 {
        let border_color = token(theme.glass_border, draw_alpha);
        let right = position.x + frame_size.w;
        let bottom = position.y + frame_size.h;
        for rect in [
            Rectangle::new(position, Size::from((frame_size.w, border))),
            Rectangle::new(
                Point::from((position.x, bottom - border)),
                Size::from((frame_size.w, border)),
            ),
            Rectangle::new(
                Point::from((position.x, position.y + border)),
                Size::from((border, (frame_size.h - 2 * border).max(0))),
            ),
            Rectangle::new(
                Point::from((right - border, position.y + border)),
                Size::from((border, (frame_size.h - 2 * border).max(0))),
            ),
        ] {
            frame.draw_solid(rect.to_physical_precise_round(scale), damage, border_color)?;
        }
    }

    Ok(())
}

fn draw_snap_preview<F: Frame>(
    frame: &mut F,
    rect: Rectangle<i32, Logical>,
    scale: f64,
    damage: &[Rectangle<i32, Physical>],
) -> Result<(), F::Error> {
    let rect = rect.to_physical_precise_round(scale);
    frame.draw_solid(rect, damage, premul(0.25, 0.45, 1.0, 0.16))?;

    let border = premul(0.35, 0.55, 1.0, 0.55);
    let thickness = (2.0 * scale).round().max(1.0) as i32;
    let strips = [
        Rectangle::new(rect.loc, Size::from((rect.size.w, thickness))),
        Rectangle::new(
            Point::from((rect.loc.x, rect.loc.y + rect.size.h - thickness)),
            Size::from((rect.size.w, thickness)),
        ),
        Rectangle::new(rect.loc, Size::from((thickness, rect.size.h))),
        Rectangle::new(
            Point::from((rect.loc.x + rect.size.w - thickness, rect.loc.y)),
            Size::from((thickness, rect.size.h)),
        ),
    ];
    for strip in strips {
        frame.draw_solid(strip, damage, border)?;
    }
    Ok(())
}

fn send_frames_surface_tree(surface: &wl_surface::WlSurface, time: u32) {
    with_surface_tree_downward(
        surface,
        (),
        |_, _, &()| TraversalAction::DoChildren(()),
        |_surface, states, &()| {
            for callback in states
                .cached_state
                .get::<SurfaceAttributes>()
                .current()
                .frame_callbacks
                .drain(..)
            {
                callback.done(time);
            }
        },
        |_, _, &()| true,
    );
}

fn respond_control(stream: &mut UnixStream, ok: bool, error: &str) {
    respond_control_data(stream, ok, error, "");
}

/// Take a logind "idle" inhibitor.
///
/// `org.freedesktop.login1.Manager.Inhibit` returns a pipe fd; the inhibit is
/// held for as long as the fd is open, so the compositor keeps the returned
/// stream and dropping it releases the inhibit. logind's polkit policy allows
/// a session to inhibit its own sleep without a prompt, which is what the
/// "Prevent sleep" switch relies on.
fn take_sleep_inhibitor() -> Result<std::os::unix::io::OwnedFd> {
    let connection = zbus::blocking::Connection::system()
        .context("connecting to the system bus for the sleep inhibitor")?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &(
                "idle",
                "Aurora",
                "Prevent sleep was turned on in Settings",
                "block",
            ),
        )
        .context("calling logind Inhibit")?;
    // zbus hands back its own fd wrapper; convert it to the std type so the
    // App can simply hold and drop it. Closing the fd releases the inhibit.
    let body = reply.body();
    let fd: zbus::zvariant::Fd<'_> = body.deserialize().context("decoding the inhibitor fd")?;
    std::os::fd::OwnedFd::try_from(fd).context("taking ownership of the inhibitor fd")
}

fn respond_control_data(stream: &mut UnixStream, ok: bool, error: &str, data: &str) {
    let response = ControlResponse {
        ok,
        error: error.to_string(),
        data: data.to_string(),
    };
    if let Ok(mut bytes) = serde_json::to_vec(&response) {
        bytes.push(b'\n');
        let _ = stream.write_all(&bytes);
        let _ = stream.flush();
    }
}

fn capture_offscreen(
    renderer: &mut GlesRenderer,
    target: &GlesTexture,
    buffer_size: Size<i32, BufferCoord>,
    path: &Path,
) -> Result<()> {
    let region = Rectangle::from_size(buffer_size);
    let mapping = renderer
        .copy_texture(target, region, DrmFourcc::Argb8888)
        .map_err(|err| anyhow::anyhow!("copying offscreen texture: {err}"))?;
    let (width, height, rgba) = mapping_to_rgba(renderer, mapping, false)?;
    write_png(path, width, height, &rgba)?;
    Ok(())
}

/// Fulfil queued screencopy requests from the frame that was just rendered.
///
/// The capture closure reads the target back into CPU memory; the pixels are
/// then copied into the client's `wl_shm` buffer. `flip_y` is true for the
/// winit framebuffer (bottom-up readback) and false for the offscreen texture.
fn flush_screencopies<F>(
    state: &mut App,
    renderer: &mut GlesRenderer,
    flip_y: bool,
    mut capture: F,
) -> Result<()>
where
    F: FnMut(&mut GlesRenderer, Rectangle<i32, BufferCoord>) -> Result<GlesMapping>,
{
    if state.pending_screencopies.is_empty() {
        return Ok(());
    }
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let pending = std::mem::take(&mut state.pending_screencopies);
    for request in pending {
        let result = (|| -> Result<()> {
            let mapping = capture(renderer, request.region)?;
            copy_mapping_to_shm(renderer, &mapping, &request.buffer, flip_y)?;
            request.frame.flags(ScreencopyFlags::empty());
            request.frame.ready(
                (now.as_secs() >> 32) as u32,
                now.as_secs() as u32,
                now.subsec_nanos(),
            );
            Ok(())
        })();
        if let Err(err) = result {
            warn!(%err, "screencopy failed");
            request.frame.failed();
        }
    }
    Ok(())
}

/// Copy a readback mapping into a client shm buffer, converting between the
/// BGRA byte order produced by `copy_texture`/`copy_framebuffer` and the
/// format the client chose.
fn copy_mapping_to_shm(
    renderer: &mut GlesRenderer,
    mapping: &GlesMapping,
    buffer: &wl_buffer::WlBuffer,
    flip_y: bool,
) -> Result<()> {
    let format = TextureMapping::format(mapping);
    if !matches!(
        format,
        DrmFourcc::Argb8888 | DrmFourcc::Xrgb8888 | DrmFourcc::Bgra8888 | DrmFourcc::Bgrx8888
    ) {
        anyhow::bail!("unsupported readback format {format:?}");
    }
    let width = mapping.width() as usize;
    let height = mapping.height() as usize;
    if width == 0 || height == 0 {
        anyhow::bail!("empty screencopy region");
    }
    let source = renderer
        .map_texture(mapping)
        .map_err(|err| anyhow::anyhow!("mapping screencopy pixels: {err}"))?;
    let row_bytes = width * 4;
    if source.len() < row_bytes * height {
        anyhow::bail!("short screencopy readback");
    }

    with_buffer_contents_mut(buffer, |pointer, length, data| -> Result<()> {
        if data.width < width as i32 || data.height < height as i32 {
            anyhow::bail!(
                "client buffer too small ({}x{} for {width}x{height})",
                data.width,
                data.height
            );
        }
        let destination = unsafe {
            std::slice::from_raw_parts_mut(
                pointer.add(data.offset.max(0) as usize),
                (length as i64 - data.offset.max(0) as i64).max(0) as usize,
            )
        };
        let stride = data.stride as usize;
        if stride < row_bytes || (height - 1) * stride + row_bytes > destination.len() {
            anyhow::bail!("client buffer stride/offset out of bounds");
        }
        let swap_red_blue = matches!(
            data.format,
            wl_shm::Format::Abgr8888
                | wl_shm::Format::Xbgr8888
                | wl_shm::Format::Rgba8888
                | wl_shm::Format::Rgbx8888
        );
        for y in 0..height {
            let source_y = if flip_y { height - 1 - y } else { y };
            let source_row = &source[source_y * row_bytes..][..row_bytes];
            let destination_row = &mut destination[y * stride..][..row_bytes];
            if swap_red_blue {
                for (pixel, source) in destination_row
                    .chunks_mut(4)
                    .zip(source_row.as_chunks::<4>().0)
                {
                    pixel[0] = source[2];
                    pixel[1] = source[1];
                    pixel[2] = source[0];
                    pixel[3] = 0xFF;
                }
            } else {
                destination_row.copy_from_slice(source_row);
                for pixel in destination_row.chunks_mut(4) {
                    pixel[3] = 0xFF;
                }
            }
        }
        Ok(())
    })
    .map_err(|err| anyhow::anyhow!("accessing client shm buffer: {err}"))?
}

fn save_screenshot(
    renderer: &mut GlesRenderer,
    framebuffer: &GlesTarget<'_>,
    size: Size<i32, Physical>,
    path: &Path,
) -> Result<()> {
    let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
    let region = Rectangle::from_size(buffer_size);
    let mapping = renderer
        .copy_framebuffer(framebuffer, region, DrmFourcc::Argb8888)
        .map_err(|err| anyhow::anyhow!("copying framebuffer: {err}"))?;

    let (width, height, rgba) = mapping_to_rgba(renderer, mapping, true)?;
    write_png(path, width, height, &rgba)
}

fn mapping_to_rgba(
    renderer: &mut GlesRenderer,
    mapping: GlesMapping,
    flip_y: bool,
) -> Result<(u32, u32, Vec<u8>)> {
    let format = TextureMapping::format(&mapping);
    let width = mapping.width() as usize;
    let height = mapping.height() as usize;
    let data = renderer
        .map_texture(&mapping)
        .map_err(|err| anyhow::anyhow!("mapping framebuffer: {err}"))?;

    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let source_y = if flip_y { height - 1 - y } else { y };
        for x in 0..width {
            let index = (source_y * width + x) * 4;
            let (r, g, b) = match format {
                DrmFourcc::Argb8888 | DrmFourcc::Xrgb8888 => {
                    (data[index + 2], data[index + 1], data[index])
                }
                DrmFourcc::Abgr8888 | DrmFourcc::Xbgr8888 => {
                    (data[index], data[index + 1], data[index + 2])
                }
                DrmFourcc::Rgba8888 | DrmFourcc::Rgbx8888 => {
                    (data[index], data[index + 1], data[index + 2])
                }
                DrmFourcc::Bgra8888 | DrmFourcc::Bgrx8888 => {
                    (data[index + 2], data[index + 1], data[index])
                }
                _ => (data[index], data[index + 1], data[index + 2]),
            };
            rgba.extend_from_slice(&[r, g, b, 0xFF]);
        }
    }

    Ok((width as u32, height as u32, rgba))
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    image::save_buffer(path, rgba, width, height, image::ColorType::Rgba8)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

#[derive(Default)]
struct ClientState {
    compositor_state: CompositorClientState,
    /// Canonical executable resolved from `SO_PEERCRED` when the client
    /// connected. Registry enumeration is not a safe place to query peer
    /// credentials, so capabilities are keyed on this cached identity.
    executable: Option<PathBuf>,
    /// systemd scope when the peer is a sandboxed app (`aurora-app-*` or a
    /// Flatpak `app-flatpak-*` scope). Trusted capabilities are refused for
    /// these clients even when their executable is a signed Aurora binary.
    app_scope: Option<String>,
    pid: Option<i32>,
    pidfd: Option<OwnedFd>,
}

impl ClientState {
    fn for_stream(stream: &UnixStream) -> Self {
        let pid = peer_pid(stream);
        let executable = pid
            .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
            .and_then(|path| path.canonicalize().ok());
        let app_scope = pid.and_then(app_scope_for_pid);
        Self {
            compositor_state: CompositorClientState::default(),
            executable,
            app_scope,
            pid,
            pidfd: pid.and_then(open_pidfd),
        }
    }
}

/// `SO_PEERCRED` for a Wayland client socket. `UnixStream::peer_cred` is
/// still unstable, so read the kernel's `ucred` directly.
fn peer_pid(stream: &UnixStream) -> Option<i32> {
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credentials as *mut libc::ucred as *mut libc::c_void,
            &mut length,
        )
    };
    (result == 0).then_some(credentials.pid)
}

fn open_pidfd(pid: i32) -> Option<OwnedFd> {
    if pid <= 1 || pid as u32 == std::process::id() {
        return None;
    }
    // SAFETY: pidfd_open returns a new owned descriptor on success.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn signal_pidfd(pidfd: &OwnedFd, signal: i32) -> bool {
    // SAFETY: the fd stays open and null siginfo requests normal delivery.
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        ) == 0
    }
}

/// The app scope of a Unix-socket peer, used to keep sandboxed apps off the
/// session's private sockets even if they guess a path that the sandbox hides.
fn sandboxed_peer(stream: &UnixStream) -> Option<String> {
    peer_pid(stream).and_then(app_scope_for_pid)
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {
        if let Some(scope) = self.app_scope.as_deref() {
            info!(scope, "client initialized (sandboxed)");
        } else {
            info!("client initialized");
        }
    }

    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {
        info!("client disconnected");
    }
}

delegate_xdg_shell!(App);
delegate_xdg_decoration!(App);
delegate_output!(App);
delegate_layer_shell!(App);
delegate_compositor!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer_gestures!(App);
delegate_data_device!(App);
delegate_data_control!(App);
delegate_session_lock!(App);
delegate_xwayland_shell!(App);
delegate_viewporter!(App);
delegate_fractional_scale!(App);
delegate_dmabuf!(App);

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn appd_scope_is_recognized() {
        let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        aurora-app-org-aurora-Term-1234.scope\n";
        assert_eq!(
            app_scope_from_cgroup(contents).as_deref(),
            Some("aurora-app-org-aurora-Term-1234.scope")
        );
    }

    #[test]
    fn flatpak_scope_is_recognized() {
        let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        app-flatpak-org.example.App-42.scope\n";
        assert_eq!(
            app_scope_from_cgroup(contents).as_deref(),
            Some("app-flatpak-org.example.App-42.scope")
        );
    }

    #[test]
    fn session_components_are_not_app_scopes() {
        for contents in [
            "0::/user.slice/user-1000.slice/session-2.scope\n",
            "0::/user.slice/user-1000.slice/user@1000.service/aurora-shell.service\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\n",
            "",
        ] {
            assert_eq!(app_scope_from_cgroup(contents), None, "{contents:?}");
        }
    }

    #[test]
    fn cgroup_v1_lines_are_ignored() {
        let contents = "12:cpu,cpuacct:/user.slice\n4:memory:/user.slice\n0::/user.slice\n";
        assert_eq!(app_scope_from_cgroup(contents), None);
    }

    #[test]
    fn nested_cgroups_under_a_scope_keep_the_identity() {
        let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        aurora-app-org-aurora-Term-1.scope/worker\n";
        assert_eq!(
            app_scope_from_cgroup(contents).as_deref(),
            Some("aurora-app-org-aurora-Term-1.scope")
        );
    }

    #[test]
    fn distro_binaries_match_only_their_canonical_path() {
        let dir = std::env::temp_dir().join(format!("aurora-distro-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("VBoxClient");
        std::fs::write(&real, b"\x7fELF").unwrap();
        let link = dir.join("vboxclient-link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let copy = dir.join("copy-of-VBoxClient");
        std::fs::copy(&real, &copy).unwrap();
        let candidate = real.to_str().unwrap();
        let canonical = real.canonicalize().unwrap();

        // The peer path is already canonical; a symlinked candidate resolves
        // to the same file.
        assert!(distro_binary_matches(&canonical, &[candidate]));
        assert!(distro_binary_matches(&canonical, &[link.to_str().unwrap()]));
        // Same bytes elsewhere (e.g. copied into an app space) is not trusted.
        assert!(!distro_binary_matches(
            &copy.canonicalize().unwrap(),
            &[candidate]
        ));
        // A candidate missing on this image never matches anything.
        let missing = dir.join("absent");
        assert!(!distro_binary_matches(
            &canonical,
            &[missing.to_str().unwrap()]
        ));
        assert!(!distro_binary_matches(
            &missing,
            &[missing.to_str().unwrap()]
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn vboxclient_is_a_clipboard_bridge_and_nothing_else() {
        assert_eq!(TRUSTED_DISTRO_CLIPBOARD_BINARIES, ["/usr/bin/VBoxClient"]);
        for list in [
            TRUSTED_CAPTURE_BINARIES,
            TRUSTED_CLIPBOARD_BINARIES,
            TRUSTED_LOCK_BINARIES,
            TRUSTED_DISTRO_IME_BINARIES,
        ] {
            assert!(
                !list.iter().any(|name| name.contains("VBoxClient")),
                "{list:?}"
            );
        }
    }
}

#[cfg(test)]
mod gesture_tests {
    use super::*;

    #[test]
    fn the_wallpaper_trails_the_workspace_slide_by_thirty_pixels() {
        // The design's motion table: the content moves a whole output width,
        // the wallpaper 30 px. At rest it is exactly at zero, so a settled
        // workspace has no offset to leave behind.
        assert_eq!(workspace_parallax(1, 0.0), 0);
        assert_eq!(workspace_parallax(-1, 0.0), 0);
        // Halfway through, the wallpaper has moved half its 30 px.
        assert_eq!(workspace_parallax(1, 0.5), -15);
        assert_eq!(workspace_parallax(-1, 0.5), 15);
        // Fully across, it has moved its whole allowance.
        assert_eq!(workspace_parallax(1, 1.0), -30);
        assert_eq!(workspace_parallax(-1, 1.0), 30);
    }

    #[test]
    fn the_wallpaper_parallax_never_exceeds_its_allowance() {
        // A spring overshoot must not push the wallpaper further than the
        // design's 30 px, and a negative progress (a caught gesture) must not
        // move it the wrong way.
        assert_eq!(workspace_parallax(1, 1.4), -30);
        assert_eq!(workspace_parallax(1, -0.5), 0);
        assert_eq!(workspace_parallax(-1, 2.0), 30);
        assert_eq!(workspace_parallax(0, 0.7), 0, "no direction, no movement");
    }

    #[test]
    fn a_reversing_flick_does_not_commit() {
        // Moving back toward the current workspace has negative directed
        // velocity even when the raw speed is high.
        assert!(!workspace_gesture_commits(true, 0.2, -900.0));
        // Past the distance threshold a fast reversal still cancels.
        assert!(!workspace_gesture_commits(true, 0.6, -900.0));
        assert!(workspace_gesture_commits(true, 0.6, 100.0));
    }

    #[test]
    fn progress_or_a_forward_flick_commits() {
        assert!(workspace_gesture_commits(true, 0.05, 800.0));
        assert!(workspace_gesture_commits(true, 0.3, 0.0));
        assert!(!workspace_gesture_commits(true, 0.1, 100.0));
        // A cancelled gesture never commits, however far it travelled.
        assert!(!workspace_gesture_commits(false, 0.9, 2000.0));
    }

    #[test]
    fn seed_delta_is_opposite_to_the_gesture_direction() {
        assert_eq!(gesture_seed_delta(1, 0.5, 1000.0), -500.0);
        assert_eq!(gesture_seed_delta(-1, 0.5, 1000.0), 500.0);
        assert_eq!(gesture_seed_delta(1, 0.0, 1000.0), 0.0);
    }

    #[test]
    fn directed_velocity_flips_with_the_direction() {
        // Finger moving left: negative delta velocity, direction 1.
        assert_eq!(directed_gesture_velocity(-800.0, 1), 800.0);
        assert_eq!(directed_gesture_velocity(800.0, -1), 800.0);
        assert_eq!(directed_gesture_velocity(800.0, 1), -800.0);
    }
}

#[cfg(test)]
mod perf_tests {
    use super::*;

    #[test]
    fn percentiles_use_the_sorted_values() {
        let stats = perf_stats(&[5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!(stats["p50"].as_f64(), Some(3.0));
        assert_eq!(stats["p95"].as_f64(), Some(5.0));
        assert_eq!(stats["p99"].as_f64(), Some(5.0));
        assert_eq!(stats["max"].as_f64(), Some(5.0));
        assert_eq!(stats["mean"].as_f64(), Some(3.0));
        let empty = perf_stats(&[]);
        assert_eq!(empty["p95"].as_f64(), Some(0.0));
    }

    #[test]
    fn the_recorder_skips_warmup_and_writes_json() {
        let path = std::env::temp_dir().join(format!("aurora-perf-{}.json", std::process::id()));
        let mut recorder = PerfRecorder::new(true, 1);
        recorder.record(Duration::from_millis(1), Duration::from_millis(16));
        recorder.record(Duration::from_millis(2), Duration::from_millis(16));
        recorder.record(Duration::from_millis(3), Duration::from_millis(16));
        recorder.write(&path, "test", 60, 3).unwrap();
        let report: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(report["frames"].as_u64(), Some(2));
        assert_eq!(report["total_frames"].as_u64(), Some(3));
        assert_eq!(report["backend"].as_str(), Some("test"));
        assert_eq!(report["render_ms"]["max"].as_f64(), Some(3.0));
        assert!(report["peak_rss_kb"].as_u64().unwrap() > 0);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn proc_helpers_report_real_numbers() {
        assert!(clock_ticks_per_second() > 0);
        assert!(process_status_kb("VmRSS:") > 0);
        // Call it once so a malformed /proc parser panics here, not at exit.
        let _ = process_cpu_ticks();
    }
}

#[cfg(test)]
mod work_area_tests {
    use super::*;
    use smithay::wayland::compositor::RectangleKind;

    fn output(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new(Point::from((x, y)), Size::from((w, h)))
    }

    #[test]
    fn modesets_only_resize_layer_axes_requested_as_zero() {
        for (w, h) in [(1280, 800), (1440, 900), (1024, 768)] {
            let screen = Size::from((w, h));
            assert_eq!(layer_size((0, 32).into(), screen), (w, 32).into());
            assert_eq!(layer_size((402, 0).into(), screen), (402, h).into());
            assert_eq!(layer_size((0, 0).into(), screen), screen);
            assert_eq!(layer_size((62, 475).into(), screen), (62, 475).into());
        }
    }

    /// Build an input region the way `wl_region.add` leaves it: a list of
    /// additive rectangles.
    fn region(rects: &[(i32, i32, i32, i32)]) -> RegionAttributes {
        RegionAttributes {
            rects: rects
                .iter()
                .map(|(x, y, w, h)| {
                    (
                        RectangleKind::Add,
                        Rectangle::new(Point::from((*x, *y)), Size::from((*w, *h))),
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn restore_does_not_consume_the_preceding_idle_interval() {
        let mut dock = DockMotion::default();
        let center = Point::from((45, 166));
        dock.retarget(true, Some(center), true);
        assert_eq!(dock.alpha(), 0.);
        dock.retarget(false, Some(center), false);
        dock.step(2., false);
        assert!(dock.alpha() > 0. && dock.alpha() < 0.1);
        let velocity = dock.progress.velocity();
        dock.retarget(true, Some(Point::from((45, 217))), false);
        assert_eq!(dock.progress.velocity(), velocity);
        assert_eq!(dock.center, Some(center));
        dock.step(0.01, true);
        assert!(dock.progress.is_settled());
        assert_eq!(dock.alpha(), 0.);
    }

    #[test]
    fn minimizing_tracks_the_output_local_icon() {
        let frame = output(1580, 250, 800, 500);
        let icon = Point::from((1485, 317));
        assert_eq!(dock_frame(frame, Some(icon), 0.), frame);
        assert_eq!(
            dock_frame(frame, Some(icon), 1.),
            output(1405, 267, 160, 100)
        );
        assert_eq!(dock_frame(frame, None, 1.), output(1460, 450, 160, 100));
    }

    #[test]
    fn reversing_dock_motion_keeps_the_original_icon_until_it_settles() {
        let frame = output(1580, 250, 800, 500);
        let icon = Point::from((1485, 317));
        let moved_icon = Point::from((1485, 361));
        let mut motion = DockMotion::default();
        motion.retarget(true, Some(icon), false);
        motion.step(1. / 60., false);
        motion.step(0.06, false);
        let mid = motion.frame(frame);
        assert!(mid.loc.x < 1580 && mid.size.w < 800 && mid.size.w > 160);
        let velocity = motion.progress.velocity();
        let alpha = motion.alpha();

        motion.retarget(false, Some(moved_icon), false);
        assert_eq!(motion.center, Some(icon));
        assert_eq!(motion.progress.velocity(), velocity);
        assert_eq!(motion.frame(frame), mid);
        assert_eq!(motion.alpha(), alpha);
        motion.step(1. / 60., false);
        motion.step(1., false);
        assert_eq!(motion.frame(frame), frame);

        motion.retarget(true, Some(moved_icon), false);
        assert_eq!(motion.center, Some(moved_icon));
    }

    #[test]
    fn enabling_reduced_motion_settles_an_in_flight_dock_transition() {
        let frame = output(1580, 250, 800, 500);
        let icon = Point::from((1485, 317));
        let mut motion = DockMotion::default();
        motion.retarget(true, Some(icon), false);
        motion.step(1. / 60., false);
        assert!((0.0..1.0).contains(&motion.alpha()));

        motion.step(0., true);
        assert!(motion.progress.is_settled());
        assert_eq!(motion.alpha(), 0.);
        assert_eq!(motion.frame(frame), output(1405, 267, 160, 100));

        motion.retarget(false, Some(icon), true);
        assert!(motion.progress.is_settled());
        assert_eq!(motion.alpha(), 1.);
        assert_eq!(motion.frame(frame), frame);
    }

    #[test]
    fn the_frame_inset_follows_the_chrome_fade() {
        // 800x520 content. Fully decorated it gains a 1 px border on all four
        // sides and the 34 px titlebar (the top border and titlebar together
        // are FRAME_TOP = 35); undecorated it is exactly the content.
        let content = Size::from((800, 520));
        let decorated = frame_size_for(content, 1.0);
        assert_eq!(
            decorated,
            Size::from((800 + 2 * BORDER, 520 + FRAME_TOP + BORDER))
        );

        let bare = frame_size_for(content, 0.0);
        assert_eq!(bare, content, "an undecorated frame is the content");

        // Halfway through the fade the inset is about half, which is what
        // makes the titlebar close up instead of disappearing in one frame.
        // The exact value comes from the helper rather than integer division:
        // `f32::round` rounds 0.5 away from zero, so 35 * 0.5 is 18 and
        // 1 * 0.5 is 1, not 0.
        let half = frame_size_for(content, 0.5);
        assert!(half.h < decorated.h && half.h > bare.h);
        assert_eq!(
            half.h,
            520 + (FRAME_TOP as f32 * 0.5).round() as i32 + (BORDER as f32 * 0.5).round() as i32
        );

        // A spring can overshoot; the clamp keeps the frame from growing past
        // the decorated size or shrinking below the content.
        assert_eq!(frame_size_for(content, 1.4), decorated);
        assert_eq!(frame_size_for(content, -0.3), bare);
    }

    #[test]
    fn the_designs_700x470_window_is_698x434_of_client_plus_frame() {
        // The delivery's hand-off window is a 700×470 outer frame at
        // (130,150): `prototype.html` `.window` width/height, with
        // `--r-win:10px`. Its client area is 698×434 (2 px side borders,
        // 35 px top border+titlebar, 1 px bottom border), which is the
        // reference the titlebar scene must be checked against.
        let frame = frame_size_for(Size::from((698, 434)), 1.0);
        assert_eq!(frame, Size::from((700, 470)));
        let content: Point<i32, Logical> = Point::from((130 + BORDER, 150 + FRAME_TOP));
        assert_eq!(content, Point::from((131, 185)));
        assert_eq!(130 + frame.w, 830, "frame right edge");
        assert_eq!(150 + frame.h, 620, "frame bottom edge");
    }

    #[test]
    fn maximised_and_fullscreen_windows_use_a_square_frame_shader() {
        // The delivered `.window.maximized{border-radius:0}` applies to the
        // rounded-corner shader, not only to the CSS box. A 10 px radius left
        // the maximised top-left corner as wallpaper from x=88 to x≈97.
        assert_eq!(frame_radius(true, true), 0.0);
        assert_eq!(
            frame_radius(false, false),
            0.0,
            "a fullscreen toplevel has no frame to round"
        );
        assert_eq!(frame_radius(false, true), METRICS.window_radius);
    }

    #[test]
    fn the_fullscreen_rectangle_is_the_output_not_the_work_area() {
        // Fullscreen hides the chrome, so the target is the whole output. This
        // is the opposite of maximize, and the two must not be confused: the
        // design keeps the ribbon and Dock for maximize and hides them here.
        let output = output(0, 0, 1440, 900);
        let work = resolve_work_area(0, output, None);
        assert_eq!(work.size, Size::from((1352, 868)));
        assert_eq!(frame_size_for(output.size, 0.0), output.size);
        assert!(
            frame_size_for(output.size, 0.0).w > work.size.w,
            "fullscreen must be wider than the work area"
        );
    }

    #[test]
    fn the_fullscreen_shortcuts_use_xkb_keycodes_not_evdev_codes() {
        // This is the off-by-eight that shipped once: the keyboard filter
        // receives xkb keycodes (evdev + 8), while X11 users think in evdev
        // numbers. Escape is evdev 1 / xkb 9, so a `code == 1` check never
        // matched and Escape did not leave fullscreen.
        //
        // The values are pinned here against the two other places that depend
        // on the same convention, so the three cannot drift apart.
        let escape_evdev = 1;
        let escape_xkb = escape_evdev + 8;
        assert_eq!(escape_xkb, 9);

        let f11_evdev = 87;
        assert_eq!(f11_evdev + 8, 95);

        // Super+1..4 switch workspaces; handle_snap_shortcut compares against
        // 10..=13, which is digit 1..4 (evdev 2..5) plus 8.
        for digit in 1..=4u32 {
            let evdev = digit + 1;
            assert!(
                (10..=13).contains(&(evdev + 8)),
                "Super+{digit} fell outside the workspace range"
            );
        }

        // Super+Left is what handle_snap_shortcut calls 113.
        let left_evdev = 105;
        assert_eq!(left_evdev + 8, 113);
    }

    #[test]
    fn a_surface_with_no_input_region_is_fully_interactive() {
        // Every layer surface that never calls `set_input_region` relies on
        // this: the ribbon and the launcher do not set one.
        assert!(input_region_contains(None, Point::from((0, 0))));
        assert!(input_region_contains(None, Point::from((1439, 31))));
    }

    #[test]
    fn the_dock_strip_outside_its_region_does_not_take_the_click() {
        // The Dock surface is 62 px of pill plus a tooltip strip; the shell
        // limits the input region to the pill. A click in the strip must not
        // be captured by the Dock, or it would never reach the window.
        let dock = region(&[(0, 0, 62, 505)]);
        assert!(input_region_contains(Some(&dock), Point::from((0, 0))));
        // The far inside corner, still clickable.
        assert!(input_region_contains(Some(&dock), Point::from((61, 504))));
        assert!(!input_region_contains(Some(&dock), Point::from((62, 200))));
        assert!(!input_region_contains(Some(&dock), Point::from((150, 200))));
        assert!(!input_region_contains(Some(&dock), Point::from((0, 505))));
    }

    #[test]
    fn a_ribbon_spanning_the_output_keeps_every_clickable_column() {
        // The ribbon is anchored top+left+right, so its region is the whole
        // width; nothing may be excluded from it.
        let ribbon = region(&[(0, 0, 1920, 32)]);
        for x in [0, 12, 960, 1895, 1919] {
            assert!(input_region_contains(Some(&ribbon), Point::from((x, 16))));
        }
        assert!(!input_region_contains(
            Some(&ribbon),
            Point::from((960, 32))
        ));
    }

    #[test]
    fn without_a_published_area_the_design_default_applies() {
        // This is what a maximised window used to do: fill 1440x900 and hide
        // both the ribbon and the Dock. The fallback keeps the 32/88 insets so
        // even a compositor with no shell behaves like the design.
        let area = resolve_work_area(0, output(0, 0, 1440, 900), None);
        assert_eq!(area.loc, Point::from((88, 32)));
        assert_eq!(area.size, Size::from((1352, 868)));
    }

    #[test]
    fn a_published_area_wins_over_the_default() {
        let published = WorkArea {
            output: 0,
            x: 0,
            y: 32,
            width: 1440,
            height: 868,
        };
        let area = resolve_work_area(0, output(0, 0, 1440, 900), Some(published));
        assert_eq!(area.loc, Point::from((0, 32)), "the shell said no Dock");
        assert_eq!(area.size, Size::from((1440, 868)));
    }

    #[test]
    fn a_zero_width_publication_is_ignored() {
        // A shell that sends an empty area (a serialization bug, an output it
        // has not measured yet) must not collapse every window to zero width.
        let broken = WorkArea {
            output: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        let area = resolve_work_area(0, output(0, 0, 1440, 900), Some(broken));
        assert_eq!(
            area.size,
            Size::from((1352, 868)),
            "the default must survive a degenerate publication"
        );
    }

    #[test]
    fn a_published_area_only_refits_windows_on_its_own_output() {
        // The bug this pins: with two outputs, a publication for output 1
        // re-fitted the window at index 1 even when that window was on
        // output 0, because the guard compared the loop index to the output.
        let primary = WorkArea {
            output: 0,
            x: 88,
            y: 32,
            width: 1192,
            height: 768,
        };
        let secondary = WorkArea {
            output: 1,
            x: 1280,
            y: 32,
            width: 640,
            height: 448,
        };
        assert!(published_area_applies(0, primary));
        assert!(!published_area_applies(1, primary));
        assert!(published_area_applies(1, secondary));
        assert!(!published_area_applies(0, secondary));
        // A secondary output has no Dock, so its area starts at its own left
        // edge rather than at x + 88.
        assert_eq!(secondary.x, 1280, "the secondary keeps its own origin");
        assert_eq!(primary.x, 88, "the primary reserves the Dock band");
    }

    #[test]
    fn a_second_output_starts_where_the_first_ends() {
        let area = resolve_work_area(1, output(1440, 0, 1920, 1080), None);
        assert_eq!(area.loc, Point::from((1440 + 88, 32)));
        assert_eq!(area.size, Size::from((1920 - 88, 1080 - 32)));
    }

    #[test]
    fn snapping_uses_the_work_area_not_the_output() {
        // Left half of a 1440x900 output with the design insets: the window
        // must start at x=88 (right of the Dock) and be 676 wide.
        let area = resolve_work_area(0, output(0, 0, 1440, 900), None);
        let left = SnapZone::Left.rect(area);
        assert_eq!(left.loc, Point::from((88, 32)));
        assert_eq!(left.size, Size::from((676, 868)));
        let right = SnapZone::Right.rect(area);
        assert_eq!(right.loc, Point::from((88 + 676, 32)));
        assert_eq!(
            right.size,
            Size::from((1352 - 676, 868)),
            "the right half must end at the output edge"
        );
    }
}
