//! SkParagraph adapter for the existing aurora-text style and bitmap contracts.
use crate::{
    InputMetrics, InputRenderer, InputStyle, RasterSurface, RowSpan, TextBitmap, TextColor,
    TextStyle, Weight,
};
use anyhow::{Context, Result};
use skia_safe::{
    Color, FontArguments, FontMgr, FontStyle,
    font_arguments::{VariationPosition, variation_position::Coordinate},
    font_style::{Slant, Width},
    icu,
    textlayout::{
        FontCollection, Paragraph, ParagraphBuilder, ParagraphStyle, RectHeightStyle,
        RectWidthStyle, StrutStyle, TextStyle as SkStyle, TypefaceFontProvider,
    },
};
use std::path::Path;

pub struct TextRenderer {
    fonts: FontCollection,
    studio_faces: bool,
}

impl TextRenderer {
    /// All faces come from the image asset stage, including CJK fallback.
    pub fn from_dir(dir: &Path) -> Result<Self> {
        let mut renderer = Self::from_files(&[
            ("Inter", &dir.join("InterVariable.ttf")),
            ("Noto Sans SC", &dir.join("NotoSansSC-VF.ttf")),
            ("JetBrains Mono", &dir.join("JetBrainsMono-Regular.ttf")),
            ("JetBrains Mono", &dir.join("JetBrainsMono-Bold.ttf")),
        ])?;
        renderer.studio_faces = true;
        Ok(renderer)
    }

    /// Only the packaged family set can use Studio's measured font profiles.
    pub fn has_studio_faces(&self) -> bool {
        self.studio_faces
    }

    pub fn from_files(files: &[(&str, &Path)]) -> Result<Self> {
        anyhow::ensure!(!files.is_empty(), "no font files");
        icu::init();
        let manager = FontMgr::custom_empty().context("FreeType font manager")?;
        let mut provider = TypefaceFontProvider::new();
        for &(family, path) in files {
            let bytes =
                std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            let face = manager
                .new_from_bytes(&bytes, None)
                .with_context(|| format!("decoding {}", path.display()))?;
            provider.register_typeface(face, Some(family));
        }
        let mut fonts = FontCollection::new();
        fonts.set_asset_font_manager(Some(provider.into()));
        fonts.disable_font_fallback();
        Ok(Self {
            fonts,
            studio_faces: false,
        })
    }

    /// Fallback backed by the host FontConfig database for development/CI runs
    /// where `/usr/share/fonts/aurora` is not staged. Installed images always
    /// load the vendored TTF faces via [`Self::from_dir`].
    pub fn from_system() -> Self {
        icu::init();
        let mut fonts = FontCollection::new();
        fonts.set_default_font_manager(FontMgr::new(), None);
        Self {
            fonts,
            studio_faces: false,
        }
    }

    pub fn layout(
        &self,
        text: &str,
        style: TextStyle,
        color: [u8; 4],
        width: f32,
        single: bool,
    ) -> Paragraph {
        self.layout_at_scale(text, style, color, width, single.then_some(1), 1.)
    }

    pub fn layout_at_scale(
        &self,
        text: &str,
        style: TextStyle,
        color: [u8; 4],
        width: f32,
        limit: Option<usize>,
        scale: f32,
    ) -> Paragraph {
        self.paragraph(text, style, style.family, color, width, limit, scale)
    }

