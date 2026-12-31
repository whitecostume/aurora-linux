//! Shared Skia surfaces, SkParagraph typography and editing widgets.
use anyhow::Result;
use std::path::Path;
mod paragraph;
mod surface;
pub use Color as TextColor;
pub use Weight as TextWeight;
pub use paragraph::TextRenderer;
pub use surface::{Color, RasterSurface, shrink_region};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Weight(pub u16);
impl Weight {
    pub const NORMAL: Self = Self(400);
    pub const MEDIUM: Self = Self(500);
    pub const SEMIBOLD: Self = Self(600);
    pub const BOLD: Self = Self(700);
}
pub mod document;
pub mod input;
pub mod layout;
pub use document::{Document, Match, Move, Position};
pub use input::{CharFilter, Clipboard, MemoryClipboard, Movement, TextInput};
pub use layout::{
    Align, Edges, Item, Justify, LayoutDump, Rect, draw_styled_aligned, dump_rect, grid_columns,
    row, text_rect,
};

#[cfg(feature = "wayland-clipboard")]
pub mod clipboard;
#[cfg(feature = "wayland-clipboard")]
pub use clipboard::{LocalClipboard, WaylandClipboard};

const SHEET_WIDTH: i32 = 1500;
const SHEET_HEIGHT: i32 = 1180;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub background_top: Color,
    pub background_bottom: Color,
    pub card: Color,
    pub card_shadow: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub rule: Color,
}

impl Palette {
    pub const LIGHT: Self = Self {
        background_top: Color::rgb(0xF7, 0xF8, 0xFC),
        background_bottom: Color::rgb(0xE9, 0xEC, 0xF4),
        card: Color::rgb(0xFF, 0xFF, 0xFF),
        card_shadow: Color::rgba(0x20, 0x28, 0x40, 0x12),
        text: Color::rgb(0x1C, 0x1E, 0x24),
        text_secondary: Color::rgb(0x5C, 0x62, 0x70),
        text_muted: Color::rgb(0x80, 0x86, 0x94),
        accent: Color::rgb(0x40, 0x6E, 0xFF),
        accent_soft: Color::rgba(0x40, 0x6E, 0xFF, 0x18),
        rule: Color::rgba(0x20, 0x28, 0x40, 0x14),
    };

    pub const DARK: Self = Self {
        background_top: Color::rgb(0x12, 0x13, 0x18),
        background_bottom: Color::rgb(0x18, 0x1A, 0x21),
        card: Color::rgb(0x22, 0x24, 0x2C),
        card_shadow: Color::rgba(0x00, 0x00, 0x00, 0x40),
        text: Color::rgb(0xF0, 0xF1, 0xF5),
        text_secondary: Color::rgb(0xA8, 0xAD, 0xBA),
        text_muted: Color::rgb(0x78, 0x7E, 0x8C),
        accent: Color::rgb(0x78, 0xA0, 0xFF),
        accent_soft: Color::rgba(0x78, 0xA0, 0xFF, 0x22),
        rule: Color::rgba(0xFF, 0xFF, 0xFF, 0x12),
    };
}

/// A rasterized text run ready for GPU upload.
pub struct TextBitmap {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA, top-down rows, transparent background.
    pub pixels: Vec<u8>,
}

impl TextBitmap {
    /// Copy the bitmap with premultiplied RGB.
    ///
    /// GLES compositing uses `ONE, ONE_MINUS_SRC_ALPHA`, so a transparent
    /// overlay texture must carry premultiplied colour; uploading straight
    /// RGBA makes every anti-aliased edge over-bright and the glyphs look
    /// hard-edged.
    pub fn premultiplied_rgba(&self) -> Vec<u8> {
        let mut pixels = self.pixels.clone();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = pixel[3] as u32;
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u32 * alpha + 127) / 255) as u8;
            }
        }
        pixels
    }
}

/// Design weights on the variable font axis.
pub const WEIGHT_THIN: Weight = Weight(250);
pub const WEIGHT_LIGHT: Weight = Weight(300);
pub const WEIGHT_BODY: Weight = Weight(400);
pub const WEIGHT_MEDIUM: Weight = Weight(500);
pub const WEIGHT_LABEL: Weight = Weight(600);
pub const WEIGHT_TITLE: Weight = Weight(650);
pub const WEIGHT_STRONG: Weight = Weight(700);

