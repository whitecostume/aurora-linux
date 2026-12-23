//! Stage 2.7 Component Gallery renderer (`development-plan.md` §4 / Round 4).
//!
//! Renders a deterministic 720×540 logical Aurora Studio component gallery
//! (typography, primary/secondary/disabled buttons, on/off switches, elevated
//! cards, frosted glass surface) through `aurora-scene` + `aurora-text` across
//! dark/light themes and 1× / 1.25× / 1.5× / 2× fractional scales, exporting
//! raw RGBA buffers, `Snapshot::layout_json()`, and resolved `Theme` tokens for
//! in-place Linux Chromium reference comparison.

use std::{env, fs, path::PathBuf};

use aurora_common::{settings::Settings, theme::Theme};
use aurora_scene::{
    CursorHint, Fill, Label as SceneLabel, Node as SceneNode, Rect as SceneRect, Semantics, Stroke,
    TextAlign, raster::RasterTarget, scale::physical_size,
};
use aurora_text::{TextRenderer, TextStyle, WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE};

const LOGICAL_W: i32 = 720;
const LOGICAL_H: i32 = 540;
const SCALES: [u32; 4] = [120, 150, 180, 240];

fn css_rgba(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("rgb({}, {}, {})", c[0], c[1], c[2])
    } else {
        format!(
            "rgba({}, {}, {}, {:.4})",
            c[0],
            c[1],
            c[2],
            f32::from(c[3]) / 255.0
        )
    }
}

