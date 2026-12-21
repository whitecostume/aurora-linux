//! One bounded control-socket sample of the running desktop. Keep the reply
//! pending while the normal event loop runs, including entirely idle periods.

use std::{
    collections::{HashMap, HashSet},
    ffi::CStr,
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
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

/// Non-overlapping render phases timed on both CPU and GPU (when the context
/// supports `GL_EXT_disjoint_timer_query`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum GpuStage {
    Windows = 0,
    Blur = 1,
    Composite = 2,
    Shell = 3,
}

impl GpuStage {
    const COUNT: usize = 4;
    const ALL: [(Self, &'static str); Self::COUNT] = [
        (Self::Windows, "windows"),
        (Self::Blur, "blur"),
        (Self::Composite, "composite"),
        (Self::Shell, "shell"),
    ];
}

// GL_EXT_disjoint_timer_query. Use ES 3 query objects only when the
// context exposes both the extension and the core entry points.
// GL_TIME_ELAPSED_EXT cannot nest, so each frame slot owns a small sequence
// of non-overlapping stage queries whose durations sum to the frame's GPU time.
const TIME_ELAPSED_EXT: u32 = 0x88BF;
const GPU_DISJOINT_EXT: u32 = 0x8FBB;
const QUERY_COUNTER_BITS_EXT: u32 = 0x8864;
const SLOTS: usize = 8;
const MAX_STAGE_QUERIES: usize = 8;

#[derive(Clone, Copy, Default)]
struct StageSlot {
    used: usize,
    busy: bool,
    stages: [Option<GpuStage>; MAX_STAGE_QUERIES],
}

#[derive(Default)]
struct GpuSample {
    slots: [StageSlot; SLOTS],
    current_slot: Option<usize>,
    active_stage: Option<(GpuStage, usize)>,
    cpu_stage_start: Option<(GpuStage, Instant)>,
    cpu_frame_stage_ms: [f64; GpuStage::COUNT],
    cpu_frame_stage_used: [bool; GpuStage::COUNT],
    ms: Vec<f64>,
    stage_ms: [Vec<f64>; GpuStage::COUNT],
    cpu_stage_ms: [Vec<f64>; GpuStage::COUNT],
    disjoint: u64,
}

impl GpuSample {
    /// Fold one frame's completed `(stage, ms)` GPU samples into the per-stage
    /// histograms and the whole-frame `gpu_elapsed_ms` series.
    fn record_gpu_frame(&mut self, entries: &[(GpuStage, f64)]) {
        if entries.is_empty() {
            return;
        }
        let mut totals = [0.0_f64; GpuStage::COUNT];
        let mut seen = [false; GpuStage::COUNT];
        let mut frame_total = 0.0;
        for &(stage, ms) in entries {
            totals[stage as usize] += ms;
            seen[stage as usize] = true;
            frame_total += ms;
        }
        for i in 0..GpuStage::COUNT {
            if seen[i] {
                self.stage_ms[i].push(totals[i]);
            }
        }
        self.ms.push(frame_total);
    }