/// Typography for one run of text.
///
/// This is the smallest useful subset of CSS typography the design uses:
/// family, size, line box, weight, tracking and tabular numerals. The old
/// `draw`/`rasterize` entry points still exist for code that only needs a
/// family and size, but a design-token call should use [`TextStyle`] so the
/// weight and tracking cannot be forgotten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub font_size: f32,
    pub line_height: f32,
    pub family: &'static str,
    pub weight: Weight,
    /// Tracking in em, matching CSS `letter-spacing` (0.12 = .12em).
    pub letter_spacing: f32,
    /// Enable the OpenType `tnum` feature for aligned digits.
    pub tabular_numerals: bool,
    /// Disable standard/contextual ligatures (`liga`, `clig`, `calt`) so
    /// monospace terminal cells keep a 1:1 glyph-to-column mapping.
    pub disable_ligatures: bool,
    /// CSS text shadows (vertical offset, blur radius, black opacity).
    pub shadows: &'static [(f32, f32, u8)],
    pub center_lines: bool,
}

impl TextStyle {
    pub const fn new(font_size: f32, line_height: f32, family: &'static str) -> Self {
        Self {
            font_size,
            line_height,
            family,
            weight: Weight::NORMAL,
            letter_spacing: 0.0,
            tabular_numerals: false,
            disable_ligatures: false,
            shadows: &[],
            center_lines: false,
        }
    }

    pub const fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight;
        self
    }

    pub const fn tracking(mut self, em: f32) -> Self {
        self.letter_spacing = em;
        self
    }

    pub const fn tabular(mut self, enabled: bool) -> Self {
        self.tabular_numerals = enabled;
        self
    }

    pub const fn no_ligatures(mut self) -> Self {
        self.disable_ligatures = true;
        self
    }
}

/// One run of characters inside a terminal row.
pub struct RowSpan<'a> {
    pub text: &'a str,
    pub color: Color,
    pub weight: Weight,
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}
/// Shaped positions of a single-line string: the caret x for every character
/// index `0..=len`. Ligatures collapse several characters onto one glyph, so
/// the intermediate indices share the glyph's start position.
#[derive(Debug, Default, Clone)]
pub struct InputMetrics {
    /// Width of the shaped run in logical pixels.
    pub width: f32,
    /// `caret_x[char_index]`, length `len + 1`.
    pub caret_x: Vec<f32>,
}

/// Style for [`draw_text_input`]. Colours and metrics are passed in so the
/// component follows each host's palette.
#[derive(Clone, Copy)]
pub struct InputStyle<'a> {
    pub font_size: f32,
    pub line_height: f32,
    pub family: &'a str,
    pub text: TextColor,
    pub placeholder: TextColor,
    pub background: TextColor,
    pub border: TextColor,
    pub accent: TextColor,
    pub radius: f32,
    pub padding: f32,
}

/// Placement of a text field inside the host canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl From<InputRect> for Rect {
    fn from(r: InputRect) -> Self {
        Self::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32)
    }
}

impl InputRect {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64
            && y >= self.y as f64
            && x < (self.x + self.width) as f64
            && y < (self.y + self.height) as f64
    }
}

