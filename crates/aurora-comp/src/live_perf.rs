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

#[derive(Default, serde::Serialize)]
struct Planes {
    submissions: u64,
    direct_scanout: u64,
    hardware_cursor: u64,
    overlay_planes: u64,
    damage_pixels: u64,
    missing_damage: u64,
}

#[derive(Default)]
struct Presentation {
    // Motion arriving while a flip is outstanding belongs to the next
    // submission. Keep the two timestamps separate and per connector.
    motion: Option<Duration>,
    submitted_motion: Option<Duration>,
    motion_to_flip: Vec<f64>,
    last: Option<Duration>,
    intervals: Vec<f64>,
    variable: bool,
    flips: u64,
}

impl Presentation {
    fn submit(&mut self, queued: bool) {
        self.submitted_motion = self.motion.take().filter(|_| queued);
    }

    fn record(&mut self, stamp: Option<Duration>, variable: bool) {
        if let (Some(time), Some(input)) = (stamp, self.submitted_motion.take())
            && let Some(delta) = time.checked_sub(input)
        {
            self.motion_to_flip.push(delta.as_secs_f64() * 1000.);
        }
        self.flips += 1;
        self.variable |= variable;
        if let (Some(time), Some(previous)) = (stamp, self.last)
            && let Some(delta) = time.checked_sub(previous)
        {
            self.intervals.push(delta.as_secs_f64() * 1000.);
        }
        self.last = stamp;
    }
}

// GL_EXT_disjoint_timer_query. Use ES 3 query objects only when the
// context exposes both the extension and the core entry points.
const TIME_ELAPSED_EXT: u32 = 0x88BF;
const GPU_DISJOINT_EXT: u32 = 0x8FBB;
const QUERY_COUNTER_BITS_EXT: u32 = 0x8864;
const SLOTS: usize = 4;

#[derive(Default)]
struct GpuSample {
    submitted: [bool; SLOTS],
    active: Option<usize>,
    ms: Vec<f64>,
    disjoint: u64,
}

/// Counts backing-texture operations. Two outputs may reuse one backing
/// within a frame. This area is independent of KMS plane damage.
#[derive(Default, Clone, Copy, serde::Serialize)]
pub(crate) struct CacheStats {
    pub(crate) hits: u64,
    partial: u64,
    full: u64,
    painted_pixels: u64,
}

impl CacheStats {
    pub(crate) fn updated(&mut self, width: i32, height: i32, partial: bool) {
        self.partial += u64::from(partial);
        self.full += u64::from(!partial);
        self.painted_pixels = self
            .painted_pixels
            .wrapping_add(width as u64 * height as u64);
    }

    fn since(self, base: Self) -> Self {
        Self {
            hits: self.hits.wrapping_sub(base.hits),
            partial: self.partial.wrapping_sub(base.partial),
            full: self.full.wrapping_sub(base.full),
            painted_pixels: self.painted_pixels.wrapping_sub(base.painted_pixels),
        }
    }
}

struct Sample {
    cache_start: [CacheStats; 2],
    cache: [CacheStats; 2],
    last_move: Option<(i32, i32)>,
    move_frames: u64,
    cross_output_move_frames: u64,
    preview_visible: bool,
    preview_ms: Vec<f64>,
    after_preview_ms: Vec<f64>,
    crossing_ms: Vec<f64>,
    gpu: GpuSample,
    presentation: std::collections::HashMap<usize, Presentation>,
    planes: Planes,
    stream: UnixStream,
    deadline: Instant,
    last_frame: Option<Instant>,
    recorder: PerfRecorder,
    layout_changed: bool,
    wakeups: u64,
}

pub(super) struct LivePerf {
    // Query names are local to the one renderer context and recycled
    // between samples. Destroying the context releases the entire ring.
    queries: Option<[u32; SLOTS]>,
    backend: &'static str,
    renderer: Option<String>,
    pending: Option<Sample>,
}

