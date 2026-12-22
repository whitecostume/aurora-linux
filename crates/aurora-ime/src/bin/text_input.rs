//! Minimal text-input-v3 test client.
//!
//! Enables a text-input-v3 context when the compositor gives the window
//! keyboard focus, writes preedit/commit events to `--out` and renders the
//! received text. It is deliberately not trusted: it may bind text-input-v3
//! but never sees the input-method manager.

use std::{fs, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use aurora_text::{RasterSurface, TextColor, TextRenderer, TextWeight};
use clap::Parser;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_output, delegate_registry, delegate_shm, delegate_xdg_shell,
    delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::EventLoop,
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, Proxy, QueueHandle,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_seat, wl_shm, wl_surface},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentHint, ContentPurpose, Event as TextInputEvent, ZwpTextInputV3},
};

const WIDTH: u32 = 460;
const HEIGHT: u32 = 240;

#[derive(Parser)]
#[command(name = "aurora-text-input", about = "Aurora text-input-v3 test client")]
struct Args {
    #[arg(long, default_value = "normal", value_parser = ["normal", "password", "pin"])]
    purpose: String,
    /// Write preedit/commit state here for tests.
    #[arg(long)]
    out: PathBuf,
}

struct App {
    registry_state: RegistryState,
    #[allow(dead_code)]
    compositor_state: CompositorState,
    output_state: OutputState,
    shm: Shm,
    window: Window,
    pool: SlotPool,
    width: u32,
    height: u32,
    purpose: ContentPurpose,
    configured: bool,
    exit: bool,
    text: TextRenderer,
    text_input: ZwpTextInputV3,
    preedit: String,
    committed: String,
    out: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let xdg_shell = XdgShell::bind(&globals, &qh).context("xdg-shell")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    let text_manager: ZwpTextInputManagerV3 = globals
        .bind(&qh, 1..=1, ())
        .context("text-input-v3 is not available")?;
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).context("wl_seat")?;
    let _keyboard = seat.get_keyboard(&qh, ());
    let text_input = text_manager.get_text_input(&seat, &qh, ());

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(loop_handle)?;

    let surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Text Input Test");
    window.set_app_id("org.aurora.TextInputTest");
    window.set_min_size(Some((360, 180)));
    window.commit();

    let pool = SlotPool::new((WIDTH * HEIGHT * 4) as usize, &shm).context("creating pool")?;
    let output_state = OutputState::new(&globals, &qh);

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        compositor_state: compositor,
        output_state,
        shm,
        window,
        pool,
        width: WIDTH,
        height: HEIGHT,
        purpose: match args.purpose.as_str() {
            "password" => ContentPurpose::Password,
            "pin" => ContentPurpose::Pin,
            _ => ContentPurpose::Normal,
        },
        configured: false,
        exit: false,
        text: TextRenderer::new(),
        text_input,
        preedit: String::new(),
        committed: String::new(),
        out: args.out,
    };
    app.save();

    while !app.exit {
        event_loop.dispatch(Duration::from_millis(100), &mut app)?;
    }
    Ok(())
}

