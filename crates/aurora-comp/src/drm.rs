//! Native DRM/KMS backend: libseat session, udev discovery, libinput and
//! GBM/GLES scan-out.
//!
//! A connector owns its damage history, plane assignment and frame clock.
//! Captures and effects can still use the shared GLES scene as a fallback.

use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
    os::fd::AsFd,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use aurora_common::{ipc::DisplayMode, settings::Settings};
use drm_fourcc::DrmFourcc;
use rustix::fs::OFlags;
use smithay::{
    backend::{
        allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        drm::{
            DrmDevice, DrmDeviceFd, DrmDeviceNotifier, DrmEvent, DrmNode,
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{EGLContext, EGLDisplay, context::GlAttributes},
        input::{
            AbsolutePositionEvent, Event as _, GestureBeginEvent as _, GestureEndEvent as _,
            GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _, InputEvent, KeyState,
            KeyboardKeyEvent, PointerButtonEvent, PointerMotionEvent, TouchEvent,
        },
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            Color32F, ImportDma, Offscreen, Texture,
            element::{
                Kind,
                texture::{TextureBuffer, TextureRenderElement},
            },
            gles::{GlesRenderer, GlesTexture},
        },
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev::{UdevBackend, UdevEvent},
    },
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken, generic::Generic,
        },
        drm::control::{Mode as DrmMode, ModeTypeFlags, connector, crtc},
        input::{Device, Libinput},
        wayland_server::{Resource, backend::ObjectId},
    },
    utils::{DeviceFd, Logical, Physical, Point, Rectangle, Size, Transform},
};
use tracing::{info, warn};

use crate::{
    App, Args, OutputSpec, Session as AuroraSession, output::OutputState, prepare_output,
    render_scene, setup_session_with_outputs, spawn_demo_clients,
};

type OutputManager = DrmOutputManager<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<ObjectId>,
    DrmDeviceFd,
>;
type Presenter = DrmOutput<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<ObjectId>,
    DrmDeviceFd,
>;
use crate::planes::{OutputElement as Element, Planes};
use smithay::backend::renderer::damage::OutputDamageTracker;

const RESCUE_VT: i32 = 6;
const RESCUE_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

// Smithay's libinput backend adds 8 to Linux input-event-codes.h keycodes.
const RESCUE_F6: u32 = 64 + 8;
const LEFT_CTRL: u32 = 29 + 8;
const RIGHT_CTRL: u32 = 97 + 8;
const LEFT_ALT: u32 = 56 + 8;
const RIGHT_ALT: u32 = 100 + 8;

#[derive(Debug, PartialEq, Eq)]
enum RescueKeyAction {
    Forward,
    Consume,
    Switch,
}

#[derive(Default)]
struct RescueKeys {
    modifiers: HashSet<u32>,
    // Keep the press and release together even if modifiers change in between.
    f6_intercepted: Option<bool>,
}

impl RescueKeys {
    fn key_event(&mut self, code: u32, state: KeyState) -> RescueKeyAction {
        let pressed = state == KeyState::Pressed;
        match code {
            LEFT_CTRL | RIGHT_CTRL | LEFT_ALT | RIGHT_ALT => {
                if pressed {
                    self.modifiers.insert(code);
                } else {
                    self.modifiers.remove(&code);
                }
            }
            RESCUE_F6 if pressed => {
                if let Some(intercepted) = self.f6_intercepted {
                    return if intercepted {
                        RescueKeyAction::Consume
                    } else {
                        RescueKeyAction::Forward
                    };
                }
                let ctrl =
                    self.modifiers.contains(&LEFT_CTRL) || self.modifiers.contains(&RIGHT_CTRL);
                let alt = self.modifiers.contains(&LEFT_ALT) || self.modifiers.contains(&RIGHT_ALT);
                self.f6_intercepted = Some(ctrl && alt);
                if ctrl && alt {
                    return RescueKeyAction::Switch;
                }
            }
            RESCUE_F6 if self.f6_intercepted.take() == Some(true) => {
                return RescueKeyAction::Consume;
            }
            _ => {}
        }
        RescueKeyAction::Forward
    }
}

pub(crate) type DrmHandle = Rc<RefCell<Option<DrmRuntime>>>;

pub(crate) fn empty_handle() -> DrmHandle {
    Rc::new(RefCell::new(None))
}

struct InitializedDevice {
    node: DrmNode,
    notifier: DrmDeviceNotifier,
    renderer: GlesRenderer,
    manager: OutputManager,
    surfaces: Vec<SurfaceState>,
    outputs: Vec<(OutputState, Point<i32, Logical>, bool)>,
}

fn open_drm_device(
    session: &mut LibSeatSession,
    device_path: &Path,
    requested_mode: Option<ModeRequest>,
    scale: f64,
    settings: &Settings,
) -> Result<InitializedDevice> {
    let node = DrmNode::from_path(device_path)
        .with_context(|| format!("resolving DRM node {}", device_path.display()))?;
    info!(node = ?node, path = %device_path.display(), "opening DRM device");

    let fd = session
        .open(
            device_path,
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
        )
        .map_err(|err| {
            anyhow::anyhow!("opening {} through libseat: {err:?}", device_path.display())
        })?;
    let fd = DeviceFd::from(fd);
    let result = initialize_drm_device(node, fd.clone(), requested_mode, scale, settings);
    if result.is_err() {
        // Dropping the fd alone leaves libseat's device registration active.
        // Release it before the next attempt can reuse the same fd number.
        match fd.try_into() {
            Ok(fd) => {
                if let Err(err) = session.close(fd) {
                    warn!(%err, path = %device_path.display(), "releasing failed DRM device");
                }
            }
            Err(_) => warn!(path = %device_path.display(), "failed DRM device still in use"),
        }
    }
    result
}

fn initialize_drm_device(
    node: DrmNode,
    fd: DeviceFd,
    requested_mode: Option<ModeRequest>,
    scale: f64,
    settings: &Settings,
) -> Result<InitializedDevice> {
    let fd = DrmDeviceFd::new(fd);
    let (drm, drm_notifier) = DrmDevice::new(fd.clone(), true)
        .map_err(|err| anyhow::anyhow!("initializing DRM device: {err:?}"))?;
    let selected = probe_outputs(&drm, requested_mode)?;
    if selected.is_empty() {
        bail!(
            "no connected DRM connector with a CRTC (connect a display or use a VM with virtio-gpu)"
        );
    }
    let gbm = GbmDevice::new(fd).map_err(|err| anyhow::anyhow!("creating GBM device: {err:?}"))?;

    // EGL/GLES on the same device GBM allocates from.
    let egl_display = unsafe { EGLDisplay::new(gbm.clone()) }
        .map_err(|err| anyhow::anyhow!("creating EGL display from the DRM device: {err:?}"))?;
    let attributes = GlAttributes {
        version: (3, 0),
        profile: None,
        debug: cfg!(debug_assertions),
        vsync: false,
    };
    let context = EGLContext::new_with_config(
        &egl_display,
        attributes,
        smithay::backend::egl::context::PixelFormatRequirements::_8_bit(),
    )
    .or_else(|_| EGLContext::new(&egl_display))
    .map_err(|err| anyhow::anyhow!("creating EGL context on the DRM device: {err:?}"))?;
    let mut renderer = unsafe { GlesRenderer::new(context) }
        .map_err(|err| anyhow::anyhow!("creating GLES renderer: {err:?}"))?;
    let render_formats = renderer
        .egl_context()
        .dmabuf_render_formats()
        .iter()
        .copied()
        .collect::<Vec<_>>();

    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(node));
    let mut manager = DrmOutputManager::new(
        drm,
        allocator,
        exporter,
        Some(gbm),
        [DrmFourcc::Xrgb8888, DrmFourcc::Argb8888],
        render_formats,
    );

    let elements = DrmOutputRenderElements::<GlesRenderer, Element>::new();
    let mut surfaces = Vec::with_capacity(selected.len());
    let mut outputs = Vec::with_capacity(selected.len());
    let mut next_x = 0;
    // Prepare the same Output objects the session will publish. A failed KMS
    // or EGL setup leaves no sockets or clients behind for this card.
    for (index, output) in selected.into_iter().enumerate() {
        let mode = remembered_mode(&output, settings);
        let mut spec = output_spec(&output.connector, mode, scale);
        spec.position = Point::from((next_x, 0));
        next_x += spec.size.w;
        let remembered = settings.display(&spec.name);
        let output_state = prepare_output(&spec, remembered, false);
        let physical: Size<i32, Physical> = mode_size(mode);
        let presenter = manager
            .initialize_output(
                output.crtc,
                mode,
                &[output.connector.handle()],
                &output_state.output,
                None,
                &mut renderer,
                &elements,
            )
            .map_err(|err| anyhow::anyhow!("initializing DRM output {}: {err:?}", spec.name))?;
        surfaces.push(SurfaceState {
            crtc: output.crtc,
            output_index: index,
            connector: spec.name,
            mode,
            available_modes: output.connector.modes().to_vec(),
            physical,
            planes: Planes::default(),
            damage: OutputDamageTracker::from_output(&output_state.output),
            dirty: true,
            connector_handle: output.connector.handle(),
            presenter,
            feedback: None,
            vrr_request: None,
            frame_pending: false,
            lock_frame_presented: false,
            pending_since: None,
            frame_interval: Duration::from_secs_f64(1.0 / f64::from(mode.vrefresh().max(1))),
            clock: Default::default(),
        });
        outputs.push((output_state, spec.position, remembered.is_some()));
    }

    Ok(InitializedDevice {
        node,
        notifier: drm_notifier,
        renderer,
        manager,
        surfaces,
        outputs,
    })
}

