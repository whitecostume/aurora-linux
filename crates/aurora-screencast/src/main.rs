//! Aurora's trusted screen-cast producer.
//!
//! Captures the primary output through `zwlr_screencopy_manager_v1` and
//! exports the frames as a PipeWire video source node. The ScreenCast portal
//! starts this process, reads the node id from its first stdout line, and
//! returns it to xdg-desktop-portal, which connects the app to PipeWire.

use std::{
    io::Write as _,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::Parser;
use pipewire as pw;
use pw::spa;
use smithay_client_toolkit::{
    delegate_shm,
    reexports::client::{
        Connection, Dispatch, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_output, wl_registry},
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{Event as FrameEvent, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::{Event as ManagerEvent, ZwlrScreencopyManagerV1},
};

#[derive(Parser)]
#[command(
    name = "aurora-screencast",
    about = "Export the screen as a PipeWire node"
)]
struct Args {
    /// Capture rate.
    #[arg(long, default_value_t = 30)]
    fps: u32,
    /// Include the pointer in the captured frame.
    #[arg(long)]
    overlay_cursor: bool,
    /// Stop capturing after this many frames (0 = until killed). The node
    /// stays up and keeps serving the last frame.
    #[arg(long, default_value_t = 0, hide = true)]
    frames: u64,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let fps = args.fps.clamp(1, 240);

    // The capture thread owns the Wayland connection and captures the first
    // frame before PipeWire knows the stream size.
    let latest = Arc::new(Mutex::new(Vec::new()));
    let (first_tx, first_rx) = mpsc::sync_channel(1);
    let capture_latest = latest.clone();
    thread::Builder::new()
        .name("aurora-screencast-capture".to_string())
        .spawn(move || {
            if let Err(err) = capture_loop(
                capture_latest,
                fps,
                args.frames,
                args.overlay_cursor,
                first_tx,
            ) {
                eprintln!("aurora-screencast: capture stopped: {err:#}");
            }
        })
        .context("starting the capture thread")?;

    let (width, height) = match first_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(size)) => size,
        Ok(Err(err)) => bail!("screencopy failed: {err}"),
        Err(_) => bail!("screencopy did not produce a frame"),
    };

    serve_pipewire(latest, width, height, fps)
}

fn capture_loop(
    latest: Arc<Mutex<Vec<u8>>>,
    fps: u32,
    max_frames: u64,
    overlay_cursor: bool,
    first: mpsc::SyncSender<Result<(i32, i32)>>,
) -> Result<()> {
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<Capture>(&connection)?;
    let qh = queue.handle();
    let shm = Shm::bind(&globals, &qh).context("wl_shm is missing")?;
    let manager = globals
        .bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_screencopy_manager_v1 (trusted-only capability) is unavailable")?;
    let output = globals
        .bind::<wl_output::WlOutput, _, _>(&qh, 1..=4, ())
        .context("wl_output is missing")?;

    let mut state = Capture {
        shm,
        pool: None,
        buffer: None,
        size: None,
        frame: None,
        latest,
        first: Some(first),
        frames: 0,
        max_frames,
        failures: 0,
    };

    loop {
        if state.frame.is_none() {
            state.frame = Some(manager.capture_output(i32::from(overlay_cursor), &output, &qh, ()));
        }
        queue.roundtrip(&mut state)?;
        if state.first.is_none() && state.frames > 0 {
            thread::sleep(Duration::from_millis(1000 / fps as u64));
        }
        if state.max_frames > 0 && state.frames >= state.max_frames {
            // Keep the connection and the last frame alive; the PipeWire main
            // loop still serves them.
            return Ok(());
        }
    }
}

struct Capture {
    shm: Shm,
    pool: Option<SlotPool>,
    buffer: Option<Buffer>,
    size: Option<(i32, i32, i32)>,
    frame: Option<ZwlrScreencopyFrameV1>,
    latest: Arc<Mutex<Vec<u8>>>,
    first: Option<mpsc::SyncSender<Result<(i32, i32)>>>,
    frames: u64,
    max_frames: u64,
    failures: u64,
}

