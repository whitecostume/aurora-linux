//! Synthetic CPU replay cost, excluding layout, buffer allocation and presentation.
use aurora_common::{settings::Settings, theme::Theme};
use aurora_scene::{Fill, Node, Rect, raster::RasterTarget};
use serde_json::json;
use std::{hint::black_box, time::Instant};

fn main() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(0, Rect::new(0, 0, 1440, 900));
    root.fill = Some(Fill::Surface);
    let mut tile = Node::new(1, Rect::new(101, 101, 165, 165));
    tile.fill = Some(Fill::Accent);
    root.children.push(tile);
    let first = root.snapshot(&theme);
    root.children[0].fill = Some(Fill::AccentSoft);
    let second = root.snapshot(&theme);
    let mut results = Vec::new();
    for scale_120 in [120, 150, 180, 240] {
        let width = 1440 * scale_120 / 120;
        let height = 900 * scale_120 / 120;
        let mut pixels = vec![0; (4 * width * height) as usize];
        let mut target = RasterTarget {
            pixels: &mut pixels,
            width: width as i32,
            height: height as i32,
            stride: 4 * width as usize,
            scale_120,
        };
        for partial in [false, true] {
            target.paint(&first, None).unwrap();
            let mut samples = Vec::with_capacity(180);
            for i in 0..240 {
                let (old, new) = if i % 2 == 0 {
                    (&first, &second)
                } else {
                    (&second, &first)
                };
                let start = Instant::now();
                black_box(target.paint(new, partial.then_some(old)).unwrap());
                let ms = start.elapsed().as_secs_f64() * 1000.;
                if i >= 60 {
                    samples.push(ms);
                }
            }
            samples.sort_by(f64::total_cmp);
            let percentile = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1];
            results.push(json!({
                "scale_120": scale_120, "width": width, "height": height,
                "scene": if partial { "tile-64" } else { "full" },
                "frames": samples.len(), "render_ms": {
                    "p50": percentile(50), "p95": percentile(95), "p99": percentile(99),
                },
            }));
        }
    }
    println!(
        "{}",
        json!({"backend":"skia-raster", "warmup":60, "samples":results})
    );
}
