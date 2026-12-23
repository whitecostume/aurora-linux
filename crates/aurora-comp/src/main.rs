mod compat;
mod control;
mod cursor;
mod input;
use cursor::*;
use input::*;
mod output_mgmt;
use output_mgmt::*;
mod render_assets;
use render_assets::*;
mod shell_ipc;
use shell_ipc::*;
mod trust;
use trust::*;
mod window_mgmt;
use window_mgmt::*;
mod drm;
mod effects;
use effects::{BLUR_SHADER, SHADOW_MARGIN, WINDOW_SHADOW_SHADER};
mod ime_guard;
mod live_perf;
mod output;
mod overview;
mod perf_osd;
mod planes;
mod render;
use render::*;
mod schedule;
mod session;
mod surface_anim;
mod switcher;
mod test_hooks;
pub(crate) mod l10n {
    include!(concat!(env!("OUT_DIR"), "/i18n_comp.rs"));
}
mod timing;
mod titlebar;
mod vulkan_probe;
mod xwayland;

use aurora_common::wallpaper;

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
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use aurora_common::{
    init_tracing,
    ipc::{
        CONTROL_SOCKET_NAME, ControlErrorCode, DisplayMode, MediaKey, NOTIFY_SOCKET_NAME,
        NotifyMessage, OutputInfo, SHELL_SOCKET_NAME, ShellCommand, ShellEvent, WindowInfo,
        WorkArea,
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
    X11Surface, X11Wm, XWaylandClientData, XwmHandler,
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
                GlesFrame, GlesMapping, GlesRenderer, GlesTexProgram, GlesTexture, Uniform,
                UniformName, UniformType,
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

    #[cfg(feature = "test-hooks")]
    #[command(flatten)]
    test: test_hooks::TestArgs,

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
/// `.win-controls .close:hover{color:#FF6B6B}`: the design uses this literal
/// in both themes, not the light theme's darker `danger` token.
const CLOSE_HOVER: [u8; 4] = [0xFF, 0x6B, 0x6B, 0xFF];

mod window;
use window::{
    ClosingWindow, FullscreenRestore, ManagedWindow, WindowLifecycle, WindowLookup, WindowState,
    X11Popup, X11Window, XdgWindow,
};
#[cfg(test)]
use window::{DockMotion, dock_frame};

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

    windows: Vec<ManagedWindow>,
    /// Server side of the Wayland connection, owned by the backend loop that
    /// drives it. The DRM loop has no per-iteration Wayland source wakeup, so
    /// it flushes from its own timer instead.
    display: Option<Display<App>>,
    display_handle: DisplayHandle,
    active: Option<WlSurface>,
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
    timing: timing::Timing,
    compat: compat::Compat,
    xwayland_shell_state: XWaylandShellState,
    /// The running X11 window manager, set once XWayland is ready.
    x11_wm: Option<X11Wm>,
    /// Only the advertised formats, never clipboard contents.
    x11_clipboard_formats: Vec<String>,
    /// The nested X11 loop's handle, used to start the X11 WM.
    x11_loop_handle: Option<smithay::reexports::calloop::LoopHandle<'static, App>>,
    /// The XWayland server's Wayland client, needed by `X11Wm::start_wm`.
    x11_client: Option<Client>,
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
    separate_cursor: bool,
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
    pointer_only: bool,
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
    ipc_wake: Option<aurora_common::wake::Peers>,
    control_pending: Vec<control::Pending>,
    live_perf: live_perf::LivePerf,
    perf_osd: Option<perf_osd::PerfOsd>,
    pending_screenshot: Option<(PathBuf, UnixStream)>,
    snap_preview: Option<Rectangle<i32, Logical>>,
    closing_windows: Vec<ClosingWindow>,
    surface_anims: Vec<surface_anim::SurfaceAnimData>,
    /// The Live ISO has no shell to restore an accidentally windowed kiosk.
    installer_kiosk: bool,
    #[cfg(feature = "test-hooks")]
    test: test_hooks::TestState,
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
    overview_card_program: Option<GlesTexProgram>,
    shadow_program: Option<GlesTexProgram>,
    shadow_program_failed: bool,
    blur_program: Option<GlesTexProgram>,
    blur_program_failed: bool,
    wallpaper: Option<GlesTexture>,
    wallpaper_opaque: bool,
    wallpaper_key: Option<WallpaperKey>,
    /// Native DRM state; `None` for the winit/headless backends.
    drm: crate::drm::DrmHandle,
    virtual_desktops: Vec<planes::Desktop>,
    virtual_damage: Option<render::VirtualDamage>,
    window_texture_cache: render::WindowCache,
    /// Four window-control glyphs in the three design colours, rebuilt only
    /// when the theme or scale changes.
    control_glyphs: Option<ControlGlyphs>,
    /// Offscreen scene target for the winit backend. Acrylic layers must
    /// sample the composited scene before they are drawn, and a window
    /// framebuffer cannot be sampled as a texture.
    scene_texture: Option<(Size<i32, BufferCoord>, GlesTexture)>,
    acrylic_program: Option<GlesTexProgram>,
    acrylic_program_failed: bool,
    /// Scratch targets keyed by expanded sample size and reduction level.
    acrylic_chains: HashMap<(i32, i32, u32), AcrylicChain>,
    acrylic_inputs: Vec<GlesTexture>,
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

impl App {
    fn next_serial(&mut self) -> Serial {
        self.serial = self.serial.wrapping_add(1);
        if self.serial == 0 {
            self.serial = 1;
        }
        Serial::from(self.serial)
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
            for window in self
                .windows
                .iter_mut()
                .filter_map(ManagedWindow::as_xdg_mut)
            {
                let progress = &mut window.dock.progress;
                progress.snap_to(progress.target());
                window.opacity.snap_to(window.opacity.target());
                window.slide.snap_to(window.slide.target());
                window.motion.pos_x.snap_to(window.motion.pos_x.target());
                window.motion.pos_y.snap_to(window.motion.pos_y.target());
                window.motion.size_w.snap_to(window.motion.size_w.target());
                window.motion.size_h.snap_to(window.motion.size_h.target());
                window.chrome.snap_to(window.chrome.target());
            }
            for window in self
                .windows
                .iter_mut()
                .filter_map(ManagedWindow::as_x11_mut)
            {
                let progress = &mut window.dock.progress;
                progress.snap_to(progress.target());
                window.lifecycle.snap();
                window.transition = None;
            }
            self.closing_windows.clear();
            if let Some(switcher) = self.switcher.as_mut() {
                switcher.snap();
            }
            for output in &mut self.layout.outputs {
                output.workspace_transition = None;
            }
            self.update_workspace_projection();
        }
        for index in 0..self.windows.len() {
            self.rasterize_title(index);
        }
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
}

fn main() -> Result<()> {
    init_tracing();
    let args = Args::parse();
    if let Some(ms) = args.perf_sample_ms {
        return live_perf::sample_session(ms);
    }
    test_hooks::init_app_scope(&args);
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
    // Compositor-driven surface animations for trusted shell components (3.1).
    let _anim_global = dh.create_global::<App, surface_anim::OrgAuroraAnimManagerV1, ()>(1, ());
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
    #[cfg(feature = "test-hooks")]
    let test = test_hooks::TestState::from_args(args)?;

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
        timing: timing::Timing::new(&dh),
        compat: compat::Compat::new(&dh),
        pointer_gestures_state,
        xwayland_shell_state,
        x11_wm: None,
        x11_clipboard_formats: Vec::new(),
        x11_loop_handle: None,
        x11_client: None,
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
        separate_cursor: false,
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
        last_input_at: test_hooks::initial_last_input(args),
        pointer_only: false,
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
        ipc_wake: None,
        control_pending: Vec::new(),
        live_perf: live_perf::LivePerf::new(args.backend),
        // Opt out at session start so the sampler itself cannot wake an
        // idle compositor or prevent primary-plane scanout during benchmarks.
        perf_osd: (aurora_common::DEVELOPMENT_IMAGE
            && std::env::var_os("AURORA_PERF_OSD").as_deref() != Some(std::ffi::OsStr::new("0")))
        .then(perf_osd::PerfOsd::new),
        pending_screenshot: None,
        snap_preview: None,
        closing_windows: Vec::new(),
        surface_anims: Vec::new(),
        installer_kiosk: args.spawn_installer,
        #[cfg(feature = "test-hooks")]
        test,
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
        overview_card_program: None,
        shadow_program: None,
        shadow_program_failed: false,
        blur_program: None,
        blur_program_failed: false,
        wallpaper: None,
        wallpaper_opaque: false,
        wallpaper_key: None,
        drm: crate::drm::empty_handle(),
        virtual_desktops: Vec::new(),
        virtual_damage: None,
        window_texture_cache: Default::default(),
        control_glyphs: None,
        scene_texture: None,
        acrylic_program: None,
        acrylic_program_failed: false,
        acrylic_chains: HashMap::new(),
        acrylic_inputs: Vec::new(),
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
    crate::compat::signal_ready_fd();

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
    state.enable_dmabuf(backend.renderer(), None);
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
        state.live_perf.wakeup();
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
            state.live_perf.begin_gpu(backend.renderer());
            let result = render_winit(&mut state, &mut backend, &args);
            state.live_perf.end_gpu(backend.renderer(), result.is_ok());
            captured = result?;
            state.frames += 1;
            state.finish_virtual_frame();
            state.record_render(frame_started, args.frame_skip_enabled());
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
            && !test_hooks::dnd_screenshot_pending(&args)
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
    state.enable_dmabuf(&renderer, None);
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

    let mut refresh = state.layout.max_refresh_hz();
    let mut frame_interval = Duration::from_secs_f64(1.0 / refresh as f64);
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
        state.live_perf.wakeup();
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
        // DRM advances these before drawing, outside the presenter borrow.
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
            state.live_perf.begin_gpu(&mut renderer);
            let result = render_scene(
                &mut state,
                &mut renderer,
                &mut target,
                output_size,
                buffer_size,
                &args,
            );
            state.live_perf.end_gpu(&mut renderer, result.is_ok());
            captured = result?;
            state.frames += 1;
            state.finish_virtual_frame();
            state.record_render(frame_started, args.frame_skip_enabled());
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
            && !test_hooks::dnd_screenshot_pending(&args)
            && state.frames > args.screenshot_frame + 2
        {
            break;
        }

        let active_refresh = state.layout.max_refresh_hz();
        if active_refresh != refresh {
            refresh = active_refresh;
            frame_interval = Duration::from_secs_f64(1.0 / refresh as f64);
            info!(refresh, "headless frame clock updated");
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