    #[allow(clippy::too_many_arguments)]
    fn paragraph(
        &self,
        text: &str,
        style: TextStyle,
        family: &str,
        [r, g, b, a]: [u8; 4],
        width: f32,
        limit: Option<usize>,
        scale: f32,
    ) -> Paragraph {
        let mut ts = SkStyle::new();
        let weight = i32::from(style.weight.0);
        let families = [family, "Inter", "Noto Sans SC"];
        let font_style = FontStyle::new(weight.into(), Width::NORMAL, Slant::Upright);
        let size = style.font_size * scale;
        ts.set_font_families(&families)
            .set_font_style(font_style)
            .set_font_size(size)
            // Linux Chromium (`--disable-lcd-text`) uses grayscale AA with
            // Normal FreeType hinting across sizes; switching small tabular
            // runs to Slight drifted ±3–4 px from Chrome at 10.5–13.125 px.
            .set_font_edging(skia_safe::font::Edging::AntiAlias)
            .set_subpixel(true)
            .set_font_hinting(skia_safe::FontHinting::Normal)
            .set_height(style.line_height / style.font_size)
            .set_height_override(true)
            .set_half_leading(true)
            .set_letter_spacing(style.letter_spacing * size)
            .set_color(Color::from_argb(a, r, g, b));
        for &(dy, blur, alpha) in style.shadows {
            ts.add_shadow(skia_safe::textlayout::TextShadow::new(
                Color::from_argb(alpha, 0, 0, 0),
                (0., dy * scale),
                f64::from(blur * scale / 2.),
            ));
        }
        // Matching the nearest face alone loses intermediate weights such as 650.
        let coordinates = [
            Coordinate {
                axis: u32::from_be_bytes(*b"wght").into(),
                value: weight as f32,
            },
            Coordinate {
                // Optical size follows the CSS font size. FreeType hinting,
                // in contrast, needs the actual buffer resolution.
                axis: u32::from_be_bytes(*b"opsz").into(),
                value: style.font_size,
            },
        ];
        let args = FontArguments::new().set_variation_design_position(VariationPosition {
            coordinates: &coordinates,
        });
        ts.set_font_arguments(&args);
        if style.tabular_numerals {
            ts.add_font_feature("tnum", 1);
        }
        if style.disable_ligatures {
            for tag in ["liga", "clig", "calt"] {
                ts.add_font_feature(tag, 0);
            }
        }
        let mut paragraph = ParagraphStyle::new();
        if style.center_lines && width.is_finite() {
            paragraph.set_text_align(skia_safe::textlayout::TextAlign::Center);
        }
        // Keep the primary family's line box when a CJK fallback has
        // taller metrics. Otherwise one mixed-script run moves the baseline.
        let mut strut = StrutStyle::new();
        strut
            .set_font_families(&families)
            .set_font_style(font_style)
            .set_font_size(size)
            .set_height(style.line_height / style.font_size)
            .set_height_override(true)
            .set_half_leading(true)
            .set_force_strut_height(true)
            .set_strut_enabled(true);
        paragraph
            .set_strut_style(strut)
            .set_text_style(&ts)
            .set_apply_rounding_hack(false)
            .set_letter_spacing_by_css_spec(true);
        if let Some(lines) = limit {
            paragraph.set_max_lines(lines.max(1)).set_ellipsis("…");
        }
        let mut builder = ParagraphBuilder::new(&paragraph, self.fonts.clone());
        builder.add_text(text);
        let mut p = builder.build();
        p.layout((width * scale).max(1.));
        p
    }

    pub fn measure_styled(&self, text: &str, style: TextStyle) -> f32 {
        self.measure_styled_at_scale(text, style, 1.0)
    }

    /// Measure a single line in logical pixels using the exact SkParagraph
    /// shaping run used to paint at `scale`.
    pub fn measure_styled_at_scale(&self, text: &str, style: TextStyle, scale: f32) -> f32 {
        if text.is_empty() {
            return 0.;
        }
        let scale = scale.max(0.1);
        self.layout_at_scale(text, style, [0; 4], f32::INFINITY, None, scale)
            .longest_line()
            / scale
    }

    pub fn measure_wrapped_styled(&self, text: &str, style: TextStyle, width: f32) -> i32 {
        self.measure_wrapped_styled_at_scale(text, style, width, 1.0)
    }

    /// Measure a wrapped paragraph height in logical pixels at `scale`.
    pub fn measure_wrapped_styled_at_scale(
        &self,
        text: &str,
        style: TextStyle,
        width: f32,
        scale: f32,
    ) -> i32 {
        let scale = scale.max(0.1);
        (self
            .layout_at_scale(text, style, [0; 4], width, None, scale)
            .height()
            / scale)
            .ceil() as i32
    }

