//! CPU replay into a caller-owned, little-endian wl_shm ARGB8888 buffer, plus
//! cached offscreen snapshot compositing for smooth surface transitions.

use super::{Image, Rect, ResolvedFill, Snapshot, TextAlign, merge};
use skia_safe::{
    AlphaType, Color, Color4f, ColorType, Data, FilterMode, Image as SkImage, ImageInfo, Paint,
    QuickReject, RRect, Rect as SkRect, TileMode, canvas::SaveLayerRec, gradient, images, paint,
    surfaces,
};

pub struct RasterTarget<'a> {
    pub pixels: &'a mut [u8],
    pub width: i32,
    pub height: i32,
    pub stride: usize,
    /// wp_fractional_scale_v1 units (120 = 1x).
    pub scale_120: u32,
}

fn sk_rect(r: Rect) -> SkRect {
    SkRect::new(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
}

fn sk_color([r, g, b, a]: [u8; 4]) -> Color {
    Color::from_argb(a, r, g, b)
}

impl RasterTarget<'_> {
    /// Supply the snapshot last painted into this exact buffer. Use None
    /// on first use, after resizing or changing scale, or for unknown age.
    /// Returns damage_buffer rectangles in physical pixels.
    pub fn paint(
        &mut self,
        scene: &Snapshot,
        previous: Option<&Snapshot>,
    ) -> Result<Vec<Rect>, &'static str> {
        self.paint_with_text(scene, previous, None)
    }

    pub fn paint_with_text(
        &mut self,
        scene: &Snapshot,
        previous: Option<&Snapshot>,
        fonts: Option<&aurora_text::TextRenderer>,
    ) -> Result<Vec<Rect>, &'static str> {
        if self.width <= 0
            || self.height <= 0
            || self.scale_120 == 0
            || !self.stride.is_multiple_of(4)
            || self.stride / 4 < self.width as usize
            || self
                .stride
                .checked_mul(self.height as usize)
                .is_none_or(|n| n > self.pixels.len())
        {
            return Err("invalid buffer dimensions, stride or scale");
        }

        let damage = self.damage(scene, previous);
        if damage.is_empty() {
            return Ok(damage);
        }
        let info = ImageInfo::new(
            (self.width, self.height),
            ColorType::BGRA8888,
            AlphaType::Premul,
            None,
        );
        let mut surface = surfaces::wrap_pixels(&info, self.pixels, self.stride, None)
            .ok_or("Skia rejected the pixel buffer")?;
        replay(
            surface.canvas(),
            scene,
            fonts,
            self.scale_120 as f32 / 120.,
            &damage,
        )?;
        Ok(damage)
    }

    /// For wl_surface.damage_buffer pass the last submitted snapshot, even
    /// when the slot selected for repaint was last used several frames ago.
    pub fn damage(&self, scene: &Snapshot, previous: Option<&Snapshot>) -> Vec<Rect> {
        let full = Rect::new(0, 0, self.width, self.height);
        let scale = self.scale_120 as f32 / 120.0;
        if let Some(old) = previous {
            let mut regions = Vec::new();
            for logical in scene.damage_since(old) {
                let down = |v: i32| (v as f32 * scale).floor() as i32;
                let up = |v: i32| (v as f32 * scale).ceil() as i32;
                let physical = Rect::new(
                    down(logical.left),
                    down(logical.top),
                    up(logical.right),
                    up(logical.bottom),
                );
                if let Some(r) = physical.intersect(full) {
                    merge(&mut regions, r);
                }
            }
            regions
        } else {
            vec![full]
        }
    }
}

/// Rasterize an entire snapshot into an immutable premultiplied RGBA8888 Skia
/// image so surface-level open/close transitions can composite it cleanly
/// without re-shaping text or nearest-neighbour resampling on every frame.
pub fn snapshot_image(
    scene: &Snapshot,
    fonts: Option<&aurora_text::TextRenderer>,
    width: i32,
    height: i32,
    scale: f32,
) -> Result<SkImage, &'static str> {
    if width <= 0 || height <= 0 || scale <= 0.0 {
        return Err("invalid snapshot surface dimensions or scale");
    }
    let info = ImageInfo::new(
        (width, height),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let mut surface =
        surfaces::raster(&info, None, None).ok_or("failed to allocate offscreen Skia surface")?;
    replay(
        surface.canvas(),
        scene,
        fonts,
        scale,
        &[Rect::new(0, 0, width, height)],
    )?;
    Ok(surface.image_snapshot())
}