/// Keep caret placement, selection and scrolling in one control when
/// switching the shaping engine. Offsets are Unicode scalar indices.
pub trait InputRenderer {
    fn input_metrics(&mut self, text: &str, style: &InputStyle<'_>, width: f32) -> InputMetrics;
    fn input_bitmap(
        &mut self,
        text: &str,
        style: &InputStyle<'_>,
        color: TextColor,
        width: f32,
    ) -> TextBitmap;
}

/// Draw a single-line text field into `canvas` at `rect`.
///
/// The field renders into its own canvas and is composited in one go, so text
/// that is scrolled horizontally is clipped to the field instead of painting
/// over the window. The caret is solid while `input` is being edited and
/// blinks otherwise (`TextInput::tick`).
pub fn draw_text_input(
    canvas: &mut RasterSurface,
    renderer: &mut (impl InputRenderer + ?Sized),
    input: &mut TextInput,
    rect: InputRect,
    style: &InputStyle<'_>,
    focused: bool,
    placeholder: &str,
) -> i32 {
    draw_text_input_with_preedit(
        canvas,
        renderer,
        input,
        rect,
        style,
        focused,
        placeholder,
        None,
    )
}

/// Draw a single-line text field with an optional IME preedit character range.
///
/// The preedit range is underlined under the baseline so uncommitted
/// composition text stays visually distinct from committed characters even
/// while a sub-range selection or caret sits inside it.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_input_with_preedit(
    canvas: &mut RasterSurface,
    renderer: &mut (impl InputRenderer + ?Sized),
    input: &mut TextInput,
    rect: InputRect,
    style: &InputStyle<'_>,
    focused: bool,
    placeholder: &str,
    preedit: Option<std::ops::Range<usize>>,
) -> i32 {
    let InputRect {
        x,
        y,
        width,
        height,
    } = rect;
    if width <= 0 || height <= 0 {
        return x;
    }
    canvas.fill_rounded_rect(
        x as f32,
        y as f32,
        width as f32,
        height as f32,
        style.radius,
        style.background,
    );
    if focused {
        // A ring instead of a fill: the field keeps its background colour.
        canvas.stroke_rounded_rect(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            style.radius,
            style.accent,
        );
    } else {
        canvas.stroke_rect(x, y, width, height, style.border);
    }

    let avail = (width as f32 - style.padding * 2.0).max(1.0);
    let display = input.display_text().into_owned();
    let metrics = renderer.input_metrics(&display, style, avail);
    let caret_index = input.cursor().min(metrics.caret_x.len().saturating_sub(1));

    // Keep the caret inside the visible area. The scroll is remembered on the
    // input so successive keystrokes do not jump around.
    let caret_x = metrics.caret_x.get(caret_index).copied().unwrap_or(0.0);
    let mut scroll = input.scroll();
    let caret_limit = (avail - 2.0).max(0.0);
    if caret_x - scroll > caret_limit {
        scroll = (caret_x - caret_limit).max(0.0);
    } else if caret_x < scroll {
        scroll = caret_x;
    }
    input.set_scroll(scroll);

    let mut field = RasterSurface::new_transparent(width, height);
    // Selection highlight behind the glyphs so the text stays readable.
    if let Some((start, end)) = input.selection() {
        let start_x = metrics.caret_x.get(start).copied().unwrap_or(0.0);
        let end_x = metrics.caret_x.get(end).copied().unwrap_or(0.0);
        field.fill_rect(
            (style.padding + start_x - scroll).floor() as i32,
            3,
            (end_x - start_x).ceil().max(0.0) as i32,
            height - 6,
            TextColor::rgba(style.accent.r(), style.accent.g(), style.accent.b(), 90),
        );
    }

    let text_y = ((height as f32 - style.line_height) / 2.0).round() as i32;
    if display.is_empty() {
        let bitmap = renderer.input_bitmap(placeholder, style, style.placeholder, avail);
        field.blend_bitmap(&bitmap, style.padding as i32, text_y);
    } else {
        let bitmap = renderer.input_bitmap(
            &display,
            style,
            style.text,
            metrics.width.ceil().max(avail) + 1.0,
        );
        field.blend_bitmap(
            &bitmap,
            style.padding as i32 - scroll.round() as i32,
            text_y,
        );
    }

    if let Some(range) = preedit
        && range.start < range.end
        && !display.is_empty()
    {
        let max_idx = metrics.caret_x.len().saturating_sub(1);
        let start_x = metrics
            .caret_x
            .get(range.start.min(max_idx))
            .copied()
            .unwrap_or(0.0);
        let end_x = metrics
            .caret_x
            .get(range.end.min(max_idx))
            .copied()
            .unwrap_or(start_x);
        let line_w = (end_x - start_x).ceil().max(0.0) as i32;
        if line_w > 0 {
            let line_y = (text_y + style.line_height.round() as i32 - 1).clamp(0, height - 1);
            field.fill_rect(
                (style.padding + start_x - scroll).floor() as i32,
                line_y,
                line_w,
                1,
                TextColor::rgba(style.accent.r(), style.accent.g(), style.accent.b(), 220),
            );
        }
    }

    let caret_x = (style.padding + caret_x - scroll).floor() as i32;
    if focused && input.caret_visible() {
        field.fill_rect(
            caret_x,
            (height as f32 * 0.18) as i32,
            2,
            (height as f32 * 0.64) as i32,
            style.accent,
        );
    }

    canvas.draw_surface(&field, x, y);
    x + caret_x
}

