//! One Skia backplate, icon and glyph compositor for the entire top bar.
//! The buffer is shared with the shell's hover/press feedback pass.
use super::{Canvas, IconImage, Region, TextColor};
use anyhow::Context;
use aurora_text::TextBitmap;
use skia_safe::{self as sk, AlphaType, ColorType, ImageInfo, Paint, gradient};

pub struct RibbonCanvas<'a> {
    pub target: &'a sk::Canvas,
}

fn color([r, g, b, a]: [u8; 4]) -> sk::Color {
    sk::Color::from_argb(a, r, g, b)
}

pub fn surface(buffer: &mut Canvas) -> anyhow::Result<sk::Borrows<'_, sk::Surface>> {
    let info = ImageInfo::new(
        (buffer.width, buffer.height),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let stride = buffer.width as usize * 4;
    sk::surfaces::wrap_pixels(&info, buffer.pixels_mut(), stride, None)
        .context("wrapping ribbon pixels")
}

/// Convert premultiplied RGBA8888 pixels written by Skia back to the straight
/// alpha representation expected by `Canvas` / `Shell::submit_pixels`.
pub fn unpremultiply(buffer: &mut Canvas) {
    for pixel in buffer.pixels_mut().as_chunks_mut::<4>().0 {
        let a = u32::from(pixel[3]);
        if a > 0 && a < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

impl RibbonCanvas<'_> {
    pub fn fill(&mut self, r: Region, radius: f32, tint: TextColor) {
        self.round(r, radius, Paint::default().set_color(color(tint.as_rgba())));
    }

    fn round(&self, r: Region, radius: f32, paint: &mut Paint) {
        let rect = sk::Rect::from_xywh(r.x as f32, r.y as f32, r.width as f32, r.height as f32);
        self.target
            .draw_round_rect(rect, radius, radius, paint.set_anti_alias(true));
    }

    pub fn outline(&self, r: Region, radius: f32, tint: [u8; 4]) {
        let rect = Region::from_floats(r.x + 0.5, r.y + 0.5, r.width - 1., r.height - 1.);
        self.round(
            rect,
            radius - 0.5,
            Paint::default()
                .set_color(color(tint))
                .set_style(sk::paint::Style::Stroke)
                .set_stroke_width(1.),
        );
    }

    pub fn gradient(&self, r: Region, radius: f32, angle: f32, stops: [[u8; 4]; 2]) {
        // CSS measures angles clockwise from vertical. Project the corners
        // onto the gradient axis so a 120° chip also works with larger text.
        let (dx, cos) = angle.to_radians().sin_cos();
        let dy = -cos;
        let span = (dx.abs() * r.width as f32 + dy.abs() * r.height as f32) * 0.5;
        let cx = (r.x + r.width * 0.5) as f32;
        let cy = (r.y + r.height * 0.5) as f32;
        let ends = (
            (cx - dx * span, cy - dy * span),
            (cx + dx * span, cy + dy * span),
        );
        let colors = stops.map(|c| sk::Color4f::from(color(c)));
        let ramp = gradient::Colors::new_evenly_spaced(&colors, sk::TileMode::Clamp, None);
        let g = gradient::Gradient::new(ramp, gradient::Interpolation::default());
        let shader = gradient::shaders::linear_gradient(ends, &g, None);
        self.round(r, radius, Paint::default().set_shader(shader));
    }

    pub fn icon(&mut self, image: Option<IconImage>, cell: Region, tint: TextColor, size: f32) {
        let Some(image) = image else { return };
        let mask: Vec<_> = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3])
            .collect();
        let info = ImageInfo::new(
            (image.width, image.height),
            ColorType::Alpha8,
            AlphaType::Premul,
            None,
        );
        if let Some(icon) =
            sk::images::raster_from_data(&info, sk::Data::new_copy(&mask), image.width as usize)
        {
            // The theme ships 16px PNGs. Preserve fractional CSS sizes
            // (.tb-tool 13px, .tray 13.5px) when sampling the mask.
            let x = cell.x as f32 + (cell.width as f32 - size) * 0.5;
            let y = cell.y as f32 + (cell.height as f32 - size) * 0.5;
            let dst = sk::Rect::from_xywh(x, y, size, size);
            self.target.draw_image_rect_with_sampling_options(
                icon,
                None,
                dst,
                sk::FilterMode::Linear,
                Paint::default()
                    .set_anti_alias(true)
                    .set_color(color(tint.as_rgba())),
            );
        }
    }

    pub fn blend_bitmap(&mut self, bitmap: &TextBitmap, x: i32, y: i32) {
        let info = ImageInfo::new(
            (bitmap.width as i32, bitmap.height as i32),
            ColorType::RGBA8888,
            AlphaType::Unpremul,
            None,
        );
        if let Some(image) = sk::images::raster_from_data(
            &info,
            sk::Data::new_copy(&bitmap.pixels),
            bitmap.width as usize * 4,
        ) {
            self.target.draw_image(image, (x as f32, y as f32), None);
        }
    }

    /// Draw a full-colour RGBA8888 icon (e.g. a third-party SNI `IconPixmap`)
    /// centred inside `cell` at `size`×`size` with rounded corners (`radius`).
    pub fn color_icon(&mut self, image: &IconImage, cell: Region, size: f32, radius: f32) {
        let info = ImageInfo::new(
            (image.width, image.height),
            ColorType::RGBA8888,
            AlphaType::Unpremul,
            None,
        );
        let Some(raster) = sk::images::raster_from_data(
            &info,
            sk::Data::new_copy(&image.pixels),
            image.width as usize * 4,
        ) else {
            return;
        };
        let x = cell.x as f32 + (cell.width as f32 - size) * 0.5;
        let y = cell.y as f32 + (cell.height as f32 - size) * 0.5;
        let dst = sk::Rect::from_xywh(x, y, size, size);
        let rrect = sk::RRect::new_rect_xy(dst, radius, radius);
        self.target.save();
        self.target.clip_rrect(rrect, sk::ClipOp::Intersect, true);
        self.target.draw_image_rect_with_sampling_options(
            raster,
            None,
            dst,
            sk::FilterMode::Linear,
            Paint::default().set_anti_alias(true),
        );
        self.target.restore();
    }
}
