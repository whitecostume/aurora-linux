//! CPU-backed Skia render target for SHM clients and compositor textures.
//! Keep snapshots premultiplied until crossing a straight-RGBA boundary.
use crate::{Palette, Rect, TextBitmap, lerp_color, shrink_region};
use anyhow::{Context, Result};
use skia_safe::{
    self as sk, AlphaType, ColorType, ImageInfo, Paint, RRect, Rect as Bounds, images, surfaces,
};
use std::{cell::RefCell, path::Path};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Color([u8; 4]);
impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([r, g, b, a])
    }
    pub const fn as_rgba(self) -> [u8; 4] {
        self.0
    }
    pub const fn r(self) -> u8 {
        self.0[0]
    }
    pub const fn g(self) -> u8 {
        self.0[1]
    }
    pub const fn b(self) -> u8 {
        self.0[2]
    }
    pub const fn a(self) -> u8 {
        self.0[3]
    }
    fn paint(self) -> Paint {
        let mut paint = Paint::default();
        paint.set_color(sk::Color::from_argb(self.a(), self.r(), self.g(), self.b()));
        paint
    }
}

pub struct RasterSurface {
    pub width: i32,
    pub height: i32,
    // Skia may flush pending draws even for a read-only image snapshot.
    surface: RefCell<sk::Surface>,
}
fn info(w: i32, h: i32, alpha: AlphaType) -> ImageInfo {
    ImageInfo::new((w, h), ColorType::RGBA8888, alpha, None)
}
impl Clone for RasterSurface {
    fn clone(&self) -> Self {
        let mut dst = Self::new_transparent(self.width, self.height);
        dst.draw_surface(self, 0, 0);
        dst
    }
}
impl RasterSurface {
    pub fn new_transparent(width: i32, height: i32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let target = surfaces::raster(&info(width, height, AlphaType::Premul), None, None)
            .expect("valid surface dimensions");
        Self {
            width,
            height,
            surface: RefCell::new(target),
        }
    }
    pub fn new(width: i32, height: i32, palette: Palette) -> Self {
        let mut target = Self::new_transparent(width, height);
        for y in 0..height {
            target.fill_rect(
                0,
                y,
                width,
                1,
                lerp_color(
                    palette.background_top,
                    palette.background_bottom,
                    y as f32 / (height - 1).max(1) as f32,
                ),
            );
        }
        target
    }
    pub fn skia(&mut self) -> &sk::Canvas {
        self.surface.get_mut().canvas()
    }
    pub(crate) fn rgba(&self) -> Vec<u8> {
        let dst = info(self.width, self.height, AlphaType::Unpremul);
        let mut pixels = vec![0; dst.compute_min_byte_size()];
        assert!(self.surface.borrow_mut().read_pixels(
            &dst,
            &mut pixels,
            dst.min_row_bytes(),
            (0, 0)
        ));
        pixels
    }
    /// SHM uses tightly packed little-endian ARGB8888. Keep premultiplied
    /// colour throughout, including fractional glyph coverage.
    pub fn write_argb8888(&self, pixels: &mut [u8]) -> Result<()> {
        let dst = ImageInfo::new(
            (self.width, self.height),
            ColorType::BGRA8888,
            AlphaType::Premul,
            None,
        );
        anyhow::ensure!(
            pixels.len() >= dst.compute_min_byte_size()
                && self
                    .surface
                    .borrow_mut()
                    .read_pixels(&dst, pixels, dst.min_row_bytes(), (0, 0)),
            "invalid ARGB8888 destination"
        );
        Ok(())
    }

    /// Clear reused slots before letterboxing a page or fading the lock screen.
    pub fn composite_argb8888(
        &self,
        pixels: &mut [u8],
        size: (i32, i32),
        origin: (i32, i32),
        scale: f32,
        opacity: f32,
        background: Color,
    ) -> Result<()> {
        anyhow::ensure!(
            size.0 > 0 && size.1 > 0 && scale.is_finite() && scale > 0.,
            "invalid SHM geometry"
        );
        let info = ImageInfo::new(size, ColorType::BGRA8888, AlphaType::Premul, None);
        anyhow::ensure!(
            pixels.len() >= info.compute_min_byte_size(),
            "short SHM buffer"
        );
        let mut target = surfaces::wrap_pixels(&info, pixels, info.min_row_bytes(), None)
            .context("wrapping ARGB8888 destination")?;
        let canvas = target.canvas();
        let [r, g, b, a] = background.as_rgba();
        canvas.clear(sk::Color::from_argb(a, r, g, b));
        let mut paint = Paint::default();
        paint.set_alpha_f(opacity.clamp(0., 1.));
        let dst = Bounds::from_xywh(
            origin.0 as f32,
            origin.1 as f32,
            self.width as f32 * scale,
            self.height as f32 * scale,
        );
        canvas.draw_image_rect_with_sampling_options(
            self.surface.borrow_mut().image_snapshot(),
            None,
            dst,
            sk::FilterMode::Linear,
            &paint,
        );
        Ok(())
    }