    /// Logical alphabetic baseline offset from the top of the line box at `scale`.
    pub fn line_baseline_at_scale(&self, text: &str, style: TextStyle, scale: f32) -> f32 {
        let scale = scale.max(0.1);
        self.layout_at_scale(text, style, [0; 4], f32::INFINITY, Some(1), scale)
            .alphabetic_baseline()
            / scale
    }

    /// Measure per-character caret positions in logical pixels at `scale`
    /// using the unified SkParagraph layout path.
    pub fn measure_input_at_scale(&self, text: &str, style: TextStyle, scale: f32) -> InputMetrics {
        let scale = scale.max(0.1);
        let p = self.layout_at_scale(text, style, [0; 4], f32::INFINITY, None, scale);
        let mut metrics = Self::caret_positions(text, &p);
        metrics.width /= scale;
        for x in &mut metrics.caret_x {
            *x /= scale;
        }
        metrics
    }

    pub fn rasterize_wrapped_styled(
        &self,
        text: &str,
        style: TextStyle,
        rgba: [u8; 4],
        width: f32,
        max_lines: usize,
    ) -> (TextBitmap, usize) {
        let limit = max_lines.max(1);
        let p = self.layout_at_scale(text, style, rgba, width, Some(limit), 1.);
        let lines = p.line_number().clamp(1, limit);
        (
            bitmap(
                &p,
                width,
                style.line_height.ceil() as i32 * limit as i32 + 4,
            ),
            lines,
        )
    }

    /// Check whether every glyph in `text` resolves within the packaged font
    /// collection.
    pub fn has_all_glyphs(&self, text: &str, style: TextStyle) -> bool {
        if text.is_empty() {
            return true;
        }
        let mut p = self.layout(text, style, [0; 4], f32::INFINITY, false);
        p.unresolved_glyphs() == Some(0)
    }

    /// Measure and paint the same unwrapped run. Missing glyphs must
    /// fall back before the caller places its hit target.
    pub fn try_single_line(
        &self,
        text: &str,
        style: TextStyle,
        color: [u8; 4],
    ) -> Option<TextBitmap> {
        let mut p = self.layout(text, style, color, f32::INFINITY, false);
        if p.unresolved_glyphs() != Some(0)
            || p.line_number() != 1
            || !(0.0..=8192.).contains(&p.longest_line())
        {
            return None;
        }
        Some(bitmap(
            &p,
            p.longest_line(),
            style.line_height.ceil() as i32 + 4,
        ))
    }

    pub fn rasterize_styled(
        &self,
        text: &str,
        style: TextStyle,
        rgba: [u8; 4],
        max_width: f32,
    ) -> TextBitmap {
        let p = self.layout(text, style, rgba, max_width, true);
        bitmap(&p, max_width, style.line_height.ceil() as i32 + 4)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &self,
        canvas: &mut RasterSurface,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        style: TextStyle,
        color: TextColor,
    ) -> i32 {
        let p = self.layout(
            text,
            style,
            [color.r(), color.g(), color.b(), color.a()],
            max_width,
            false,
        );
        let height = p.height().ceil() as i32;
        p.paint(canvas.skia(), (x as f32, y as f32));
        height
    }
}

impl InputRenderer for TextRenderer {
    fn input_metrics(&mut self, text: &str, style: &InputStyle<'_>, _width: f32) -> InputMetrics {
        // The field scrolls over a complete single line. Shaping against
        // its viewport would wrap or truncate the caret positions.
        let p = self.paragraph(
            text,
            TextStyle::new(style.font_size, style.line_height, "Inter"),
            style.family,
            [0; 4],
            f32::INFINITY,
            None,
            1.,
        );
        Self::caret_positions(text, &p)
    }