    fn flush_cpu_frame(&mut self, rendered: bool) {
        if rendered {
            for i in 0..GpuStage::COUNT {
                if self.cpu_frame_stage_used[i] {
                    self.cpu_stage_ms[i].push(self.cpu_frame_stage_ms[i]);
                }
            }
        }
        self.cpu_frame_stage_ms = [0.0; GpuStage::COUNT];
        self.cpu_frame_stage_used = [false; GpuStage::COUNT];
        self.cpu_stage_start = None;
    }
}

/// Process GPU memory snapshot parsed from Linux DRM `/proc/<pid>/fdinfo/*`
/// (`Documentation/gpu/drm-usage-stats.rst`), deduplicated by `(driver, client_id)`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct GpuMemory {
    pub(crate) driver: String,
    pub(crate) clients: usize,
    pub(crate) vram_kb: u64,
    pub(crate) gtt_kb: u64,
    pub(crate) resident_kb: u64,
    pub(crate) total_kb: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
struct GpuMemoryDelta {
    vram_kb: i64,
    gtt_kb: i64,
    resident_kb: i64,
    total_kb: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DrmFdinfo {
    driver: String,
    client_id: Option<String>,
    vram_kb: u64,
    gtt_kb: u64,
    resident_kb: u64,
    total_kb: u64,
}

fn parse_size_kb(raw: &str) -> Option<u64> {
    let mut parts = raw.split_whitespace();
    let value: u64 = parts.next()?.parse().ok()?;
    let unit = parts.next().unwrap_or("B");
    Some(match unit {
        "B" => value.div_ceil(1024),
        "KiB" | "KB" | "kB" => value,
        "MiB" | "MB" => value.saturating_mul(1024),
        "GiB" | "GB" => value.saturating_mul(1024 * 1024),
        _ => return None,
    })
}

fn parse_drm_fdinfo(content: &str) -> Option<DrmFdinfo> {
    let mut driver: Option<String> = None;
    let mut client_id: Option<String> = None;
    let mut vram_mem = 0u64;
    let mut vram_res = 0u64;
    let mut gtt_mem = 0u64;
    let mut gtt_res = 0u64;
    let mut resident = 0u64;
    let mut total = 0u64;
    let mut has_memory_key = false;

    for line in content.lines() {
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        if key == "drm-driver" {
            driver = Some(val.to_string());
        } else if key == "drm-client-id" {
            client_id = Some(val.to_string());
        } else if let Some(region) = key.strip_prefix("drm-resident-") {
            if let Some(kb) = parse_size_kb(val) {
                has_memory_key = true;
                resident = resident.saturating_add(kb);
                if region.starts_with("vram") || region.starts_with("local") {
                    vram_res = vram_res.saturating_add(kb);
                } else if region.starts_with("gtt") || region.starts_with("system") {
                    gtt_res = gtt_res.saturating_add(kb);
                }
            }
        } else if let Some(region) = key.strip_prefix("drm-total-") {
            if let Some(kb) = parse_size_kb(val) {
                has_memory_key = true;
                total = total.saturating_add(kb);
                if region.starts_with("vram") || region.starts_with("local") {
                    // Fallback if driver only reports total without resident/memory.
                    if vram_mem == 0 && vram_res == 0 {
                        vram_mem = vram_mem.saturating_add(kb);
                    }
                } else if (region.starts_with("gtt") || region.starts_with("system"))
                    && gtt_mem == 0
                    && gtt_res == 0
                {
                    gtt_mem = gtt_mem.saturating_add(kb);
                }
            }
        } else if let Some(region) = key.strip_prefix("drm-memory-")
            && let Some(kb) = parse_size_kb(val)
        {
            has_memory_key = true;
            if region.starts_with("vram") || region.starts_with("local") {
                vram_mem = vram_mem.saturating_add(kb);
            } else if region.starts_with("gtt") || region.starts_with("system") {
                gtt_mem = gtt_mem.saturating_add(kb);
            }
        }
    }

    let driver = driver?;
    if !has_memory_key {
        return None;
    }
    let vram_kb = if vram_res > 0 { vram_res } else { vram_mem };
    let gtt_kb = if gtt_res > 0 { gtt_res } else { gtt_mem };
    let resident_kb = if resident > 0 {
        resident
    } else {
        vram_kb.saturating_add(gtt_kb)
    };
    let total_kb = if total > 0 { total } else { resident_kb };
    Some(DrmFdinfo {
        driver,
        client_id,
        vram_kb,
        gtt_kb,
        resident_kb,
        total_kb,
    })
}

fn aggregate_drm_fdinfo(entries: impl IntoIterator<Item = DrmFdinfo>) -> Option<GpuMemory> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut driver: Option<String> = None;
    let mut clients = 0usize;
    let mut vram_kb = 0u64;
    let mut gtt_kb = 0u64;
    let mut resident_kb = 0u64;
    let mut total_kb = 0u64;

    for entry in entries {
        if let Some(cid) = &entry.client_id
            && !seen.insert((entry.driver.clone(), cid.clone()))
        {
            continue;
        }
        driver.get_or_insert(entry.driver);
        clients += 1;
        vram_kb = vram_kb.saturating_add(entry.vram_kb);
        gtt_kb = gtt_kb.saturating_add(entry.gtt_kb);
        resident_kb = resident_kb.saturating_add(entry.resident_kb);
        total_kb = total_kb.saturating_add(entry.total_kb);
    }

