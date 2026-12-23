//! Diagnostic xdg-toplevel for comparing SHM and EGL presenters at any scale.
use anyhow::{Context, Result, ensure};
use aurora_common::{settings::Settings, theme::Theme};
use aurora_scene::{
    Fill, Label, Node, Rect, Scene, Snapshot,
    egl::EglTarget,
    scale::{ScaleGlobals, SurfaceScale},
    shm::ShmPresenter,
};
use aurora_text::{TextStyle, WEIGHT_TITLE};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_output, delegate_registry, delegate_shm, delegate_xdg_shell,
    delegate_xdg_window,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_output::WlOutput, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{Event, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

const W: i32 = 480;
const H: i32 = 320;

struct State {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    configured: bool,
    ready: bool,
    exit: bool,
    scale: u32,
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let backend = args.next().context("expected shm or egl")?;
    ensure!(matches!(backend.as_str(), "shm" | "egl"), "unknown backend");
    let dir = args.next().context("font directory")?;
    let fonts = aurora_text::TextRenderer::from_dir(dir.as_ref())?;
    let style = TextStyle::new(28., 40., "Inter")
        .weight(WEIGHT_TITLE)
        .tracking(0.02)
        .tabular(true);
    let text = "Aurora 0123  极光";
    let width = fonts.measure_styled(text, style);
    ensure!(width > 0. && width < 400., "invalid label width {width}");
    ensure!(
        fonts
            .layout(text, style, [255; 4], 400., false)
            .unresolved_glyphs()
            == Some(0),
        "missing glyphs"
    );
    let mut root = Node::new(0, Rect::new(0, 0, W, H));
    root.fill = Some(Fill::Surface);
    let mut label = Node::new(1, Rect::new(40, 40, 440, 100));
    label.label = Some(Label::new(text, style));
    let mut tile = Node::new(2, Rect::new(40, 160, 104, 224));
    tile.fill = Some(Fill::Accent);
    root.children = vec![label, tile];
    let mut scene = Scene::new(root, Theme::from(&Settings::default()));

    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let scale_globals = ScaleGlobals::bind(&globals, &qh);
    let mut state = State {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        shm: Shm::bind(&globals, &qh)?,
        configured: false,
        ready: true,
        exit: false,
        scale: 0,
    };
    let surface = compositor.create_surface(&qh);
    let mut surface_scale: SurfaceScale = scale_globals.attach(&surface, &qh);
    let window = shell.create_window(surface, WindowDecorations::RequestClient, &qh);
    window.set_title("Aurora Skia probe");
    window.set_app_id("org.aurora.SkiaProbe");
    window.set_min_size(Some((W as u32, H as u32)));
    window.set_max_size(Some((W as u32, H as u32)));
    window.commit();
    while !state.exit && (!state.configured || state.scale == 0) {
        queue.blocking_dispatch(&mut state)?;
    }
    ensure!(
        !state.exit && state.scale <= 480,
        "invalid initial configure"
    );
    let surface = window.wl_surface();
    surface_scale.set_preferred_scale(state.scale);
    let (w, h, scale) = surface_scale.configure_surface(surface, W, H);
    let mut gpu = if backend == "egl" {
        Some(EglTarget::new(&connection, surface, w, h)?)
    } else {
        None
    };
    let mut shm = if gpu.is_none() {
        Some(ShmPresenter::new((w * h * 4 * 3) as usize, &state.shm)?)
    } else {
        None
    };
    let mut front: Option<Snapshot> = None;
    for frame in 0..9 {
        while !state.exit && !state.ready {
            queue.blocking_dispatch(&mut state)?;
        }
        ensure!(!state.exit && state.scale == scale, "probe output changed");
        let x = 40 + frame * 36;
        scene
            .edit(&[1], |tile| tile.bounds = Rect::new(x, 160, x + 64, 224))
            .map_err(anyhow::Error::msg)?;
        let snapshot = scene.snapshot();
        state.ready = false;
        surface.frame(&qh, surface.clone());
        if let Some(gpu) = &mut gpu {
            let report = gpu.submit(&snapshot, Some(&fonts), w, h, scale)?;
            ensure!(report.presented, "expected frame {frame} to present");
            println!(
                "frame={frame} age={} full={} repair={:?} submit={:?}",
                report.buffer_age, report.full_repaint, report.repair_rects, report.damage_rects
            );
        } else if let Some(shm) = &mut shm {
            let report = shm.present(surface, &snapshot, Some(&fonts), W, H, scale)?;
            ensure!(report.presented, "expected frame {frame} to present");
            println!(
                "frame={frame} full={} repair={:?} submit={:?}",
                report.full_repaint, report.repair_rects, report.damage_rects
            );
        }
        front = Some(snapshot);
    }
    while !state.exit && !state.ready {
        queue.blocking_dispatch(&mut state)?;
    }
    // Verify stationary resubmission skips duplicate commits on both paths.
    let final_snap = front.as_ref().unwrap();
    if let Some(gpu) = &mut gpu {
        let idle = gpu.submit(final_snap, Some(&fonts), w, h, scale)?;
        ensure!(!idle.presented, "stationary EGL snapshot re-presented");
    } else if let Some(shm) = &mut shm {
        let idle = shm.present(surface, final_snap, Some(&fonts), W, H, scale)?;
        ensure!(!idle.presented, "stationary SHM snapshot re-presented");
    }
    println!("layout={}", final_snap.layout_json()?);
    println!("presented {backend} scale={scale} size={w}x{h} frames=9");
    while !state.exit {
        queue.blocking_dispatch(&mut state)?;
    }
    Ok(())
}

impl WindowHandler for State {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        _: WindowConfigure,
        _: u32,
    ) {
        self.configured = true;
    }
}
impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wayland_client::protocol::wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.ready = true;
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}
impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}
impl Dispatch<WpFractionalScaleV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Event::PreferredScale { scale } = event {
            state.scale = scale;
        }
    }
}
impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}
delegate_noop!(State:WpFractionalScaleManagerV1);
delegate_noop!(State:WpViewporter);
delegate_noop!(State:WpViewport);
delegate_compositor!(State);
delegate_output!(State);
delegate_registry!(State);
delegate_shm!(State);
delegate_xdg_shell!(State);
delegate_xdg_window!(State);