    fn input_bitmap(
        &mut self,
        text: &str,
        style: &InputStyle<'_>,
        color: TextColor,
        width: f32,
    ) -> TextBitmap {
        let p = self.paragraph(
            text,
            TextStyle::new(style.font_size, style.line_height, "Inter"),
            style.family,
            color.as_rgba(),
            width,
            Some(1),
            1.,
        );
        bitmap(&p, width, style.line_height.ceil() as i32 + 4)
    }
}

fn bitmap(p: &Paragraph, width: f32, height: i32) -> TextBitmap {
    let width = width.ceil().max(1.) as i32;
    let height = height.max(1);
    let mut target = RasterSurface::new_transparent(width, height);
    p.paint(target.skia(), (0., 0.));
    TextBitmap {
        width: width as u32,
        height: height as u32,
        pixels: target.into_pixels(),
    }
}

impl TextRenderer {
    fn caret_positions(text: &str, p: &Paragraph) -> InputMetrics {
        let mut caret_x = vec![0.];
        let mut utf16 = 0;
        let mut x = 0_f32;
        // SkParagraph ranges count UTF-16 code units, TextInput counts
        // scalar values. A surrogate pair advances exactly one caret.
        for ch in text.chars() {
            let next = utf16 + ch.len_utf16();
            for region in
                p.get_rects_for_range(utf16..next, RectHeightStyle::Tight, RectWidthStyle::Tight)
            {
                x = x.max(region.rect.right);
            }
            caret_x.push(x);
            utf16 = next;
        }
        InputMetrics { width: x, caret_x }
    }