impl LivePerf {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|s| s.deadline)
    }

    pub(super) fn new(backend: Backend) -> Self {
        Self {
            backend: match backend {
                Backend::Drm => "drm",
                Backend::Headless => "headless",
                Backend::Winit => "winit",
            },
            queries: None,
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
                    let ext = gl.GetString(ffi::EXTENSIONS);
                    let version = gl.GetString(ffi::VERSION);
                    if !version.is_null()
                        && CStr::from_ptr(version.cast())
                            .to_bytes()
                            .starts_with(b"OpenGL ES 3.")
                        && !ext.is_null()
                        && CStr::from_ptr(ext.cast())
                            .to_bytes()
                            .split(|b| *b == b' ')
                            .any(|s| s == b"GL_EXT_disjoint_timer_query")
                        && gl.BeginQuery.is_loaded()
                        && gl.EndQuery.is_loaded()
                        && gl.GenQueries.is_loaded()
                        && gl.GetQueryiv.is_loaded()
                        && gl.GetQueryObjectuiv.is_loaded()
                    {
                        let mut bits = 0;
                        gl.GetQueryiv(TIME_ELAPSED_EXT, QUERY_COUNTER_BITS_EXT, &mut bits);
                        if bits >= 32 {
                            self.queries = Some([0; SLOTS]);
                        }
                    }
                    let ptr = gl.GetString(ffi::RENDERER);
                    (!ptr.is_null())
                        .then(|| CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned())
                }
            })
            .ok()
            .flatten();
    }

    pub(super) fn begin_gpu(&mut self, renderer: &mut GlesRenderer) {
        let Some(sample) = &mut self.pending else {
            return;
        };
        let Some(queries) = self.queries.as_mut() else {
            return;
        };
        let gpu = &mut sample.gpu;
        let _ = renderer.with_context(|gl| {
            // SAFETY: identify checked the current renderer and entry points.
            // Every id belongs to this context. Never read QUERY_RESULT
            // until the driver has reported availability.
            unsafe {
                if queries[0] == 0 {
                    gl.GenQueries(SLOTS as i32, queries.as_mut_ptr());
                }
                let before = gpu.ms.len();
                for (&query, busy) in queries.iter().zip(&mut gpu.submitted) {
                    if !*busy {
                        continue;
                    }
                    let mut available = 0;
                    gl.GetQueryObjectuiv(query, ffi::QUERY_RESULT_AVAILABLE, &mut available);
                    if available == 0 {
                        continue;
                    }
                    let mut ns = 0;
                    gl.GetQueryObjectuiv(query, ffi::QUERY_RESULT, &mut ns);
                    if ns != u32::MAX {
                        gpu.ms.push(f64::from(ns) / 1_000_000.);
                    }
                    *busy = false;
                }
                let mut disjoint = 0;
                gl.GetIntegerv(GPU_DISJOINT_EXT, &mut disjoint);
                if disjoint != 0 {
                    gpu.ms.truncate(before);
                    gpu.submitted.fill(false);
                    gpu.disjoint += 1;
                }
                if let Some(slot) = gpu.submitted.iter().position(|busy| !*busy)
                    && queries[slot] != 0
                {
                    gl.BeginQuery(TIME_ELAPSED_EXT, queries[slot]);
                    gpu.active = Some(slot);
                }
            }
        });
    }

    pub(super) fn end_gpu(&mut self, renderer: &mut GlesRenderer, rendered: bool) {
        let Some(sample) = &mut self.pending else {
            return;
        };
        if let Some(slot) = sample.gpu.active.take() {
            // SAFETY: the matching begin succeeded in this renderer before
            // drawing. Close it even on a failed or direct-scanout frame.
            if renderer
                .with_context(|gl| unsafe { gl.EndQuery(TIME_ELAPSED_EXT) })
                .is_ok()
            {
                sample.gpu.submitted[slot] = rendered;
            } else {
                self.queries = None;
            }
        }
    }

    pub(super) fn start(
        &mut self,
        mut stream: UnixStream,
        ms: Option<u64>,
        locked: bool,
        cache_start: [CacheStats; 2],
    ) {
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
            cache_start,
            cache: Default::default(),
            last_move: None,
            move_frames: 0,
            cross_output_move_frames: 0,
            preview_visible: false,
            preview_ms: Vec::new(),
            after_preview_ms: Vec::new(),
            crossing_ms: Vec::new(),
            gpu: GpuSample::default(),
            stream,
            deadline: now + Duration::from_millis(ms),
            last_frame: None,
            recorder,
            layout_changed: false,
            wakeups: 0,
            planes: Planes::default(),
            presentation: Default::default(),
        });
        tracing::debug!("live performance sample started for {ms} ms");
    }

    pub(super) fn plane(&mut self, direct: bool, cursor: bool, overlays: usize, area: Option<u64>) {
        if let Some(s) = &mut self.pending {
            s.planes.submissions += 1;
            s.planes.direct_scanout += u64::from(direct);
            s.planes.hardware_cursor += u64::from(cursor);
            s.planes.overlay_planes += overlays as u64;
            s.planes.damage_pixels += area.unwrap_or(0);
            s.planes.missing_damage += u64::from(area.is_none());
        }
    }

    pub(super) fn motion(&mut self, output: usize, time_us: u64) {
        if let Some(sample) = &mut self.pending {
            sample.presentation.entry(output).or_default().motion =
                Some(Duration::from_micros(time_us));
        }
    }

    pub(super) fn submitted(&mut self, output: usize, queued: bool) {
        if let Some(sample) = &mut self.pending {
            sample
                .presentation
                .entry(output)
                .or_default()
                .submit(queued);
        }
    }

    pub(super) fn presented(&mut self, output: usize, stamp: Option<Duration>, variable: bool) {
        if let Some(sample) = self.pending.as_mut()
            && Instant::now() < sample.deadline
        {
            sample
                .presentation
                .entry(output)
                .or_default()
                .record(stamp, variable);
        }
    }

    pub(super) fn wakeup(&mut self) {
        if let Some(sample) = &mut self.pending {
            sample.wakeups += 1;
        }
    }

    pub(super) fn layout_changed(&mut self) {
        if let Some(sample) = &mut self.pending {
            sample.layout_changed = true;
        }
    }

    pub(super) fn poll(&mut self, layout: &OutputLayout, locked: bool, perf_osd: bool) {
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
        let virtual_mhz = layout.max_refresh_mhz();
        let effective_mhz = if self.backend == "drm" {
            output.refresh_mhz
        } else {
            virtual_mhz
        };
        let refresh = (effective_mhz.max(0) as u32 + 500) / 1000;
        let mut report = sample
            .recorder
            .report(self.backend, refresh, sample.recorder.seen);
        report["build"] = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
        .into();
        report["beta"] = aurora_common::DEVELOPMENT_IMAGE.into();
        report["perf_osd"] = perf_osd.into();
        report["gpu_elapsed_ms"] = if sample.gpu.ms.is_empty() {
            serde_json::Value::Null
        } else {
            crate::perf_stats(&sample.gpu.ms)
        };
        report["gpu_samples"] = sample.gpu.ms.len().into();
        report["gpu_timer_supported"] = self.queries.is_some().into();
        report["gpu_disjoint_events"] = sample.gpu.disjoint.into();
        report["drm_planes"] = serde_json::json!(sample.planes);
        report["window_cache"] =
            serde_json::json!({"wayland": sample.cache[0], "x11": sample.cache[1]});
        for (key, times) in [
            ("preview", &sample.preview_ms),
            ("after_preview", &sample.after_preview_ms),
            ("crossing", &sample.crossing_ms),
        ] {
            report["drag_phases"][key] = serde_json::json!({
                "frames": times.len(),
                "render_ms": crate::perf_stats(times),
            });
        }
        report["move_frames"] = sample.move_frames.into();
        report["cross_output_move_frames"] = sample.cross_output_move_frames.into();
        report["loop_wakeups"] = sample.wakeups.into();
        report["compositor_pid"] = std::process::id().into();
        // KMS can flip buffers without invoking a compositor draw. Keep
        // the hardware clock separate from the CPU render-start cadence.
        report["presentation"] = layout
            .outputs
            .iter()
            .enumerate()
            .filter_map(|(index, o)| {
                let stats = sample.presentation.get(&index)?;
                Some(serde_json::json!({"output":o.name,"flips":stats.flips,
                "variable_refresh":stats.variable,"interval_count":stats.intervals.len(),
                "pointer_samples":stats.motion_to_flip.len(),
                "pointer_to_flip_ms":(!stats.motion_to_flip.is_empty()).then(||crate::perf_stats(&stats.motion_to_flip)),
                "interval_ms":(!stats.intervals.is_empty()).then(||crate::perf_stats(&stats.intervals))}))
            })
            .collect();
        report["estimated_missed_refresh_percent"] = if self.backend == "drm" {
            sample
                .presentation
                .get(&layout.primary)
                .filter(|stats| !stats.variable)
                .and_then(|stats| missed_refreshes(&stats.intervals, output.refresh_mhz))
        } else {
            missed_refreshes(&sample.recorder.frame_ms, effective_mhz)
        }
        .into();
        report["renderer"] = serde_json::json!(self.renderer);
        report["layout_changed"] = sample.layout_changed.into();
        report["outputs"] = layout
            .outputs
            .iter()
            .map(|o| {
                serde_json::json!({
                    "name": o.name, "width": o.mode_size.w, "height": o.mode_size.h,
                    "x": o.position.x, "y": o.position.y,
                    "refresh_mhz": o.refresh_mhz, "scale": o.scale,
                })
            })
            .collect();
        respond_control_data(&mut sample.stream, true, "", &report.to_string());
    }
}