pub(crate) fn run(args: Args) -> Result<()> {
    if args.list_devices {
        return list_devices();
    }

    let requested_mode = args
        .drm_mode
        .as_deref()
        .map(parse_mode_request)
        .transpose()?;
    let (mut session, session_notifier) = LibSeatSession::new()
        .map_err(|err| anyhow::anyhow!("initializing a libseat session: {err:?}"))?;
    let seat = session.seat();
    let candidates = match &args.drm_device {
        Some(path) => vec![path.clone()],
        None => gpu_candidates(&seat)?,
    };
    let settings = Settings::load();
    let (device_path, device) = try_drm_devices(candidates, |path| {
        open_drm_device(
            &mut session,
            path,
            requested_mode,
            args.output_scale,
            &settings,
        )
    })?;
    let InitializedDevice {
        node,
        notifier,
        mut renderer,
        manager,
        surfaces,
        outputs,
    } = device;
    info!(?node, path = %device_path.display(), "selected DRM device");
    for surface in &surfaces {
        info!(
            output = %surface.connector,
            crtc = ?surface.crtc,
            size = ?surface.physical,
            refresh_mhz = surface.mode.vrefresh() * 1000,
            "selected DRM output"
        );
    }

    let AuroraSession {
        display,
        mut state,
        listener,
        runtime_dir,
        socket_path: _,
        x11: mut session_x11,
    } = setup_session_with_outputs(&args, outputs)?;
    // The DRM loop drives the event loop itself, so it keeps the display in
    // `App` and flushes it from the timer and the input path. Without that,
    // outgoing events (keys, pointer, frame callbacks) wait for the next
    // client request and the desktop feels seconds behind.
    state.display = Some(display);
    // Only advertise scanout modifiers usable on every connected head.
    // A compositor import path must remain available on plane rejection.
    let mut scanout: Vec<_> = renderer.dmabuf_formats().iter().copied().collect();
    for surface in &surfaces {
        if let Ok(planes) = manager.device().planes(&surface.crtc) {
            scanout.retain(|format| {
                planes
                    .primary
                    .iter()
                    .any(|plane| plane.formats.contains(format))
            });
        } else {
            scanout.clear();
        }
    }
    state.enable_dmabuf(&renderer, Some((node.dev_id(), scanout)));
    state.live_perf.identify(&mut renderer);
    if let Some(osd) = &mut state.perf_osd {
        osd.set_device(&device_path);
    }
    if args.spawn_demo {
        spawn_demo_clients(&args.socket, &runtime_dir, args.demo_clients);
    }
    if args.spawn_firstrun {
        crate::spawn_firstrun(&args.socket, &runtime_dir);
    }
    if args.spawn_installer {
        crate::spawn_installer(&args.socket, &runtime_dir);
    }

    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    if !state.dmabuf_formats.is_empty() {
        state.timing.enable_sync(
            &state.display_handle,
            manager.device().device_fd(),
            &loop_handle,
        );
    }
    let session_for_input = session.clone();

    let runtime = DrmRuntime {
        session,
        device_path,
        renderer,
        libinput: None,
        pointer_devices: Vec::new(),
        rescue_keys: HashMap::new(),
        rescue_requested_at: None,
        // The greeter owns its own session lock. Never launch a competing
        // lock client while the greeter is starting.
        greeter: std::env::var_os("GREETD_SOCK").is_some(),
        devices: HashMap::new(),
        primary: Some(node),
        args: args.clone(),
        requested_mode,
        hotplug: HotplugDebounce::default(),
        paused: false,
        stats_start: std::time::Instant::now(),
        stats_frames: 0,
    };
    state.drm = Rc::new(RefCell::new(Some(runtime)));

    // Device notifier (vblank/error) for the primary node.
    let notifier_token = insert_drm_notifier(&loop_handle, notifier, node)?;
    // Register the manager/scanner/presenter/surface state under the node.
    {
        let handle = state.drm.clone();
        let mut guard = handle.borrow_mut();
        let runtime = guard.as_mut().expect("DRM runtime");
        runtime.devices.insert(
            node,
            DeviceState {
                manager,
                notifier: notifier_token,
                surfaces,
                scene: None,
            },
        );
    }

    // libinput through the same seat.
    let mut libinput = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(
        session_for_input.into(),
    );
    // Input is not required to validate scan-out (for example an SSH-only VM
    // with a builtin libseat session). Render without input instead of
    // refusing to start.
    if libinput.udev_assign_seat(&seat).is_ok() {
        let libinput_backend = LibinputInputBackend::new(libinput.clone());
        {
            let handle = state.drm.clone();
            let mut guard = handle.borrow_mut();
            guard.as_mut().expect("DRM runtime").libinput = Some(libinput);
        }
        loop_handle
            .insert_source(libinput_backend, |event, _, app: &mut App| {
                drm_input_event(app, event);
                // Input goes out on the same tick; waiting for the next
                // client request would add seconds of latency.
                app.flush_wayland();
            })
            .map_err(|err| anyhow::anyhow!("registering libinput: {err}"))?;
    } else {
        warn!(seat = %seat, "libinput could not open this seat; continuing without input");
    }

    // Session pause/resume (VT switch, logind, seatd).
    loop_handle
        .insert_source(session_notifier, |event, _, app: &mut App| match event {
            SessionEvent::PauseSession => app.drm_session_pause(),
            SessionEvent::ActivateSession => app.drm_session_activate(),
        })
        .map_err(|err| anyhow::anyhow!("registering the session notifier: {err}"))?;

    // Keep card removal immediate. Connector changes can arrive once per
    // host window size during a VirtualBox drag, so probe after it settles.
    match UdevBackend::new(&seat) {
        Ok(udev_backend) => {
            loop_handle
                .insert_source(udev_backend, |event, _, app: &mut App| match event {
                    UdevEvent::Added { path, .. } => {
                        if let Ok(node) = DrmNode::from_path(&path)
                            && !app.drm_has_node(node)
                        {
                            info!(?node, path = %path.display(), "DRM device added (not initialised)");
                        }
                    }
                    UdevEvent::Removed { .. } => app.drm_check_primary(),
                    // A monitor being plugged in or out shows up as a change
                    // on the card, not as a device add/remove.
                    UdevEvent::Changed { .. } => {
                        app.drm_check_primary();
                        if let Some(runtime) = app.drm.borrow_mut().as_mut() {
                            runtime.hotplug.schedule(Instant::now());
                        }
                    }
                })
                .map_err(|err| anyhow::anyhow!("registering udev: {err}"))?;
        }
        Err(err) => warn!(seat = %seat, %err, "udev hotplug unavailable"),
    }

    // Wayland socket: accept new clients from the listening socket.
    loop_handle
        .insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            move |_, listener, app: &mut App| {
                while let Some(stream) = listener.accept()? {
                    let client_state = std::sync::Arc::new(crate::ClientState::for_stream(&stream));
                    match app.display_handle.insert_client(stream, client_state) {
                        Ok(_) => info!("client connected"),
                        Err(err) => warn!(%err, "inserting Wayland client"),
                    }
                }
                Ok(PostAction::Continue)
            },
        )
        .map_err(|err| anyhow::anyhow!("registering the Wayland listener: {err}"))?;

    // Listener fds stay level-triggered so a bounded accept batch cannot
    // starve a pending control command. Stream reads drain to WouldBlock.
    let peers = aurora_common::wake::Peers::new()?;
    let mut sockets = vec![
        state.control_listener.as_fd().try_clone_to_owned()?,
        state.notify_listener.as_fd().try_clone_to_owned()?,
        peers.source()?,
    ];
    peers.register(&state.shell_listener)?;
    state.ipc_wake = Some(peers);
    if let Some(x11) = &session_x11 {
        sockets.push(x11.wake_fd()?);
    }
    for socket in sockets {
        loop_handle
            .insert_source(
                Generic::new(socket, Interest::READ, Mode::Level),
                |_, _, _| Ok(PostAction::Continue),
            )
            .map_err(|err| anyhow::anyhow!("watching session fd: {err}"))?;
    }
    let settings_watch = aurora_common::wake::settings().ok();
    let fallback = settings_watch.is_none();
    if let Some(fd) = settings_watch {
        loop_handle
            .insert_source(
                Generic::new(fd, Interest::READ, Mode::Level),
                |_, fd, app: &mut App| {
                    aurora_common::wake::drain_changes(fd.as_fd())?;
                    app.poll_settings();
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|err| anyhow::anyhow!("watching settings: {err}"))?;
    }
    state.poll_settings();
    let display_fd = state
        .display
        .as_ref()
        .expect("the session display")
        .as_fd()
        .try_clone_to_owned()
        .map_err(|err| anyhow::anyhow!("duplicating the Wayland display fd: {err}"))?;
    loop_handle
        .insert_source(
            Generic::new(display_fd, Interest::READ, Mode::Level),
            move |_, _, app: &mut App| {
                app.dispatch_wayland().map_err(std::io::Error::other)?;
                Ok(PostAction::Continue)
            },
        )
        .map_err(|err| anyhow::anyhow!("registering the Wayland display: {err}"))?;

    while !state.exit_requested {
        state.ipc_wake.as_ref().unwrap().drain()?;
        let (paused, rescan) = {
            let mut drm = state.drm.borrow_mut();
            let runtime = drm.as_mut().expect("active DRM backend");
            (
                runtime.paused,
                !runtime.paused && runtime.hotplug.take_due(Instant::now()),
            )
        };
        if !paused {
            if fallback {
                state.poll_settings();
            }
            if rescan {
                state.drm_scan_hotplug();
            }
            if state.animating() {
                state.note_scene_change();
            }
            state.tick_animations();
        }
        if let Some(x11) = session_x11.as_mut() {
            x11.dispatch(&mut state);
        }
        state.drm_poll();
        state.flush_wayland();
        if state.exit_requested {
            break;
        }
        let timeout = state.drm_timeout(fallback);
        let idle = !state.animating();
        event_loop
            .dispatch(timeout, &mut state)
            .map_err(|err| anyhow::anyhow!("DRM event loop: {err}"))?;
        if idle {
            // Input delivered after a long sleep can start a spring. Its
            // first step must not include the time spent asleep.
            state.last_tick = Instant::now();
        }
        state.live_perf.wakeup();
    }
    Ok(())
}

struct SelectedOutput {
    connector: connector::Info,
    crtc: crtc::Handle,
    mode: DrmMode,
}

#[derive(Default)]
struct HotplugDebounce(Option<Instant>);

