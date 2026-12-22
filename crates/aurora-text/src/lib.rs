//! Aurora's text rendering experiments.
//!
//! This is deliberately a standalone CPU renderer: it lets us iterate on
//! shaping, line height and subpixel placement without a compositor or a GPU.
//! The public compositor text path will share the same token definitions.

use std::path::Path;

use anyhow::{Context, Result};
use cosmic_text::{
    Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, Family, FeatureTag, FontFeatures,
    FontSystem, LetterSpacing, Metrics, Shaping, SwashCache, Weight, Wrap,
};

pub use cosmic_text::{Color as TextColor, Weight as TextWeight};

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

#[derive(Clone)]
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pixels: Vec<u8>,
}

/// Apply press feedback to tightly packed 4-channel pixels. Each channel is
/// interpolated independently, so premultiplied BGRA works as well as RGBA.
pub fn shrink_region(pixels: &mut [u8], width: i32, height: i32, rect: Rect, scale: f32) {
    if width <= 0 || height <= 0 || (width as u64 * height as u64) > (pixels.len() / 4) as u64 {
        return;
    }
        if !(0.0..1.0).contains(&scale) || scale == 0.0 {
            return;
        }
        let x = (rect.x.round() as i32).max(0);
        let y = (rect.y.round() as i32).max(0);
        let w = (rect.right().round() as i32).min(width) - x;
        let h = (rect.bottom().round() as i32).min(height) - y;
        if w <= 1 || h <= 1 {
            return;
        }
        let stride = width as usize * 4;
        let start = y as usize * stride + x as usize * 4;
        let (w, h) = (w as usize, h as usize);
        let mut source = Vec::with_capacity(w * h * 4);
        for row in pixels[start..].chunks(stride).take(h) {
            source.extend_from_slice(&row[..w * 4]);
        }
        // Rounded controls expose their backdrop at the corners. Use the
        // nearest corner outside the transformed box, never a neighbour's ink.
        let axis = |i: usize, extent: usize| {
            let centre = (extent - 1) as f32 * 0.5;
            let pos = (i as f32 - centre) / scale + centre;
            let base = pos.floor() as i32;
            (base, pos - base as f32)
        };
        for (j, row) in pixels[start..].chunks_mut(stride).take(h).enumerate() {
            let (iy, ty) = axis(j, h);
            for (i, pixel) in row[..w * 4].as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (ix, tx) = axis(i, w);
                let sample = |a: i32, b: i32| {
                    let index = if (0..w as i32).contains(&a) && (0..h as i32).contains(&b) {
                        b as usize * w + a as usize
                    } else {
                        (if j < h / 2 { 0 } else { (h - 1) * w })
                            + if i < w / 2 { 0 } else { w - 1 }
                    };
                    &source[index * 4..index * 4 + 4]
                };
                let (tl, tr, bl, br) = (
                    sample(ix, iy),
                    sample(ix + 1, iy),
                    sample(ix, iy + 1),
                    sample(ix + 1, iy + 1),
                );
                for c in 0..4 {
                    let lerp = |a: u8, b: u8| a as f32 * (1.0 - tx) + b as f32 * tx;
                    pixel[c] =
                        (lerp(tl[c], tr[c]) * (1.0 - ty) + lerp(bl[c], br[c]) * ty).round() as u8;
                }
            }
        }
    }

impl Canvas {
    /// An empty, fully transparent canvas for text textures.
    pub fn new_transparent(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0u8; (width * height * 4).max(0) as usize],
        }
    }

    /// Resample only the pressed control about its centre. Preserve the
    /// surrounding surface and the untransformed layout used for input.
    pub fn shrink_region(&mut self, rect: Rect, scale: f32) {
        shrink_region(&mut self.pixels, self.width, self.height, rect, scale);
    }

    /// Straight RGBA. An external premultiplied painter can write here
    /// when it starts with an opaque base and keeps every pixel opaque.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    /// Composite a rasterized text bitmap at (x, y).
    pub fn blend_bitmap(&mut self, bitmap: &TextBitmap, x: i32, y: i32) {
        let width = bitmap.width.max(1) as usize;
        let pixels = bitmap.pixels.as_chunks::<4>().0;
        for (row, row_pixels) in pixels.chunks(width).enumerate() {
            for (column, pixel) in row_pixels.iter().enumerate() {
                self.blend_pixel(
                    x + column as i32,
                    y + row as i32,
                    Color::rgba(pixel[0], pixel[1], pixel[2], pixel[3]),
                );
            }
        }
    }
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

impl Canvas {
    pub fn new(width: i32, height: i32, palette: Palette) -> Self {
        let mut pixels = vec![0u8; (width * height * 4) as usize];

        // Vertical gradient. Keeping the background opaque avoids compositing
        // surprises when the sheet is viewed in an image viewer.
        for y in 0..height {
            let t = if height > 1 {
                y as f32 / (height - 1) as f32
            } else {
                0.0
            };
            let color = lerp_color(palette.background_top, palette.background_bottom, t);
            for x in 0..width {
                let index = ((y * width + x) * 4) as usize;
                pixels[index..index + 4].copy_from_slice(&color.as_rgba());
            }
        }

        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        image::save_buffer(
            path,
            &self.pixels,
            self.width as u32,
            self.height as u32,
            image::ColorType::Rgba8,
        )
        .with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }

    pub fn blend_pixel(&mut self, x: i32, y: i32, color: Color) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let [r, g, b, a] = color.as_rgba();
        if a == 0 {
            return;
        }
        let source_alpha = a as f32 / 255.0;
        let index = ((y * self.width + x) * 4) as usize;
        let dst = &mut self.pixels[index..index + 4];
        let dest_alpha = dst[3] as f32 / 255.0;
        let out_alpha = source_alpha + dest_alpha * (1.0 - source_alpha);
        if out_alpha <= 0.0 {
            return;
        }
        let blend = |source: u8, dest: u8| {
            ((source as f32 * source_alpha + dest as f32 * dest_alpha * (1.0 - source_alpha))
                / out_alpha)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        dst[0] = blend(r, dst[0]);
        dst[1] = blend(g, dst[1]);
        dst[2] = blend(b, dst[2]);
        dst[3] = (out_alpha * 255.0).round() as u8;
    }

    /// Composite `source` at (x, y). Pixels outside this canvas are clipped,
    /// which is how a text field keeps scrolled text inside its background.
    pub fn blend_canvas(&mut self, source: &Canvas, x: i32, y: i32) {
        for row in 0..source.height {
            let target_y = y + row;
            if target_y < 0 || target_y >= self.height {
                continue;
            }
            for column in 0..source.width {
                let target_x = x + column;
                if target_x < 0 || target_x >= self.width {
                    continue;
                }
                let index = ((row * source.width + column) * 4) as usize;
                let pixel = &source.pixels[index..index + 4];
                self.blend_pixel(
                    target_x,
                    target_y,
                    Color::rgba(pixel[0], pixel[1], pixel[2], pixel[3]),
                );
            }
        }
    }