impl crate::App {
    pub(super) fn record_live_frame(&mut self, started: Instant) {
        let Some(sample) = self
            .live_perf
            .pending
            .as_mut()
            .filter(|s| started < s.deadline)
        else {
            return;
        };
        let previous = sample.last_frame.replace(started).unwrap_or(started);
        let elapsed = started.elapsed();
        sample
            .recorder
            .record(elapsed, started.duration_since(previous));
        let ms = elapsed.as_secs_f64() * 1000.;
        let preview = self.snap_preview.is_some();
        let after_preview = std::mem::replace(&mut sample.preview_visible, preview) && !preview;
        if preview {
            sample.preview_ms.push(ms);
        } else if after_preview {
            sample.after_preview_ms.push(ms);
        }
        sample.cache = [
            self.window_texture_cache.stats[0].since(sample.cache_start[0]),
            self.window_texture_cache.stats[1].since(sample.cache_start[1]),
        ];
        // A pointer crossing alone is not evidence of window movement.
        let Some(crate::Grab::Move { surface, .. }) = &self.grab else {
            sample.last_move = None;
            return;
        };
        let rect = self
            .windows
            .iter()
            .find(|w| w.surface() == surface)
            .and_then(|w| match w {
                crate::ManagedWindow::Xdg(w) => w
                    .render_visible
                    .then(|| crate::Rectangle::new(w.visual_position(), w.visual_frame_size())),
                crate::ManagedWindow::X11(w) => Some(self.x11_frame_rect(w)),
            });
        if let Some(rect) = rect
            && let Some(sample) = &mut self.live_perf.pending
            && sample
                .last_move
                .replace((rect.loc.x, rect.loc.y))
                .is_some_and(|last| last != (rect.loc.x, rect.loc.y))
        {
            sample.move_frames += 1;
            if self
                .layout
                .outputs
                .iter()
                .filter(|o| rect.overlaps(o.rect()))
                .nth(1)
                .is_some()
            {
                sample.cross_output_move_frames += 1;
                if !preview && !after_preview {
                    sample.crossing_ms.push(ms);
                }
            }
        }
    }
}

