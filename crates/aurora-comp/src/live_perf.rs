//! One bounded control-socket sample of the running desktop. Keep the reply
//! pending while the normal event loop runs, including entirely idle periods.

use std::{
    ffi::CStr,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use aurora_common::ipc::{CONTROL_SOCKET_NAME, ControlRequest, ControlResponse};
use smithay::backend::renderer::gles::{GlesRenderer, ffi};

use crate::{
    Backend, OutputLayout, PerfRecorder, process_cpu_ticks, respond_control, respond_control_data,
    runtime_dir,
};

const SAMPLE_MS: std::ops::RangeInclusive<u64> = 100..=60_000;
const BAD_DURATION: &str = "sample duration must be between 100 and 60000 ms";

pub(super) fn sample_session(ms: u64) -> Result<()> {
    ensure!(SAMPLE_MS.contains(&ms), BAD_DURATION);
    let mut stream = UnixStream::connect(runtime_dir()?.join(CONTROL_SOCKET_NAME))
        .context("connecting to the running Aurora session")?;
    stream.set_read_timeout(Some(Duration::from_millis(ms + 3000)))?;
    let request = ControlRequest {
        kind: "perf.sample".into(),
        duration_ms: Some(ms),
        ..Default::default()
    };
    serde_json::to_writer(&mut stream, &request)?;
    stream.write_all(b"\n")?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .context("reading the live performance sample from the Aurora control socket")?;
    ensure!(
        !line.is_empty(),
        "Aurora closed the control socket before returning the performance sample"
    );
    let reply: ControlResponse = serde_json::from_str(&line)?;
    ensure!(reply.ok, "{}", reply.error);
    println!("{}", reply.data);
    Ok(())
}

struct Sample {
    stream: UnixStream,
    deadline: Instant,
    last_frame: Option<Instant>,
    recorder: PerfRecorder,
    layout_changed: bool,
}

pub(super) struct LivePerf {
    backend: &'static str,
    renderer: Option<String>,
    pending: Option<Sample>,
}

impl LivePerf {
    pub(super) fn new(backend: Backend) -> Self {
        Self {
            backend: match backend {
                Backend::Drm => "drm",
                Backend::Headless => "headless",
                Backend::Winit => "winit",
            },
            renderer: None,
            pending: None,
        }
    }

    // Query the actual compositor context. A separate probe can run on a
    // different GPU, and enabling 3D in the VM does not rule out llvmpipe.
    pub(super) fn identify(&mut self, renderer: &mut GlesRenderer) {
        self.renderer = renderer
            .with_context(|gl| {
                // SAFETY: the context is current here. Copy the driver's
                // NUL-terminated string before returning from the callback.
                unsafe {
                    let ptr = gl.GetString(ffi::RENDERER);
                    (!ptr.is_null())
                        .then(|| CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned())
                }
            })
            .ok()
            .flatten();
    }

    pub(super) fn start(&mut self, mut stream: UnixStream, ms: Option<u64>, locked: bool) {
        let Some(ms) = ms.filter(|ms| SAMPLE_MS.contains(ms)) else {
            return respond_control(&mut stream, false, BAD_DURATION);
        };
        if locked {
            return respond_control(&mut stream, false, "session locked");
        }
        if self.pending.is_some() {
            return respond_control(&mut stream, false, "sample already running");
        }
        let now = Instant::now();
        let mut recorder = PerfRecorder::new(true, 0);
        // Idle CPU must cover the entire sample even if no frame is drawn.
        recorder.measured_start = Some(now);
        recorder.cpu_start_ticks = process_cpu_ticks();
        self.pending = Some(Sample {
            stream,
            deadline: now + Duration::from_millis(ms),
            last_frame: None,
            recorder,
            layout_changed: false,
        });
        tracing::debug!("live performance sample started for {ms} ms");
    }

    pub(super) fn record(&mut self, started: Instant) {
        if let Some(sample) = &mut self.pending
            && started < sample.deadline
        {
            let previous = sample.last_frame.replace(started).unwrap_or(started);
            sample
                .recorder
                .record(started.elapsed(), started.duration_since(previous));
        }
    }

    pub(super) fn layout_changed(&mut self) {
        if let Some(sample) = &mut self.pending {
            sample.layout_changed = true;
        }
    }

    pub(super) fn poll(&mut self, layout: &OutputLayout, locked: bool) {
        let Some(mut sample) = self
            .pending
            .take_if(|s| locked || Instant::now() >= s.deadline)
        else {
            return;
        };
        if locked {
            return respond_control(&mut sample.stream, false, "session locked");
        }
        let output = &layout.outputs[layout.primary];
        let refresh = (output.refresh_mhz.max(0) as u32 + 500) / 1000;
        let mut report = sample
            .recorder
            .report(self.backend, refresh, sample.recorder.seen);
        report["renderer"] = serde_json::json!(self.renderer);
        report["layout_changed"] = sample.layout_changed.into();
        report["outputs"] = layout
            .outputs
            .iter()
            .map(|o| {
                serde_json::json!({
                    "name": o.name, "width": o.mode_size.w, "height": o.mode_size.h,
                    "refresh_mhz": o.refresh_mhz, "scale": o.scale,
                })
            })
            .collect();
        respond_control_data(&mut sample.stream, true, "", &report.to_string());
    }
}
