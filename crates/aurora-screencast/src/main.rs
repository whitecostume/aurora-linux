//! Aurora's trusted screen-cast producer and native screen recorder (UF46).
//!
//! Captures any output (or logical region) through `zwlr_screencopy_manager_v1`.
//! - Default mode (ScreenCast portal): exports frames as a PipeWire video source
//!   node, printing `node-id <id> size <w>x<h>` to stdout.
//! - Direct recording mode (`--record <path>`): pipes raw BGRx frames directly
//!   into `ffmpeg` (H.264 MP4 or VP8 WebM, with `gst-launch-1.0` fallback) and
//!   finalizes cleanly on `SIGINT` / `SIGTERM`.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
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

static STOP_RECORDING: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_stop_signal(_sig: libc::c_int) {
    STOP_RECORDING.store(true, Ordering::SeqCst);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CaptureRegion {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

fn parse_region(raw: &str) -> Result<CaptureRegion, String> {
    let parts: Vec<i32> = raw
        .split(',')
        .map(|part| part.trim().parse::<i32>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| "expected X,Y,W,H integers".to_string())?;
    if parts.len() != 4 || parts[2] <= 0 || parts[3] <= 0 {
        return Err("expected X,Y,W,H with positive W and H".to_string());
    }
    Ok(CaptureRegion {
        x: parts[0],
        y: parts[1],
        width: parts[2],
        height: parts[3],
    })
}

#[derive(Parser)]
#[command(
    name = "aurora-screencast",
    about = "Export the screen as a PipeWire node or record directly to MP4/WebM"
)]
struct Args {
    /// Capture rate.
    #[arg(long, default_value_t = 30)]
    fps: u32,
    /// Include the pointer in the captured frame.
    #[arg(long)]
    overlay_cursor: bool,
    /// Stop capturing after this many frames (0 = until killed / SIGINT).
    #[arg(long, default_value_t = 0, hide = true)]
    frames: u64,
    /// Record directly to an MP4 or WebM file instead of exporting to PipeWire.
    #[arg(long)]
    record: Option<PathBuf>,
    /// Target Wayland output connector name (e.g. `Aurora-0`, `eDP-1`).
    #[arg(long)]
    output: Option<String>,
    /// Output-local logical region `X,Y,W,H` to capture instead of the whole output.
    #[arg(long, value_parser = parse_region)]
    region: Option<CaptureRegion>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let fps = args.fps.clamp(1, 240);

    if let Some(record_path) = args.record {
        return record_to_file(
            &record_path,
            fps,
            args.frames,
            args.overlay_cursor,
            args.output.as_deref(),
            args.region,
        );
    }

    // The capture thread owns the Wayland connection and captures the first
    // frame before PipeWire knows the stream size.
    let latest = Arc::new(Mutex::new(Vec::new()));
    let (first_tx, first_rx) = mpsc::sync_channel(1);
    let capture_latest = latest.clone();
    let output_name = args.output.clone();
    let region = args.region;
    thread::Builder::new()
        .name("aurora-screencast-capture".to_string())
        .spawn(move || {
            if let Err(err) = capture_loop(
                capture_latest,
                fps,
                args.frames,
                args.overlay_cursor,
                output_name.as_deref(),
                region,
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

struct OutputEntry {
    output: wl_output::WlOutput,
    name: Option<String>,
}

fn select_output(
    globals: &smithay_client_toolkit::reexports::client::globals::GlobalList,
    queue: &mut smithay_client_toolkit::reexports::client::EventQueue<Capture>,
    state: &mut Capture,
    wanted_name: Option<&str>,
) -> Result<wl_output::WlOutput> {
    let qh = queue.handle();
    let names: Vec<_> = globals.contents().with_list(|list| {
        list.iter()
            .filter(|g| g.interface == "wl_output")
            .map(|g| (g.name, g.version.min(4)))
            .collect()
    });
    if names.is_empty() {
        bail!("wl_output is missing");
    }
    let registry = globals.registry();
    for (global_name, version) in names {
        let index = state.outputs.len();
        let output: wl_output::WlOutput = registry.bind(global_name, version, &qh, index);
        state.outputs.push(OutputEntry { output, name: None });
    }
    queue.roundtrip(state)?;

    if let Some(wanted) = wanted_name
        && let Some(entry) = state
            .outputs
            .iter()
            .find(|entry| entry.name.as_deref() == Some(wanted))
    {
        return Ok(entry.output.clone());
    }
    Ok(state.outputs[0].output.clone())
}

fn install_stop_handlers() {
    unsafe {
        libc::signal(libc::SIGINT, handle_stop_signal as *const () as usize);
        libc::signal(libc::SIGTERM, handle_stop_signal as *const () as usize);
    }
}

struct VideoEncoder {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl VideoEncoder {
    fn spawn(path: &Path, width: i32, height: i32, fps: u32) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating recording directory {}", parent.display()))?;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp4")
            .to_ascii_lowercase();
        let size = format!("{width}x{height}");
        let fps_str = fps.to_string();

        // A reduced FFmpeg build can be installed without the requested encoder.
        let codec = if ext == "webm" { "libvpx" } else { "libx264" };
        let has_ffmpeg_encoder = Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|output| {
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .any(|line| line.split_whitespace().nth(1) == Some(codec))
            });
        let mut ffmpeg = Command::new("ffmpeg");
        ffmpeg.args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "bgr0",
            "-video_size",
            &size,
            "-framerate",
            &fps_str,
            "-i",
            "pipe:0",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
        ]);
        if ext == "webm" {
            ffmpeg.args([
                "-c:v",
                codec,
                "-b:v",
                "4M",
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-pix_fmt",
                "yuv420p",
            ]);
        } else {
            ffmpeg.args([
                "-c:v",
                codec,
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ]);
        }
        ffmpeg
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());