impl HotplugDebounce {
    const QUIET: Duration = Duration::from_millis(150);

    fn schedule(&mut self, now: Instant) {
        self.0 = Some(now + Self::QUIET);
    }

    fn take_due(&mut self, now: Instant) -> bool {
        self.0.take_if(|deadline| now >= *deadline).is_some()
    }
}

#[derive(Default)]
struct ConnectorChanges {
    added: Vec<SelectedOutput>,
    removed: Vec<String>,
    resized: Vec<(String, (u16, u16))>,
}

#[derive(Default)]
struct CrtcCandidates {
    current: Option<crtc::Handle>,
    compatible: Vec<crtc::Handle>,
}

/// Reserve active routes first so a newly connected output cannot claim one.
fn assign_crtcs(candidates: &[CrtcCandidates]) -> Vec<Option<crtc::Handle>> {
    let mut used = HashSet::new();
    let mut assignments = candidates
        .iter()
        .map(|output| {
            output
                .current
                .filter(|crtc| output.compatible.contains(crtc) && used.insert(*crtc))
        })
        .collect::<Vec<_>>();
    for (output, assigned) in candidates.iter().zip(&mut assignments) {
        if assigned.is_none() {
            *assigned = output
                .compatible
                .iter()
                .copied()
                .find(|crtc| used.insert(*crtc));
        }
    }
    assignments
}

/// Probe connected outputs and respect each encoder's possible CRTC mask.
fn probe_outputs(
    device: &DrmDevice,
    requested: Option<ModeRequest>,
) -> Result<Vec<SelectedOutput>> {
    use smithay::reexports::drm::control::{Device as _, connector::State as ConnectorState};

    let resources = device
        .resource_handles()
        .map_err(|err| anyhow::anyhow!("querying DRM resources: {err:?}"))?;
    let mut connected = Vec::new();
    let mut candidates = Vec::new();
    for &handle in resources.connectors() {
        let info = device
            .get_connector(handle, true)
            .map_err(|err| anyhow::anyhow!("probing connector {handle:?}: {err:?}"))?;
        if info.state() != ConnectorState::Connected {
            continue;
        }
        let Some(mode) = choose_mode(&info, requested) else {
            warn!(?handle, "connected connector has no modes");
            continue;
        };
        let mut output = CrtcCandidates::default();
        for &handle in info.encoders() {
            let encoder = match device.get_encoder(handle) {
                Ok(encoder) => encoder,
                Err(err) => {
                    warn!(?handle, %err, "could not read the DRM encoder");
                    continue;
                }
            };
            output
                .compatible
                .extend(resources.filter_crtcs(encoder.possible_crtcs()));
            if Some(handle) == info.current_encoder() {
                output.current = encoder.crtc();
            }
        }
        connected.push((info, mode));
        candidates.push(output);
    }

    let mut selected = Vec::new();
    for ((info, mode), crtc) in connected.into_iter().zip(assign_crtcs(&candidates)) {
        let Some(crtc) = crtc else {
            warn!(connector = ?info.handle(), "connector has no free compatible CRTC; leaving it off");
            continue;
        };
        selected.push(SelectedOutput {
            connector: info,
            crtc,
            mode,
        });
    }
    Ok(selected)
}

/// Explicit `--drm-mode` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ModeRequest {
    width: u16,
    height: u16,
    refresh: Option<u32>,
}

fn parse_mode_request(value: &str) -> Result<ModeRequest> {
    let (size, refresh) = match value.split_once('@') {
        Some((size, refresh)) => (
            size,
            Some(
                refresh
                    .parse::<u32>()
                    .with_context(|| format!("invalid refresh rate in --drm-mode {value}"))?,
            ),
        ),
        None => (value, None),
    };
    let (width, height) = size
        .split_once('x')
        .with_context(|| format!("--drm-mode must look like 1920x1080@60, got {value}"))?;
    Ok(ModeRequest {
        width: width
            .parse()
            .with_context(|| format!("invalid width in --drm-mode {value}"))?,
        height: height
            .parse()
            .with_context(|| format!("invalid height in --drm-mode {value}"))?,
        refresh,
    })
}

fn choose_mode(connector: &connector::Info, requested: Option<ModeRequest>) -> Option<DrmMode> {
    if let Some(request) = requested {
        let mode = connector.modes().iter().copied().find(|mode| {
            mode.size() == (request.width, request.height)
                && request
                    .refresh
                    .is_none_or(|refresh| mode.vrefresh() == refresh)
        });
        if mode.is_some() {
            return mode;
        }
        // Virtual displays may omit the requested 1280×800 while listing
        // modes much larger than the firmware and Plymouth scanout.
        let closest = connector.modes().iter().copied().min_by_key(|mode| {
            let (width, height) = mode.size();
            (
                u32::from(request.width.abs_diff(width))
                    + u32::from(request.height.abs_diff(height)),
                request.refresh.map_or(0, |hz| hz.abs_diff(mode.vrefresh())),
                Reverse(mode.vrefresh()),
            )
        });
        if let Some(mode) = closest {
            warn!(
                width = request.width,
                height = request.height,
                refresh = ?request.refresh,
                selected = ?mode.size(),
                "requested DRM mode is not available; using the closest supported mode"
            );
        }
        return closest;
    }
    preferred_mode(connector)
}

/// Use the connector's preferred timing before considering larger modes.
/// Virtual GPUs can advertise resolutions far above the initial scanout size.
pub(crate) fn preferred_mode(connector: &connector::Info) -> Option<DrmMode> {
    connector.modes().iter().copied().max_by_key(|mode| {
        let (width, height) = mode.size();
        (
            mode.mode_type().contains(ModeTypeFlags::PREFERRED),
            u64::from(width) * u64::from(height),
            mode.vrefresh(),
        )
    })
}

fn mode_size(mode: DrmMode) -> Size<i32, Physical> {
    let (width, height) = mode.size();
    Size::from((i32::from(width), i32::from(height)))
}

fn mode_refresh_mhz(mode: DrmMode) -> i32 {
    mode.vrefresh().saturating_mul(1000).max(1000) as i32
}

fn mode_for_size(modes: &[DrmMode], size: (u16, u16), current: DrmMode) -> Option<DrmMode> {
    if current.size() == size {
        return Some(current);
    }
    modes
        .iter()
        .copied()
        .filter(|mode| mode.size() == size)
        .max_by_key(|mode| {
            (
                mode.vrefresh() == current.vrefresh(),
                mode.mode_type().contains(ModeTypeFlags::PREFERRED),
                mode.vrefresh(),
            )
        })
}

fn pinned_size(settings: &Settings, name: &str) -> Option<(u16, u16)> {
    let entry = settings.display(name)?;
    Some((
        u16::try_from(entry.mode_width?).ok()?,
        u16::try_from(entry.mode_height?).ok()?,
    ))
}

fn remembered_mode(output: &SelectedOutput, settings: &Settings) -> DrmMode {
    let Some(size) = pinned_size(settings, &connector_name(&output.connector)) else {
        return output.mode;
    };
    mode_for_size(output.connector.modes(), size, output.mode).unwrap_or(output.mode)
}

fn automatic_resize(
    current: (u16, u16),
    preferred: Option<(u16, u16)>,
    requested: Option<ModeRequest>,
    pinned: Option<(u16, u16)>,
) -> Option<(u16, u16)> {
    preferred.filter(|&size| size != current && requested.is_none() && pinned.is_none())
}

/// The stable name a connector is published under, e.g. `eDP-1`.
fn connector_name(connector: &connector::Info) -> String {
    format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    )
}

fn output_spec(connector: &connector::Info, mode: DrmMode, scale: f64) -> OutputSpec {
    let (width, height) = mode.size();
    let physical_mm = connector
        .size()
        .map(|(width, height)| Size::from((width as i32, height as i32)))
        .unwrap_or_else(|| Size::from((344, 194)));
    // The mode size is physical; the compositor lays out in logical pixels.
    let scale = scale.clamp(0.5, 4.0);
    let logical_w = (f64::from(width) / scale).round().max(1.0) as i32;
    let logical_h = (f64::from(height) / scale).round().max(1.0) as i32;
    OutputSpec {
        name: connector_name(connector),
        size: Size::from((logical_w, logical_h)),
        mode_size: Size::from((i32::from(width), i32::from(height))),
        // Overwritten by the caller, which knows the desktop arrangement.
        position: Point::from((0, 0)),
        scale,
        refresh_mhz: mode_refresh_mhz(mode),
        physical_mm,
        make: "Aurora".to_string(),
        model: format!("{} connector", connector.interface().as_str()),
        subpixel: subpixel(connector.subpixel()),
    }
}

fn subpixel(subpixel: connector::SubPixel) -> smithay::output::Subpixel {
    use connector::SubPixel;
    match subpixel {
        SubPixel::Unknown => smithay::output::Subpixel::Unknown,
        SubPixel::None => smithay::output::Subpixel::None,
        SubPixel::HorizontalRgb => smithay::output::Subpixel::HorizontalRgb,
        SubPixel::HorizontalBgr => smithay::output::Subpixel::HorizontalBgr,
        SubPixel::VerticalRgb => smithay::output::Subpixel::VerticalRgb,
        SubPixel::VerticalBgr => smithay::output::Subpixel::VerticalBgr,
        _ => smithay::output::Subpixel::Unknown,
    }
}

fn gpu_candidates(seat: &str) -> Result<Vec<PathBuf>> {
    let primary = smithay::backend::udev::primary_gpu(seat).context("querying the primary GPU")?;
    let mut candidates = smithay::backend::udev::all_gpus(seat).context("enumerating GPUs")?;
    if let Some(primary) = primary {
        candidates.retain(|path| path != &primary);
        candidates.insert(0, primary);
    }
    Ok(candidates)
}

