//! Diagnostic xdg-toplevel for comparing both backends at a fixed scale.
mod egl;
use anyhow::{Context, Result, ensure};
use aurora_common::{settings::Settings, theme::Theme};
use aurora_scene::{
    Fill, Label, Node, Rect, Scene, Snapshot, raster::RasterTarget, text::SkiaTextRenderer,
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
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_output::WlOutput, wl_shm::Format, wl_surface::WlSurface},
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

struct Slot {
    buffer: Buffer,
    content: Option<Snapshot>,
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let backend = args.next().context("expected shm or egl")?;
    ensure!(matches!(backend.as_str(), "shm" | "egl"), "unknown backend");
    let dir = args.next().context("font directory")?;
    let fonts = SkiaTextRenderer::from_dir(dir.as_ref())?;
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
    label.label = Some(Label {
        text: text.into(),
        style,
    });
    let mut tile = Node::new(2, Rect::new(40, 160, 104, 224));
    tile.fill = Some(Fill::Accent);
    root.children = vec![label, tile];
    let mut scene = Scene::new(root, Theme::from(&Settings::default()));

    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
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
    let scaler = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ())?;
    let _fractional = scaler.get_fractional_scale(&surface, &qh, ());
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ())?;
    let viewport = viewporter.get_viewport(&surface, &qh, ());
    viewport.set_destination(W, H);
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
    let scale = state.scale;
    let (w, h) = (W * scale as i32 / 120, H * scale as i32 / 120);
    let mut gpu = if backend == "egl" {
        Some(egl::Target::new(&connection, surface, w, h)?)
    } else {
        None
    };
    let mut pool = SlotPool::new(
        if gpu.is_none() {
            (w * h * 4 * 3) as usize
        } else {
            4
        },
        &state.shm,
    )?;
    let mut slots = Vec::new();
    if gpu.is_none() {
        for _ in 0..3 {
            slots.push(Slot {
                buffer: pool.create_buffer(w, h, w * 4, Format::Argb8888)?.0,
                content: None,
            });
        }
    }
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
            gpu.submit(&snapshot, &fonts, w, h, scale as f32 / 120.)?;
        } else {
            let slot = &mut slots[frame as usize % 3];
            let pixels = pool
                .canvas(&slot.buffer)
                .context("buffer still in use after three frames")?;
            let mut target = RasterTarget {
                pixels,
                width: w,
                height: h,
                stride: w as usize * 4,
                scale_120: scale,
            };
            let repaired = target
                .paint_with_text(&snapshot, slot.content.as_ref(), Some(&fonts))
                .map_err(anyhow::Error::msg)?;
            let mut full = vec![0; (w * h * 4) as usize];
            RasterTarget {
                pixels: &mut full,
                ..target
            }
            .paint_with_text(&snapshot, None, Some(&fonts))
            .map_err(anyhow::Error::msg)?;
            ensure!(target.pixels == full, "stale pixels in frame {frame}");
            // A reused slot can be several commits old. The server sees the
            // difference from the last submission, not the slot repair.
            let damage = target.damage(&snapshot, front.as_ref());
            for rect in &damage {
                surface.damage_buffer(
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                );
            }
            slot.buffer.attach_to(surface)?;
            window.commit();
            println!("frame={frame} repair={repaired:?} submit={damage:?}");
            slot.content = Some(snapshot.clone());
        }
        front = Some(snapshot);
    }
    while !state.exit && !state.ready {
        queue.blocking_dispatch(&mut state)?;
    }
    println!("layout={}", front.unwrap().layout_json()?);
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