    /// Composite `source` at (x, y) scaled by `scale`.
    ///
    /// Used by the settings window, which composes every page at the design's
    /// 1120×720 reference size and shrinks the finished page into a smaller
    /// window. Downscaling uses a box filter over each destination pixel's
    /// source footprint rather than nearest-neighbour: a 10 px label at 0.71×
    /// loses strokes to nearest-neighbour sampling, which is the same defect
    /// that made launcher icons illegible before `icon_for_size`. Averaging in
    /// premultiplied space keeps the anti-aliased edges from darkening.
    ///
    /// A `scale` of 1.0 is exactly [`Self::blend_canvas`].
    pub fn blend_canvas_scaled(&mut self, source: &Canvas, x: i32, y: i32, scale: f32) {
        let scale = scale.clamp(0.05, 8.0);
        if (scale - 1.0).abs() < f32::EPSILON {
            return self.blend_canvas(source, x, y);
        }
        // The destination rectangle. `ceil` so a 0.71× page does not lose its
        // last column to rounding.
        let dst_w = (source.width as f32 * scale).ceil() as i32;
        let dst_h = (source.height as f32 * scale).ceil() as i32;
        let inverse = 1.0 / scale;
        for dy in 0..dst_h {
            let target_y = y + dy;
            if target_y < 0 || target_y >= self.height {
                continue;
            }
            // The source rows this destination row covers.
            let sy0 = (dy as f32 * inverse).floor() as i32;
            let sy1 = (((dy + 1) as f32 * inverse).ceil() as i32)
                .min(source.height)
                .max(sy0 + 1);
            for dx in 0..dst_w {
                let target_x = x + dx;
                if target_x < 0 || target_x >= self.width {
                    continue;
                }
                let sx0 = (dx as f32 * inverse).floor() as i32;
                let sx1 = (((dx + 1) as f32 * inverse).ceil() as i32)
                    .min(source.width)
                    .max(sx0 + 1);
                // Accumulate premultiplied so the average of a transparent and
                // an opaque pixel does not darken the result.
                let mut summed = [0u32; 4];
                let mut count = 0u32;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let index = ((sy * source.width + sx) * 4) as usize;
                        let pixel = &source.pixels[index..index + 4];
                        let alpha = u32::from(pixel[3]);
                        summed[0] += u32::from(pixel[0]) * alpha / 255;
                        summed[1] += u32::from(pixel[1]) * alpha / 255;
                        summed[2] += u32::from(pixel[2]) * alpha / 255;
                        summed[3] += alpha;
                        count += 1;
                    }
                }
                if count == 0 {
                    continue;
                }
                let alpha = summed[3] / count;
                if alpha == 0 {
                    continue;
                }
                // Un-premultiply: the canvas blends straight alpha.
                let channel = |value: u32| (value * 255 / count / alpha.max(1)).min(255) as u8;
                self.blend_pixel(
                    target_x,
                    target_y,
                    Color::rgba(
                        channel(summed[0]),
                        channel(summed[1]),
                        channel(summed[2]),
                        alpha as u8,
                    ),
                );
            }
        }
    }

    /// Composite straight RGBA pixels at (x, y), clipping to the canvas.
    ///
    /// Used for decoded content such as image thumbnails. Fully opaque pixels
    /// are copied, which is the common case for photographs; anything else goes
    /// through the normal alpha blend.
    pub fn blend_rgba(&mut self, pixels: &[u8], width: u32, height: u32, x: i32, y: i32) {
        let width = width as i32;
        let height = height as i32;
        for row in 0..height {
            let target_y = y + row;
            if target_y < 0 || target_y >= self.height {
                continue;
            }
            for column in 0..width {
                let target_x = x + column;
                if target_x < 0 || target_x >= self.width {
                    continue;
                }
                let offset = ((row * width + column) * 4) as usize;
                let Some(pixel) = pixels.get(offset..offset + 4) else {
                    return;
                };
                if pixel[3] == 255 {
                    let index = ((target_y * self.width + target_x) * 4) as usize;
                    self.pixels[index..index + 4].copy_from_slice(pixel);
                } else {
                    self.blend_pixel(
                        target_x,
                        target_y,
                        Color::rgba(pixel[0], pixel[1], pixel[2], pixel[3]),
                    );
                }
            }
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Color) {
        for py in y.max(0)..(y + height).min(self.height) {
            for px in x.max(0)..(x + width).min(self.width) {
                self.blend_pixel(px, py, color);
            }
        }
    }

    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: Color,
    ) {
        self.fill_rounded_rect_with(x, y, width, height, radius, |_, _| color);
    }

    /// Fill a rounded rectangle whose colour depends on the sample position.
    ///
    /// `color_at` receives the pixel centre in canvas coordinates, so a
    /// gradient is a closure over `y` (the ribbon) or over `x + y` (the
    /// 135-degree orb). The edge coverage is computed exactly as in
    /// [`Self::fill_rounded_rect`], so a gradient keeps the anti-aliased edge.
    pub fn fill_rounded_rect_with<F>(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color_at: F,
    ) where
        F: Fn(f32, f32) -> Color,
    {
        let x0 = x.floor() as i32;
        let y0 = y.floor() as i32;
        let x1 = (x + width).ceil() as i32;
        let y1 = (y + height).ceil() as i32;

        for py in y0.max(0)..y1.min(self.height) {
            for px in x0.max(0)..x1.min(self.width) {
                let sample_x = px as f32 + 0.5;
                let sample_y = py as f32 + 0.5;
                // One pixel of analytic coverage on the edge, shared with the
                // ring so a stroke hugs the fill exactly.
                let coverage = rounded_coverage(x, y, width, height, radius, sample_x, sample_y);
                if coverage > 0.0 {
                    let [r, g, b, a] = color_at(sample_x, sample_y).as_rgba();
                    let alpha = (a as f32 / 255.0) * coverage;
                    self.blend_pixel(px, py, Color::rgba(r, g, b, (alpha * 255.0) as u8));
                }
            }
        }
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Color) {
        self.fill_rect(x, y, width, 1, color);
        self.fill_rect(x, y + height - 1, width, 1, color);
        self.fill_rect(x, y, 1, height, color);
        self.fill_rect(x + width - 1, y, 1, height, color);
    }

    /// A 1 px outline that follows a rounded rectangle's arc.
    ///
    /// [`Self::stroke_rect`] would square off the corners, which on a 16 px
    /// radius tile or a 20 px Dock pill leaves visible black wedges where the
    /// fill's arc goes in. The ring is drawn as the difference between the
    /// rounded rect and a rect inset by one pixel, using the same coverage
    /// function as the fill so the two edges line up exactly.
    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: Color,
    ) {
        let x0 = x.floor() as i32;
        let y0 = y.floor() as i32;
        let x1 = (x + width).ceil() as i32;
        let y1 = (y + height).ceil() as i32;
        let [r, g, b, a] = color.as_rgba();
        let alpha = a as f32 / 255.0;
        if alpha <= 0.0 {
            return;
        }
        // The inner rect is the fill shrunk by one pixel; a sample must be
        // inside the outer rounded rect and outside the inner one.
        let (ix, iy) = (x + 1.0, y + 1.0);
        let (iw, ih) = (width - 2.0, height - 2.0);
        let inner_radius = (radius - 1.0).max(0.0);
        for py in y0.max(0)..y1.min(self.height) {
            for px in x0.max(0)..x1.min(self.width) {
                let sx = px as f32 + 0.5;
                let sy = py as f32 + 0.5;
                let outer = rounded_coverage(x, y, width, height, radius, sx, sy);
                if outer <= 0.0 {
                    continue;
                }
                let inner = if iw <= 0.0 || ih <= 0.0 {
                    0.0
                } else {
                    rounded_coverage(ix, iy, iw, ih, inner_radius, sx, sy)
                };
                let ring = (outer - inner).clamp(0.0, 1.0);
                if ring > 0.0 {
                    self.blend_pixel(px, py, Color::rgba(r, g, b, (alpha * ring * 255.0) as u8));
                }
            }
        }
    }
}

