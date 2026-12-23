//! IM3 trusted native candidate panel (`aurora-ime-panel`).
//!
//! Renders Fcitx5 kimpanel updates (`org.kde.impanel` / `org.kde.impanel2` on
//! Aurora's private IME D-Bus) using `aurora-scene` + Skia rasterization, and
//! provides a deterministic `--fixture <json> --render-png <out>` mode for
//! headless visual & geometry regression testing across dark/light, accents,
//! text sizes and horizontal/vertical layouts.

use std::path::PathBuf;

use anyhow::{Context, Result};
use aurora_common::{settings::Settings, theme::Theme};
use aurora_ime::panel::{
    CandidateLayout, CandidateState, CursorRect, OutputBounds, build_candidate_scene, place_panel,
};
use aurora_scene::raster::RasterTarget;
use aurora_text::TextRenderer;
use clap::Parser;
use zbus::{blocking::connection::Builder, interface};

#[derive(Parser)]
#[command(
    name = "aurora-ime-panel",
    about = "Aurora trusted scene-tree IME candidate panel (IM3)"
)]
struct Args {
    /// Load a CandidateState JSON fixture instead of connecting to Fcitx kimpanel.
    #[arg(long)]
    fixture: Option<PathBuf>,
    /// Render the panel to a PNG file at the given scale (120 = 1x, 150 = 1.25x, 240 = 2x).
    #[arg(long)]
    render_png: Option<PathBuf>,
    /// Fractional scale in 1/120 units (default 120 = 1.0x).
    #[arg(long, default_value_t = 120)]
    scale_120: u32,
    /// Override layout orientation (`horizontal` or `vertical`).
    #[arg(long)]
    layout: Option<String>,
    /// Cursor rectangle `x,y,w,h` for clamping calculation (printed as JSON when set).
    #[arg(long)]
    cursor_rect: Option<String>,
    /// Output bounds `x,y,w,h` for clamping calculation.
    #[arg(long, default_value = "88,32,1352,868")]
    output_bounds: String,
}

fn parse_rect4(spec: &str) -> Result<(i32, i32, i32, i32)> {
    let parts: Vec<i32> = spec
        .split(',')
        .map(|s| s.trim().parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("invalid rectangle {spec:?}, expected x,y,w,h"))?;
    anyhow::ensure!(parts.len() == 4, "expected 4 integers in {spec:?}");
    Ok((parts[0], parts[1], parts[2], parts[3]))
}

/// D-Bus kimpanel receiver on Fcitx5's private IME bus (`org.kde.impanel2`).
struct KimpanelService {
    state: std::sync::Arc<std::sync::Mutex<CandidateState>>,
}

#[interface(name = "org.kde.impanel2")]
impl KimpanelService {
    fn set_spot_rect(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    #[allow(clippy::too_many_arguments)]
    fn set_lookup_table(
        &self,
        labels: Vec<String>,
        texts: Vec<String>,
        _attrs: Vec<String>,
        has_prev: bool,
        has_next: bool,
        cursor: i32,
        layout: i32,
    ) {
        if let Ok(mut state) = self.state.lock() {
            state.candidates = labels
                .into_iter()
                .zip(texts)
                .map(|(label, text)| aurora_ime::panel::CandidateItem { label, text })
                .collect();
            state.has_prev = has_prev;
            state.has_next = has_next;
            state.selected = usize::try_from(cursor).unwrap_or(0);
            state.layout = match layout {
                1 => CandidateLayout::Vertical,
                _ => CandidateLayout::Horizontal,
            };
        }
    }
}

fn render_state_png(
    state: &CandidateState,
    settings: &Settings,
    scale_120: u32,
    out_path: &PathBuf,
    cursor_spec: Option<&str>,
    output_spec: &str,
) -> Result<()> {
    let mut text = TextRenderer::new();
    let theme = Theme::from(settings);
    let built = build_candidate_scene(state, settings, &mut text);
    let snapshot = built.root.snapshot(&theme);

    let phys_w = ((built.width as f32 * scale_120 as f32) / 120.0).ceil() as i32;
    let phys_h = ((built.height as f32 * scale_120 as f32) / 120.0).ceil() as i32;
    let stride = (phys_w as usize) * 4;
    let mut bgra = vec![0u8; stride * (phys_h as usize)];
    let mut target = RasterTarget {
        pixels: &mut bgra,
        width: phys_w,
        height: phys_h,
        stride,
        scale_120,
    };
    target
        .paint_with_text(&snapshot, None, Some(&text))
        .map_err(|err| anyhow::anyhow!("rasterizing candidate panel: {err}"))?;

    // Convert premultiplied BGRA8888 to straight RGBA8888 for PNG output.
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[3];
        if a == 0 {
            *dst = [0, 0, 0, 0];
        } else {
            let unpremul =
                |c: u8| ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8;
            *dst = [unpremul(src[2]), unpremul(src[1]), unpremul(src[0]), a];
        }
    }
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    image::save_buffer(
        out_path,
        &rgba,
        phys_w as u32,
        phys_h as u32,
        image::ColorType::Rgba8,
    )
    .with_context(|| format!("writing {}", out_path.display()))?;

