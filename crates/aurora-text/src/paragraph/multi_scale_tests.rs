use super::*;
use crate::{WEIGHT_BODY, WEIGHT_LABEL, WEIGHT_TITLE};

#[test]
fn skparagraph_layout_metrics_stay_consistent_across_fractional_and_hidpi_scales() {
    let fonts = TextRenderer::new();
    let styles = [
        TextStyle::new(13.0, 19.0, "Inter").weight(WEIGHT_BODY),
        TextStyle::new(15.0, 21.0, "Inter").weight(WEIGHT_LABEL),
        TextStyle::new(22.0, 30.0, "Inter").weight(WEIGHT_TITLE),
        TextStyle::new(12.0, 22.0, "JetBrains Mono").weight(WEIGHT_BODY),
    ];
    let sample = "Aurora 极光 0123 · Hello";
    for style in styles {
        let base_w = fonts.measure_styled_at_scale(sample, style, 1.0);
        let base_bl = fonts.line_baseline_at_scale(sample, style, 1.0);
        let base_in = fonts.measure_input_at_scale(sample, style, 1.0);
        assert!(base_w > 0.0);
        assert_eq!(base_in.caret_x.len(), sample.chars().count() + 1);
        assert_eq!(base_in.caret_x[0], 0.0);

        for scale in [1.25_f32, 1.5, 2.0] {
            let w = fonts.measure_styled_at_scale(sample, style, scale);
            let bl = fonts.line_baseline_at_scale(sample, style, scale);
            let metrics = fonts.measure_input_at_scale(sample, style, scale);
            assert!(
                (w - base_w).abs() <= base_w * 0.06 + 2.0,
                "logical width drifted at scale {scale}: base={base_w}, scaled={w}"
            );
            assert!(
                (metrics.width - w).abs() <= 1.0,
                "input width and styled width diverged at scale {scale}: input={}, styled={w}",
                metrics.width
            );
            assert!(
                (bl - base_bl).abs() <= 1.0,
                "logical baseline drifted at scale {scale}: base={base_bl}, scaled={bl}"
            );
            assert_eq!(metrics.caret_x.len(), base_in.caret_x.len());
            for pair in metrics.caret_x.windows(2) {
                assert!(pair[1] >= pair[0], "non-monotonic caret at scale {scale}");
            }
            assert!(
                (*metrics.caret_x.last().unwrap() - w).abs() <= 1.5,
                "final caret drifted from line width at scale {scale}"
            );
        }
    }
}

#[test]
fn wrapped_height_stays_consistent_across_scales() {
    let fonts = TextRenderer::new();
    let style = TextStyle::new(13.0, 20.0, "Inter").weight(WEIGHT_BODY);
    let prose = "Aurora desktop renders retained scene trees cleanly at every scale factor.";
    let base_h = fonts.measure_wrapped_styled_at_scale(prose, style, 180.0, 1.0);
    assert!(base_h >= 40, "expected multi-line wrap, got {base_h}");
    for scale in [1.25_f32, 1.5, 2.0] {
        let h = fonts.measure_wrapped_styled_at_scale(prose, style, 180.0, scale);
        assert!(
            (h - base_h).abs() <= 20,
            "wrapped height diverged at scale {scale}: base={base_h} scaled={h}"
        );
    }
}

#[test]
fn monospace_advance_matches_rendered_paragraph_across_sizes_and_scales() {
    let fonts = TextRenderer::new();
    let prompt = "[aurora@fedora ~]$ flsdkf";
    let ligs = "-> != === <= >= ::";
    let all_ascii: String = (0x20u8..=0x7Eu8).map(char::from).collect();
    for factor in [1.0_f32, 1.25, 1.5] {
        let font_size = 11.5 * factor;
        let line_height = 18.86 * factor;
        let base_adv = fonts.monospace_advance(font_size, "JetBrains Mono");
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            let style = TextStyle::new(font_size, line_height, "JetBrains Mono")
                .weight(WEIGHT_BODY)
                .no_ligatures();
            let bold_style = style.weight(WEIGHT_TITLE);
            let adv = fonts.monospace_advance_at_scale(style, scale);
            assert!(adv > 0.0);
            if (scale - 1.0).abs() < 1e-4 {
                assert!(
                    (adv - base_adv).abs() <= 1e-3,
                    "1x monospace_advance ({base_adv}) diverged from monospace_advance_at_scale ({adv})"
                );
            }
            let prompt_w = fonts.measure_styled_at_scale(prompt, style, scale);
            let bold_w = fonts.measure_styled_at_scale(prompt, bold_style, scale);
            let ligs_w = fonts.measure_styled_at_scale(ligs, style, scale);
            let ascii_w = fonts.measure_styled_at_scale(&all_ascii, style, scale);
            assert!(
                (25.0 * adv - prompt_w).abs() <= 0.5,
                "prompt drift at factor={factor} scale={scale}: 25*adv={} vs rendered={prompt_w}",
                25.0 * adv
            );
            assert!(
                (25.0 * adv - bold_w).abs() <= 0.5,
                "bold prompt drift at factor={factor} scale={scale}: 25*adv={} vs rendered={bold_w}",
                25.0 * adv
            );
            assert!(
                (18.0 * adv - ligs_w).abs() <= 0.5,
                "ligature run drift at factor={factor} scale={scale}: 18*adv={} vs rendered={ligs_w}",
                18.0 * adv
            );
            assert!(
                (95.0 * adv - ascii_w).abs() <= 0.5,
                "ascii run drift at factor={factor} scale={scale}: 95*adv={} vs rendered={ascii_w}",
                95.0 * adv
            );
        }
    }
}