fn try_drm_devices<T>(
    candidates: Vec<PathBuf>,
    mut initialize: impl FnMut(&Path) -> Result<T>,
) -> Result<(PathBuf, T)> {
    if candidates.is_empty() {
        bail!("no DRM device found for this seat");
    }
    let mut failures = Vec::new();
    for path in candidates {
        match initialize(&path) {
            Ok(device) => return Ok((path, device)),
            Err(err) => {
                warn!(path = %path.display(), error = %format_args!("{err:#}"), "DRM device initialization failed");
                failures.push(format!("{}: {err:#}", path.display()));
            }
        }
    }
    bail!("no usable DRM device found: {}", failures.join("; "))
}

pub(crate) fn list_devices() -> Result<()> {
    let paths = smithay::backend::udev::all_gpus("seat0")
        .map_err(|err| anyhow::anyhow!("enumerating DRM devices: {err}"))?;
    if paths.is_empty() {
        println!("no DRM devices found (WSL2 has no /dev/dri; use real hardware or a VM)");
        return Ok(());
    }
    for path in paths {
        let node = DrmNode::from_path(&path)
            .map(|node| format!("{node:?}"))
            .unwrap_or_else(|_| "unknown node".to_string());
        println!("{node} {}", path.display());
    }
    Ok(())
}

pub(crate) struct DrmRuntime {
    session: LibSeatSession,
    /// Card node we opened; used to detect removal.
    device_path: PathBuf,
    renderer: GlesRenderer,
    libinput: Option<Libinput>,
    /// Devices the session may configure. A device handle is refcounted, so
    /// keeping them here keeps the underlying libinput device alive even
    /// after a replug event.
    pointer_devices: Vec<Device>,
    // Shared XKB modifiers can include portal input. Require the physical keys
    // to arrive from the same keyboard through the DRM libinput source.
    rescue_keys: HashMap<Device, RescueKeys>,
    rescue_requested_at: Option<Instant>,
    greeter: bool,
    devices: HashMap<DrmNode, DeviceState>,
    /// The card that owns the session seat; used to detect removal.
    primary: Option<DrmNode>,
    args: Args,
    /// `--drm-mode`, reapplied to monitor that appears while the session runs.
    requested_mode: Option<ModeRequest>,
    hotplug: HotplugDebounce,
    paused: bool,
    stats_start: std::time::Instant,
    stats_frames: u64,
}

struct DeviceState {
    manager: OutputManager,
    #[allow(dead_code)]
    notifier: RegistrationToken,
    surfaces: Vec<SurfaceState>,
    /// Shared desktop image at `scene_scale`; every connector blits its region
    /// out of this one texture.
    scene: Option<(f64, GlesTexture)>,
}

struct SurfaceState {
    crtc: crtc::Handle,
    /// Index into `App::layout.outputs`.
    output_index: usize,
    /// Connector name (`eDP-1`), which is how hotplug diffs the live set.
    connector: String,
    /// The DRM mode currently driven on the connector.
    mode: DrmMode,
    /// Every mode the connector advertises; a control request is matched
    /// against this list rather than invented.
    available_modes: Vec<DrmMode>,
    physical: Size<i32, Physical>,
    planes: Planes,
    damage: OutputDamageTracker,
    dirty: bool,
    connector_handle: connector::Handle,
    presenter: Presenter,
    feedback: Option<crate::timing::Feedback>,
    vrr_request: Option<bool>,
    frame_pending: bool,
    lock_frame_presented: bool,
    pending_since: Option<std::time::Instant>,
    /// Nominal frame interval of the selected mode. Some virtual displays
    /// deliver vblanks faster than the mode refresh; do not render more often
    /// than the output actually refreshes.
    frame_interval: Duration,
    clock: crate::schedule::FrameClock,
}

impl DrmRuntime {
    /// Push the pointer settings onto every device the session can configure.
    ///
    /// Returns how many devices accepted a speed change. A device that does
    /// not support acceleration (`config_accel_is_available` false, e.g. a
    /// touchscreen or a tablet) is skipped rather than reported as a failure —
    /// the user has no choice about that.
    pub(crate) fn apply_pointer_settings(
        &mut self,
        pointer: &aurora_common::settings::PointerSettings,
    ) -> usize {
        use smithay::reexports::input::AccelProfile;

        let profile = if pointer.acceleration {
            AccelProfile::Adaptive
        } else {
            AccelProfile::Flat
        };
        let speed = pointer.clamped_speed();
        let mut applied = 0;
        for device in &mut self.pointer_devices {
            if !device.config_accel_is_available() {
                continue;
            }
            let _ = device.config_accel_set_profile(profile);
            if device.config_accel_set_speed(speed).is_ok() {
                applied += 1;
            }
        }
        applied
    }

    /// Names of the configurable pointer devices, for the log line and for a
    /// test hook that has no real mouse.
    pub(crate) fn pointer_device_names(&self) -> Vec<String> {
        self.pointer_devices
            .iter()
            .map(|device| device.name().to_string())
            .collect()
    }

    /// Render the desktop once and present every connector that is due.
    ///
    /// Pacing is per output: a 60 Hz panel and a 30 Hz panel can share the
    /// scene, but each presenter only gets a frame when its own interval has
    /// elapsed and its previous page flip has completed.
    fn render_if_idle(&mut self, app: &mut App) -> Result<bool> {
        if self.paused {
            return Ok(false);
        }
        let Some(node) = self.primary else {
            return Ok(false);
        };
        let Some(device) = self.devices.get_mut(&node) else {
            return Ok(false);
        };
        // Drop surfaces whose output disappeared from the layout.
        let outputs = app.layout.outputs.len();
        device
            .surfaces
            .retain(|surface| surface.output_index < outputs);
        if device.surfaces.is_empty() {
            return Ok(false);
        }

        let now = std::time::Instant::now();
        let mut due = Vec::new();
        for (index, surface) in device.surfaces.iter_mut().enumerate() {
            if surface.frame_pending {
                // A lost page-flip event must not freeze the desktop forever.
                if surface
                    .pending_since
                    .is_some_and(|since| since.elapsed() > Duration::from_millis(250))
                {
                    warn!("DRM page-flip timed out; retrying");
                    surface.feedback = None;
                    surface.dirty = true;
                    surface.presenter.reset_buffers();
                    surface.frame_pending = false;
                    surface.pending_since = None;
                } else {
                    continue;
                }
            }
            // Pace by render start time, not by queue time: the GPU/CPU work
            // for one frame must not be added on top of the vblank interval.
            if surface
                .clock
                .deadline(surface.frame_interval)
                .is_some_and(|deadline| now < deadline)
            {
                continue;
            }
            due.push(index);
        }
        if due.is_empty() {
            return Ok(false);
        }

        // Skip the whole render when nothing changed. On powered-off or
        // static desktops this is the difference between keeping the GPU and
        // llvmpipe workers awake at the refresh rate and letting the loop
        // sleep until input, a client commit or an animation deadline.
        let dispatched = std::mem::take(&mut app.client_requests_since_frame);
        let demand = app.frame_demand(dispatched);
        let lock_request = app
            .pending_lock_confirmation
            .as_ref()
            .map(|confirmation| confirmation.ext_session_lock().id());
        // A slower output might have been busy when the first cleared frame
        // was drawn. Keep rendering for it even if the desktop is idle.
        let needs_lock_frame = lock_request.is_some()
            && due
                .iter()
                .any(|&index| !device.surfaces[index].lock_frame_presented);
        let capture = app.capture_active(&self.args);
        let pointer_only = app.pointer_only
            && demand.input
            && !demand.scene_dirty
            && !demand.client_committed
            && !demand.session_changed
            && !demand.animating
            && !capture
            && !app.locked
            && app.grab.is_none()
            && app.dnd_icon.is_none()
            && !app.overview
            && app.switcher.is_none();
        let changed = demand.wants_frame() || !self.args.frame_skip_enabled() || needs_lock_frame;
        if changed {
            for surface in &mut device.surfaces {
                surface.dirty = true;
                if !pointer_only {
                    surface.planes.backdrop = None;
                }
            }
        }
        // If one connector was waiting for a page flip when a client
        // committed, its damage survives until that connector is ready.
        due.retain(|&index| device.surfaces[index].dirty);
        if due.is_empty() {
            return Ok(false);
        }

        app.update_workspace_projection();
        let desktop = app.output_size();
        let scene_scale = app.effective_scale(desktop.to_physical_precise_round(1.0));
        app.scene_scale = scene_scale;
        let scene_size: Size<i32, Physical> = desktop.to_physical_precise_round(scene_scale);
        let scene_buffer = scene_size.to_logical(1).to_buffer(1, Transform::Normal);
        let mut captured = false;
        let mut scene_buffer_cache = None;
        let mut presented = 0;
        let mut composited = false;
        app.live_perf.begin_gpu(&mut self.renderer);
        let result = (|| -> Result<()> {
            for index in due {
                let surface = &mut device.surfaces[index];
                let output = surface.output_index;
                let request = app.settings.fullscreen_vrr
                    && !app.locked
                    && !app.display_blanked
                    && !app.overview
                    && app.switcher.is_none()
                    && app.frontmost_fullscreen(output);
                // Avoid a connector property query per frame. Never blank a display
                // to switch VRR on outputs that require a modeset.
                if surface.vrr_request != Some(request) {
                    surface.vrr_request = Some(request);
                    surface.presenter.with_compositor(|compositor| {
                        if compositor.vrr_enabled() != request
                            && (!request
                                || matches!(
                                    compositor.vrr_supported(surface.connector_handle),
                                    Ok(smithay::backend::drm::VrrSupport::Supported)
                                ))
                            && let Err(err) = compositor.use_vrr(request)
                        {
                            warn!(output, ?err, "could not change VRR");
                        }
                    });
                }
                let mut elements = Vec::new();
                if !capture
                    && let Some(cursor) = surface.planes.cursor(app, &mut self.renderer, output)
                {
                    elements.push(cursor);
                }
                let native = (!capture)
                    .then(|| {
                        app.scanout_elements(&mut self.renderer, output)
                            .or_else(|| {
                                surface.planes.scene.elements(
                                    app,
                                    &mut self.renderer,
                                    output,
                                    scene_size,
                                )
                            })
                    })
                    .flatten();
                if let Some(native) = native {
                    surface.planes.backdrop = None;
                    if let Some(osd) = surface.planes.osd(app, &mut self.renderer, output) {
                        elements.push(osd);
                    }
                    elements.extend(native);
                } else {
                    if surface.planes.backdrop.is_none() {
                        if scene_buffer_cache.is_none() {
                            if device.scene.as_ref().is_none_or(|(scale, texture)| {
                                *scale != scene_scale || texture.size() != scene_buffer
                            }) {
                                let texture = self
                                    .renderer
                                    .create_buffer(DrmFourcc::Argb8888, scene_buffer)
                                    .map_err(|err| {
                                        anyhow::anyhow!("creating the DRM scene target: {err:?}")
                                    })?;
                                device.scene = Some((scene_scale, texture));
                            }
                            let texture = &mut device.scene.as_mut().expect("scene target").1;
                            app.separate_cursor = !capture;
                            let result = render_scene(
                                app,
                                &mut self.renderer,
                                texture,
                                scene_size,
                                scene_buffer,
                                &self.args,
                            );
                            app.separate_cursor = false;
                            captured = result?;
                            composited = true;
                            scene_buffer_cache = Some(TextureBuffer::from_texture(
                                &self.renderer,
                                texture.clone(),
                                1,
                                Transform::Normal,
                                None,
                            ));
                        }
                        surface.planes.backdrop.clone_from(&scene_buffer_cache);
                    }
                    // Source coordinates are texture pixels (buffer scale 1).
                    // Smithay applies the connector's own fractional scale once.
                    let region = app.layout.output_source(output, scene_scale);
                    let source = Rectangle::new(
                        Point::from((region.loc.x as f64, region.loc.y as f64)),
                        Size::from((region.size.w as f64, region.size.h as f64)),
                    );
                    elements.push(
                        TextureRenderElement::from_texture_buffer(
                            (0., 0.),
                            surface.planes.backdrop.as_ref().unwrap(),
                            None,
                            Some(source),
                            Some(app.layout.outputs[output].logical_size),
                            Kind::Unspecified,
                        )
                        .into(),
                    );
                    if capture {
                        surface.planes.backdrop = None;
                    }
                }
                surface.clock.start(now);
                let frame = surface
                    .presenter
                    .render_frame(
                        &mut self.renderer,
                        &elements,
                        Color32F::TRANSPARENT,
                        FrameFlags::DEFAULT,
                    )
                    .map_err(|err| anyhow::anyhow!("DRM render_frame: {err:?}"))?;
                surface.dirty = false;
                if !frame.is_empty {
                    let direct = matches!(&frame.primary_element, PrimaryPlaneElement::Element(_));
                    let cursor = frame.cursor_element.is_some();
                    let area = frame.damage_from_age(&mut surface.damage, 1, []).ok().map(
                        |(regions, _)| {
                            regions
                                .into_iter()
                                .flatten()
                                .map(|r| r.size.w as u64 * r.size.h as u64)
                                .sum::<u64>()
                        },
                    );
                    composited |= !direct && (!pointer_only || !cursor);
                    tracing::debug!(
                        output,
                        direct,
                        cursor,
                        overlays = frame.overlay_elements.len(),
                        ?area,
                        "DRM plane assignment"
                    );
                    let overlays = frame.overlay_elements.len();
                    if frame.needs_sync()
                        && let PrimaryPlaneElement::Swapchain(element) = &frame.primary_element
                    {
                        let _ = element.sync.wait();
                    }
                    surface
                        .presenter
                        .queue_frame(lock_request.clone())
                        .map_err(|err| anyhow::anyhow!("DRM queue_frame: {err:?}"))?;
                    app.live_perf.plane(direct, cursor, overlays, area);
                    app.live_perf.submitted(output, true);
                    surface.feedback = Some(app.feedback(surface.output_index));
                    surface.frame_pending = true;
                    surface.pending_since = Some(std::time::Instant::now());
                    presented += 1;
                } else {
                    app.live_perf.submitted(output, false);
                    // A no-damage commit may still carry presentation
                    // feedback. No actual flip will ever arrive for it.
                    drop(app.feedback(output));
                }
                surface.clock.rendered(now.elapsed());
                if !capture {
                    app.send_output_callbacks(output);
                }
            }

            Ok(())
        })();
        app.live_perf
            .end_gpu(&mut self.renderer, composited && result.is_ok());
        result?;
        if presented == 0 {
            app.advance_barriers(true);
        }
        app.frames += 1;
        if composited {
            app.record_render(now, self.args.frame_skip_enabled() && !needs_lock_frame);
        }
        if presented > 0 {
            self.stats_frames += presented;
            let elapsed = self.stats_start.elapsed();
            if elapsed >= Duration::from_secs(5) {
                info!(
                    fps = format!("{:.1}", self.stats_frames as f64 / elapsed.as_secs_f64()),
                    frames = self.stats_frames,
                    "DRM frame statistics"
                );
                self.stats_start = std::time::Instant::now();
                self.stats_frames = 0;
            }
        }
        if captured {
            app.exit_requested = true;
        }
        Ok(captured)
    }