/// Composite a stationary scrim and a transformed cached content snapshot into
/// a caller-owned `wl_shm` little-endian ARGB8888 (Skia `BGRA8888`) buffer.
#[allow(clippy::too_many_arguments)]
pub fn composite_transformed_argb8888(
    pixels: &mut [u8],
    width: i32,
    height: i32,
    stride: usize,
    scrim_rgba: [u8; 4],
    content: &SkImage,
    scale: f32,
    dx: f32,
    dy: f32,
    opacity: f32,
) -> Result<(), &'static str> {
    if width <= 0
        || height <= 0
        || !stride.is_multiple_of(4)
        || stride / 4 < width as usize
        || stride
            .checked_mul(height as usize)
            .is_none_or(|n| n > pixels.len())
    {
        return Err("invalid destination ARGB8888 buffer");
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let info = ImageInfo::new(
        (width, height),
        ColorType::BGRA8888,
        AlphaType::Premul,
        None,
    );
    let mut surface = surfaces::wrap_pixels(&info, pixels, stride, None)
        .ok_or("Skia rejected destination ARGB8888 buffer")?;
    let canvas = surface.canvas();
    let scrim_alpha = (scrim_rgba[3] as f32 * opacity).round() as u8;
    canvas.clear(Color::from_argb(
        scrim_alpha,
        scrim_rgba[0],
        scrim_rgba[1],
        scrim_rgba[2],
    ));
    if opacity > 0.0 {
        canvas.save();
        canvas.translate((dx, dy));
        canvas.scale((scale, scale));
        let mut paint = Paint::default();
        paint.set_alpha_f(opacity);
        let dst = SkRect::from_xywh(0.0, 0.0, width as f32, height as f32);
        canvas.draw_image_rect_with_sampling_options(
            content,
            None,
            dst,
            FilterMode::Linear,
            &paint,
        );
        canvas.restore();
    }
    Ok(())
}

/// Both Ganesh and raster use the same logical drawing commands. The clip
/// is installed in buffer pixels before applying the fractional scale.
pub fn replay(
    canvas: &skia_safe::Canvas,
    scene: &Snapshot,
    fonts: Option<&aurora_text::TextRenderer>,
    scale: f32,
    damage: &[Rect],
) -> Result<(), &'static str> {
    let mut paint = Paint::default();
    for &region in damage {
        canvas.save();
        canvas.clip_rect(sk_rect(region), None, false);
        canvas.clear(Color::TRANSPARENT);
        canvas.scale((scale, scale));
        let result = scene
            .0
            .as_ref()
            .map(|root| draw(canvas, root, fonts, &mut paint, scale));
        canvas.restore();
        result.transpose()?;
    }
    Ok(())
}

fn build_linear_gradient(
    bounds: SkRect,
    angle_deg: f32,
    stops: &[super::GradientStop],
) -> Option<skia_safe::Shader> {
    if stops.len() < 2 {
        return None;
    }
    // CSS angles run clockwise from vertical (0deg = upward, 135deg = SE).
    let (dx, cos) = angle_deg.to_radians().sin_cos();
    let dy = -cos;
    let span = (dx.abs() * bounds.width() + dy.abs() * bounds.height()) * 0.5;
    let cx = bounds.center_x();
    let cy = bounds.center_y();
    let ends = (
        (cx - dx * span, cy - dy * span),
        (cx + dx * span, cy + dy * span),
    );
    let colors: Vec<Color4f> = stops
        .iter()
        .map(|s| Color4f::from(sk_color(s.color)))
        .collect();
    let positions: Vec<f32> = stops.iter().map(|s| s.offset).collect();
    let ramp = gradient::Colors::new(&colors, Some(&positions), TileMode::Clamp, None);
    let g = gradient::Gradient::new(ramp, gradient::Interpolation::default());
    gradient::shaders::linear_gradient(ends, &g, None)
}