impl App {
    fn save(&self) {
        let _ = fs::write(
            &self.out,
            format!("preedit={}\ncommit={}\n", self.preedit, self.committed),
        );
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) -> Result<()> {
        let width = self.width.max(1) as i32;
        let height = self.height.max(1) as i32;
        let mut canvas = RasterSurface::new_transparent(width, height);
        canvas.fill_rect(0, 0, width, height, TextColor::rgb(0x10, 0x13, 0x1A));
        canvas.fill_rect(0, 0, width, 2, TextColor::rgb(0x40, 0x6E, 0xFF));
        self.text.draw(
            &mut canvas,
            "Text Input",
            24,
            20,
            width as f32 - 48.0,
            20.0,
            26.0,
            "Inter",
            TextWeight::BOLD,
            TextColor::rgb(0xF0, 0xF2, 0xF8),
        );
        self.text.draw(
            &mut canvas,
            "text-input-v3  ·  sandbox-friendly",
            24,
            52,
            width as f32 - 48.0,
            11.0,
            16.0,
            "Inter",
            TextWeight::NORMAL,
            TextColor::rgb(0x8A, 0x92, 0xA4),
        );
        self.text.draw(
            &mut canvas,
            &format!("preedit: {}", self.preedit),
            24,
            96,
            width as f32 - 48.0,
            15.0,
            22.0,
            "Inter",
            TextWeight::NORMAL,
            TextColor::rgb(0x9F, 0xB0, 0xD0),
        );
        self.text.draw(
            &mut canvas,
            &format!("commit: {}", self.committed),
            24,
            132,
            width as f32 - 48.0,
            22.0,
            30.0,
            "Inter",
            TextWeight::MEDIUM,
            TextColor::rgb(0xF0, 0xF2, 0xF8),
        );

        let pixels = canvas.into_pixels();
        let stride = width * 4;
        let (buffer, shm_canvas) = self
            .pool
            .create_buffer(width, height, stride, wl_shm::Format::Argb8888)
            .context("creating text-input buffer")?;
        let dst_pixels = shm_canvas.as_chunks_mut::<4>().0;
        let src_pixels = pixels.as_chunks::<4>().0;
        for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
            let alpha = src[3] as u32;
            dst[0] = (src[2] as u32 * alpha / 255) as u8;
            dst[1] = (src[1] as u32 * alpha / 255) as u8;
            dst[2] = (src[0] as u32 * alpha / 255) as u8;
            dst[3] = src[3];
        }
        self.window.wl_surface().damage_buffer(0, 0, width, height);
        buffer
            .attach_to(self.window.wl_surface())
            .context("attaching text-input buffer")?;
        self.window.commit();
        Ok(())
    }

    fn enable(&self) {
        self.text_input.enable();
        self.text_input
            .set_content_type(ContentHint::empty(), self.purpose);
        self.text_input.set_cursor_rectangle(20, 30, 2, 20);
        self.text_input.commit();
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for App {
    fn event(
        _: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Key { state, .. } = event {
            // Test receipt without logging key values in sensitive fields.
            eprintln!("direct key {state:?}");
        }
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for App {
    fn event(
        _state: &mut App,
        _proxy: &ZwpTextInputManagerV3,
        _event: <ZwpTextInputManagerV3 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<App>,
    ) {
    }
}

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        state: &mut App,
        _proxy: &ZwpTextInputV3,
        event: TextInputEvent,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<App>,
    ) {
        match event {
            TextInputEvent::Enter { surface } => {
                if surface == *state.window.wl_surface() {
                    state.enable();
                    state.save();
                }
            }
            TextInputEvent::Leave { .. } => {
                state.text_input.disable();
                state.text_input.commit();
                state.preedit.clear();
                state.save();
                if let Err(err) = state.draw(qh) {
                    eprintln!("text-input draw failed: {err:?}");
                }
            }
            TextInputEvent::PreeditString { text, .. } => {
                state.preedit = text.unwrap_or_default();
                state.save();
                if let Err(err) = state.draw(qh) {
                    eprintln!("text-input draw failed: {err:?}");
                }
            }
            TextInputEvent::CommitString { text } => {
                state.committed = text.unwrap_or_default();
                state.preedit.clear();
                state.save();
                if let Err(err) = state.draw(qh) {
                    eprintln!("text-input draw failed: {err:?}");
                }
            }
            TextInputEvent::DeleteSurroundingText { .. } | TextInputEvent::Done { .. } => {}
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for App {
    fn event(
        _state: &mut App,
        _proxy: &wl_seat::WlSeat,
        _event: <wl_seat::WlSeat as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<App>,
    ) {
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        if let (Some(width), Some(height)) = (configure.new_size.0, configure.new_size.1) {
            self.width = width.get();
            self.height = height.get();
        }
        self.configured = true;
        if let Err(err) = self.draw(qh) {
            eprintln!("text-input draw failed: {err:?}");
            self.exit = true;
        }
    }
}

impl CompositorHandler for App {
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

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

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

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