    /// Apply pending mode changes requested through the control socket.
    ///
    /// The scene target follows automatically: `render_if_idle` recreates it
    /// when the desktop or the scale changed. A refused mode leaves the
    /// connector untouched and is reported to the caller so the layout can be
    /// rolled back rather than advertising a size the CRTC does not drive.
    fn apply_mode(&mut self, index: usize, size: Size<i32, Physical>) -> Result<i32> {
        let elements = DrmOutputRenderElements::<GlesRenderer, Element>::new();
        let DrmRuntime {
            renderer, devices, ..
        } = self;
        let surface = devices
            .values_mut()
            .flat_map(|device| &mut device.surfaces)
            .find(|surface| surface.output_index == index)
            .context("the DRM output is no longer connected")?;
        let (width, height) = (u16::try_from(size.w)?, u16::try_from(size.h)?);
        let mode = mode_for_size(&surface.available_modes, (width, height), surface.mode)
            .with_context(|| format!("the connector does not support {width}x{height}"))?;
        if surface.mode == mode {
            return Ok(mode_refresh_mhz(mode));
        }
        let physical = mode_size(mode);
        surface
            .presenter
            .use_mode(mode, renderer, &elements)
            .map_err(|err| anyhow::anyhow!("switching to {width}x{height}: {err}"))?;
        surface.mode = mode;
        surface.physical = physical;
        surface.planes = Planes::default();
        surface.dirty = true;
        surface.clock = Default::default();
        surface.feedback = None;
        surface.vrr_request = None;
        surface.frame_pending = false;
        surface.lock_frame_presented = false;
        surface.pending_since = None;
        surface.frame_interval = Duration::from_secs_f64(1.0 / f64::from(mode.vrefresh().max(1)));
        info!(
            output = surface.output_index,
            width, height, "DRM mode applied"
        );
        Ok(mode_refresh_mhz(mode))
    }

    /// Re-probe the connectors and report what changed.
    ///
    /// `udev` only says "this card changed"; the real answer is in the DRM
    /// resource list, so the backend rescans it and compares with what is
    /// currently being presented. Added and removed names are returned for the
    /// compositor to publish or withdraw through `attach_output` and
    /// `detach_output`.
    fn scan_connectors(
        &mut self,
        outputs: &[OutputState],
        settings: &Settings,
    ) -> Result<ConnectorChanges> {
        let mut changes = ConnectorChanges::default();
        let Some(node) = self.primary else {
            return Ok(changes);
        };
        let Some(device) = self.devices.get_mut(&node) else {
            return Ok(changes);
        };
        let available = probe_outputs(device.manager.device(), self.requested_mode)?;
        let mut present = HashSet::new();
        for selected in available {
            let name = connector_name(&selected.connector);
            present.insert(name.clone());
            if let Some(surface) = device
                .surfaces
                .iter_mut()
                .find(|surface| surface.connector == name)
            {
                surface.available_modes = selected.connector.modes().to_vec();
                // choose_mode can fall back to the largest mode at startup.
                // Only a real preferred timing should resize a lit display.
                let preferred = selected
                    .mode
                    .mode_type()
                    .contains(ModeTypeFlags::PREFERRED)
                    .then(|| selected.mode.size());
                if let Some(size) = automatic_resize(
                    surface.mode.size(),
                    preferred,
                    self.requested_mode,
                    pinned_size(settings, &name),
                ) {
                    changes.resized.push((name, size));
                }
            } else {
                changes.added.push(selected);
            }
        }
        changes.removed = outputs
            .iter()
            .filter(|output| !output.synthetic_mode && !present.contains(&output.name))
            .map(|output| output.name.clone())
            .collect::<Vec<_>>();
        Ok(changes)
    }

    fn submit_vblank(
        &mut self,
        node: DrmNode,
        crtc: crtc::Handle,
        lock_request: Option<ObjectId>,
        metadata: Option<smithay::backend::drm::DrmEventMetadata>,
        perf: &mut crate::live_perf::LivePerf,
    ) {
        if let Some(device) = self.devices.get_mut(&node)
            && let Some(surface) = device
                .surfaces
                .iter_mut()
                .find(|surface| surface.crtc == crtc)
        {
            surface.clock.flipped(Instant::now());
            if let Ok(Some(request)) = surface.presenter.frame_submitted() {
                let variable = surface.presenter.with_compositor(|c| c.vrr_enabled());
                let stamp = metadata.as_ref().and_then(|data| match data.time {
                    smithay::backend::drm::DrmEventTime::Monotonic(time) => Some(time),
                    _ => None,
                });
                perf.presented(surface.output_index, stamp, variable);
                if let Some(feedback) = surface.feedback.take() {
                    feedback.present(metadata, variable);
                }
                if request.is_some() && request == lock_request {
                    surface.lock_frame_presented = true;
                }
            }
            surface.frame_pending = false;
            surface.pending_since = None;
        }
    }

    fn lock_presented(&self) -> bool {
        !self.paused
            && self
                .primary
                .and_then(|node| self.devices.get(&node))
                .is_some_and(|device| {
                    !device.surfaces.is_empty()
                        && device
                            .surfaces
                            .iter()
                            .all(|surface| surface.lock_frame_presented)
                })
    }

