//! Beta compositor diagnostics. These pixels have no Wayland surface, input
//! region or client-provided content, including while the session is locked.

use super::*;
use aurora_text::{RasterSurface, TextColor, WEIGHT_BODY};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

// Studio prototype.html .osd / .osd.val. Align the beta strip with .dock.
const HEIGHT: i32 = 44;
const BOTTOM: i32 = 26;
const PAD: i32 = 14;
const GAP: i32 = 10;
const RADIUS: f32 = 12.0;
const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Cpu {
    total: u64,
    idle: u64,
}

impl Cpu {
    fn parse(stat: &str) -> Option<Self> {
        let mut fields = stat.lines().next()?.split_whitespace();
        if fields.next()? != "cpu" {
            return None;
        }
        // guest and guest_nice are already included in user and nice.
        let mut ticks = [0u64; 8];
        for tick in &mut ticks {
            *tick = fields.next()?.parse().ok()?;
        }
        Some(Self {
            total: ticks.iter().sum(),
            idle: ticks[3] + ticks[4],
        })
    }

    fn read() -> Option<Self> {
        Self::parse(&fs::read_to_string("/proc/stat").ok()?)
    }

    fn usage(self, previous: Self) -> Option<u8> {
        let total = self.total.checked_sub(previous.total)?;
        let idle = self.idle.checked_sub(previous.idle)?;
        (total > 0)
            .then(|| (100.0 * total.saturating_sub(idle) as f64 / total as f64).round() as u8)
    }
}