fn draw(
    canvas: &skia_safe::Canvas,
    item: &super::Item,
    fonts: Option<&aurora_text::TextRenderer>,
    paint: &mut Paint,
    scale: f32,
) -> Result<(), &'static str> {
    if item.opacity <= 0.0 {
        return Ok(());
    }
    let bounds = sk_rect(item.bounds);
    let visible = sk_rect(item.visible);
    let has_transform = item.transform.is_some();
    if let Some(t) = item.transform {
        let (px, py) = t.pivot_in(item.bounds);
        canvas.save();
        canvas.translate((px + t.translate_x, py + t.translate_y));
        if t.rotation_deg != 0.0 {
            canvas.rotate(t.rotation_deg, None);
        }
        if t.scale_x != 1.0 || t.scale_y != 1.0 {
            canvas.scale((t.scale_x, t.scale_y));
        }
        canvas.translate((-px, -py));
    }
    if canvas.quick_reject(&visible) {
        if has_transform {
            canvas.restore();
        }
        return Ok(());
    }
    let use_layer = item.opacity < 1.0;
    if use_layer {
        let mut layer_paint = Paint::default();
        layer_paint.set_alpha_f(item.opacity);
        let rec = SaveLayerRec::default().bounds(&visible).paint(&layer_paint);
        canvas.save_layer(&rec);
    }

    if let Some(fill) = &item.fill {
        paint.set_style(paint::Style::Fill);
        paint.set_shader(None);
        match fill {
            ResolvedFill::Solid(rgba) => {
                paint.set_color(sk_color(*rgba));
                if item.radius > 0.0 {
                    paint.set_anti_alias(true);
                    canvas.save();
                    canvas.clip_rect(visible, None, false);
                    canvas.draw_round_rect(bounds, item.radius, item.radius, paint);
                    canvas.restore();
                } else {
                    paint.set_anti_alias(false);
                    canvas.draw_rect(visible, paint);
                }
            }
            ResolvedFill::LinearGradient { angle_deg, stops } => {
                if let Some(shader) = build_linear_gradient(bounds, *angle_deg, stops) {
                    paint.set_color(Color::WHITE);
                    paint.set_shader(shader);
                    paint.set_anti_alias(item.radius > 0.0);
                    canvas.save();
                    canvas.clip_rect(visible, None, false);
                    if item.radius > 0.0 {
                        canvas.draw_round_rect(bounds, item.radius, item.radius, paint);
                    } else {
                        canvas.draw_rect(visible, paint);
                    }
                    canvas.restore();
                    paint.set_shader(None);
                }
            }
            ResolvedFill::RadialGradient {
                center,
                radii,
                stops,
            } => {
                if !stops.is_empty() {
                    let cx = bounds.left + bounds.width() * center.0;
                    let cy = bounds.top + bounds.height() * center.1;
                    let r = (bounds.width() * radii.0)
                        .max(bounds.height() * radii.1)
                        .max(1.0);
                    let colors: Vec<Color4f> = stops
                        .iter()
                        .map(|s| Color4f::from(sk_color(s.color)))
                        .collect();
                    let positions: Vec<f32> = stops.iter().map(|s| s.offset).collect();
                    let ramp =
                        gradient::Colors::new(&colors, Some(&positions), TileMode::Clamp, None);
                    let g = gradient::Gradient::new(ramp, gradient::Interpolation::default());
                    if let Some(shader) =
                        gradient::shaders::radial_gradient(((cx, cy), r), &g, None)
                    {
                        paint.set_color(Color::WHITE);
                        paint.set_shader(shader);
                        paint.set_anti_alias(item.radius > 0.0);
                        canvas.save();
                        canvas.clip_rect(visible, None, false);
                        if item.radius > 0.0 {
                            canvas.draw_round_rect(bounds, item.radius, item.radius, paint);
                        } else {
                            canvas.draw_rect(visible, paint);
                        }
                        canvas.restore();
                        paint.set_shader(None);
                    }
                }
            }
        }
    }

    if let Some(image) = &item.image {
        canvas.save();
        if item.radius > 0.0 {
            canvas.clip_rrect(
                RRect::new_rect_xy(bounds, item.radius, item.radius),
                None,
                true,
            );
        }
        canvas.clip_rect(visible, None, false);
        match image {
            Image::Rgba {
                width,
                height,
                pixels,
            } if *width > 0 && *height > 0 => {
                let info = ImageInfo::new(
                    (*width as i32, *height as i32),
                    ColorType::RGBA8888,
                    AlphaType::Unpremul,
                    None,
                );
                if let Some(img) =
                    images::raster_from_data(&info, Data::new_copy(pixels), *width as usize * 4)
                {
                    let mut img_paint = Paint::default();
                    img_paint.set_anti_alias(true);
                    canvas.draw_image_rect_with_sampling_options(
                        img,
                        None,
                        bounds,
                        FilterMode::Linear,
                        &img_paint,
                    );
                }
            }
            Image::AlphaMask {
                width,
                height,
                alpha,
                tint,
            } if *width > 0 && *height > 0 => {
                let info = ImageInfo::new(
                    (*width as i32, *height as i32),
                    ColorType::Alpha8,
                    AlphaType::Premul,
                    None,
                );
                if let Some(mask) =
                    images::raster_from_data(&info, Data::new_copy(alpha), *width as usize)
                {
                    let mut mask_paint = Paint::default();
                    mask_paint.set_anti_alias(true);
                    mask_paint.set_color(sk_color(*tint));
                    canvas.draw_image_rect_with_sampling_options(
                        mask,
                        None,
                        bounds,
                        FilterMode::Linear,
                        &mask_paint,
                    );
                }
            }
            _ => {}
        }
        canvas.restore();
    }

    if let Some(stroke) = item.stroke
        && stroke.width > 0.0
    {
        let inset = stroke.width * 0.5;
        let stroke_rect = SkRect::from_xywh(
            bounds.left + inset,
            bounds.top + inset,
            (bounds.width() - stroke.width).max(0.0),
            (bounds.height() - stroke.width).max(0.0),
        );
        let stroke_radius = (item.radius - inset).max(0.0);
        let mut sp = Paint::default();
        sp.set_anti_alias(true);
        sp.set_style(paint::Style::Stroke);
        sp.set_stroke_width(stroke.width);
        if stroke.dashed {
            let segment = 3. * stroke.width;
            sp.set_path_effect(skia_safe::PathEffect::dash(&[segment, segment], 0.));
        }
        sp.set_color(sk_color(stroke.color));
        canvas.save();
        canvas.clip_rect(visible, None, false);
        if stroke_radius > 0.0 {
            canvas.draw_round_rect(stroke_rect, stroke_radius, stroke_radius, &sp);
        } else {
            canvas.draw_rect(stroke_rect, &sp);
        }
        canvas.restore();
    }

    if let Some(vp) = &item.path
        && vp.points.len() >= 2
        && vp.width > 0.0
    {
        let mut builder = skia_safe::PathBuilder::new();
        builder.move_to((bounds.left + vp.points[0].0, bounds.top + vp.points[0].1));
        for &(px, py) in &vp.points[1..] {
            builder.line_to((bounds.left + px, bounds.top + py));
        }
        if vp.closed {
            builder.close();
        }
        let path = builder.detach();
        let mut pp = Paint::default();
        pp.set_anti_alias(true);
        pp.set_style(paint::Style::Stroke);
        pp.set_stroke_width(vp.width);
        pp.set_stroke_cap(paint::Cap::Round);
        pp.set_stroke_join(paint::Join::Round);
        pp.set_color(sk_color(vp.color));
        canvas.save();
        canvas.clip_rect(visible, None, false);
        canvas.draw_path(&path, &pp);
        canvas.restore();
    }

    if let Some((label, color)) = &item.label {
        let fonts = fonts.ok_or("label requires an explicit font collection")?;
        let paragraph = fonts.layout_at_scale(
            &label.text,
            label.style,
            *color,
            label.paragraph_width(bounds.width()),
            label.max_lines,
            scale,
        );
        let box_w = bounds.width() * scale;
        let run_w = paragraph.longest_line().min(box_w);
        let x = match label.align {
            TextAlign::Left => bounds.left * scale,
            TextAlign::Center => bounds.left * scale + ((box_w - run_w) * 0.5).max(0.0),
            TextAlign::Right => bounds.right * scale - run_w,
        };
        let y = if label.vertical_center {
            bounds.top * scale + ((bounds.height() - label.style.line_height) * 0.5 * scale)
        } else {
            bounds.top * scale
        };
        canvas.save();
        canvas.clip_rect(visible, None, false);
        canvas.scale((scale.recip(), scale.recip()));
        paragraph.paint(canvas, (x, y));
        canvas.restore();
    }

    if item.clip_children {
        canvas.save();
        if item.radius > 0.0 {
            canvas.clip_rrect(
                RRect::new_rect_xy(bounds, item.radius, item.radius),
                None,
                true,
            );
        } else {
            canvas.clip_rect(bounds, None, false);
        }
    }
    let mut child_err = None;
    for child in item.children.iter().flatten() {
        if let Err(err) = draw(canvas, child, fonts, paint, scale) {
            child_err = Some(err);
            break;
        }
    }
    if item.clip_children {
        canvas.restore();
    }
    if use_layer {
        canvas.restore();
    }
    if has_transform {
        canvas.restore();
    }
    if let Some(err) = child_err {
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fill, GradientStop, Node, Stroke};
    use aurora_common::{settings::Settings, theme::Theme};
    use std::sync::Arc;

    #[test]
    fn fractional_partial_replay_matches_full_with_stride_and_alpha() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::new(0, 0, 16, 16));
        root.fill = Some(Fill::Surface);
        let mut child = Node::new(1, Rect::new(1, 1, 4, 4));
        child.fill = Some(Fill::AccentSoft);
        root.children.push(child);
        let before = root.snapshot(&theme);
        root.children[0].bounds = Rect::new(3, 3, 7, 7);
        let after = root.snapshot(&theme);
        for scale_120 in [120, 150, 180, 240] {
            let mut pixels = vec![0x55; 132 * 32];
            let mut expected = pixels.clone();
            let mut target = RasterTarget {
                pixels: &mut pixels,
                width: 32,
                height: 32,
                stride: 132,
                scale_120,
            };
            target.paint(&before, None).unwrap();
            let damage = target.paint(&after, Some(&before)).unwrap();
            if scale_120 == 150 {
                assert_eq!(damage, [Rect::new(1, 1, 9, 9)]);
            }
            assert!(target.paint(&after, Some(&after)).unwrap().is_empty());
            RasterTarget {
                pixels: &mut expected,
                ..target
            }
            .paint(&after, None)
            .unwrap();
            assert_eq!(pixels, expected);
            assert!(
                pixels
                    .as_chunks::<132>()
                    .0
                    .iter()
                    .all(|row| row[128..] == [0x55; 4])
            );
        }
    }

    #[test]
    fn validates_buffer_and_writes_bgra_without_touching_clean_pixels() {
        let theme = Theme::from(&Settings::default());
        let mut node = Node::new(1, Rect::new(0, 0, 1, 1));
        let empty = node.snapshot(&theme);
        node.fill = Some(Fill::Accent);
        let mut target = RasterTarget {
            pixels: &mut [99; 8],
            width: 2,
            height: 1,
            stride: 4,
            scale_120: 120,
        };
        assert!(target.paint(&empty, None).is_err());
        target.stride = 8;
        target.paint(&node.snapshot(&theme), Some(&empty)).unwrap();
        let [r, g, b, a] = theme.accent;
        assert_eq!(target.pixels, &[b, g, r, a, 99, 99, 99, 99]);
    }

    #[test]
    fn rounded_gradient_stroke_mask_and_snapshot_composite_render_cleanly() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 64, 64));
        let mut orb = Node::new(1, Rect::xywh(8, 8, 48, 48));
        orb.radius = 12.0;
        orb.fill = Some(Fill::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop::new(0.0, [0x40, 0x6E, 0xFF, 255]),
                GradientStop::new(0.55, [0x8B, 0x5C, 0xF6, 255]),
                GradientStop::new(1.0, [0x22, 0xC5, 0x8A, 255]),
            ],
        });
        orb.stroke = Some(Stroke::new([255, 255, 255, 255], 1.0));
        let mut mask = Node::new(2, Rect::xywh(16, 16, 16, 16));
        mask.image = Some(Image::AlphaMask {
            width: 4,
            height: 4,
            alpha: Arc::from(vec![255u8; 16]),
            tint: [255, 255, 255, 255],
        });
        orb.children.push(mask);
        root.children.push(orb);

        let snap = root.snapshot(&theme);
        let img = snapshot_image(&snap, None, 64, 64, 1.0).unwrap();
        let mut dst = vec![0u8; 64 * 64 * 4];
        composite_transformed_argb8888(
            &mut dst,
            64,
            64,
            64 * 4,
            [2, 5, 6, 200],
            &img,
            0.995,
            0.16,
            4.0,
            0.5,
        )
        .unwrap();
        // Outside orb corner has faded scrim (~100 alpha); center has bright mask.
        let corner_a = dst[(2 * 64 + 2) * 4 + 3];
        let center_r = dst[(36 * 64 + 32) * 4 + 2];
        assert!((90..=110).contains(&corner_a), "corner_a={corner_a}");
        assert!(center_r > 100, "center_r={center_r}");
    }

    #[test]
    fn transformed_offscreen_node_slides_in_and_paints_pixels() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::xywh(0, 0, 64, 64));
        let mut card = Node::new(1, Rect::xywh(-20, 10, 20, 20))
            .with_transform(crate::NodeTransform::translate(35.0, 0.0));
        card.fill = Some(Fill::Solid([0x40, 0x6E, 0xFF, 255]));
        root.children.push(card);

        let snap = root.snapshot(&theme);
        let mut pixels = vec![0u8; 64 * 64 * 4];
        let mut target = RasterTarget {
            pixels: &mut pixels,
            width: 64,
            height: 64,
            stride: 64 * 4,
            scale_120: 120,
        };
        target.paint(&snap, None).unwrap();
        // Translated from x=-20..0 by +35 -> visible at x=15..35, y=10..30.
        let hit = &pixels[(20 * 64 + 25) * 4..][..4];
        assert_eq!(hit, &[0xFF, 0x6E, 0x40, 0xFF]); // little-endian ARGB8888 (BGRA)
        let miss = &pixels[(20 * 64 + 5) * 4..][..4];
        assert_eq!(miss, &[0, 0, 0, 0]);
    }
}
