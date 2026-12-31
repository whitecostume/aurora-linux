use super::*;
use crate::{Fill, Node, Scene};
use aurora_common::{settings::Settings, theme::Theme};

#[test]
fn triple_buffered_partial_redraw_matches_full_and_handles_scale_switch() {
    let theme = Theme::from(&Settings::default());
    let mut root = Node::new(0, Rect::xywh(0, 0, 120, 80));
    root.fill = Some(Fill::Surface);
    let mut badge = Node::new(1, Rect::xywh(4, 10, 20, 20));
    badge.fill = Some(Fill::Accent);
    root.children.push(badge);
    let mut scene = Scene::new(root, theme);
    let mut ring = ShmRing::new(3);

    for scale_120 in [120, 150, 180, 240] {
        for step in 0..6 {
            let x = 4 + step * 14;
            scene
                .edit(&[0], |n| n.bounds = Rect::xywh(x, 10, 20, 20))
                .unwrap();
            let snap = scene.snapshot();
            let (report, pixels) = ring.paint(&snap, None, 120, 80, scale_120).unwrap();
            assert!(report.presented);
            if step == 0 {
                assert!(report.full_repaint);
            } else if step >= 3 {
                assert!(!report.full_repaint);
                assert!(report.damage_rects.iter().all(|r| r.width() < report.width));
            }
            let mut expected = vec![0u8; (report.width * report.height * 4) as usize];
            RasterTarget {
                pixels: &mut expected,
                width: report.width,
                height: report.height,
                stride: report.width as usize * 4,
                scale_120,
            }
            .paint(&snap, None)
            .unwrap();
            assert_eq!(
                pixels,
                expected.as_slice(),
                "mismatch at scale {scale_120} step {step}"
            );
        }
        // Identical stationary submission produces zero commit.
        let snap = scene.snapshot();
        let (idle, _) = ring.paint(&snap, None, 120, 80, scale_120).unwrap();
        assert!(!idle.presented);
        assert!(idle.damage_rects.is_empty());
    }
}