/// Analytic coverage of a rounded rectangle at one sample point.
///
/// Shared by the fill and the ring so a stroke hugs the fill's edge instead of
/// drifting by a pixel at the corners.
fn rounded_coverage(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    sample_x: f32,
    sample_y: f32,
) -> f32 {
    let half_w = width * 0.5;
    let half_h = height * 0.5;
    let radius = radius.min(half_w).min(half_h).max(0.0);
    let cx = x + half_w;
    let cy = y + half_h;
    let qx = (sample_x - cx).abs() - (half_w - radius);
    let qy = (sample_y - cy).abs() - (half_h - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let distance = outside + qx.max(qy).min(0.0) - radius;
    (-distance).clamp(0.0, 1.0)
}

/// The design's named weights, as static values.
///
/// The delivery uses Inter's variable axis; the image ships static faces, so a
/// request for 650 resolves to the nearest face (SemiBold). That is still much
/// closer to the mockup than the previous implicit 400.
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

    fn attrs(&self) -> Attrs<'static> {
        let mut features = FontFeatures::new();
        if self.tabular_numerals {
            features.enable(FeatureTag::new(b"tnum"));
        }
        let mut attrs = Attrs::new()
            .family(Family::Name(self.family))
            .weight(self.weight)
            .font_features(features);
        attrs.letter_spacing_opt = Some(LetterSpacing(self.letter_spacing));
        attrs
    }
}

pub struct TextRenderer {
    font_system: FontSystem,
    cache: SwashCache,
}

impl TextRenderer {
    /// Render a font preview using only the font the user opened.
    pub fn preview_font(data: Vec<u8>) -> Option<(Self, String)> {
        let mut db = fontdb::Database::new();
        db.load_font_data(data);
        let family = db.faces().next()?.families.first()?.0.clone();
        db.set_sans_serif_family(&family);
        Some((
            Self {
                font_system: FontSystem::new_with_locale_and_db("en-US".to_string(), db),
                cache: SwashCache::new(),
            },
            family,
        ))
    }

    /// Load only the four packaged faces so probes can compare engines
    /// without a host font silently replacing a missing delivery file.
    pub fn from_design_dir(directory: &Path) -> Option<Self> {
        let design = [
            "InterVariable.ttf",
            "NotoSansSC-VF.ttf",
            "JetBrainsMono-Regular.ttf",
            "JetBrainsMono-Bold.ttf",
        ]
        .map(|name| directory.join(name));

        // A release image has exactly the delivery's four faces. Build the
        // database from those alone instead of `FontSystem::new()`'s full
        // system scan, so a distro Inter/Noto CJK cannot win the family
        // lookup. The variable `wght` axis is applied by cosmic-text's swash
        // path, so 250/550/650 are real weights, not synthetic ones.
        if design.iter().all(|path| path.is_file()) {
            let mut db = fontdb::Database::new();
            for path in &design {
                let _ = db.load_font_file(path);
            }
            if db.len() >= design.len() {
                db.set_sans_serif_family("Inter");
                db.set_monospace_family("JetBrains Mono");
                return Some(Self {
                    font_system: FontSystem::new_with_locale_and_db("zh-CN".to_string(), db),
                    cache: SwashCache::new(),
                });
            }
        }

        None
    }

    pub fn new() -> Self {
        let directory = std::path::PathBuf::from("/usr/share/fonts/aurora");
        // Scene tests stage the image fonts without modifying the host.
        #[cfg(debug_assertions)]
        let directory = std::env::var_os("AURORA_TEST_FONT_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or(directory);
        if let Some(renderer) = Self::from_design_dir(&directory) {
            return renderer;
        }

        // Development fallback: a host without the installed delivery fonts
        // can still draw. This is the old distro path.
        let mut font_system = FontSystem::new();
        for path in [
            "/usr/share/fonts/opentype/inter/Inter-ExtraLight.otf",
            "/usr/share/fonts/opentype/inter/Inter-Light.otf",
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/opentype/inter/Inter-Medium.otf",
            "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            "/usr/share/fonts/opentype/inter/Inter-Bold.otf",
            "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        ] {
            if Path::new(path).exists() {
                let _ = font_system.db_mut().load_font_file(path);
            }
        }

        Self {
            font_system,
            cache: SwashCache::new(),
        }
    }

    /// Draw text at a logical top-left position. All sizes are already in
    /// physical pixels; callers multiply logical values by the sheet scale.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        font_size: f32,
        line_height: f32,
        family: &str,
        weight: Weight,
        color: Color,
    ) -> i32 {
        let metrics = Metrics::new(font_size, line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(max_width), None);
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(family)).weight(weight),
            Shaping::Advanced,
            None,
        );

        buffer.draw(&mut self.cache, color, |gx, gy, gw, gh, pixel| {
            for py in 0..gh as i32 {
                for px in 0..gw as i32 {
                    canvas.blend_pixel(x + gx + px, y + gy + py, pixel);
                }
            }
        });

        let lines = buffer.layout_runs().count().max(1);
        (lines as f32 * line_height).ceil() as i32
    }

    /// [`Self::draw`] with weight, tracking and OpenType features from a
    /// design token.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        x: i32,
        y: i32,
        max_width: f32,
        style: TextStyle,
        color: Color,
    ) -> i32 {
        let metrics = Metrics::new(style.font_size, style.line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(max_width), None);
        buffer.set_text(text, &style.attrs(), Shaping::Advanced, None);

        buffer.draw(&mut self.cache, color, |gx, gy, gw, gh, pixel| {
            for py in 0..gh as i32 {
                for px in 0..gw as i32 {
                    canvas.blend_pixel(x + gx + px, y + gy + py, pixel);
                }
            }
        });

        let lines = buffer.layout_runs().count().max(1);
        (lines as f32 * style.line_height).ceil() as i32
    }

    /// Measure the same wrapped text layout as `draw_styled`.
    pub fn measure_wrapped_styled(&mut self, text: &str, style: TextStyle, width: f32) -> i32 {
        let metrics = Metrics::new(style.font_size, style.line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(width), None);
        buffer.set_text(text, &style.attrs(), Shaping::Advanced, None);
        let lines = buffer.layout_runs().count().max(1);
        (lines as f32 * style.line_height).ceil() as i32
    }
}