/// Render one typography specimen at the given scale.
pub fn render_specimen(scale: f32, dark: bool, output: &Path) -> Result<()> {
    let scale = scale.clamp(0.5, 4.0);
    let palette = if dark { Palette::DARK } else { Palette::LIGHT };
    let width = (SHEET_WIDTH as f32 * scale).round() as i32;
    let height = (SHEET_HEIGHT as f32 * scale).round() as i32;
    let mut canvas = RasterSurface::new(width, height, palette);
    let mut text = TextRenderer::new();

    let s = |value: f32| (value * scale).round() as i32;
    let sf = |value: f32| value * scale;

    // Top accent strip.
    canvas.fill_rounded_rect(0.0, 0.0, width as f32, sf(6.0), 0.0, palette.accent);
    canvas.fill_rect(0, 0, width, s(1.0), palette.rule);

    // Header.
    text.draw(
        &mut canvas,
        "AURORA",
        s(72.0),
        s(48.0),
        sf(500.0),
        sf(13.0),
        sf(18.0),
        "Inter",
        Weight::BOLD,
        palette.accent,
    );
    text.draw(
        &mut canvas,
        "极光桌面 · Typography Specimen",
        s(72.0),
        s(76.0),
        sf(900.0),
        sf(30.0),
        sf(40.0),
        "Inter",
        Weight::BOLD,
        palette.text,
    );
    text.draw(
        &mut canvas,
        "Text metrics, baseline rhythm and CJK/Latin fallback on one sheet.",
        s(72.0),
        s(122.0),
        sf(1200.0),
        sf(14.0),
        sf(20.0),
        "Inter",
        Weight::NORMAL,
        palette.text_secondary,
    );

    // Card 1: display sample.
    card(
        &mut canvas,
        s(72.0) as f32,
        s(166.0) as f32,
        sf(1356.0),
        sf(228.0),
        sf(18.0),
        palette,
    );
    text.draw(
        &mut canvas,
        "DISPLAY / 标题",
        s(104.0),
        s(194.0),
        sf(600.0),
        sf(12.0),
        sf(16.0),
        "Inter",
        Weight::NORMAL,
        palette.text_muted,
    );
    text.draw(
        &mut canvas,
        "Aa 中文字体渲染",
        s(104.0),
        s(218.0),
        sf(900.0),
        sf(46.0),
        sf(58.0),
        "Inter",
        Weight::BOLD,
        palette.text,
    );
    text.draw(
        &mut canvas,
        "Typographic rhythm, not just pixels.",
        s(104.0),
        s(292.0),
        sf(900.0),
        sf(16.0),
        sf(24.0),
        "Inter",
        Weight::NORMAL,
        palette.text_secondary,
    );
    text.draw(
        &mut canvas,
        "极光 0123",
        s(920.0),
        s(224.0),
        sf(460.0),
        sf(46.0),
        sf(58.0),
        "Inter",
        Weight::BOLD,
        palette.accent,
    );
    text.draw(
        &mut canvas,
        "Inter · Noto Sans CJK SC",
        s(920.0),
        s(296.0),
        sf(460.0),
        sf(13.0),
        sf(18.0),
        "Inter",
        Weight::NORMAL,
        palette.text_muted,
    );

    // Card 2: UI scale ladder with visible baselines.
    card(
        &mut canvas,
        s(72.0) as f32,
        s(418.0) as f32,
        sf(1356.0),
        sf(268.0),
        sf(18.0),
        palette,
    );
    text.draw(
        &mut canvas,
        "UI SCALE / 字号阶梯",
        s(104.0),
        s(446.0),
        sf(600.0),
        sf(12.0),
        sf(16.0),
        "Inter",
        Weight::NORMAL,
        palette.text_muted,
    );

    let rows: [(f32, &str); 4] = [
        (13.0, "13 px  界面辅助文字 · Secondary label 0123456789"),
        (14.0, "14 px  界面正文 · Body text for dialogs and lists"),
        (16.0, "16 px  强调正文 · Emphasised body copy"),
        (20.0, "20 px  小标题 · Section heading 你好，极光"),
    ];
    for (index, (size, sample)) in rows.iter().enumerate() {
        let top = 486.0 + index as f32 * 46.0;
        let baseline = top + size * 1.22;
        canvas.fill_rect(
            s(104.0),
            s(baseline),
            s(1292.0),
            1,
            if index == 1 {
                palette.accent_soft
            } else {
                palette.rule
            },
        );
        text.draw(
            &mut canvas,
            sample,
            s(104.0),
            s(top),
            sf(1292.0),
            sf(*size),
            sf(size * 1.5),
            "Inter",
            Weight::NORMAL,
            palette.text,
        );
    }

    // Card 3: mixed paragraph.
    card(
        &mut canvas,
        s(72.0) as f32,
        s(708.0) as f32,
        sf(1356.0),
        sf(206.0),
        sf(18.0),
        palette,
    );
    text.draw(
        &mut canvas,
        "MIXED TEXT / 中英混排",
        s(104.0),
        s(736.0),
        sf(600.0),
        sf(12.0),
        sf(16.0),
        "Inter",
        Weight::NORMAL,
        palette.text_muted,
    );
    text.draw(
        &mut canvas,
        "Aurora 把字体渲染当成第一等公民：HarfRust 负责字形整形，子像素定位让字距自然，行高与基线保持 4px 网格。中文使用 Noto Sans SC，西文使用 Inter，等宽使用 JetBrains Mono。\nThe quick brown fox jumps over the lazy dog. 0123456789 — 让每个界面都保持相同的呼吸感。",
        s(104.0),
        s(766.0),
        sf(1292.0),
        sf(15.0),
        sf(27.0),
        "Inter",
        Weight::NORMAL,
        palette.text_secondary,
    );

    // Card 4: monospace.
    card(
        &mut canvas,
        s(72.0) as f32,
        s(936.0) as f32,
        sf(1356.0),
        sf(150.0),
        sf(18.0),
        palette,
    );
    text.draw(
        &mut canvas,
        "MONOSPACE / 等宽",
        s(104.0),
        s(964.0),
        sf(600.0),
        sf(12.0),
        sf(16.0),
        "Inter",
        Weight::NORMAL,
        palette.text_muted,
    );
    text.draw(
        &mut canvas,
        "fn main() { println!(\"你好, Aurora\"); }",
        s(104.0),
        s(994.0),
        sf(1292.0),
        sf(14.0),
        sf(22.0),
        "JetBrains Mono",
        Weight::NORMAL,
        palette.accent,
    );

    // Footer.
    canvas.fill_rect(s(72.0), s(1108.0), s(1356.0), 1, palette.rule);
    text.draw(
        &mut canvas,
        &format!(
            "Aurora text stack · scale {:.1}x · {}×{} physical px · Inter / Noto Sans CJK SC / JetBrains Mono",
            scale, width, height
        ),
        s(72.0),
        s(1122.0),
        sf(1356.0),
        sf(11.0),
        sf(16.0),
        "Inter",
        Weight::NORMAL,
        palette.text_muted,
    );

    canvas.save(output)
}

fn card(
    canvas: &mut RasterSurface,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    palette: Palette,
) {
    // Cheap two-layer shadow; enough to judge visual rhythm without a blur pass.
    canvas.fill_rounded_rect(x, y + 4.0, width, height, radius, palette.card_shadow);
    canvas.fill_rounded_rect(x, y, width, height, radius, palette.card);
}

#[cfg(test)]
mod tests;