        if has_ffmpeg_encoder && let Ok(mut child) = ffmpeg.spawn() {
            let stdin = child.stdin.take();
            return Ok(Self { child, stdin });
        }

        // GStreamer fallback (openh264 / vp8enc in Fedora bootc image).
        let mut gst = Command::new("gst-launch-1.0");
        gst.args(["-q", "fdsrc", "!", "rawvideoparse", "format=bgrx"])
            .arg(format!("width={width}"))
            .arg(format!("height={height}"))
            .arg(format!("framerate={fps}/1"))
            .args(["!", "videoconvert", "!", "video/x-raw,format=I420"]);
        if ext == "webm" {
            gst.args(["!", "vp8enc", "deadline=1", "!", "webmmux"]);
        } else {
            // Region captures may be odd-sized. Pad as in the FFmpeg path.
            if width % 2 != 0 || height % 2 != 0 {
                gst.args(["!", "videobox"])
                    .arg(format!("right={}", -(width % 2)))
                    .arg(format!("bottom={}", -(height % 2)));
            }
            // OpenH264 emits byte-stream H.264; MP4 needs AVC framing.
            gst.args(["!", "openh264enc", "!", "h264parse", "!", "mp4mux"]);
        }
        gst.args(["!", "filesink"])
            .arg(format!("location={}", path.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let mut child = gst
            .spawn()
            .context("starting GStreamer recording without a usable FFmpeg encoder")?;
        let stdin = child.stdin.take();
        Ok(Self { child, stdin })
    }

    fn write_frame(&mut self, bytes: &[u8]) -> Result<()> {
        if let Some(stdin) = self.stdin.as_mut() {
            stdin.write_all(bytes).context("writing video frame")?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        drop(self.stdin.take());
        let status = self.child.wait().context("waiting for video encoder")?;
        if !status.success() {
            bail!("video encoder exited with {status}");
        }
        Ok(())
    }
}

fn record_to_file(
    path: &Path,
    fps: u32,
    max_frames: u64,
    overlay_cursor: bool,
    output_name: Option<&str>,
    region: Option<CaptureRegion>,
) -> Result<()> {
    install_stop_handlers();
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<Capture>(&connection)?;
    let qh = queue.handle();
    let shm = Shm::bind(&globals, &qh).context("wl_shm is missing")?;
    let manager = globals
        .bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_screencopy_manager_v1 (trusted-only capability) is unavailable")?;

    let latest = Arc::new(Mutex::new(Vec::new()));
    let mut state = Capture {
        shm,
        pool: None,
        buffer: None,
        size: None,
        frame: None,
        latest: latest.clone(),
        first: None,
        frames: 0,
        max_frames,
        failures: 0,
        outputs: Vec::new(),
        frame_ready: false,
    };
    let output = select_output(&globals, &mut queue, &mut state, output_name)?;
    let frame_period = Duration::from_secs_f64(1.0 / f64::from(fps));
    let mut encoder: Option<VideoEncoder> = None;

    while !STOP_RECORDING.load(Ordering::SeqCst) {
        let tick = Instant::now();
        state.frame_ready = false;
        if state.frame.is_none() {
            state.frame = Some(match region {
                Some(r) => manager.capture_output_region(
                    i32::from(overlay_cursor),
                    &output,
                    r.x,
                    r.y,
                    r.width,
                    r.height,
                    &qh,
                    (),
                ),
                None => manager.capture_output(i32::from(overlay_cursor), &output, &qh, ()),
            });
        }
        queue.roundtrip(&mut state)?;
        if state.frame_ready
            && let Some((w, h, _)) = state.size
        {
            if encoder.is_none() {
                let enc = VideoEncoder::spawn(path, w, h, fps)?;
                println!("recording-started {} size {w}x{h}", path.display());
                let _ = std::io::stdout().flush();
                encoder = Some(enc);
            }
            if let Some(enc) = encoder.as_mut() {
                let pixels = latest.lock().unwrap();
                if pixels.len() == (w as usize) * (h as usize) * 4 {
                    enc.write_frame(&pixels)?;
                }
            }
        }
        if max_frames > 0 && state.frames >= max_frames {
            break;
        }
        if let Some(rem) = frame_period.checked_sub(tick.elapsed()) {
            thread::sleep(rem);
        }
    }

    if let Some(enc) = encoder {
        enc.finish()?;
        println!("recording-saved {}", path.display());
        let _ = std::io::stdout().flush();
    } else {
        bail!("recording stopped before any frame was captured");
    }
    Ok(())
}

fn capture_loop(
    latest: Arc<Mutex<Vec<u8>>>,
    fps: u32,
    max_frames: u64,
    overlay_cursor: bool,
    output_name: Option<&str>,
    region: Option<CaptureRegion>,
    first: mpsc::SyncSender<Result<(i32, i32)>>,
) -> Result<()> {
    let connection = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<Capture>(&connection)?;
    let qh = queue.handle();
    let shm = Shm::bind(&globals, &qh).context("wl_shm is missing")?;
    let manager = globals
        .bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=1, ())
        .context("zwlr_screencopy_manager_v1 (trusted-only capability) is unavailable")?;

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
        outputs: Vec::new(),
        frame_ready: false,
    };
    let output = select_output(&globals, &mut queue, &mut state, output_name)?;