impl ShmHandler for Capture {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_shm!(Capture);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Capture {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, ()> for Capture {
    fn event(
        _: &mut Self,
        _: &wl_output::WlOutput,
        _: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for Capture {
    fn event(
        _: &mut Self,
        _: &ZwlrScreencopyManagerV1,
        _: ManagerEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for Capture {
    fn event(
        state: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: FrameEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            FrameEvent::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let smithay_client_toolkit::reexports::client::WEnum::Value(format) = format else {
                    state.fail("unknown shm format");
                    return;
                };
                let width = width as i32;
                let height = height as i32;
                let stride = stride as i32;
                let shape = (width, height, stride);
                if state.size != Some(shape) || state.buffer.is_none() {
                    let result = (|| -> Result<(SlotPool, Buffer)> {
                        let mut pool = SlotPool::new((stride * height) as usize, &state.shm)
                            .context("creating the capture pool")?;
                        let (buffer, _) = pool
                            .create_buffer(width, height, stride, format)
                            .context("creating the capture buffer")?;
                        Ok((pool, buffer))
                    })();
                    match result {
                        Ok((pool, buffer)) => {
                            state.pool = Some(pool);
                            state.buffer = Some(buffer);
                            state.size = Some(shape);
                        }
                        Err(err) => {
                            state.fail(&format!("{err:#}"));
                            return;
                        }
                    }
                }
                if let Some(buffer) = state.buffer.as_ref() {
                    frame.copy(buffer.wl_buffer());
                }
            }
            FrameEvent::Ready { .. } => {
                let Some((width, height, _stride)) = state.size else {
                    state.fail("ready before buffer");
                    return;
                };
                let copied = (|| -> Result<()> {
                    let pool = state.pool.as_mut().context("missing capture pool")?;
                    let buffer = state.buffer.as_ref().context("missing capture buffer")?;
                    let canvas = buffer
                        .canvas(pool)
                        .context("capture buffer is not mapped")?;
                    let row = (width * 4) as usize;
                    let mut pixels = vec![0u8; row * height as usize];
                    for y in 0..height as usize {
                        let start = y * row;
                        pixels[start..start + row].copy_from_slice(&canvas[start..start + row]);
                    }
                    *state.latest.lock().unwrap() = pixels;
                    Ok(())
                })();
                match copied {
                    Ok(()) => {
                        state.frames += 1;
                        state.frame = None;
                        if let Some(first) = state.first.take() {
                            let _ = first.send(Ok((width, height)));
                        }
                    }
                    Err(err) => state.fail(&format!("{err:#}")),
                }
            }
            FrameEvent::Failed => {
                // A transient failure (output busy, monitor off) should not
                // kill the stream; retry on the next iteration.
                state.frame = None;
                state.failures += 1;
                if state.first.is_some() && state.failures > 120 {
                    state.fail("screencopy kept failing");
                }
            }
            _ => {}
        }
    }
}

impl Capture {
    fn fail(&mut self, message: &str) {
        if let Some(first) = self.first.take() {
            let _ = first.send(Err(anyhow::anyhow!("{message}")));
        }
        self.frame = None;
        eprintln!("aurora-screencast: {message}");
    }
}

struct Producer {
    latest: Arc<Mutex<Vec<u8>>>,
    width: i32,
    height: i32,
    printed: bool,
}

fn serve_pipewire(latest: Arc<Mutex<Vec<u8>>>, width: i32, height: i32, fps: u32) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None).context("creating the PipeWire loop")?;
    let context =
        pw::context::ContextRc::new(&mainloop, None).context("creating the PipeWire context")?;
    let core = context
        .connect_rc(None)
        .context("connecting to the PipeWire daemon")?;
    let stream = pw::stream::StreamBox::new(
        &core,
        "aurora-screencast",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Camera",
            *pw::keys::NODE_NAME => "aurora-screencast",
        },
    )
    .context("creating the PipeWire stream")?;

    let data = Producer {
        latest,
        width,
        height,
        printed: false,
    };
    let _listener = stream
        .add_local_listener_with_user_data(data)
        .state_changed(|stream, data, _old, new| {
            if !data.printed
                && matches!(
                    new,
                    pw::stream::StreamState::Paused | pw::stream::StreamState::Streaming
                )
            {
                let node_id = stream.node_id();
                if node_id != 0 {
                    println!("node-id {node_id} size {}x{}", data.width, data.height);
                    let _ = std::io::stdout().flush();
                    data.printed = true;
                }
            }
        })
        .process(|stream, data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            if datas.is_empty() {
                return;
            }
            let Some(bytes) = datas[0].data() else {
                return;
            };
            let latest = data.latest.lock().unwrap();
            let count = bytes.len().min(latest.len());
            bytes[..count].copy_from_slice(&latest[..count]);
            let stride = data.width * 4;
            drop(latest);
            let chunk = datas[0].chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride;
            *chunk.size_mut() = count as u32;
        })
        .register()
        .context("registering the PipeWire stream")?;

    let obj = pw::spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaType,
            Id,
            spa::param::format::MediaType::Video
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaSubtype,
            Id,
            spa::param::format::MediaSubtype::Raw
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Id,
            spa::param::video::VideoFormat::BGRx
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Rectangle,
            spa::utils::Rectangle {
                width: width as u32,
                height: height as u32
            }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Fraction,
            spa::utils::Fraction { num: fps, denom: 1 }
        ),
    );
    let values = pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &pw::spa::pod::Value::Object(obj),
    )
    .context("serializing the video format")?
    .0
    .into_inner();
    let mut params =
        [pw::spa::pod::Pod::from_bytes(&values).context("building the video format pod")?];

    stream
        .connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .context("connecting the PipeWire stream")?;

    mainloop.run();
    Ok(())
}