    fn pause(&mut self) {
        self.paused = true;
        self.rescue_keys.clear();
        self.rescue_requested_at = None;
        if let Some(libinput) = self.libinput.as_mut() {
            libinput.suspend();
        }
        for device in self.devices.values_mut() {
            device.manager.pause();
        }
    }

    fn activate(&mut self) {
        self.paused = false;
        if let Some(libinput) = self.libinput.as_mut() {
            let _ = libinput.resume();
        }
        for device in self.devices.values_mut() {
            if let Err(err) = device.manager.activate(false) {
                warn!(?err, "reactivating the DRM device failed");
            }
            for surface in &mut device.surfaces {
                surface.presenter.reset_buffers();
                surface.vrr_request = None;
                surface.feedback = None;
                surface.clock = Default::default();
                surface.dirty = true;
                surface.frame_pending = false;
                surface.pending_since = None;
                surface.lock_frame_presented = false;
            }
        }
    }

    fn switch_to_rescue(&mut self) {
        if let Err(err) = self.session.change_vt(RESCUE_VT) {
            warn!(
                ?err,
                vt = RESCUE_VT,
                "switching to the rescue console failed"
            );
        } else {
            info!(vt = RESCUE_VT, "requested the rescue console");
        }
    }

    fn has_node(&self, node: DrmNode) -> bool {
        self.devices.contains_key(&node)
    }

    fn primary_node(&self) -> Option<DrmNode> {
        self.primary
    }
}

fn insert_drm_notifier(
    loop_handle: &LoopHandle<'static, App>,
    notifier: DrmDeviceNotifier,
    node: DrmNode,
) -> Result<RegistrationToken> {
    loop_handle
        .insert_source(
            notifier,
            move |event, metadata, app: &mut App| match event {
                DrmEvent::VBlank(crtc) => app.drm_vblank(node, crtc, *metadata),
                DrmEvent::Error(err) => warn!(?err, "DRM device error"),
            },
        )
        .map_err(|err| anyhow::anyhow!("registering the DRM notifier: {err}"))
}

impl App {
    pub(super) fn drm_session_inactive(&self) -> bool {
        self.drm.try_borrow().map_or(true, |drm| {
            drm.as_ref().is_some_and(|runtime| runtime.paused)
        })
    }

    /// Dispatch every pending Wayland request and flush the replies.
    ///
    /// The display is held in `App` because the DRM loop owns the event loop;
    /// it is taken out for the call so the request handlers can still borrow
    /// `self`.
    fn dispatch_wayland(&mut self) -> Result<()> {
        let Some(mut display) = self.display.take() else {
            return Ok(());
        };
        let dispatched = display.dispatch_clients(self);
        let flushed = display.flush_clients();
        self.display = Some(display);
        let dispatched = dispatched?;
        flushed?;
        self.client_requests_since_frame =
            self.client_requests_since_frame.saturating_add(dispatched);
        Ok(())
    }

    /// Deliver queued events (input, frame callbacks) to their clients.
    ///
    /// Flush before sleeping, including when no client request arrived.
    fn flush_wayland(&mut self) {
        if let Some(display) = self.display.as_mut() {
            let _ = display.flush_clients();
        }
    }

    fn drm_render_if_idle(&mut self) -> Result<bool> {
        let handle = self.drm.clone();
        let mut guard = handle.borrow_mut();
        let Some(runtime) = guard.as_mut() else {
            return Ok(false);
        };
        if self.pending_lock_confirmation.is_some() && runtime.lock_presented() {
            self.confirm_lock_if_presented();
        }
        if let Some(requested) = runtime.rescue_requested_at {
            if requested.elapsed() >= RESCUE_LOCK_TIMEOUT
                || (!self.locked && self.lock_client.is_none())
            {
                runtime.rescue_requested_at = None;
                warn!("rescue console switch cancelled before the session locked");
            } else if self.locked && self.pending_lock_confirmation.is_none() {
                runtime.rescue_requested_at = None;
                runtime.switch_to_rescue();
            }
        }
        runtime.render_if_idle(self)
    }

    fn drm_rescue_key(&mut self, device: Device, code: u32, state: KeyState) -> bool {
        let action = {
            let mut drm = self.drm.borrow_mut();
            let Some(runtime) = drm
                .as_mut()
                .filter(|runtime| !runtime.paused && runtime.session.seat() == "seat0")
            else {
                return false;
            };
            runtime
                .rescue_keys
                .entry(device)
                .or_default()
                .key_event(code, state)
        };
        match action {
            RescueKeyAction::Forward => false,
            RescueKeyAction::Consume => true,
            RescueKeyAction::Switch => {
                self.note_input();
                self.unblank_display();
                // A console user can return to this VT using the kernel's
                // keyboard shortcuts. Clear the desktop before leaving it.
                let handle = self.drm.clone();
                if let Some(runtime) = handle.borrow_mut().as_mut() {
                    if self.locked && self.pending_lock_confirmation.is_none() {
                        runtime.switch_to_rescue();
                    } else if self.locked || !runtime.greeter {
                        self.request_session_lock();
                        if self.locked || self.lock_client.is_some() {
                            runtime.rescue_requested_at = Some(Instant::now());
                        }
                    }
                }
                true
            }
        }
    }

    fn drm_vblank(
        &mut self,
        node: DrmNode,
        crtc: crtc::Handle,
        metadata: Option<smithay::backend::drm::DrmEventMetadata>,
    ) {
        aurora_common::profile_scope!("drm.page_flip");
        let handle = self.drm.clone();
        {
            let mut guard = handle.borrow_mut();
            let Some(runtime) = guard.as_mut() else {
                return;
            };
            let lock_request = self
                .pending_lock_confirmation
                .as_ref()
                .map(|confirmation| confirmation.ext_session_lock().id());
            runtime.submit_vblank(node, crtc, lock_request, metadata, &mut self.live_perf);
        }
        self.advance_barriers(true);
    }

    fn drm_session_pause(&mut self) {
        self.finish_switcher(false);
        self.sync_sleep_inhibitor(false);
        let handle = self.drm.clone();
        if let Some(runtime) = handle.borrow_mut().as_mut() {
            runtime.pause();
        }
    }

    fn drm_session_activate(&mut self) {
        let handle = self.drm.clone();
        {
            let mut guard = handle.borrow_mut();
            if let Some(runtime) = guard.as_mut() {
                runtime.activate();
            }
        }
        // Time on a different VT counts neither as inactivity nor as one
        // giant animation frame. Waking the display keeps the lock intact.
        self.last_tick = Instant::now();
        self.unblank_display();
        self.poll_settings();
        self.note_scene_change();
        let _ = self.drm_render_if_idle();
    }

    /// Re-probe connectors after a udev change and publish the difference.
    ///
    /// Adding a monitor needs a new `DrmOutput` *and* a new `wl_output`; the
    /// compositor builds the latter through `attach_output`. Removing one drops
    /// the presenter, then the compositor withdraws the global.
    fn drm_scan_hotplug(&mut self) {
        let ConnectorChanges {
            added,
            removed,
            resized,
        } = {
            let handle = self.drm.clone();
            let mut guard = handle.borrow_mut();
            let Some(runtime) = guard.as_mut() else {
                return;
            };
            match runtime.scan_connectors(&self.layout.outputs, &self.settings) {
                Ok(result) => result,
                Err(err) => {
                    // A transient probe failure during a modeset is normal;
                    // the next change event retries.
                    warn!(%err, "re-probing DRM connectors failed");
                    return;
                }
            }
        };

        if added.is_empty() && removed.is_empty() && resized.is_empty() {
            return;
        }
        info!(
            added = added.len(),
            removed = removed.len(),
            resized = resized.len(),
            "DRM connector change"
        );

        // Free the CRTCs before bringing up new connectors. The last layout
        // rectangle can stay as a placeholder until a display is available.
        for name in &removed {
            self.drm_remove_presenter(name);
        }
        // Resolve by connector name outside the runtime borrow: modesetting
        // needs mutable access to the presenter and the Wayland layout.
        for (name, (width, height)) in resized {
            if let Err(err) = self.output_index_by_name(&name).and_then(|index| {
                self.switch_output_mode(index, i32::from(width), i32::from(height))
            }) {
                warn!(%err, output = %name, width, height, "applying preferred DRM mode failed");
            }
        }
        for mut selected in added {
            let name = connector_name(&selected.connector);
            selected.mode = remembered_mode(&selected, &self.settings);
            let mut spec = output_spec(&selected.connector, selected.mode, self.hotplug_scale());
            let next_x = self.layout.desktop_size.w;
            spec.position = Point::from((next_x, 0));
            let existing = self
                .layout
                .outputs
                .iter()
                .position(|output| output.name == name);
            let index = match existing {
                Some(index) => Ok(index),
                None => self.attach_output(&spec, false),
            };
            match index {
                Ok(index) => {
                    if let Err(err) = self.drm_add_presenter(index, &selected) {
                        warn!(%err, output = %name, "initializing the new connector failed");
                        if existing.is_none() {
                            let _ = self.detach_output(&name);
                        }
                    } else if existing.is_some() {
                        let output = &mut self.layout.outputs[index];
                        output.set_mode_size(spec.mode_size);
                        output.refresh_mhz = spec.refresh_mhz;
                        output.apply();
                        self.relayout_outputs();
                        self.reflow_windows();
                    }
                }
                Err(err) => warn!(%err, output = %name, "attaching the new output failed"),
            }
        }

        for name in removed {
            if self.layout.outputs.len() > 1
                && let Err(err) = self.detach_output(&name)
            {
                warn!(%err, output = %name, "detaching the removed output failed");
            }
        }
        self.note_scene_change();
        let _ = self.drm_render_if_idle();
    }

    /// The scale a newly attached connector should use: whatever the session
    /// is already rendering at, clamped to what the output can show.
    fn hotplug_scale(&self) -> f64 {
        self.scene_scale.clamp(0.5, 4.0)
    }