    pub fn into_pixels(self) -> Vec<u8> {
        self.rgba()
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        image::save_buffer(
            path,
            &self.rgba(),
            self.width as u32,
            self.height as u32,
            image::ColorType::Rgba8,
        )
        .with_context(|| format!("writing {}", path.display()))
    }
    pub fn shrink_region(&mut self, rect: Rect, scale: f32) {
        let target = self.surface.get_mut();
        let mut map = target.peek_pixels().expect("raster pixels");
        shrink_region(
            map.bytes_mut().expect("RGBA pixels"),
            self.width,
            self.height,
            rect,
            scale,
        );
    }
    pub fn blend_bitmap(&mut self, b: &TextBitmap, x: i32, y: i32) {
        self.blend_rgba(&b.pixels, b.width, b.height, x, y)
    }
    pub fn blend_rgba(&mut self, pixels: &[u8], width: u32, height: u32, x: i32, y: i32) {
        self.blend_rgba_scaled(pixels, (width, height), (x, y), (width, height));
    }

    pub fn blend_rgba_scaled(
        &mut self,
        pixels: &[u8],
        (width, height): (u32, u32),
        (x, y): (i32, i32),
        (dw, dh): (u32, u32),
    ) {
        if dw == 0
            || dh == 0
            || width == 0
            || height == 0
            || width as u64 * height as u64 > (pixels.len() / 4) as u64
        {
            return;
        }
        let src = info(width as i32, height as i32, AlphaType::Unpremul);
        if let Some(image) =
            images::raster_from_data(&src, sk::Data::new_copy(pixels), src.min_row_bytes())
        {
            if (width, height) == (dw, dh) {
                self.skia().draw_image(image, (x as f32, y as f32), None);
            } else {
                let dst = Bounds::from_xywh(x as f32, y as f32, dw as f32, dh as f32);
                self.skia().draw_image_rect_with_sampling_options(
                    image,
                    None,
                    dst,
                    sk::FilterMode::Linear,
                    &Paint::default(),
                );
            }
        }
    }
    pub fn draw_surface(&mut self, source: &Self, x: i32, y: i32) {
        let image = source.surface.borrow_mut().image_snapshot();
        self.skia().draw_image(image, (x as f32, y as f32), None);
    }
    pub fn draw_surface_scaled(&mut self, source: &Self, x: i32, y: i32, scale: f32) {
        if scale == 1. {
            return self.draw_surface(source, x, y);
        }
        let scale = scale.clamp(0.05, 8.);
        let dst = Bounds::from_xywh(
            x as f32,
            y as f32,
            source.width as f32 * scale,
            source.height as f32 * scale,
        );
        let image = source.surface.borrow_mut().image_snapshot();
        self.skia().draw_image_rect_with_sampling_options(
            image,
            None,
            dst,
            sk::FilterMode::Linear,
            &Paint::default(),
        );
    }
    pub fn blend_pixel(&mut self, x: i32, y: i32, color: Color) {
        self.fill_rect(x, y, 1, 1, color)
    }
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        if w > 0 && h > 0 {
            self.skia().draw_rect(
                Bounds::from_xywh(x as f32, y as f32, w as f32, h as f32),
                &color.paint(),
            );
        }
    }
    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        self.stroke_rounded_rect(x as f32, y as f32, w as f32, h as f32, 0., color);
    }
    pub fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
        if w <= 0. || h <= 0. {
            return;
        }
        self.skia().draw_round_rect(
            Bounds::from_xywh(x, y, w, h),
            r,
            r,
            color.paint().set_anti_alias(true),
        );
    }
    pub fn stroke_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
        if w <= 1. || h <= 1. {
            return self.fill_rounded_rect(x, y, w, h, r, color);
        }
        let radius = (r - 0.5).max(0.);
        self.skia().draw_round_rect(
            Bounds::from_xywh(x + 0.5, y + 0.5, w - 1., h - 1.),
            radius,
            radius,
            color
                .paint()
                .set_anti_alias(true)
                .set_style(sk::paint::Style::Stroke)
                .set_stroke_width(1.),
        );
    }
    pub fn fill_rounded_rect_with<F: Fn(f32, f32) -> Color>(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        color_at: F,
    ) {
        let (left, top) = ((x.floor() as i32).max(0), (y.floor() as i32).max(0));
        let (right, bottom) = (
            ((x + w).ceil() as i32).min(self.width),
            ((y + h).ceil() as i32).min(self.height),
        );
        if left >= right || top >= bottom {
            return;
        }
        let mut tile = Vec::with_capacity((right - left) as usize * (bottom - top) as usize * 4);
        for row in top..bottom {
            for col in left..right {
                tile.extend_from_slice(&color_at(col as f32 + 0.5, row as f32 + 0.5).as_rgba());
            }
        }
        self.skia().save();
        self.skia().clip_rrect(
            RRect::new_rect_xy(Bounds::from_xywh(x, y, w, h), r, r),
            None,
            true,
        );
        self.blend_rgba(
            &tile,
            (right - left) as u32,
            (bottom - top) as u32,
            left,
            top,
        );
        self.skia().restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shm_is_premultiplied_bgra_and_never_writes_past_the_frame() {
        let mut page = RasterSurface::new_transparent(1, 1);
        page.fill_rect(0, 0, 1, 1, Color::rgba(255, 0, 0, 128));
        let mut output = [11; 8];
        assert!(page.write_argb8888(&mut output[..3]).is_err());
        page.write_argb8888(&mut output).unwrap();
        assert_eq!(output, [0, 0, 128, 128, 11, 11, 11, 11]);
        page.composite_argb8888(
            &mut output,
            (2, 1),
            (1, 0),
            1.,
            0.5,
            Color::rgba(0, 0, 0, 0),
        )
        .unwrap();
        assert_eq!(output, [0, 0, 0, 0, 0, 0, 64, 64]);
    }
}