    driver.map(|driver| GpuMemory {
        driver,
        clients,
        vram_kb,
        gtt_kb,
        resident_kb,
        total_kb,
    })
}

pub(crate) fn read_process_gpu_memory(pid: u32) -> Option<GpuMemory> {
    let dir = Path::new("/proc").join(pid.to_string()).join("fdinfo");
    let entries = fs::read_dir(dir).ok()?;
    let mut parsed = Vec::new();
    for entry in entries.flatten() {
        if let Ok(content) = fs::read_to_string(entry.path())
            && let Some(info) = parse_drm_fdinfo(&content)
        {
            parsed.push(info);
        }
    }
    aggregate_drm_fdinfo(parsed)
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
    gpu_memory_start: Option<GpuMemory>,
    presentation: HashMap<usize, Presentation>,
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
    queries: Option<[[u32; MAX_STAGE_QUERIES]; SLOTS]>,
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
                            self.queries = Some([[0; MAX_STAGE_QUERIES]; SLOTS]);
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

    /// Reap completed per-stage GPU timer slots from previous frames and
    /// reserve one fresh slot for the upcoming frame.
    pub(super) fn begin_gpu(&mut self, renderer: &mut GlesRenderer) {
        let Some(sample) = &mut self.pending else {
            return;
        };
        sample.gpu.flush_cpu_frame(false);
        let Some(queries) = self.queries.as_mut() else {
            return;
        };
        let gpu = &mut sample.gpu;
        let _ = renderer.with_context(|gl| {
            // SAFETY: identify checked the current renderer and entry points.
            // Every id belongs to this context. Never read QUERY_RESULT
            // until the driver has reported availability.
            unsafe {
                if queries[0][0] == 0 {
                    gl.GenQueries((SLOTS * MAX_STAGE_QUERIES) as i32, queries[0].as_mut_ptr());
                }
                let before_total = gpu.ms.len();
                let before_stages = [
                    gpu.stage_ms[0].len(),
                    gpu.stage_ms[1].len(),
                    gpu.stage_ms[2].len(),
                    gpu.stage_ms[3].len(),
                ];
                let mut frame_entries = Vec::with_capacity(MAX_STAGE_QUERIES);
                for (slot_idx, slot_queries) in queries.iter().enumerate() {
                    let used = gpu.slots[slot_idx].used;
                    if !gpu.slots[slot_idx].busy || used == 0 {
                        continue;
                    }
                    let mut all_ready = true;
                    for &query in &slot_queries[..used] {
                        let mut available = 0;
                        gl.GetQueryObjectuiv(query, ffi::QUERY_RESULT_AVAILABLE, &mut available);
                        if available == 0 {
                            all_ready = false;
                            break;
                        }
                    }
                    if !all_ready {
                        continue;
                    }
                    frame_entries.clear();
                    for (&query, stage) in slot_queries[..used]
                        .iter()
                        .zip(&gpu.slots[slot_idx].stages[..used])
                    {
                        let mut ns = 0;
                        gl.GetQueryObjectuiv(query, ffi::QUERY_RESULT, &mut ns);
                        if ns != u32::MAX
                            && let Some(stage) = *stage
                        {
                            frame_entries.push((stage, f64::from(ns) / 1_000_000.));
                        }
                    }
                    gpu.slots[slot_idx] = StageSlot::default();
                    gpu.record_gpu_frame(&frame_entries);
                }
                let mut disjoint = 0;
                gl.GetIntegerv(GPU_DISJOINT_EXT, &mut disjoint);
                if disjoint != 0 {
                    gpu.ms.truncate(before_total);
                    for i in 0..GpuStage::COUNT {
                        gpu.stage_ms[i].truncate(before_stages[i]);
                    }
                    for slot in &mut gpu.slots {
                        slot.busy = false;
                        slot.used = 0;
                        slot.stages = [None; MAX_STAGE_QUERIES];
                    }
                    gpu.disjoint += 1;
                }
                gpu.current_slot = gpu.slots.iter().position(|s| !s.busy);
                if let Some(slot_idx) = gpu.current_slot {
                    gpu.slots[slot_idx].used = 0;
                    gpu.slots[slot_idx].stages = [None; MAX_STAGE_QUERIES];
                }
                gpu.active_stage = None;
            }
        });
    }

    pub(crate) fn begin_stage(&mut self, renderer: &mut GlesRenderer, stage: GpuStage) {
        let Some(sample) = &mut self.pending else {
            return;
        };
        let gpu = &mut sample.gpu;
        if gpu.cpu_stage_start.is_none() {
            gpu.cpu_stage_start = Some((stage, Instant::now()));
        }
        let Some(queries) = self.queries.as_ref() else {
            return;
        };
        if gpu.active_stage.is_some() {
            return;
        }
        let Some(slot_idx) = gpu.current_slot else {
            return;
        };
        let slot = &mut gpu.slots[slot_idx];
        if slot.used >= MAX_STAGE_QUERIES {
            return;
        }
        let q_idx = slot.used;
        let query = queries[slot_idx][q_idx];
        if query == 0 {
            return;
        }
        if renderer
            .with_context(|gl| unsafe { gl.BeginQuery(TIME_ELAPSED_EXT, query) })
            .is_ok()
        {
            slot.stages[q_idx] = Some(stage);
            gpu.active_stage = Some((stage, q_idx));
        }
    }

    pub(crate) fn end_stage(&mut self, renderer: &mut GlesRenderer, stage: GpuStage) {
        let Some(sample) = &mut self.pending else {
            return;
        };
        let gpu = &mut sample.gpu;
        if let Some((active, started)) = gpu.cpu_stage_start
            && active == stage
        {
            gpu.cpu_stage_start = None;
            gpu.cpu_frame_stage_ms[stage as usize] += started.elapsed().as_secs_f64() * 1000.;
            gpu.cpu_frame_stage_used[stage as usize] = true;
        }
        let Some((active, _)) = gpu.active_stage else {
            return;
        };
        if active != stage {
            return;
        }
        gpu.active_stage = None;
        if renderer
            .with_context(|gl| unsafe { gl.EndQuery(TIME_ELAPSED_EXT) })
            .is_ok()
        {
            if let Some(slot_idx) = gpu.current_slot {
                gpu.slots[slot_idx].used += 1;
            }
        } else {
            self.queries = None;
        }
    }

    pub(super) fn end_gpu(&mut self, renderer: &mut GlesRenderer, rendered: bool) {
        let Some(sample) = &mut self.pending else {
            return;
        };
        // Safety net if a stage returned early via `?`.
        if let Some((stage, _)) = sample.gpu.active_stage {
            self.end_stage(renderer, stage);
        }
        let Some(sample) = &mut self.pending else {
            return;
        };
        sample.gpu.flush_cpu_frame(rendered);
        if let Some(slot_idx) = sample.gpu.current_slot.take() {
            let slot = &mut sample.gpu.slots[slot_idx];
            if rendered && slot.used > 0 {
                slot.busy = true;
                // `DrmCompositor::render_frame` flushes the GL stream before
                // returning, so the trailing `EndQuery(GL_TIME_ELAPSED)` from
                // `end_stage(Composite)` would otherwise sit unflushed until
                // the next frame — inflating `composite` by the full inter-frame
                // idle gap on llvmpipe/SVGA3D and starving query readiness.
                let _ = renderer.with_context(|gl| unsafe { gl.Flush() });
            } else {
                slot.busy = false;
                slot.used = 0;
                slot.stages = [None; MAX_STAGE_QUERIES];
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
        let gpu_memory_start = read_process_gpu_memory(std::process::id());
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
            gpu_memory_start,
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
        report["gpu_stages_ms"] = stage_report(&sample.gpu.stage_ms);
        report["cpu_stages_ms"] = stage_report(&sample.gpu.cpu_stage_ms);
        let gpu_memory_end = read_process_gpu_memory(std::process::id());
        let gpu_memory_delta = match (&sample.gpu_memory_start, &gpu_memory_end) {
            (Some(start), Some(end)) => Some(GpuMemoryDelta {
                vram_kb: end.vram_kb as i64 - start.vram_kb as i64,
                gtt_kb: end.gtt_kb as i64 - start.gtt_kb as i64,
                resident_kb: end.resident_kb as i64 - start.resident_kb as i64,
                total_kb: end.total_kb as i64 - start.total_kb as i64,
            }),
            _ => None,
        };
        report["gpu_memory_kb"] = serde_json::json!(gpu_memory_end);
        report["gpu_memory_delta_kb"] = serde_json::json!(gpu_memory_delta);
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
        // the hardware clock separate from the CPU render-start cadence and
        // evaluate each output against its own refresh rate.
        let mut distinct_rates = HashSet::new();
        for o in &layout.outputs {
            distinct_rates.insert(o.refresh_mhz);
        }
        report["multi_output_mixed_refresh"] = (distinct_rates.len() > 1).into();
        report["presentation"] = presentation_report(layout, &sample.presentation);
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

fn stage_report(series: &[Vec<f64>; GpuStage::COUNT]) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (stage, name) in GpuStage::ALL {
        let values = &series[stage as usize];
        map.insert(
            name.to_string(),
            if values.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::json!({
                    "samples": values.len(),
                    "stats": crate::perf_stats(values),
                })
            },
        );
    }
    serde_json::Value::Object(map)
}

fn presentation_report(
    layout: &OutputLayout,
    presentation: &HashMap<usize, Presentation>,
) -> serde_json::Value {
    serde_json::Value::Array(
        layout
            .outputs
            .iter()
            .enumerate()
            .filter_map(|(index, o)| {
                let stats = presentation.get(&index)?;
                let refresh_hz = (o.refresh_mhz.max(0) as u32 + 500) / 1000;
                let missed = (!stats.variable)
                    .then(|| missed_refreshes(&stats.intervals, o.refresh_mhz))
                    .flatten();
                Some(serde_json::json!({
                    "output": o.name,
                    "refresh_mhz": o.refresh_mhz,
                    "refresh_hz": refresh_hz,
                    "flips": stats.flips,
                    "variable_refresh": stats.variable,
                    "interval_count": stats.intervals.len(),
                    "missed_refresh_percent": missed,
                    "pointer_samples": stats.motion_to_flip.len(),
                    "pointer_to_flip_ms": (!stats.motion_to_flip.is_empty())
                        .then(|| crate::perf_stats(&stats.motion_to_flip)),
                    "interval_ms": (!stats.intervals.is_empty())
                        .then(|| crate::perf_stats(&stats.intervals)),
                }))
            })
            .collect(),
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::OutputState;
    use smithay::{
        output::{Output, PhysicalProperties, Subpixel},
        utils::Size,
    };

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

    #[test]
    fn cadence_uses_the_actual_output_period() {
        assert_eq!(missed_refreshes(&[], 60_000), None);
        assert_eq!(missed_refreshes(&[16.6, 33.3, 16.7], 60_000), Some(25.));
        assert_eq!(missed_refreshes(&[8.3, 16.7], 120_000), Some(33.333));
        assert_eq!(missed_refreshes(&[6.94, 6.95, 6.94], 144_000), Some(0.));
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

    #[test]
    fn fdinfo_parses_amdgpu_xe_generic_and_deduplicates_clients() {
        let amdgpu = "\
pos:\t0
flags:\t02100002
drm-driver:\tamdgpu
drm-client-id:\t42
drm-memory-vram:\t128 MiB
drm-memory-gtt:\t32768 KiB
drm-resident-vram:\t96 MiB
drm-total-vram:\t128 MiB
drm-total-gtt:\t32 MiB
";
        let dup = amdgpu;
        let parsed_a = parse_drm_fdinfo(amdgpu).expect("amdgpu parsed");
        let parsed_dup = parse_drm_fdinfo(dup).expect("amdgpu dup parsed");
        let agg = aggregate_drm_fdinfo([parsed_a, parsed_dup]).expect("aggregated");
        assert_eq!(agg.driver, "amdgpu");
        assert_eq!(agg.clients, 1, "same drm-client-id must not double-count");
        assert_eq!(agg.vram_kb, 96 * 1024);
        assert_eq!(agg.gtt_kb, 32 * 1024);
        assert_eq!(agg.total_kb, 160 * 1024);

        let intel_xe = "\
drm-driver:\txe
drm-client-id:\t7
drm-resident-local0:\t64 MiB
drm-resident-system0:\t12288 KiB
drm-total-local0:\t80 MiB
drm-total-system0:\t16 MiB
";
        let xe = parse_drm_fdinfo(intel_xe).expect("xe parsed");
        assert_eq!(xe.driver, "xe");
        assert_eq!(xe.vram_kb, 64 * 1024);
        assert_eq!(xe.gtt_kb, 12288);
        assert_eq!(xe.resident_kb, 64 * 1024 + 12288);
        assert_eq!(xe.total_kb, 96 * 1024);

        let generic = "\
drm-driver:\tvirtio_gpu
drm-client-id:\t3
drm-resident-memory:\t4096 KiB
drm-total-memory:\t8192 KiB
";
        let virtio = parse_drm_fdinfo(generic).expect("virtio_gpu parsed");
        assert_eq!(virtio.resident_kb, 4096);
        assert_eq!(virtio.total_kb, 8192);

        // Non-DRM fdinfo (such as pipes or sockets) is ignored cleanly.
        assert!(parse_drm_fdinfo("pos:\t0\nflags:\t02000002\n").is_none());
    }

    #[test]
    fn gpu_stage_aggregation_sums_multi_output_calls_per_frame() {
        let mut gpu = GpuSample::default();
        // Frame 1: dual-output frame runs Blur twice + Windows + Composite.
        gpu.record_gpu_frame(&[
            (GpuStage::Windows, 0.8),
            (GpuStage::Blur, 0.5),
            (GpuStage::Blur, 0.7),
            (GpuStage::Composite, 2.0),
        ]);
        // Frame 2: cached windows, only Composite runs.
        gpu.record_gpu_frame(&[(GpuStage::Composite, 1.5)]);

        assert_eq!(gpu.ms.len(), 2);
        assert!((gpu.ms[0] - 4.0).abs() < 1e-6);
        assert!((gpu.ms[1] - 1.5).abs() < 1e-6);
        assert_eq!(gpu.stage_ms[GpuStage::Windows as usize], vec![0.8]);
        assert_eq!(gpu.stage_ms[GpuStage::Blur as usize], vec![1.2]);
        assert_eq!(gpu.stage_ms[GpuStage::Composite as usize], vec![2.0, 1.5]);
        assert!(gpu.stage_ms[GpuStage::Shell as usize].is_empty());
    }

    #[test]
    fn mixed_refresh_presentation_tracks_each_output_independently() {
        let make_output = |name: &str, refresh_mhz: i32| {
            let output = Output::new(
                name.to_string(),
                PhysicalProperties {
                    size: Size::from((344, 194)),
                    subpixel: Subpixel::Unknown,
                    make: "Aurora".into(),
                    model: "Test".into(),
                },
            );
            OutputState::new(output, None, Size::from((1920, 1080)), 1.0, refresh_mhz)
        };
        let mut layout = OutputLayout::new(make_output("DP-1", 60_000));
        layout.push(make_output("DP-2", 144_000), None);
        layout.push(make_output("HDMI-A-1", 120_000), None);

        let mut pres: HashMap<usize, Presentation> = HashMap::new();
        // DP-1 (60 Hz): drops one refresh (33.3 ms gap among 16.67 ms flips).
        let p0 = pres.entry(0).or_default();
        for us in [0u64, 16_667, 50_000, 66_667] {
            p0.record(Some(Duration::from_micros(us)), false);
        }
        // DP-2 (144 Hz): clean independent 6.944 ms cadence (0% missed).
        let p1 = pres.entry(1).or_default();
        for step in 0u64..10 {
            p1.record(Some(Duration::from_micros(step * 6_944)), false);
        }
        // HDMI-A-1 (120 Hz VRR): variable refresh omits missed percentage.
        let p2 = pres.entry(2).or_default();
        for us in [0u64, 9_500, 21_000] {
            p2.record(Some(Duration::from_micros(us)), true);
        }

        let report = presentation_report(&layout, &pres);
        let rows = report.as_array().expect("presentation array");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["output"], "DP-1");
        assert_eq!(rows[0]["refresh_hz"], 60);
        assert_eq!(rows[0]["flips"], 4);
        assert_eq!(rows[0]["missed_refresh_percent"], 25.0);

        assert_eq!(rows[1]["output"], "DP-2");
        assert_eq!(rows[1]["refresh_hz"], 144);
        assert_eq!(rows[1]["flips"], 10);
        assert_eq!(rows[1]["missed_refresh_percent"], 0.0);

        assert_eq!(rows[2]["output"], "HDMI-A-1");
        assert_eq!(rows[2]["refresh_hz"], 120);
        assert_eq!(rows[2]["variable_refresh"], true);
        assert!(rows[2]["missed_refresh_percent"].is_null());
    }
}