    /// Create a `DrmOutput` for a connector that appeared at runtime.
    fn drm_add_presenter(&mut self, index: usize, selected: &SelectedOutput) -> Result<()> {
        let Some(output_state) = self.layout.outputs.get_mut(index) else {
            anyhow::bail!("layout has no output at index {index}");
        };
        let elements = DrmOutputRenderElements::<GlesRenderer, Element>::new();
        let handle = self.drm.clone();
        let mut guard = handle.borrow_mut();
        let Some(runtime) = guard.as_mut() else {
            anyhow::bail!("no DRM runtime");
        };
        let node = runtime
            .primary
            .ok_or_else(|| anyhow::anyhow!("no primary DRM node"))?;
        let mode = selected.mode;
        let physical: Size<i32, Physical> = mode_size(mode);
        let Some(device) = runtime.devices.get_mut(&node) else {
            anyhow::bail!("the primary DRM device disappeared");
        };
        let presenter = device
            .manager
            .initialize_output(
                selected.crtc,
                mode,
                &[selected.connector.handle()],
                &output_state.output,
                None,
                &mut runtime.renderer,
                &elements,
            )
            .map_err(|err| anyhow::anyhow!("initializing the new connector: {err}"))?;
        device.surfaces.push(SurfaceState {
            crtc: selected.crtc,
            output_index: index,
            connector: connector_name(&selected.connector),
            mode,
            available_modes: selected.connector.modes().to_vec(),
            physical,
            planes: Planes::default(),
            damage: OutputDamageTracker::from_output(&output_state.output),
            dirty: true,
            connector_handle: selected.connector.handle(),
            presenter,
            feedback: None,
            vrr_request: None,
            frame_pending: false,
            lock_frame_presented: false,
            pending_since: None,
            frame_interval: Duration::from_secs_f64(1.0 / f64::from(mode.vrefresh().max(1))),
            clock: Default::default(),
        });
        info!(index, size = ?physical, "DRM connector presenter added");
        Ok(())
    }

    /// Drop the presenter for a connector that went away.
    fn drm_remove_presenter(&mut self, name: &str) {
        let handle = self.drm.clone();
        let mut guard = handle.borrow_mut();
        let Some(runtime) = guard.as_mut() else {
            return;
        };
        for device in runtime.devices.values_mut() {
            let before = device.surfaces.len();
            device.surfaces.retain(|surface| surface.connector != name);
            if device.surfaces.len() != before {
                info!(connector = name, "DRM connector presenter removed");
            }
        }
    }

    pub(crate) fn drm_reindex_after_detach(&mut self, index: usize) {
        if let Some(runtime) = self.drm.borrow_mut().as_mut() {
            for device in runtime.devices.values_mut() {
                device
                    .surfaces
                    .retain(|surface| surface.output_index != index);
                for surface in &mut device.surfaces {
                    if surface.output_index > index {
                        surface.output_index -= 1;
                    }
                }
            }
        }
    }

    pub(crate) fn drm_reset_lock_presentation(&mut self) {
        if let Some(runtime) = self.drm.borrow_mut().as_mut() {
            for device in runtime.devices.values_mut() {
                for surface in &mut device.surfaces {
                    surface.lock_frame_presented = false;
                }
            }
        }
    }

    fn drm_has_node(&self, node: DrmNode) -> bool {
        self.drm
            .borrow()
            .as_ref()
            .is_some_and(|runtime| runtime.has_node(node))
    }

    fn drm_check_primary(&mut self) {
        let handle = self.drm.clone();
        let mut guard = handle.borrow_mut();
        let Some(runtime) = guard.as_mut() else {
            return;
        };
        let Some(node) = runtime.primary_node() else {
            return;
        };
        if !runtime.device_path.exists() {
            warn!(?node, "primary DRM device disappeared; stopping");
            self.exit_requested = true;
        }
    }

    pub(crate) fn drm_available_modes(&self, index: usize) -> Vec<DisplayMode> {
        let drm = self.drm.borrow();
        let Some(surface) = drm.as_ref().and_then(|runtime| {
            runtime
                .devices
                .values()
                .flat_map(|device| &device.surfaces)
                .find(|surface| surface.output_index == index)
        }) else {
            return Vec::new();
        };
        let mut sizes: BTreeSet<_> = surface
            .available_modes
            .iter()
            .map(|mode| mode.size())
            .collect();
        sizes.insert(surface.mode.size());
        sizes
            .into_iter()
            .rev()
            .filter_map(|(width, height)| {
                let mode = mode_for_size(&surface.available_modes, (width, height), surface.mode)?;
                Some(DisplayMode {
                    width: i32::from(width),
                    height: i32::from(height),
                    refresh_mhz: mode_refresh_mhz(mode),
                })
            })
            .collect()
    }

    pub(crate) fn drm_apply_mode(
        &mut self,
        index: usize,
        size: Size<i32, Physical>,
    ) -> Result<i32> {
        let mut drm = self.drm.borrow_mut();
        let runtime = drm.as_mut().context("the DRM backend is unavailable")?;
        if runtime.paused {
            bail!("the DRM session is inactive");
        }
        runtime.apply_mode(index, size)
    }

    fn frontmost_fullscreen(&self, output: usize) -> bool {
        // Match the renderer's stacking order. A normal window over a
        // fullscreen app must restore the fixed refresh policy.
        if let Some(window) = self.x11_windows.iter().rev().find(|w| {
            w.output == output && self.x11_on_active_workspace(w) && !w.x11.is_minimized()
        }) {
            return window.x11.is_fullscreen();
        }
        self.windows
            .iter()
            .rev()
            .find(|w| w.output == output && w.render_visible && w.mapped)
            .is_some_and(|w| w.fullscreen && !w.closing && !w.minimizing)
    }

    fn drm_timeout(&self, fallback: bool) -> Option<Duration> {
        let now = Instant::now();
        let guard = self.drm.borrow();
        let runtime = guard.as_ref()?;
        let mut deadline = self
            .control_pending
            .iter()
            .map(|p| p.expires)
            .chain(self.session.flush_deadline())
            .chain(self.live_perf.deadline())
            .chain(self.ime.deadline())
            .chain(self.commit_deadline())
            .min();
        let mut wake = |at: Instant| deadline = Some(deadline.map_or(at, |d| d.min(at)));
        if !runtime.paused {
            if fallback {
                wake(now + Duration::from_secs(1));
            }
            for at in [
                runtime.hotplug.0,
                self.inhibitor_retry_at,
                runtime.rescue_requested_at.map(|t| t + RESCUE_LOCK_TIMEOUT),
            ]
            .into_iter()
            .flatten()
            {
                wake(at);
            }
            let power = &self.settings.power;
            if !self.suspend_requested {
                if !self.display_blanked && power.blank_minutes() != 0 {
                    wake(
                        self.last_input_at
                            + Duration::from_secs(u64::from(power.blank_minutes()) * 60),
                    );
                }
                if !power.inhibit && power.suspend_minutes() != 0 {
                    wake(
                        self.last_input_at
                            + Duration::from_secs(u64::from(power.suspend_minutes()) * 60),
                    );
                }
            }
            let osd = self
                .perf_osd
                .as_ref()
                .filter(|_| !self.display_blanked)
                .map(|osd| osd.deadline());
            let demand = self.client_requests_since_frame > 0
                || self.animating()
                || self.scene_dirty_since_frame
                || self.input_since_frame
                || self.session_changed_since_frame
                || !runtime.args.frame_skip_enabled();
            for surface in runtime.devices.values().flat_map(|d| &d.surfaces) {
                if let Some(start) = surface.pending_since {
                    wake(start + Duration::from_millis(250));
                } else {
                    let due = surface
                        .clock
                        .deadline(surface.frame_interval)
                        .unwrap_or(now);
                    if surface.dirty || demand {
                        wake(due);
                    } else if let Some(at) = osd {
                        wake(due.max(at));
                    }
                }
            }
        }
        deadline.map(|t| t.saturating_duration_since(now))
    }

    fn drm_poll(&mut self) {
        self.session.flush_if_due();
        self.poll_shell();
        self.poll_notifications();
        self.poll_control();
        self.inject_test_input();
        // Keep a wall-clock paced render loop alive. Some virtual GPUs
        // complete page flips without a real 60 Hz vblank clock, so relying on
        // vblank alone would spin at render speed; render_if_idle applies the
        // mode's frame interval.
        let _ = self.drm_render_if_idle();
        let should_stop = {
            let handle = self.drm.clone();
            let guard = handle.borrow();
            let Some(runtime) = guard.as_ref() else {
                return;
            };
            self.exit_requested
                || (runtime.args.exit_after_frames > 0
                    && self.frames >= runtime.args.exit_after_frames)
        };
        if should_stop {
            self.exit_requested = true;
        }
    }
}