    pub fn new() -> Self {
        let directory = std::path::PathBuf::from("/usr/share/fonts/aurora");
        // Scene tests stage the image fonts without modifying the host.
        #[cfg(debug_assertions)]
        let directory = std::env::var_os("AURORA_TEST_FONT_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or(directory);

        Self::from_dir(&directory).unwrap_or_else(|_| Self::from_system())
    }

    pub fn preview_font(data: Vec<u8>) -> Option<(Self, String)> {
        icu::init();
        let face = FontMgr::custom_empty()?.new_from_bytes(&data, None)?;
        let name = face.family_name();
        let mut provider = TypefaceFontProvider::new();
        provider.register_typeface(face, Some(name.as_str()));
        let mut fonts = FontCollection::new();
        fonts.set_asset_font_manager(Some(provider.into()));
        Some((
            Self {
                fonts,
                studio_faces: false,
            },
            name,
        ))
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        canvas: &mut RasterSurface,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        font_size: f32,
        line_height: f32,
        family: &str,
        weight: Weight,
        color: TextColor,
    ) -> i32 {
        let style = TextStyle::new(font_size, line_height, "Inter").weight(weight);
        let p = self.paragraph(text, style, family, color.as_rgba(), max_width, None, 1.);
        p.paint(canvas.skia(), (x as f32, y as f32));
        p.height().ceil() as i32
    }
    pub fn measure(&self, text: &str, font_size: f32, family: &str) -> f32 {
        self.paragraph(
            text,
            TextStyle::new(font_size, font_size, "Inter"),
            family,
            [0; 4],
            f32::INFINITY,
            None,
            1.,
        )
        .longest_line()
        .max(0.)
    }
    /// Measure one monospace cell advance in logical pixels using the same
    /// SkParagraph shaping and hinting configuration that `SceneLabel` paints
    /// with at `scale`.
    pub fn monospace_advance_at_scale(&self, style: TextStyle, scale: f32) -> f32 {
        self.measure_styled_at_scale("M", style, scale)
    }

    pub fn monospace_advance(&self, font_size: f32, family: &str) -> f32 {
        self.paragraph(
            "M",
            TextStyle::new(font_size, font_size, "Inter").no_ligatures(),
            family,
            [0; 4],
            f32::INFINITY,
            None,
            1.,
        )
        .longest_line()
        .max(0.)
    }
    // Shape a complete row so colour changes and measurement share the same
    // advances. Contextual alternates would join neighbouring terminal cells.
    fn row(&self, spans: &[RowSpan<'_>], size: f32, height: f32, family: &str) -> Paragraph {
        let mut paragraph = ParagraphStyle::new();
        paragraph.set_apply_rounding_hack(false);
        let mut builder = ParagraphBuilder::new(&paragraph, self.fonts.clone());
        for span in spans {
            let mut style = SkStyle::new();
            let c = span.color;
            style
                .set_font_families(&[family, "monospace", "Noto Sans SC"])
                .set_font_style(FontStyle::new(
                    i32::from(span.weight.0).into(),
                    Width::NORMAL,
                    Slant::Upright,
                ))
                .set_font_size(size)
                .set_height(height / size)
                .set_height_override(true)
                .set_half_leading(true)
                .set_subpixel(true)
                .set_color(Color::from_argb(c.a(), c.r(), c.g(), c.b()));
            for tag in ["liga", "clig", "calt"] {
                style.add_font_feature(tag, 0);
            }
            builder.push_style(&style);
            builder.add_text(span.text);
            builder.pop();
        }
        let mut p = builder.build();
        p.layout(f32::INFINITY);
        p
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw_row(
        &self,
        canvas: &mut RasterSurface,
        spans: &[RowSpan<'_>],
        x: i32,
        y: i32,
        font_size: f32,
        line_height: f32,
        family: &str,
    ) {
        self.row(spans, font_size, line_height, family)
            .paint(canvas.skia(), (x as f32, y as f32));
    }
    pub fn measure_row(&self, text: &str, font_size: f32, line_height: f32, family: &str) -> f32 {
        self.row(
            &[RowSpan {
                text,
                color: TextColor::rgb(0, 0, 0),
                weight: Weight::NORMAL,
            }],
            font_size,
            line_height,
            family,
        )
        .max_intrinsic_width()
    }
    /// Rasterize a single-line UI label into a transparent RGBA bitmap.
    #[allow(clippy::too_many_arguments)]
    pub fn rasterize(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        family: &str,
        rgba: [u8; 4],
        max_width: f32,
    ) -> TextBitmap {
        self.rasterize_weighted(
            text,
            font_size,
            line_height,
            family,
            Weight::NORMAL,
            rgba,
            max_width,
        )
    }

    /// [`Self::rasterize`] with an explicit font weight.
    #[allow(clippy::too_many_arguments)]
    pub fn rasterize_weighted(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        family: &str,
        weight: Weight,
        rgba: [u8; 4],
        max_width: f32,
    ) -> TextBitmap {
        let style = TextStyle::new(font_size, line_height, "Inter").weight(weight);
        let p = self.paragraph(text, style, family, rgba, max_width, Some(1), 1.);
        bitmap(&p, max_width, line_height.ceil() as i32 + 4)
    }
    pub fn wrap_lines(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        family: &str,
        max_width: f32,
        max_lines: usize,
    ) -> usize {
        if max_lines == 0 {
            return 0;
        }
        self.paragraph(
            text,
            TextStyle::new(font_size, line_height, "Inter"),
            family,
            [0; 4],
            max_width,
            Some(max_lines),
            1.,
        )
        .line_number()
        .clamp(1, max_lines)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn rasterize_wrapped(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        family: &str,
        rgba: [u8; 4],
        max_width: f32,
        max_lines: usize,
    ) -> TextBitmap {
        let p = self.paragraph(
            text,
            TextStyle::new(font_size, line_height, "Inter"),
            family,
            rgba,
            max_width,
            Some(max_lines),
            1.,
        );
        bitmap(
            &p,
            max_width,
            line_height.ceil() as i32 * max_lines.max(1) as i32 + 4,
        )
    }
    pub fn measure_input(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        family: &str,
        _max_width: f32,
    ) -> InputMetrics {
        let p = self.paragraph(
            text,
            TextStyle::new(font_size, line_height, "Inter"),
            family,
            [0; 4],
            f32::INFINITY,
            None,
            1.,
        );
        Self::caret_positions(text, &p)
    }
}

#[cfg(test)]
mod multi_scale_tests {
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
}
