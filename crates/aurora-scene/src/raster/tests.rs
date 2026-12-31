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
