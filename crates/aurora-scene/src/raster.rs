//! CPU replay into a caller-owned, little-endian wl_shm ARGB8888 buffer.

use super::{Rect, Snapshot, merge, text::SkiaTextRenderer};
use skia_safe::QuickReject;
use skia_safe::{AlphaType, Color, ColorType, ImageInfo, Paint, Rect as SkRect, surfaces};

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
        fonts: Option<&SkiaTextRenderer>,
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

/// Both Ganesh and raster use the same logical drawing commands. The clip
/// is installed in buffer pixels before applying the fractional scale.
pub fn replay(
    canvas: &skia_safe::Canvas,
    scene: &Snapshot,
    fonts: Option<&SkiaTextRenderer>,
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

fn draw(
    canvas: &skia_safe::Canvas,
    item: &super::Item,
    fonts: Option<&SkiaTextRenderer>,
    paint: &mut Paint,
    scale: f32,
) -> Result<(), &'static str> {
    let visible = sk_rect(item.visible);
    if canvas.quick_reject(&visible) {
        return Ok(());
    }
    if let Some([r, g, b, a]) = item.color {
        paint.set_color(Color::from_argb(a, r, g, b));
        canvas.draw_rect(visible, paint);
    }
    if let Some((label, color)) = &item.label {
        let fonts = fonts.ok_or("label requires an explicit font collection")?;
        let bounds = sk_rect(item.bounds);
        let paragraph = fonts.layout_at_scale(
            &label.text,
            label.style,
            *color,
            bounds.width(),
            false,
            scale,
        );
        canvas.save();
        canvas.clip_rect(visible, None, false);
        canvas.scale((scale.recip(), scale.recip()));
        paragraph.paint(canvas, (bounds.left * scale, bounds.top * scale));
        canvas.restore();
    }
    for child in item.children.iter().flatten() {
        draw(canvas, child, fonts, paint, scale)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fill, Node};
    use aurora_common::{settings::Settings, theme::Theme};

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
}
