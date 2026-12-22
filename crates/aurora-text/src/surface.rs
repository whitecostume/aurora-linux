//! CPU-backed Skia render target for SHM clients and compositor textures.
//! Keep snapshots premultiplied until crossing a straight-RGBA boundary.
use crate::{Palette, Rect, TextBitmap};
use anyhow::{Context, Result};
use skia_safe::{
    self as sk, AlphaType, ColorType, ImageInfo, Paint, RRect, Rect as Bounds, gradient, images,
    surfaces,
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
    fn sk_color(self) -> sk::Color {
        sk::Color::from_argb(self.a(), self.r(), self.g(), self.b())
    }
    fn paint(self) -> Paint {
        let mut paint = Paint::default();
        paint.set_color(self.sk_color());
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
        // Anchor the stops on pixel centres so the end rows use the exact tokens.
        let colors = [palette.background_top, palette.background_bottom]
            .map(|c| sk::Color4f::from(c.sk_color()));
        let ramp = gradient::Colors::new_evenly_spaced(&colors, sk::TileMode::Clamp, None);
        let gradient = gradient::Gradient::new(ramp, gradient::Interpolation::default());
        let ends = ((0., 0.5), (0., target.height.max(2) as f32 - 0.5));
        let shader = gradient::shaders::linear_gradient(ends, &gradient, None);
        let bounds = Bounds::from_xywh(0., 0., target.width as f32, target.height as f32);
        target
            .skia()
            .draw_rect(bounds, palette.background_top.paint().set_shader(shader));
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
        canvas.clear(background.sk_color());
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
        shrink_surface(self.surface.get_mut(), self.width, self.height, rect, scale);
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
    /// The PNG supplies coverage only. Skia applies both tint and opacity.
    pub fn blend_mask(
        &mut self,
        alpha: &[u8],
        (w, h): (i32, i32),
        (x, y): (i32, i32),
        tint: Color,
    ) {
        if w <= 0 || h <= 0 || w as usize * h as usize > alpha.len() {
            return;
        }
        let src = ImageInfo::new((w, h), ColorType::Alpha8, AlphaType::Premul, None);
        if let Some(image) =
            images::raster_from_data(&src, sk::Data::new_copy(alpha), src.min_row_bytes())
        {
            self.skia()
                .draw_image(image, (x as f32, y as f32), Some(&tint.paint()));
        }
    }

    pub fn stroke_path(&mut self, points: &[(f32, f32)], closed: bool, width: f32, tint: Color) {
        let points: Vec<_> = points.iter().copied().map(sk::Point::from).collect();
        let path = sk::Path::polygon(&points, closed, None, None);
        let mut paint = tint.paint();
        paint
            .set_anti_alias(true)
            .set_style(sk::paint::Style::Stroke)
            .set_stroke_width(width)
            .set_stroke_cap(sk::paint::Cap::Round)
            .set_stroke_join(sk::paint::Join::Round);
        self.skia().draw_path(&path, &paint);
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
    pub fn with_rounded_clip(&mut self, rect: Rect, radius: f32, draw: impl FnOnce(&mut Self)) {
        let bounds = Bounds::from_xywh(rect.x, rect.y, rect.width, rect.height);
        let saved = self.skia().save();
        self.skia()
            .clip_rrect(RRect::new_rect_xy(bounds, radius, radius), None, true);
        draw(self);
        self.skia().restore_to_count(saved);
    }

    /// x_weight is the horizontal share of the colour change across the box.
    pub fn fill_linear_gradient<const N: usize>(
        &mut self,
        rect: Rect,
        radius: f32,
        x_weight: f32,
        stops: [(f32, Color); N],
    ) {
        if rect.width <= 0. || rect.height <= 0. || N < 2 {
            return;
        }
        let colors = stops.map(|(_, c)| sk::Color4f::from(c.sk_color()));
        let positions = stops.map(|(p, _)| p);
        let ramp = gradient::Colors::new(&colors, Some(&positions), sk::TileMode::Clamp, None);
        let gradient = gradient::Gradient::new(ramp, gradient::Interpolation::default());
        // Skia projects onto an axis. Invert its squared length so the bottom
        // right is at stop 1 even for a wide, shallow preview.
        let gx = x_weight / rect.width;
        let gy = (1. - x_weight) / rect.height;
        let scale = 1. / (gx * gx + gy * gy);
        let ends = ((rect.x, rect.y), (rect.x + gx * scale, rect.y + gy * scale));
        let shader = gradient::shaders::linear_gradient(ends, &gradient, None);
        self.skia().draw_round_rect(
            Bounds::from_xywh(rect.x, rect.y, rect.width, rect.height),
            radius,
            radius,
            Paint::default().set_anti_alias(true).set_shader(shader),
        );
    }

    /// CSS ellipse centre and radii as fractions of the border box.
    pub fn fill_radial_gradient(
        &mut self,
        rect: Rect,
        radius: f32,
        center: (f32, f32),
        radii: (f32, f32),
        colors: [Color; 2],
    ) {
        if rect.width <= 0. || rect.height <= 0. || radii.0 <= 0. || radii.1 <= 0. {
            return;
        }
        let colors = colors.map(|c| sk::Color4f::from(c.sk_color()));
        let ramp = gradient::Colors::new_evenly_spaced(&colors, sk::TileMode::Clamp, None);
        let gradient = gradient::Gradient::new(ramp, gradient::Interpolation::default());
        let shader = gradient::shaders::radial_gradient(((0., 0.), 1.), &gradient, None);
        self.with_rounded_clip(rect, radius, |target| {
            target
                .skia()
                .translate((
                    rect.x + rect.width * center.0,
                    rect.y + rect.height * center.1,
                ))
                .scale((rect.width * radii.0, rect.height * radii.1))
                .draw_paint(Paint::default().set_shader(shader));
        });
    }
}

/// Press feedback for premultiplied Wayland ARGB8888 buffers.
pub fn shrink_region(pixels: &mut [u8], width: i32, height: i32, rect: Rect, scale: f32) {
    if width <= 0 || height <= 0 || !(0. < scale && scale < 1.) {
        return;
    }
    let dst = ImageInfo::new(
        (width, height),
        ColorType::BGRA8888,
        AlphaType::Premul,
        None,
    );
    if let Some(mut target) = surfaces::wrap_pixels(&dst, pixels, dst.min_row_bytes(), None) {
        shrink_surface(&mut target, width, height, rect, scale);
    }
}

fn shrink_surface(target: &mut sk::Surface, width: i32, height: i32, rect: Rect, scale: f32) {
    if !(0. < scale && scale < 1.) {
        return;
    }
    let x = (rect.x.round() as i32).clamp(0, width);
    let y = (rect.y.round() as i32).clamp(0, height);
    let w = (rect.right().round() as i32).clamp(0, width) - x;
    let h = (rect.bottom().round() as i32).clamp(0, height) - y;
    if w <= 1 || h <= 1 {
        return;
    }
    let Some(image) = target.image_snapshot_with_bounds(sk::IRect::from_xywh(x, y, w, h)) else {
        return;
    };
    let canvas = target.canvas();
    let mut paint = Paint::default();
    // Replace, rather than blend, because both the backdrop and the control
    // already include their final alpha. Never sample a neighbouring control.
    paint.set_blend_mode(sk::BlendMode::Src);
    for (sx, left, right) in [(0, 0, w / 2), (w - 1, w / 2, w)] {
        for (sy, top, bottom) in [(0, 0, h / 2), (h - 1, h / 2, h)] {
            let src = Bounds::from_xywh(sx as f32, sy as f32, 1., 1.);
            let dst = Bounds::from_xywh(
                (x + left) as f32,
                (y + top) as f32,
                (right - left) as f32,
                (bottom - top) as f32,
            );
            canvas.draw_image_rect(
                &image,
                Some((&src, sk::canvas::SrcRectConstraint::Strict)),
                dst,
                &paint,
            );
        }
    }
    let (dw, dh) = (w as f32 * scale, h as f32 * scale);
    let dst = Bounds::from_xywh(
        x as f32 + (w as f32 - dw) * 0.5,
        y as f32 + (h as f32 - dh) * 0.5,
        dw,
        dh,
    );
    canvas.draw_image_rect_with_sampling_options(
        image,
        None,
        dst,
        sk::FilterMode::Linear,
        paint.set_anti_alias(true),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn press_clips_to_the_frame_and_replaces_premultiplied_pixels() {
        let mut pixels = [7, 12, 31, 64].repeat(10 * 9);
        pixels[4 * 44..4 * 45].copy_from_slice(&[0, 0, 128, 128]);
        for row in pixels.as_chunks_mut::<40>().0 {
            row[36..].copy_from_slice(&[88, 0, 0, 255]);
        }
        shrink_region(&mut pixels, 10, 9, Rect::new(-1., -1., 10., 10.), 0.5);
        assert_eq!(&pixels[4 * 44..4 * 45], &[0, 0, 128, 128]);
        for row in pixels.as_chunks::<40>().0 {
            assert_eq!(&row[..4], &[7, 12, 31, 64]);
            assert_eq!(&row[32..36], &[7, 12, 31, 64]);
            assert_eq!(&row[36..], &[88, 0, 0, 255]);
        }
    }

    #[test]
    fn gradient_weights_are_independent_of_aspect_ratio() {
        let mut page = RasterSurface::new_transparent(101, 11);
        let black = Color::rgb(0, 0, 0);
        let white = Color::rgb(255, 255, 255);
        page.fill_linear_gradient(
            Rect::new(0., 0., 101., 11.),
            0.,
            0.5,
            [(0., black), (0.5, white), (1., black)],
        );
        let pixels = page.into_pixels();
        let red = |x: usize, y: usize| pixels[4 * (101 * y + x)];
        assert_eq!(red(50, 5), 255);
        assert!(red(0, 10) > 240 && red(100, 0) > 240);
        assert!(red(0, 0) < 15 && red(100, 10) < 15);
    }

    #[test]
    fn radial_gradient_restores_clip_and_transform() {
        let mut page = RasterSurface::new_transparent(32, 20);
        page.fill_radial_gradient(
            Rect::new(2., 2., 25., 15.),
            6.,
            (0.5, 0.5),
            (0.4, 0.4),
            [Color::rgb(255, 0, 0), Color::rgb(0, 0, 255)],
        );
        page.fill_rect(31, 19, 1, 1, Color::rgb(0, 255, 0));
        let pixels = page.into_pixels();
        let pixel = |x: usize, y: usize| {
            let i = 4 * (32 * y + x);
            &pixels[i..i + 4]
        };
        assert_eq!(pixel(2, 2), [0; 4]);
        assert_eq!(pixel(14, 9), [255, 0, 0, 255]);
        assert_eq!(pixel(14, 16), [0, 0, 255, 255]);
        assert_eq!(pixel(31, 19), [0, 255, 0, 255]);
    }

    #[test]
    fn gradient_reaches_both_endpoints() {
        for h in [1, 2, 37] {
            let pixels = RasterSurface::new(1, h, Palette::DARK).into_pixels();
            let bottom = if h == 1 {
                Palette::DARK.background_top
            } else {
                Palette::DARK.background_bottom
            };
            assert_eq!(pixels[..4], Palette::DARK.background_top.as_rgba());
            assert_eq!(pixels[pixels.len() - 4..], bottom.as_rgba());
        }
    }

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