/// One run of characters inside a terminal row.
pub struct RowSpan<'a> {
    pub text: &'a str,
    pub color: Color,
    pub weight: Weight,
}

impl TextRenderer {
    /// Advance width of one monospace cell, in pixels.
    ///
    /// Uses the font's real advance (which is usually fractional) so terminal
    /// columns line up with glyphs instead of accumulating rounding drift.
    pub fn monospace_advance(&mut self, font_size: f32, family: &str) -> f32 {
        let metrics = Metrics::new(font_size, font_size * 1.2);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(10_000.0), Some(font_size * 2.0));
        buffer.set_wrap(Wrap::None);
        buffer.set_text(
            "M",
            &Attrs::new().family(Family::Name(family)),
            Shaping::Advanced,
            None,
        );

        let mut advance: f32 = 0.0;
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                advance = advance.max(glyph.x + glyph.w);
            }
        }
        if advance > 0.0 {
            advance
        } else {
            font_size * 0.6
        }
    }

    /// Draw one pre-laid-out monospace row (used by the terminal).
    ///
    /// Ligatures are disabled: each character must occupy exactly one cell.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_row(
        &mut self,
        canvas: &mut Canvas,
        spans: &[RowSpan<'_>],
        x: i32,
        y: i32,
        font_size: f32,
        line_height: f32,
        family: &str,
    ) {
        if spans.iter().all(|span| span.text.is_empty()) {
            return;
        }
        let features = row_features();

        let metrics = Metrics::new(font_size, line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(100_000.0), Some(line_height));
        buffer.set_wrap(Wrap::None);
        let default_attrs = Attrs::new()
            .family(Family::Name(family))
            .font_features(features.clone());
        buffer.set_rich_text(
            spans.iter().map(|span| {
                (
                    span.text,
                    Attrs::new()
                        .family(Family::Name(family))
                        .font_features(features.clone())
                        .color(span.color)
                        .weight(span.weight),
                )
            }),
            &default_attrs,
            Shaping::Advanced,
            None,
        );

        buffer.draw(
            &mut self.cache,
            Color::rgb(0xFF, 0xFF, 0xFF),
            |gx, gy, gw, gh, pixel| {
                for py in 0..gh as i32 {
                    for px in 0..gw as i32 {
                        canvas.blend_pixel(x + gx + px, y + gy + py, pixel);
                    }
                }
            },
        );
    }

    /// Measure a row prefix with the same fallback fonts and ligature rules
    /// as `draw_row`. CJK glyphs may advance farther than a Latin cell.
    pub fn measure_row(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        family: &str,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_size, line_height));
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(100_000.0), Some(line_height));
        buffer.set_wrap(Wrap::None);
        buffer.set_text(
            text,
            &Attrs::new()
                .family(Family::Name(family))
                .font_features(row_features()),
            Shaping::Advanced,
            None,
        );
        buffer.layout_runs().next().map_or(0.0, |run| run.line_w)
    }

    /// The shaped width of one line of `text`, in logical pixels.
    ///
    /// Needed whenever a widget has to size itself to its label — a badge's
    /// pill, a button's chip, a right-aligned note. [`Self::rasterize`] cannot
    /// answer this: its bitmap is exactly `max_width` wide (it is a drawing
    /// surface, not a measurement), so a caller that right-aligns by
    /// `bitmap.width` puts every label `max_width` to the left of where it
    /// belongs. That is the defect this exists to remove.
    pub fn measure(&mut self, text: &str, font_size: f32, family: &str) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let metrics = Metrics::new(font_size, font_size * 1.25);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(10_000.0), Some(font_size * 2.0));
        buffer.set_wrap(Wrap::None);
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(family)),
            Shaping::Advanced,
            None,
        );
        let mut width: f32 = 0.0;
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                width = width.max(glyph.x + glyph.w);
            }
        }
        width
    }

    /// [`Self::measure`] with the weight and tracking of a design token.
    pub fn measure_styled(&mut self, text: &str, style: TextStyle) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let metrics = Metrics::new(style.font_size, style.line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(10_000.0), Some(style.line_height * 2.0));
        buffer.set_wrap(Wrap::None);
        buffer.set_text(text, &style.attrs(), Shaping::Advanced, None);
        let mut width: f32 = 0.0;
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                width = width.max(glyph.x + glyph.w);
            }
        }
        width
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
        // The plain entry points accept a non-static family; the styled path
        // is for the shell's fixed token families. When the caller passes a
        // borrowed family, use the attrs directly instead of pretending it is
        // static.
        let width = max_width.ceil().max(1.0) as i32;
        let height = line_height.ceil() as i32 + 4;
        let mut canvas = Canvas::new_transparent(width, height);

        let metrics = Metrics::new(font_size, line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(max_width), Some(height as f32));
        buffer.set_wrap(Wrap::None);
        buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(family)).weight(weight),
            Shaping::Advanced,
            None,
        );

        let color = Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        buffer.draw(&mut self.cache, color, |gx, gy, gw, gh, pixel| {
            for py in 0..gh as i32 {
                for px in 0..gw as i32 {
                    canvas.blend_pixel(gx + px, gy + py, pixel);
                }
            }
        });

        TextBitmap {
            width: width as u32,
            height: height as u32,
            pixels: canvas.into_pixels(),
        }
    }

    /// Rasterize with a full design token.
    pub fn rasterize_styled(
        &mut self,
        text: &str,
        style: TextStyle,
        rgba: [u8; 4],
        max_width: f32,
    ) -> TextBitmap {
        let width = max_width.ceil().max(1.0) as i32;
        let height = style.line_height.ceil() as i32 + 4;
        let mut canvas = Canvas::new_transparent(width, height);

        let metrics = Metrics::new(style.font_size, style.line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(max_width), Some(height as f32));
        buffer.set_wrap(Wrap::None);
        buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
        buffer.set_text(text, &style.attrs(), Shaping::Advanced, None);

        let color = Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        buffer.draw(&mut self.cache, color, |gx, gy, gw, gh, pixel| {
            for py in 0..gh as i32 {
                for px in 0..gw as i32 {
                    canvas.blend_pixel(gx + px, gy + py, pixel);
                }
            }
        });

        TextBitmap {
            width: width as u32,
            height: height as u32,
            pixels: canvas.into_pixels(),
        }
    }

    /// How many visual lines `text` needs at `max_width`, capped at
    /// `max_lines`.
    ///
    /// Shapes with the same metrics, family and word wrapping as
    /// [`Self::rasterize_wrapped`], so a card sized from this count is sized
    /// for the bitmap that will be painted into it.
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
        let metrics = Metrics::new(font_size, line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(max_width.max(1.0)), None);
        buffer.set_wrap(Wrap::Word);
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(family)),
            Shaping::Advanced,
            None,
        );
        buffer.layout_runs().count().clamp(1, max_lines)
    }

    /// Rasterize a paragraph that wraps at word boundaries, into a fixed
    /// `max_lines`-tall bitmap.
    ///
    /// The height is always `max_lines` lines plus the usual 4 px slack even
    /// when the text is shorter, so a caller that measured first and laid out
    /// afterwards does not have to re-shape. Text that does not fit is
    /// ellipsized on its last visible line rather than clipped mid-glyph.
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
        self.rasterize_paragraph(
            text,
            Metrics::new(font_size, line_height),
            Attrs::new().family(Family::Name(family)),
            rgba,
            max_width,
            max_lines,
            Wrap::Word,
        )
        .0
    }

    /// Wrap a styled label and return its visual line count for positioning
    /// adjacent text. Long words can break at glyph boundaries.
    pub fn rasterize_wrapped_styled(
        &mut self,
        text: &str,
        style: TextStyle,
        rgba: [u8; 4],
        max_width: f32,
        max_lines: usize,
    ) -> (TextBitmap, usize) {
        let wrap = if max_lines <= 1 {
            Wrap::None
        } else {
            Wrap::WordOrGlyph
        };
        self.rasterize_paragraph(
            text,
            Metrics::new(style.font_size, style.line_height),
            style.attrs(),
            rgba,
            max_width,
            max_lines,
            wrap,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_paragraph(
        &mut self,
        text: &str,
        metrics: Metrics,
        attrs: Attrs<'_>,
        rgba: [u8; 4],
        max_width: f32,
        max_lines: usize,
        wrap: Wrap,
    ) -> (TextBitmap, usize) {
        let lines = max_lines.max(1);
        let width = max_width.ceil().max(1.0) as i32;
        let height = metrics.line_height.ceil() as i32 * lines as i32 + 4;
        let mut canvas = Canvas::new_transparent(width, height);

        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(max_width.max(1.0)), Some(height as f32));
        buffer.set_wrap(wrap);
        buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(lines)));
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        let visible_lines = buffer.layout_runs().count().clamp(1, lines);

        let color = Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3]);
        buffer.draw(&mut self.cache, color, |gx, gy, gw, gh, pixel| {
            for py in 0..gh as i32 {
                for px in 0..gw as i32 {
                    canvas.blend_pixel(gx + px, gy + py, pixel);
                }
            }
        });

        let bitmap = TextBitmap {
            width: width as u32,
            height: height as u32,
            pixels: canvas.into_pixels(),
        };
        (bitmap, visible_lines)
    }

    /// Shape `text` and report the caret x for every character index.
    ///
    /// Uses the same font, size, width and shaping settings as `rasterize`,
    /// so a caret placed with these offsets lands exactly on the glyphs that
    /// are drawn.
    pub fn measure_input(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        family: &str,
        max_width: f32,
    ) -> InputMetrics {
        let metrics = Metrics::new(font_size, line_height);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(Some(max_width.max(1.0)), Some(line_height.ceil() + 4.0));
        buffer.set_wrap(Wrap::None);
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(family)),
            Shaping::Advanced,
            None,
        );

        let char_count = text.chars().count();
        let mut caret_x = vec![0.0f32; char_count + 1];
        let mut width = 0.0f32;
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let start = text[..glyph.start.min(text.len())].chars().count();
                let end = text[..glyph.end.min(text.len())].chars().count();
                // `glyph.x` is already the offset inside the line.
                let x = glyph.x;
                // Every character covered by the glyph shares its left edge;
                // the caret after the last one sits at its right edge.
                for index in start..=end.min(char_count) {
                    if index < caret_x.len() {
                        caret_x[index] = x;
                    }
                }
                width = width.max(glyph.x + glyph.w);
            }
        }
        // Trailing characters with no glyph (a trailing space, an empty
        // string) keep the previous position; the final caret is the run end.
        for index in 0..caret_x.len() {
            if index > 0 && caret_x[index] == 0.0 {
                caret_x[index] = caret_x[index - 1];
            }
        }
        if caret_x.len() > 1 && width > 0.0 {
            let last = caret_x.len() - 1;
            caret_x[last] = width;
        }
        InputMetrics { width, caret_x }
    }
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