    loop {
        if state.frame.is_none() {
            state.frame = Some(match region {
                Some(r) => manager.capture_output_region(
                    i32::from(overlay_cursor),
                    &output,
                    r.x,
                    r.y,
                    r.width,
                    r.height,
                    &qh,
                    (),
                ),
                None => manager.capture_output(i32::from(overlay_cursor), &output, &qh, ()),
            });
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
    outputs: Vec<OutputEntry>,
    frame_ready: bool,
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

impl Dispatch<wl_output::WlOutput, usize> for Capture {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(entry) = state.outputs.get_mut(*index)
        {
            entry.name = Some(name);
        }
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
                        state.frame_ready = true;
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
    // The raw format alone can negotiate zero-sized buffers when the consumer
    // leaves allocation to the producer. Each BGRx frame needs one packed block.
    let stride = width.checked_mul(4).context("invalid video stride")?;
    let size = stride
        .checked_mul(height)
        .context("video frame too large")?;
    let int = |key, value| spa::pod::Property::new(key, spa::pod::Value::Int(value));
    let buffers = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamBuffers,
        spa::param::ParamType::Buffers,
        int(spa::sys::SPA_PARAM_BUFFERS_blocks, 1),
        int(spa::sys::SPA_PARAM_BUFFERS_size, size),
        int(spa::sys::SPA_PARAM_BUFFERS_stride, stride),
    );
    let storage = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(buffers),
    )
    .context("serializing the video buffers")?
    .0
    .into_inner();
    let mut params = [
        spa::pod::Pod::from_bytes(&values).context("building the video format pod")?,
        spa::pod::Pod::from_bytes(&storage).context("building the video buffer pod")?,
    ];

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_parser_validates_bounds() {
        assert_eq!(
            parse_region("10,20,640,480").unwrap(),
            CaptureRegion {
                x: 10,
                y: 20,
                width: 640,
                height: 480
            }
        );
        assert!(parse_region("10,20,0,480").is_err());
        assert!(parse_region("10,20,640").is_err());
    }
}