    let placement = if let Some(spec) = cursor_spec {
        let (cx, cy, cw, ch) = parse_rect4(spec)?;
        let (ox, oy, ow, oh) = parse_rect4(output_spec)?;
        let (px, py) = place_panel(
            CursorRect {
                x: cx,
                y: cy,
                width: cw,
                height: ch,
            },
            (built.width, built.height),
            OutputBounds {
                x: ox,
                y: oy,
                width: ow,
                height: oh,
            },
        );
        Some((px, py))
    } else {
        None
    };

    println!(
        "{{\"width\":{},\"height\":{},\"phys_width\":{},\"phys_height\":{},\"placement\":{}}}",
        built.width,
        built.height,
        phys_w,
        phys_h,
        placement.map_or_else(
            || "null".to_string(),
            |(x, y)| format!("{{\"x\":{x},\"y\":{y}}}")
        )
    );
    Ok(())
}

fn main() -> Result<()> {
    let args = Args::parse();
    let settings = Settings::load();

    if let Some(out_path) = &args.render_png {
        let mut state = match &args.fixture {
            Some(path) => {
                let raw = std::fs::read_to_string(path)
                    .with_context(|| format!("reading fixture {}", path.display()))?;
                serde_json::from_str::<CandidateState>(&raw)?
            }
            None => CandidateState {
                preedit: "jiguang".into(),
                preedit_cursor: 7,
                candidates: vec![
                    aurora_ime::panel::CandidateItem {
                        label: "1.".into(),
                        text: "Aurora".into(),
                    },
                    aurora_ime::panel::CandidateItem {
                        label: "2.".into(),
                        text: "Aurora OS".into(),
                    },
                    aurora_ime::panel::CandidateItem {
                        label: "3.".into(),
                        text: "Aurora Shell".into(),
                    },
                ],
                selected: 0,
                hovered: Some(1),
                has_prev: false,
                has_next: true,
                engine_label: "Pinyin".into(),
                ..Default::default()
            },
        };
        if let Some(layout) = &args.layout {
            state.layout = match layout.as_str() {
                "vertical" => CandidateLayout::Vertical,
                _ => CandidateLayout::Horizontal,
            };
        }
        return render_state_png(
            &state,
            &settings,
            args.scale_120,
            out_path,
            args.cursor_rect.as_deref(),
            &args.output_bounds,
        );
    }

    // Live daemon mode: export org.kde.impanel2 on Fcitx5's isolated IME bus.
    let bus_path = aurora_appd::ime_bus_path()?;
    let addr = format!("unix:path={}", bus_path.display());
    let state = std::sync::Arc::new(std::sync::Mutex::new(CandidateState::default()));
    let _conn = Builder::address(addr.as_str())?
        .name("org.kde.impanel")?
        .serve_at("/org/kde/impanel", KimpanelService { state })?
        .build()
        .context("serving kimpanel on Aurora IME bus")?;
    eprintln!("aurora-ime-panel: listening on {}", bus_path.display());
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