#[test]
fn cache_samples_exclude_warmup_and_distinguish_damage() {
    let mut stats = CacheStats::default();
    stats.updated(800, 520, false);
    let start = stats;
    stats.hits += 2;
    stats.updated(64, 64, true);
    stats.updated(800, 520, false);
    let delta = stats.since(start);
    assert_eq!((delta.hits, delta.partial, delta.full), (2, 1, 1));
    assert_eq!(delta.painted_pixels, 800 * 520 + 64 * 64);
}

// This is a cadence estimate for continuous motion. Static gaps are not
// dropped frames, and presentation feedback is the authoritative clock.
fn missed_refreshes(intervals: &[f64], refresh_mhz: i32) -> Option<f64> {
    if intervals.is_empty() || refresh_mhz <= 0 {
        return None;
    }
    let period_ms = 1_000_000. / f64::from(refresh_mhz);
    let slots: f64 = intervals
        .iter()
        .map(|ms| (ms / period_ms).round().max(1.))
        .sum();
    Some(crate::round3(
        100. * (slots - intervals.len() as f64) / slots,
    ))
}

#[test]
fn cadence_uses_the_actual_output_period() {
    assert_eq!(missed_refreshes(&[], 60_000), None);
    assert_eq!(missed_refreshes(&[16.6, 33.3, 16.7], 60_000), Some(25.));
    assert_eq!(missed_refreshes(&[8.3, 16.7], 120_000), Some(33.333));
}

#[test]
fn hardware_cadence_does_not_bridge_missing_timestamps() {
    let mut stats = Presentation::default();
    for t in [Some(10), Some(20), None, Some(60)] {
        stats.record(t.map(Duration::from_millis), false);
    }
    assert_eq!(stats.flips, 4);
    assert_eq!(stats.intervals, [10.0]);
}

#[test]
fn motion_after_submission_belongs_to_the_next_flip() {
    let mut stats = Presentation {
        motion: Some(Duration::from_millis(10)),
        ..Default::default()
    };
    stats.submit(true);
    stats.motion = Some(Duration::from_millis(15));
    stats.record(Some(Duration::from_millis(17)), false);
    stats.submit(true);
    stats.record(Some(Duration::from_millis(25)), false);
    stats.motion = Some(Duration::from_millis(26));
    stats.submit(false);
    stats.record(Some(Duration::from_millis(40)), false);
    assert_eq!(stats.motion_to_flip, [7., 10.]);
}