fn drm_input_event(app: &mut App, event: InputEvent<LibinputInputBackend>) {
    match event {
        InputEvent::DeviceAdded { mut device } => {
            use smithay::reexports::input::{AccelProfile, DeviceCapability};

            if device.has_capability(DeviceCapability::Pointer) {
                let pointer = app.settings.pointer.clone();
                // Apply the stored configuration immediately: a mouse plugged
                // in after login must not start at libinput's defaults and
                // only pick up the slider on the next settings change.
                if device.config_accel_is_available() {
                    let profile = if pointer.acceleration {
                        AccelProfile::Adaptive
                    } else {
                        AccelProfile::Flat
                    };
                    let _ = device.config_accel_set_profile(profile);
                    let _ = device.config_accel_set_speed(pointer.clamped_speed());
                }
                if let Some(runtime) = app.drm.borrow_mut().as_mut() {
                    runtime.pointer_devices.push(device);
                }
            }
        }
        InputEvent::DeviceRemoved { device } => {
            if let Some(runtime) = app.drm.borrow_mut().as_mut() {
                runtime
                    .pointer_devices
                    .retain(|candidate| *candidate != device);
                runtime.rescue_keys.remove(&device);
            }
        }
        InputEvent::Keyboard { event } => {
            let keycode = event.key_code();
            let state = event.state();
            let code: u32 = keycode.into();
            if matches!(
                code,
                LEFT_CTRL | RIGHT_CTRL | LEFT_ALT | RIGHT_ALT | RESCUE_F6
            ) && app.drm_rescue_key(event.device(), code, state)
            {
                return;
            }
            app.handle_key_event(keycode, state);
        }
        InputEvent::PointerMotion { event } => {
            let mut location = app.pointer_location;
            location.x = (location.x + event.delta_x()).clamp(0.0, app.output_size().w as f64);
            location.y = (location.y + event.delta_y()).clamp(0.0, app.output_size().h as f64);
            app.on_pointer_motion(location, (event.time() / 1000) as u32);
            app.live_perf
                .motion(app.workspace_input_output(), event.time());
        }
        InputEvent::PointerMotionAbsolute { event } => {
            let location = Point::from((
                event.x_transformed(app.output_size().w),
                event.y_transformed(app.output_size().h),
            ));
            app.on_pointer_motion(location, (event.time() / 1000) as u32);
            app.live_perf
                .motion(app.workspace_input_output(), event.time());
        }
        InputEvent::PointerButton { event } => {
            app.on_pointer_button(
                event.button_code(),
                event.state(),
                (event.time() / 1000) as u32,
            );
        }
        InputEvent::PointerAxis { event } => app.handle_pointer_axis(event),
        InputEvent::TouchDown { event } => {
            let location = Point::from((
                event.x_transformed(app.output_size().w),
                event.y_transformed(app.output_size().h),
            ));
            app.on_touch_down(
                i32::from(event.slot()),
                location,
                (event.time() / 1000) as u32,
            );
        }
        InputEvent::TouchMotion { event } => {
            let location = Point::from((
                event.x_transformed(app.output_size().w),
                event.y_transformed(app.output_size().h),
            ));
            app.on_touch_motion(
                i32::from(event.slot()),
                location,
                (event.time() / 1000) as u32,
            );
        }
        InputEvent::TouchUp { event } => {
            app.on_touch_up(i32::from(event.slot()), (event.time() / 1000) as u32);
        }
        InputEvent::TouchCancel { .. } => app.on_touch_cancel(),
        InputEvent::GestureSwipeBegin { event } => {
            app.on_touchpad_swipe_begin(event.fingers(), (event.time() / 1000) as u32);
        }
        InputEvent::GestureSwipeUpdate { event } => {
            app.on_touchpad_swipe_update(
                event.delta_x(),
                event.delta_y(),
                (event.time() / 1000) as u32,
            );
        }
        InputEvent::GestureSwipeEnd { event } => {
            app.on_touchpad_swipe_end(event.cancelled(), (event.time() / 1000) as u32);
        }
        InputEvent::GesturePinchBegin { event } => {
            app.on_touchpad_pinch_begin(event.fingers(), (event.time() / 1000) as u32);
        }
        InputEvent::GesturePinchUpdate { event } => {
            app.on_touchpad_pinch_update(
                smithay::utils::Point::from((event.delta_x(), event.delta_y())),
                event.scale(),
                event.rotation(),
                (event.time() / 1000) as u32,
            );
        }
        InputEvent::GesturePinchEnd { event } => {
            app.on_touchpad_pinch_end(event.cancelled(), (event.time() / 1000) as u32);
        }
        InputEvent::GestureHoldBegin { event } => {
            app.on_touchpad_hold_begin(event.fingers(), (event.time() / 1000) as u32);
        }
        InputEvent::GestureHoldEnd { event } => {
            app.on_touchpad_hold_end(event.cancelled(), (event.time() / 1000) as u32);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::output::Subpixel;
    use smithay::reexports::drm::control::{connector::SubPixel, from_u32};

    #[test]
    fn hotplug_burst_probes_once_after_the_last_change() {
        let mut pending = HotplugDebounce::default();
        let start = Instant::now();
        let last = start + Duration::from_millis(100);
        assert!(!pending.take_due(start));
        pending.schedule(start);
        pending.schedule(last);
        assert!(!pending.take_due(start + HotplugDebounce::QUIET));
        assert!(pending.take_due(last + HotplugDebounce::QUIET));
        assert!(!pending.take_due(last + Duration::from_secs(1)));
    }

    #[test]
    fn preferred_resize_follows_successive_sizes_with_scale_only() {
        let mut settings = Settings::default();
        settings.set_display("Virtual-1", |d| d.scale = Some(1.25));
        let pinned = pinned_size(&settings, "Virtual-1");
        let current = (1280, 800);
        let next = (1512, 920);
        assert_eq!(
            automatic_resize(current, Some(next), None, pinned),
            Some(next)
        );
        assert_eq!(
            automatic_resize(next, Some(current), None, pinned),
            Some(current)
        );
        assert_eq!(automatic_resize(next, Some(next), None, pinned), None);
        assert_eq!(automatic_resize(next, None, None, pinned), None);
    }

    #[test]
    fn preferred_resize_respects_per_connector_pins() {
        let mut settings = Settings::default();
        settings.set_display("Virtual-1", |d| {
            d.mode_width = Some(1920);
            d.mode_height = Some(1080);
        });
        let resize = |name| {
            automatic_resize(
                (1280, 800),
                Some((1440, 900)),
                None,
                pinned_size(&settings, name),
            )
        };
        assert_eq!(resize("Virtual-1"), None);
        assert_eq!(resize("Virtual-2"), Some((1440, 900)));
    }

    #[test]
    fn explicit_drm_mode_blocks_resize_even_when_boot_used_a_fallback() {
        let request = parse_mode_request("1920x1080@60").unwrap();
        assert_eq!(
            automatic_resize((1280, 800), Some((1440, 900)), Some(request), None),
            None
        );
    }

    #[test]
    fn rescue_console_consumes_only_the_local_ctrl_alt_f6_chord() {
        use {KeyState::*, RescueKeyAction::*};

        let mut keyboard = RescueKeys::default();
        let mut other_keyboard = RescueKeys::default();
        assert_eq!(keyboard.key_event(LEFT_CTRL, Pressed), Forward);
        assert_eq!(other_keyboard.key_event(LEFT_ALT, Pressed), Forward);
        assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Forward);
        assert_eq!(keyboard.key_event(LEFT_ALT, Pressed), Forward);
        assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Forward);
        assert_eq!(keyboard.key_event(RESCUE_F6, Released), Forward);
        assert_eq!(keyboard.key_event(RESCUE_F6 - 1, Pressed), Forward);
        assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Switch);
        assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Consume);
        assert_eq!(keyboard.key_event(LEFT_ALT, Released), Forward);
        assert_eq!(keyboard.key_event(RESCUE_F6, Released), Consume);
        assert_eq!(keyboard.key_event(RESCUE_F6, Pressed), Forward);
    }

    #[test]
    fn drm_selection_tries_the_next_card_until_an_output_initializes() {
        let candidates = [
            "/dev/dri/card2",
            "/dev/dri/card0",
            "/dev/dri/card1",
            "/dev/dri/card3",
        ];
        let mut attempted = Vec::new();
        let (path, device) = try_drm_devices(candidates.map(PathBuf::from).into(), |path| {
            attempted.push(path.to_path_buf());
            match attempted.len() {
                1 => bail!("no connected DRM connector"),
                2 => bail!("initializing DRM output HDMI-A-1 failed"),
                _ => Ok("ready"),
            }
        })
        .unwrap();
        assert_eq!(
            attempted,
            candidates[..3]
                .iter()
                .map(PathBuf::from)
                .collect::<Vec<_>>()
        );
        assert_eq!(path, Path::new(candidates[2]));
        assert_eq!(device, "ready");
    }

    #[test]
    fn drm_selection_keeps_failure_details_for_every_card() {
        let candidates = ["/dev/dri/card0", "/dev/dri/card1"].map(PathBuf::from);
        let err = try_drm_devices::<()>(candidates.into(), |path| {
            if path.ends_with("card0") {
                bail!("no connected DRM connector");
            }
            bail!("creating EGL context failed");
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("/dev/dri/card0: no connected DRM connector"));
        assert!(err.contains("/dev/dri/card1: creating EGL context failed"));
    }

    #[test]
    fn crtc_assignment_respects_encoder_routes() {
        let first = from_u32::<crtc::Handle>(46).unwrap();
        let second = from_u32::<crtc::Handle>(57).unwrap();
        let last = from_u32::<crtc::Handle>(123).unwrap();
        let assignments = assign_crtcs(&[
            CrtcCandidates {
                current: None,
                compatible: vec![first],
            },
            CrtcCandidates {
                current: None,
                compatible: vec![last, second],
            },
            CrtcCandidates {
                current: Some(last),
                compatible: vec![last],
            },
            CrtcCandidates {
                current: None,
                compatible: vec![first],
            },
        ]);
        assert_eq!(assignments, [Some(first), Some(second), Some(last), None]);
    }

    #[test]
    fn drm_mode_requests_are_parsed() {
        assert_eq!(
            parse_mode_request("1920x1080").unwrap(),
            ModeRequest {
                width: 1920,
                height: 1080,
                refresh: None
            }
        );
        assert_eq!(
            parse_mode_request("1280x768@60").unwrap(),
            ModeRequest {
                width: 1280,
                height: 768,
                refresh: Some(60)
            }
        );
        assert!(parse_mode_request("1920").is_err());
        assert!(parse_mode_request("1920x").is_err());
        assert!(parse_mode_request("1920x1080@x").is_err());
    }

    #[test]
    fn subpixel_geometry_is_mapped() {
        assert_eq!(subpixel(SubPixel::Unknown), Subpixel::Unknown);
        assert_eq!(subpixel(SubPixel::None), Subpixel::None);
        assert_eq!(subpixel(SubPixel::HorizontalRgb), Subpixel::HorizontalRgb);
        assert_eq!(subpixel(SubPixel::HorizontalBgr), Subpixel::HorizontalBgr);
        assert_eq!(subpixel(SubPixel::VerticalRgb), Subpixel::VerticalRgb);
        assert_eq!(subpixel(SubPixel::VerticalBgr), Subpixel::VerticalBgr);
    }
}