fn build_gallery(theme: &Theme) -> SceneNode {
    let mut id = 1u64;
    let mut next = || {
        let v = id;
        id += 1;
        v
    };

    let mut root = SceneNode::new(next(), SceneRect::xywh(0, 0, LOGICAL_W, LOGICAL_H));
    root.fill = Some(Fill::Solid(theme.surface));

    // 1. Typography: Heading (23/650), Body (12/400), Monospace tabular (10.5/400)
    let mut heading = SceneNode::new(next(), SceneRect::xywh(28, 24, 664, 30));
    heading.label = Some(
        SceneLabel::new(
            "Aurora Studio · 组件保真画廊",
            TextStyle::new(23.0, 28.0, "Inter")
                .weight(WEIGHT_TITLE)
                .tracking(-0.01),
        )
        .color(theme.text)
        .single_line()
        .vertical_center(),
    );
    heading.semantics = Some(Semantics::new("heading", "gallery.heading"));
    root.children.push(heading);

    let mut body = SceneNode::new(next(), SceneRect::xywh(28, 62, 664, 20));
    body.label = Some(
        SceneLabel::new(
            "Inter 4.001 + Noto Sans SC 2.004 · 场景树与 Chromium 基线核对",
            TextStyle::new(12.0, 18.0, "Inter").weight(WEIGHT_BODY),
        )
        .color(theme.text_2)
        .single_line()
        .vertical_center(),
    );
    body.semantics = Some(Semantics::new("text", "gallery.body"));
    root.children.push(body);

    let mut mono = SceneNode::new(next(), SceneRect::xywh(28, 88, 664, 18));
    mono.label = Some(
        SceneLabel::new(
            "12月5日 周六 · 15:08 · 12.5 MB/s · 1440x900",
            TextStyle::new(10.5, 14.0, "JetBrains Mono")
                .weight(WEIGHT_BODY)
                .tabular(true),
        )
        .color(theme.text_3)
        .single_line()
        .vertical_center(),
    );
    mono.semantics = Some(Semantics::new("text", "gallery.mono"));
    root.children.push(mono);

    // 2. Buttons: Primary, Secondary, Disabled (128×34, radius 8)
    let mut btn_primary = SceneNode::new(next(), SceneRect::xywh(28, 128, 128, 34));
    btn_primary.fill = Some(Fill::Solid(theme.accent));
    btn_primary.radius = 8.0;
    btn_primary.interactive = true;
    btn_primary.cursor = CursorHint::Pointer;
    btn_primary.semantics = Some(Semantics::new("button", "gallery.btn.primary"));
    let mut lbl_primary = SceneNode::new(next(), SceneRect::xywh(0, 0, 128, 34));
    lbl_primary.label = Some(
        SceneLabel::new(
            "应用更改",
            TextStyle::new(11.5, 16.0, "Inter").weight(WEIGHT_LABEL),
        )
        .color(theme.on_accent)
        .align(TextAlign::Center)
        .single_line()
        .vertical_center(),
    );
    btn_primary.children.push(lbl_primary);
    root.children.push(btn_primary);

    let mut btn_secondary = SceneNode::new(next(), SceneRect::xywh(168, 128, 128, 34));
    btn_secondary.fill = Some(Fill::Solid(theme.card()));
    btn_secondary.stroke = Some(Stroke::new(theme.hairline, 1.0));
    btn_secondary.radius = 8.0;
    btn_secondary.interactive = true;
    btn_secondary.cursor = CursorHint::Pointer;
    btn_secondary.semantics = Some(Semantics::new("button", "gallery.btn.secondary"));
    let mut lbl_secondary = SceneNode::new(next(), SceneRect::xywh(0, 0, 128, 34));
    lbl_secondary.label = Some(
        SceneLabel::new(
            "取消",
            TextStyle::new(11.5, 16.0, "Inter").weight(WEIGHT_LABEL),
        )
        .color(theme.text)
        .align(TextAlign::Center)
        .single_line()
        .vertical_center(),
    );
    btn_secondary.children.push(lbl_secondary);
    root.children.push(btn_secondary);

    let mut btn_disabled = SceneNode::new(next(), SceneRect::xywh(308, 128, 128, 34));
    btn_disabled.fill = Some(Fill::Solid(theme.card()));
    btn_disabled.stroke = Some(Stroke::new(theme.hairline, 1.0));
    btn_disabled.radius = 8.0;
    btn_disabled.opacity = 0.45;
    btn_disabled.interactive = false;
    btn_disabled.cursor = CursorHint::Default;
    btn_disabled.semantics = Some(Semantics::new("button", "gallery.btn.disabled").disabled(true));
    let mut lbl_disabled = SceneNode::new(next(), SceneRect::xywh(0, 0, 128, 34));
    lbl_disabled.label = Some(
        SceneLabel::new(
            "不可用",
            TextStyle::new(11.5, 16.0, "Inter").weight(WEIGHT_LABEL),
        )
        .color(theme.text_3)
        .align(TextAlign::Center)
        .single_line()
        .vertical_center(),
    );
    btn_disabled.children.push(lbl_disabled);
    root.children.push(btn_disabled);

    // 3. Switches: On & Off (28×16 track, 8 px radius, 12×12 white knob)
    let mut sw_on = SceneNode::new(next(), SceneRect::xywh(468, 137, 28, 16));
    sw_on.fill = Some(Fill::Solid(theme.accent));
    sw_on.radius = 8.0;
    sw_on.interactive = true;
    sw_on.cursor = CursorHint::Pointer;
    sw_on.semantics = Some(Semantics::new("switch", "gallery.switch.on"));
    let mut knob_on = SceneNode::new(next(), SceneRect::xywh(14, 2, 12, 12));
    knob_on.fill = Some(Fill::Solid([255, 255, 255, 255]));
    knob_on.radius = 6.0;
    sw_on.children.push(knob_on);
    root.children.push(sw_on);

    let mut sw_off = SceneNode::new(next(), SceneRect::xywh(512, 137, 28, 16));
    sw_off.fill = Some(Fill::Solid(theme.card()));
    sw_off.stroke = Some(Stroke::new(theme.hairline, 1.0));
    sw_off.radius = 8.0;
    sw_off.interactive = true;
    sw_off.cursor = CursorHint::Pointer;
    sw_off.semantics = Some(Semantics::new("switch", "gallery.switch.off"));
    let mut knob_off = SceneNode::new(next(), SceneRect::xywh(2, 2, 12, 12));
    knob_off.fill = Some(Fill::Solid([255, 255, 255, 255]));
    knob_off.radius = 6.0;
    sw_off.children.push(knob_off);
    root.children.push(sw_off);

    // 4. Elevated Card (320×116, radius 12, 1 px hairline)
    let mut card = SceneNode::new(next(), SceneRect::xywh(28, 192, 320, 116));
    card.fill = Some(Fill::Solid(theme.card()));
    card.stroke = Some(Stroke::new(theme.hairline, 1.0));
    card.radius = 12.0;
    card.semantics = Some(Semantics::new("region", "gallery.card"));
    let mut card_title = SceneNode::new(next(), SceneRect::xywh(16, 14, 288, 20));
    card_title.label = Some(
        SceneLabel::new(
            "卡片容器 · 12 px 圆角",
            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
        )
        .color(theme.text)
        .single_line(),
    );
    card.children.push(card_title);
    let mut card_sub = SceneNode::new(next(), SceneRect::xywh(16, 40, 288, 18));
    card_sub.label = Some(
        SceneLabel::new(
            "纯色填充与 1 px 描边对齐设计令牌",
            TextStyle::new(11.0, 16.0, "Inter").weight(WEIGHT_BODY),
        )
        .color(theme.text_2)
        .single_line(),
    );
    card.children.push(card_sub);
    root.children.push(card);

    // 5. Frosted Glass / Panel Token Surface (320×116, radius 12, 1 px glass_border)
    let mut glass = SceneNode::new(next(), SceneRect::xywh(372, 192, 320, 116));
    glass.fill = Some(Fill::Solid(theme.glass));
    glass.stroke = Some(Stroke::new(theme.glass_border, 1.0));
    glass.radius = 12.0;
    glass.semantics = Some(Semantics::new("region", "gallery.glass"));
    let mut glass_title = SceneNode::new(next(), SceneRect::xywh(16, 14, 288, 20));
    glass_title.label = Some(
        SceneLabel::new(
            "玻璃面板 · glass / glass-border",
            TextStyle::new(13.0, 18.0, "Inter").weight(WEIGHT_LABEL),
        )
        .color(theme.text)
        .single_line(),
    );
    glass.children.push(glass_title);
    let mut glass_sub = SceneNode::new(next(), SceneRect::xywh(16, 40, 288, 18));
    glass_sub.label = Some(
        SceneLabel::new(
            "半透明层与减少透明回退统一取自 Theme",
            TextStyle::new(11.0, 16.0, "Inter").weight(WEIGHT_BODY),
        )
        .color(theme.text_2)
        .single_line(),
    );
    glass.children.push(glass_sub);
    root.children.push(glass);

    root
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        anyhow::bail!("usage: fidelity-gallery <fonts-dir> <out-dir>");
    }
    let fonts_dir = PathBuf::from(&args[1]);
    let out_dir = PathBuf::from(&args[2]);
    fs::create_dir_all(&out_dir)?;

    let fonts = TextRenderer::from_dir(&fonts_dir)?;
    let mut tokens_json = serde_json::Map::new();

    for (mode, dark) in [("dark", true), ("light", false)] {
        let settings = Settings {
            dark,
            accent: 2,
            ..Settings::default()
        };
        let theme = Theme::from(&settings);
        tokens_json.insert(
            mode.to_string(),
            serde_json::json!({
                "surface": css_rgba(theme.surface),
                "card": css_rgba(theme.card()),
                "hairline": css_rgba(theme.hairline),
                "glass": css_rgba(theme.glass),
                "glass_border": css_rgba(theme.glass_border),
                "accent": css_rgba(theme.accent),
                "on_accent": css_rgba(theme.on_accent),
                "text": css_rgba(theme.text),
                "text_2": css_rgba(theme.text_2),
                "text_3": css_rgba(theme.text_3),
            }),
        );

        let root = build_gallery(&theme);
        let snapshot = root.snapshot(&theme);
        fs::write(
            out_dir.join(format!("skia-{mode}-scene.json")),
            snapshot.layout_json()?,
        )?;

        for scale_120 in SCALES {
            let (pw, ph) = physical_size(LOGICAL_W, LOGICAL_H, scale_120);
            let stride = (pw as usize) * 4;
            let mut bgra = vec![0u8; stride * (ph as usize)];
            let mut target = RasterTarget {
                pixels: &mut bgra,
                width: pw,
                height: ph,
                stride,
                scale_120,
            };
            target
                .paint_with_text(&snapshot, None, Some(&fonts))
                .map_err(|e| anyhow::anyhow!("painting gallery: {e}"))?;
            // Convert premultiplied BGRA8888 (opaque canvas) to RGBA8888 for comparison.
            for px in bgra.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            fs::write(out_dir.join(format!("skia-{mode}-{scale_120}.rgba")), bgra)?;
        }
    }

    fs::write(
        out_dir.join("tokens.json"),
        serde_json::to_string_pretty(&tokens_json)?,
    )?;
    Ok(())
}