fn row_features() -> FontFeatures {
    let mut features = FontFeatures::new();
    features.disable(FeatureTag::STANDARD_LIGATURES);
    features.disable(FeatureTag::CONTEXTUAL_LIGATURES);
    features.disable(FeatureTag::CONTEXTUAL_ALTERNATES);
    features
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

impl InputRenderer for TextRenderer {
    fn input_metrics(&mut self, text: &str, style: &InputStyle<'_>, width: f32) -> InputMetrics {
        self.measure_input(
            text,
            style.font_size,
            style.line_height,
            style.family,
            width,
        )
    }
    fn input_bitmap(
        &mut self,
        text: &str,
        style: &InputStyle<'_>,
        color: TextColor,
        width: f32,
    ) -> TextBitmap {
        self.rasterize(
            text,
            style.font_size,
            style.line_height,
            style.family,
            color.as_rgba(),
            width,
        )
    }
}

/// Draw a single-line text field into `canvas` at `rect`.
///
/// The field renders into its own canvas and is composited in one go, so text
/// that is scrolled horizontally is clipped to the field instead of painting
/// over the window. The caret is solid while `input` is being edited and
/// blinks otherwise (`TextInput::tick`).
pub fn draw_text_input(
    canvas: &mut Canvas,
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
    canvas: &mut Canvas,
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

    let mut field = Canvas::new_transparent(width, height);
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

    canvas.blend_canvas(&field, x, y);
    x + caret_x
}

/// Render one typography specimen at the given scale.
pub fn render_specimen(scale: f32, dark: bool, output: &Path) -> Result<()> {
    let scale = scale.clamp(0.5, 4.0);
    let palette = if dark { Palette::DARK } else { Palette::LIGHT };
    let width = (SHEET_WIDTH as f32 * scale).round() as i32;
    let height = (SHEET_HEIGHT as f32 * scale).round() as i32;
    let mut canvas = Canvas::new(width, height, palette);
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
    canvas: &mut Canvas,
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

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let [ar, ag, ab, aa] = a.as_rgba();
    let [br, bg, bb, ba] = b.as_rgba();
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color::rgba(mix(ar, br), mix(ag, bg), mix(ab, bb), mix(aa, ba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measuring_a_label_is_independent_of_its_drawing_width() {
        // `rasterize` returns a bitmap exactly `max_width` wide, so a caller
        // that right-aligns by `bitmap.width` is off by the whole drawing
        // surface. `measure` is the real width, and it must not depend on what
        // the caller would have wrapped into.
        let mut renderer = TextRenderer::new();
        let short = renderer.measure("应用", 8.0, "Inter");
        let long = renderer.measure("最近的网络・已连接", 8.0, "Inter");
        assert!(
            short > 0.0,
            "an empty measurement would right-align to the anchor"
        );
        assert!(long > short, "a longer label must measure wider");
        // A CJK glyph is about one em, so two characters at 8 px are near 16.
        assert!(
            (14.0..=20.0).contains(&short),
            "two CJK glyphs measure {short}"
        );
        assert_eq!(renderer.measure("", 8.0, "Inter"), 0.0);
    }

    #[test]
    fn a_styled_weight_is_heavier_than_the_default_body_weight() {
        let mut renderer = TextRenderer::new();
        let base = TextStyle::new(13.0, 18.0, "Inter");
        let body = renderer.rasterize_styled("Aurora 设计", base, [255; 4], 220.0);
        let title =
            renderer.rasterize_styled("Aurora 设计", base.weight(WEIGHT_TITLE), [255; 4], 220.0);
        let ink = |bitmap: &TextBitmap| -> u64 {
            bitmap
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| u64::from(pixel[3]))
                .sum()
        };
        assert!(
            ink(&title) > ink(&body),
            "650 weight must put more ink on the canvas than 400 ({} vs {})",
            ink(&title),
            ink(&body)
        );
    }

    #[test]
    fn tracking_widens_a_styled_label() {
        let mut renderer = TextRenderer::new();
        let style = TextStyle::new(13.0, 18.0, "Inter");
        let tight = renderer.measure_styled("IIII", style);
        let tracked = renderer.measure_styled("IIII", style.tracking(0.2));
        assert!(
            tracked > tight,
            "0.2em tracking must widen the run ({tracked} vs {tight})"
        );
    }

    #[test]
    fn rasterized_title_has_visible_light_pixels() {
        let mut renderer = TextRenderer::new();
        let bitmap = renderer.rasterize(
            "Aurora Test Client",
            13.0,
            18.0,
            "Inter",
            [0xDC, 0xE1, 0xEE, 0xFF],
            280.0,
        );

        let pixels = bitmap.pixels.as_chunks::<4>().0;
        let max_alpha = pixels.iter().map(|pixel| pixel[3]).max().unwrap_or(0);
        let max_red = pixels.iter().map(|pixel| pixel[0]).max().unwrap_or(0);
        println!(
            "title bitmap {}x{} max_alpha={} max_red={}",
            bitmap.width, bitmap.height, max_alpha, max_red
        );
        assert!(max_alpha > 0);
        assert!(max_red > 100, "text RGB should be light, got {max_red}");

        let premultiplied = bitmap.premultiplied_rgba();
        assert_eq!(premultiplied.len(), bitmap.pixels.len());
        for (source, premul) in bitmap
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .zip(premultiplied.as_chunks::<4>().0)
        {
            assert_eq!(source[3], premul[3], "alpha must be preserved");
            for channel in 0..3 {
                let expected = (source[channel] as u32 * source[3] as u32 + 127) / 255;
                assert_eq!(premul[channel] as u32, expected);
            }
        }
        assert!(max_alpha > 0);
        assert!(max_red > 100, "text RGB should be light, got {max_red}");
    }

    #[test]
    fn a_wrapped_body_is_measured_and_painted_at_the_same_height() {
        let mut renderer = TextRenderer::new();
        let body = "aurora-image: 29 components staged, including the compositor and every first-party app";
        let lines = renderer.wrap_lines(body, 8.5, 12.0, "Inter", 220.0, 2);
        assert_eq!(lines, 2, "the long body must be capped at two lines");
        let bitmap = renderer.rasterize_wrapped(
            body,
            8.5,
            12.0,
            "Inter",
            [0xFF, 0xFF, 0xFF, 0xFF],
            220.0,
            2,
        );
        // Two 12 px lines plus the 4 px slack every rasterized bitmap carries.
        assert_eq!(bitmap.height, 28);
        assert_eq!(bitmap.width, 220);
        let max_alpha = bitmap
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[3])
            .max()
            .unwrap_or(0);
        assert!(max_alpha > 0, "the wrapped body painted nothing");
    }

    #[test]
    fn a_short_body_still_occupies_the_reserved_lines() {
        let mut renderer = TextRenderer::new();
        assert_eq!(
            renderer.wrap_lines("Done", 8.5, 12.0, "Inter", 220.0, 2),
            1,
            "a short body is one line, not zero"
        );
        // The bitmap keeps the reserved height so the caller's layout does not
        // depend on how much text happened to arrive.
        let bitmap = renderer.rasterize_wrapped("Done", 8.5, 12.0, "Inter", [0xFF; 4], 220.0, 2);
        assert_eq!(bitmap.height, 28);
        // Zero lines is not a crash; it is simply nothing to draw.
        assert_eq!(renderer.wrap_lines("Done", 8.5, 12.0, "Inter", 220.0, 0), 0);
    }

    #[test]
    fn a_weighted_label_paints_more_ink_than_a_regular_one() {
        // `rasterize_weighted` exists so the toast title can be semibold while
        // every other label keeps using `rasterize`. If the weight were dropped
        // the two bitmaps would be identical, which is what this pins.
        let mut renderer = TextRenderer::new();
        let ink = |bitmap: &TextBitmap| {
            bitmap
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[3] as u32)
                .sum::<u32>()
        };
        let regular = renderer.rasterize("Build finished", 10.0, 13.0, "Inter", [0xFF; 4], 200.0);
        let bold = renderer.rasterize_weighted(
            "Build finished",
            10.0,
            13.0,
            "Inter",
            Weight::SEMIBOLD,
            [0xFF; 4],
            200.0,
        );
        assert!(
            ink(&bold) > ink(&regular),
            "semibold should carry more ink: regular {} bold {}",
            ink(&regular),
            ink(&bold)
        );
    }

    #[test]
    fn a_scaled_blit_shrinks_the_source_and_averages_instead_of_sampling() {
        // A 4x4 source: the left half opaque white, the right half transparent.
        // At 0.5x the destination is 2x2, and each destination pixel covers a
        // 2x2 source block — all four of which are the same colour, so the
        // average is exact. This is the case that must be right for a page
        // background to stay uniform.
        let mut source = Canvas::new_transparent(4, 4);
        for y in 0..4 {
            for x in 0..2 {
                source.blend_pixel(x, y, Color::rgba(255, 255, 255, 255));
            }
        }
        let mut target = Canvas::new_transparent(4, 4);
        target.blend_canvas_scaled(&source, 0, 0, 0.5);
        let pixel = |canvas: &Canvas, x: i32, y: i32| {
            let index = ((y * canvas.width + x) * 4) as usize;
            [
                canvas.pixels[index],
                canvas.pixels[index + 1],
                canvas.pixels[index + 2],
                canvas.pixels[index + 3],
            ]
        };
        assert_eq!(pixel(&target, 0, 0), [255, 255, 255, 255], "white half");
        assert_eq!(pixel(&target, 1, 0)[3], 0, "transparent half");
        // Nothing was drawn outside the scaled rectangle.
        assert_eq!(pixel(&target, 3, 3)[3], 0);

        // A half-covered destination pixel must come out half-transparent, not
        // snap to either side. 0.75x puts a destination pixel over 1.33 source
        // columns, so the middle one straddles the edge.
        let mut target = Canvas::new_transparent(8, 8);
        target.blend_canvas_scaled(&source, 0, 0, 0.75);
        let edge = pixel(&target, 0, 0)[3];
        assert!(edge > 0, "the covered pixel must have ink");
        let last = pixel(&target, 2, 0)[3];
        assert!(
            last < 255,
            "the straddling pixel must be partial, got {last}"
        );
    }

    #[test]
    fn a_scaled_blit_at_one_is_the_plain_blit() {
        // The settings window draws at 1.0 in a large window; that path must
        // not go through the box filter and change any pixel.
        let mut source = Canvas::new_transparent(3, 3);
        source.blend_pixel(1, 1, Color::rgba(40, 110, 255, 200));
        let mut scaled = Canvas::new_transparent(3, 3);
        scaled.blend_canvas_scaled(&source, 0, 0, 1.0);
        let mut plain = Canvas::new_transparent(3, 3);
        plain.blend_canvas(&source, 0, 0);
        assert_eq!(scaled.pixels, plain.pixels);
    }

    #[test]
    fn blended_rgba_is_clipped_and_opaque_pixels_are_copied() {
        let mut canvas = Canvas::new(4, 4, Palette::DARK);
        let before = canvas.pixels.clone();
        // Two opaque red pixels at (1, 1) and (2, 1).
        let source = [
            255, 0, 0, 255, 255, 0, 0, 255, //
            255, 0, 0, 255, 255, 0, 0, 255,
        ];
        canvas.blend_rgba(&source, 2, 2, 1, 1);
        let pixel = |x: i32, y: i32| {
            let index = ((y * 4 + x) * 4) as usize;
            [
                canvas.pixels[index],
                canvas.pixels[index + 1],
                canvas.pixels[index + 2],
                canvas.pixels[index + 3],
            ]
        };
        assert_eq!(pixel(1, 1), [255, 0, 0, 255], "opaque pixels replace");
        assert_eq!(pixel(2, 1), [255, 0, 0, 255], "the second column too");
        assert_eq!(pixel(0, 0), before[0..4], "outside the blit is untouched");
        // Off-canvas coordinates clip instead of panicking.
        canvas.blend_rgba(&source, 2, 2, -1, 3);
        canvas.blend_rgba(&source, 2, 2, 3, 3);
    }

    #[test]
    fn input_metrics_give_a_monotonic_caret_per_character() {
        let mut renderer = TextRenderer::new();
        let metrics = renderer.measure_input("abc", 13.0, 18.0, "Inter", 200.0);
        assert_eq!(
            metrics.caret_x.len(),
            4,
            "one entry per character plus the end"
        );
        assert_eq!(metrics.caret_x[0], 0.0, "the caret starts at the left edge");
        for pair in metrics.caret_x.windows(2) {
            assert!(
                pair[1] >= pair[0],
                "caret positions must not go backwards: {:?}",
                metrics.caret_x
            );
        }
        assert!(metrics.width > 0.0);
        assert!(
            *metrics.caret_x.last().unwrap() >= metrics.width - 0.5,
            "the final caret sits at the end of the run"
        );
    }

    #[test]
    fn input_metrics_of_an_empty_field_are_a_single_position() {
        let mut renderer = TextRenderer::new();
        let metrics = renderer.measure_input("", 13.0, 18.0, "Inter", 200.0);
        assert_eq!(metrics.caret_x, vec![0.0]);
        assert_eq!(metrics.width, 0.0);
    }

    #[test]
    fn a_drawn_text_input_paints_background_text_and_caret() {
        use crate::input::TextInput;
        let mut renderer = TextRenderer::new();
        let mut canvas = Canvas::new_transparent(300, 60);
        let mut input = TextInput::new();
        input.set_text("hello");
        let style = InputStyle {
            font_size: 13.0,
            line_height: 18.0,
            family: "Inter",
            text: TextColor::rgb(0xFF, 0xFF, 0xFF),
            placeholder: TextColor::rgb(0x80, 0x80, 0x80),
            background: TextColor::rgb(0x20, 0x20, 0x20),
            border: TextColor::rgb(0x40, 0x40, 0x40),
            accent: TextColor::rgb(0x40, 0x6E, 0xFF),
            radius: 8.0,
            padding: 10.0,
        };
        draw_text_input(
            &mut canvas,
            &mut renderer,
            &mut input,
            InputRect::new(10, 10, 200, 36),
            &style,
            true,
            "Password",
        );
        let pixels = canvas.into_pixels();
        let lit = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| {
                pixel[3] > 0 && pixel[0] as u32 + pixel[1] as u32 + pixel[2] as u32 > 240
            })
            .count();
        assert!(lit > 40, "the field painted only {lit} lit pixels");
        let accent = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[2] as u32 > 150 && pixel[2] as u32 > pixel[0] as u32 + 40)
            .count();
        assert!(accent > 20, "no accent caret/focus ring ({accent} px)");
    }

    #[test]
    fn scrolled_text_input_keeps_text_inside_the_field() {
        use crate::input::TextInput;
        let mut renderer = TextRenderer::new();
        let mut canvas = Canvas::new_transparent(400, 60);
        let mut input = TextInput::new();
        input.set_text("a very long value that cannot fit in the field");
        let style = InputStyle {
            font_size: 13.0,
            line_height: 18.0,
            family: "Inter",
            text: TextColor::rgb(0xFF, 0xFF, 0xFF),
            placeholder: TextColor::rgb(0x80, 0x80, 0x80),
            background: TextColor::rgb(0x20, 0x20, 0x20),
            border: TextColor::rgb(0x40, 0x40, 0x40),
            accent: TextColor::rgb(0x40, 0x6E, 0xFF),
            radius: 8.0,
            padding: 10.0,
        };
        draw_text_input(
            &mut canvas,
            &mut renderer,
            &mut input,
            InputRect::new(10, 10, 120, 36),
            &style,
            true,
            "",
        );
        {
            let pixels = canvas.into_pixels();
            // Nothing may be painted to the right of the field's 130 px edge.
            let mut outside = 0;
            for y in 0..60 {
                for x in 131..400 {
                    let index = (y * 400 + x) * 4;
                    if pixels[index..index + 4].iter().any(|byte| *byte > 0) {
                        outside += 1;
                    }
                }
            }
            assert_eq!(outside, 0, "text leaked {outside} px outside the field");
            let glyph_pixels = (17..39)
                .flat_map(|y| (22..116).map(move |x| (y * 400 + x) * 4))
                .filter(|&index| pixels[index] > 160 && pixels[index + 1] > 160)
                .count();
            assert!(
                glyph_pixels > 20,
                "the scrolled suffix was clipped before painting"
            );
        }
        assert!(
            input.scroll() > 0.0,
            "a long value must scroll to keep the caret visible"
        );
    }
    #[test]
    fn a_gradient_fill_keeps_the_rounded_edge() {
        let mut canvas = Canvas::new_transparent(40, 40);
        canvas.fill_rounded_rect_with(4.0, 4.0, 32.0, 32.0, 8.0, |_, y| {
            // Top of the rect is opaque red, bottom is opaque blue.
            let t = ((y - 4.0) / 32.0).clamp(0.0, 1.0);
            Color::rgba(255, (255.0 * (1.0 - t)) as u8, (255.0 * t) as u8, 255)
        });

        let pixels = canvas.into_pixels();
        let at = |x: i32, y: i32| {
            let index = ((y * 40 + x) * 4) as usize;
            [
                pixels[index],
                pixels[index + 1],
                pixels[index + 2],
                pixels[index + 3],
            ]
        };

        // Inside the rect: the colour follows y, not x.
        let top = at(20, 8);
        let bottom = at(20, 32);
        assert_eq!(top[3], 255);
        assert_eq!(bottom[3], 255);
        assert!(top[1] > 200, "the top row should still be red: {top:?}");
        assert!(bottom[2] > 200, "the bottom row should be blue: {bottom:?}");

        // The corner outside the 8 px radius stays untouched.
        assert_eq!(at(4, 4)[3], 0, "the rounded corner was filled");
        assert_eq!(at(0, 20)[3], 0, "the fill escaped the rect");
    }
    #[test]
    fn a_rounded_stroke_follows_the_arc_instead_of_squaring_it_off() {
        let mut canvas = Canvas::new_transparent(40, 40);
        canvas.stroke_rounded_rect(4.0, 4.0, 32.0, 32.0, 8.0, Color::rgba(255, 255, 255, 255));
        let pixels = canvas.into_pixels();
        let at = |x: i32, y: i32| {
            let index = ((y * 40 + x) * 4) as usize;
            pixels[index + 3]
        };

        // The middle of each edge is drawn.
        assert!(at(20, 4) > 0, "top edge");
        assert!(at(20, 35) > 0, "bottom edge");
        assert!(at(4, 20) > 0, "left edge");
        assert!(at(35, 20) > 0, "right edge");

        // The straight corner of the bounding box is *outside* the arc, so it
        // must stay empty. This is the difference from `stroke_rect`, which
        // would paint all four corners solid.
        assert_eq!(at(4, 4), 0, "the corner of the bounding box was painted");
        assert_eq!(at(35, 4), 0);
        assert_eq!(at(4, 35), 0);
        assert_eq!(at(35, 35), 0);

        // The interior is not filled: a ring, not a disc.
        assert_eq!(at(20, 20), 0, "the stroke filled the middle");
    }

    #[test]
    fn a_stroke_hugs_its_fill() {
        // With the same geometry the ring must sit on the fill's edge, never
        // outside it: a fill of radius 8 and a ring of radius 8 share the arc.
        let mut filled = Canvas::new_transparent(40, 40);
        filled.fill_rounded_rect(4.0, 4.0, 32.0, 32.0, 8.0, Color::rgba(1, 1, 1, 255));
        let mut ringed = Canvas::new_transparent(40, 40);
        ringed.stroke_rounded_rect(4.0, 4.0, 32.0, 32.0, 8.0, Color::rgba(1, 1, 1, 255));
        let fill = filled.into_pixels();
        let ring = ringed.into_pixels();
        for y in 0..40 {
            for x in 0..40 {
                let index = ((y * 40 + x) * 4) as usize;
                if ring[index + 3] > 0 {
                    assert!(
                        fill[index + 3] > 0,
                        "the ring painted ({x},{y}) outside the fill"
                    );
                }
            }
        }
    }

    #[test]
    fn preedit_underline_only_spans_the_composing_range() {
        struct FixedWidthRenderer;
        impl InputRenderer for FixedWidthRenderer {
            fn input_metrics(
                &mut self,
                text: &str,
                _style: &InputStyle<'_>,
                _width: f32,
            ) -> InputMetrics {
                let count = text.chars().count();
                InputMetrics {
                    width: (count * 10) as f32,
                    caret_x: (0..=count).map(|i| (i * 10) as f32).collect(),
                }
            }
            fn input_bitmap(
                &mut self,
                _text: &str,
                _style: &InputStyle<'_>,
                _color: TextColor,
                width: f32,
            ) -> TextBitmap {
                let w = width.ceil().max(1.0) as u32;
                TextBitmap {
                    width: w,
                    height: 16,
                    pixels: vec![0; (w * 16 * 4) as usize],
                }
            }
        }

        let mut canvas = Canvas::new_transparent(120, 24);
        let mut input = TextInput::new();
        input.set_text("ab你好cd");
        let style = InputStyle {
            font_size: 13.0,
            line_height: 16.0,
            family: "Inter",
            text: Color::rgba(255, 255, 255, 255),
            placeholder: Color::rgba(150, 150, 150, 255),
            background: Color::rgba(0, 0, 0, 0),
            border: Color::rgba(0, 0, 0, 0),
            accent: Color::rgba(32, 200, 140, 255),
            radius: 0.0,
            padding: 4.0,
        };
        draw_text_input_with_preedit(
            &mut canvas,
            &mut FixedWidthRenderer,
            &mut input,
            InputRect::new(0, 0, 120, 24),
            &style,
            false,
            "",
            Some(2..4),
        );
        let pixels = canvas.into_pixels();
        let alpha = |x: usize, y: usize| pixels[(y * 120 + x) * 4 + 3];
        // text_y = (24 - 16)/2 = 4, underline y = 4 + 16 - 1 = 19.
        // Committed prefix "ab" spans x=4..24; preedit "你好" spans x=24..44; suffix "cd" spans x=44..64.
        assert_eq!(alpha(10, 19), 0, "committed prefix must not be underlined");
        assert!(alpha(30, 19) > 200, "preedit range must be underlined");
        assert_eq!(alpha(50, 19), 0, "committed suffix must not be underlined");
    }
}