fn memory(info: &str) -> Option<(u64, u64)> {
    let kib = |key| {
        info.lines().find_map(|line| {
            line.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
    };
    let total = kib("MemTotal:")?;
    let used = total.checked_sub(kib("MemAvailable:")?)?;
    (total > 0).then_some((used, total))
}

fn gpu_percent(value: &str) -> Option<u8> {
    value.trim().parse::<u8>().ok().filter(|v| *v <= 100)
}

enum Gpu {
    Busy(PathBuf),
    Nvidia(String),
}

impl Gpu {
    fn for_card(card: &Path) -> Option<Self> {
        let card = card.canonicalize().ok()?;
        let device = Path::new("/sys/class/drm")
            .join(card.file_name()?)
            .join("device");
        let busy = device.join("gpu_busy_percent");
        if busy.exists() {
            return Some(Self::Busy(busy));
        }
        if fs::read_to_string(device.join("vendor")).ok()?.trim() == "0x10de"
            && Path::new("/usr/bin/nvidia-smi").is_file()
        {
            let pci = device.canonicalize().ok()?;
            return Some(Self::Nvidia(pci.file_name()?.to_str()?.to_owned()));
        }
        None
    }

    fn read(&self) -> Option<u8> {
        match self {
            Self::Busy(path) => gpu_percent(&fs::read_to_string(path).ok()?),
            Self::Nvidia(pci) => {
                let output = Command::new("/usr/bin/nvidia-smi")
                    .args([
                        "--id",
                        pci,
                        "--query-gpu=utilization.gpu",
                        "--format=csv,noheader,nounits",
                    ])
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                gpu_percent(std::str::from_utf8(&output.stdout).ok()?)
            }
        }
    }
}

// Driver reads can stall. Never wait for a GPU query in the render loop or
// queue an unbounded backlog while the seat is inactive.
struct GpuSampler {
    request: SyncSender<()>,
    result: Receiver<Option<u8>>,
}

impl GpuSampler {
    fn start(gpu: Gpu) -> Option<Self> {
        let (request, requests) = sync_channel(1);
        let (results, result) = sync_channel(1);
        std::thread::Builder::new()
            .name("gpu-usage".into())
            .spawn(move || {
                while requests.recv().is_ok() {
                    if results.send(gpu.read()).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        request.try_send(()).ok()?;
        Some(Self { request, result })
    }

    fn poll(&self) -> Option<u8> {
        let value = self.result.try_recv().ok().flatten();
        let _ = self.request.try_send(());
        value
    }
}

#[derive(Default)]
struct Reading {
    cpu: Option<u8>,
    fps: Option<u32>,
    ram: Option<(u64, u64)>,
    gpu: Option<u8>,
}

impl Reading {
    fn fields(&self) -> Vec<String> {
        let mut fields = vec![
            self.cpu
                .map_or_else(|| "CPU —".into(), |v| format!("CPU {v}%")),
            self.fps
                .map_or_else(|| "FPS —".into(), |v| format!("FPS {v}")),
            self.ram.map_or_else(
                || "RAM —".into(),
                |(used, total)| {
                    let gib = |kib: u64| kib as f64 / 1_048_576.0;
                    format!("RAM {:.1}/{:.1} GiB", gib(used), gib(total))
                },
            ),
        ];
        if let Some(gpu) = self.gpu {
            fields.push(format!("GPU {gpu}%"));
        }
        fields
    }
}

pub(super) struct PerfOsd {
    since: Instant,
    cpu: Option<Cpu>,
    frames: u32,
    gpu: Option<GpuSampler>,
    fields: Vec<String>,
    texture: Option<(Theme, f64, GlesTexture)>,
    pub(super) osd_only: bool,
}

impl PerfOsd {
    pub(super) fn deadline(&self) -> Instant {
        self.since + INTERVAL
    }

    pub(super) fn new() -> Self {
        Self {
            since: Instant::now(),
            cpu: Cpu::read(),
            frames: 0,
            gpu: None,
            fields: Vec::new(),
            texture: None,
            osd_only: false,
        }
    }

    pub(super) fn set_device(&mut self, path: &Path) {
        self.gpu = Gpu::for_card(path).and_then(GpuSampler::start);
    }

    pub(super) fn tick(&mut self, now: Instant) -> bool {
        let elapsed = now.duration_since(self.since);
        if elapsed < INTERVAL && !self.fields.is_empty() {
            return false;
        }
        let mut reading = Reading {
            ram: fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|s| memory(&s)),
            ..Default::default()
        };
        if elapsed >= INTERVAL {
            let cpu = Cpu::read();
            reading.cpu = cpu.zip(self.cpu).and_then(|(end, start)| end.usage(start));
            self.cpu = cpu;
            reading.fps = Some((self.frames as f64 / elapsed.as_secs_f64()).round() as u32);
            reading.gpu = self.gpu.as_ref().and_then(GpuSampler::poll);
            self.frames = 0;
            self.since = now;
        }
        let fields = reading.fields();
        tracing::debug!(?fields, "beta performance OSD");
        if self.fields == fields {
            return false;
        }
        self.fields = fields;
        self.texture = None;
        true
    }

    fn prepare(
        &mut self,
        renderer: &mut GlesRenderer,
        text: &mut TextRenderer,
        theme: Theme,
        scale: f64,
    ) {
        if matches!(&self.texture, Some((t, s, _)) if *t == theme && *s == scale) {
            return;
        }
        let bitmap = paint(text, theme, scale as f32, &self.fields);
        self.texture = upload_texture(renderer, &bitmap).map(|texture| (theme, scale, texture));
    }
}

fn paint(text: &mut TextRenderer, theme: Theme, scale: f32, fields: &[String]) -> TextBitmap {
    let px = |n: i32| (n as f32 * scale).round() as i32;
    let color = |[r, g, b, a]: [u8; 4]| TextColor::rgba(r, g, b, a);
    let style = TextStyle::new(9.5 * scale, 14.0 * scale, "Inter")
        .weight(WEIGHT_BODY)
        .tabular(true);
    // Reserve the widest numeric runs so the neighbouring counters stay put.
    let samples = ["CPU 100%", "FPS 999", "RAM 00.0/00.0 GiB", "GPU 100%"];
    let widths: Vec<_> = fields
        .iter()
        .zip(samples)
        .map(|(field, sample)| {
            text.measure_styled(field, style)
                .max(text.measure_styled(sample, style))
                .ceil() as i32
                + 1
        })
        .collect();
    let width = 2 * px(PAD) + widths.iter().sum::<i32>() + (widths.len() as i32 - 1) * px(GAP);
    let height = px(HEIGHT);
    let mut canvas = RasterSurface::new_transparent(width, height);
    canvas.fill_rounded_rect(
        0.,
        0.,
        width as f32,
        height as f32,
        RADIUS * scale,
        color(theme.glass_strong),
    );
    canvas.stroke_rounded_rect(
        0.,
        0.,
        width as f32,
        height as f32,
        RADIUS * scale,
        color(theme.glass_border),
    );
    let mut x = px(PAD);
    for (field, w) in fields.iter().zip(widths) {
        text.draw_styled(
            &mut canvas,
            field,
            x,
            (height - px(14)) / 2,
            w as f32,
            style,
            color(theme.text_2),
        );
        x += w + px(GAP);
    }
    TextBitmap {
        width: width as u32,
        height: height as u32,
        pixels: canvas.into_pixels(),
    }
}

impl App {
    pub(super) fn prepare_perf_osd(&mut self, renderer: &mut GlesRenderer, scale: f64) {
        if !self.display_blanked
            && let Some(osd) = &mut self.perf_osd
        {
            osd.prepare(
                renderer,
                &mut self.text_renderer,
                Theme::from(&self.settings),
                scale,
            );
        }
    }

    pub(super) fn osd_plane(&self) -> Option<(&GlesTexture, Point<i32, Logical>)> {
        let (_, _, texture) = self.perf_osd.as_ref()?.texture.as_ref()?;
        let output = self.layout.primary().rect();
        Some((
            texture,
            Point::from((METRICS.dock_left, output.size.h - BOTTOM - HEIGHT)),
        ))
    }
    pub(super) fn draw_perf_osd(&self, frame: &mut GlesFrame<'_, '_>) -> Result<()> {
        let Some((_, scale, texture)) = self.perf_osd.as_ref().and_then(|o| o.texture.as_ref())
        else {
            return Ok(());
        };
        if self.display_blanked {
            return Ok(());
        }
        let output = self.layout.primary().rect();
        let origin = (output.loc
            + Point::from((METRICS.dock_left, output.size.h - BOTTOM - HEIGHT)))
        .to_physical_precise_round(*scale);
        let size = Size::from((texture.width() as i32, texture.height() as i32));
        frame
            .render_texture_at(
                texture,
                origin,
                1,
                1.0,
                Transform::Normal,
                &[Rectangle::from_size(size)],
                &[],
                1.0,
            )
            .map_err(|err| anyhow::anyhow!("drawing beta performance OSD: {err}"))
    }

    pub(super) fn record_render(&mut self, started: Instant, can_skip: bool) {
        if let Some(osd) = &mut self.perf_osd {
            // A diagnostic-only redraw must not create a permanent 1 FPS
            // baseline in either the desktop counter or perf.sample.
            if can_skip && osd.osd_only {
                return;
            }
            osd.frames += 1;
        }
        aurora_common::profile_frame();
        self.record_live_frame(started);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_cpu_excludes_iowait_and_does_not_double_count_guests() {
        let start = Cpu::parse("cpu  20 0 0 40 10 0 0 0 5 0\ncpu0 0").unwrap();
        let end = Cpu::parse("cpu  40 0 5 110 15 0 0 0 15 0").unwrap();
        assert_eq!(end.usage(start), Some(25));
        assert_eq!(start.usage(end), None);
        assert_eq!(start.usage(start), None);
        assert!(Cpu::parse("cpu0 0 1 2 3 4 5 6 7").is_none());
        assert!(Cpu::parse("cpu 1 2").is_none());
    }

    #[test]
    fn ram_counts_reclaimable_cache_as_available() {
        let info = "MemTotal: 6291456 kB\nMemFree: 300 kB\nMemAvailable: 4194304 kB";
        assert_eq!(memory(info), Some((2097152, 6291456)));
        assert_eq!(memory("MemTotal: 1 kB"), None);
        assert_eq!(memory("MemTotal: 1 kB\nMemAvailable: 2 kB"), None);
    }

    #[test]
    fn gpu_zero_is_reported_but_missing_or_invalid_values_are_omitted() {
        let mut reading = Reading {
            cpu: Some(12),
            fps: Some(0),
            ram: Some((2097152, 6291456)),
            gpu: gpu_percent("N/A"),
        };
        assert_eq!(reading.fields(), ["CPU 12%", "FPS 0", "RAM 2.0/6.0 GiB"]);
        assert_eq!(gpu_percent("101"), None);
        assert_eq!(gpu_percent("42\n17"), None);
        reading.gpu = gpu_percent("0\n");
        assert_eq!(reading.fields()[3], "GPU 0%");
        assert_eq!(gpu_percent(" 100 "), Some(100));
    }

    #[test]
    fn a_fourth_counter_fits_at_fractional_and_double_scale() {
        let mut text = TextRenderer::new();
        let theme = Theme::from(&Settings::default());
        let mut reading = Reading {
            cpu: Some(100),
            fps: Some(144),
            ram: Some((16 << 20, 32 << 20)),
            gpu: None,
        };
        for scale in [1.0, 1.5, 2.0] {
            reading.gpu = None;
            let three = paint(&mut text, theme, scale, &reading.fields());
            reading.gpu = Some(100);
            let four = paint(&mut text, theme, scale, &reading.fields());
            assert_eq!(four.height, (44. * scale) as u32);
            assert!(four.width > three.width);
            let row = four.width as usize * 4;
            let start = three.width as usize * 4;
            let end = row - (PAD as f32 * scale) as usize * 4;
            let bg = theme.glass_strong[0];
            assert!(four.pixels.chunks_exact(row).any(|pixels| {
                pixels[start..end]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[0].abs_diff(bg) > 50)
            }));
        }
    }

    #[test]
    fn fps_uses_elapsed_time_and_returns_to_zero_when_idle() {
        let mut osd = PerfOsd::new();
        let start = osd.since;
        assert!(osd.tick(start));
        osd.frames = 90;
        assert!(!osd.tick(start + Duration::from_millis(999)));
        assert!(osd.tick(start + Duration::from_millis(1500)));
        assert_eq!(osd.fields[1], "FPS 60");
        assert!(osd.tick(start + Duration::from_millis(2500)));
        assert_eq!(osd.fields[1], "FPS 0");
    }
}
