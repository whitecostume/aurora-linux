use super::*;
use aurora_common::settings::{DockPosition, TextSize};
#[test]
fn desktop_tracks_match_studio_and_avoid_every_dock_edge() {
    let mut settings = Settings {
        text_size: TextSize::Normal,
        ..Default::default()
    };
    let grid = Grid::new((1440, 900), &settings, false);
    assert_eq!(grid.slots[&[0, 0]], Rect::xywh(1320, 48, 104, 112));
    assert_eq!(grid.slots[&[1, 6]], Rect::xywh(1204, 768, 104, 112));
    assert_eq!(grid.order[7], [1, 0]);
    for edge in [
        DockPosition::Left,
        DockPosition::Right,
        DockPosition::Bottom,
    ] {
        settings.dock.position = edge;
        for size in [80, 100, 120] {
            settings.dock.size = size;
            for (w, h) in [(800, 600), (1280, 800), (1440, 900)] {
                let area = WorkArea::with_dock(0, 0, 0, w, h, Some(&settings.dock));
                for left in [false, true] {
                    let grid = Grid::new((w, h), &settings, left);
                    assert!(!grid.slots.is_empty());
                    for r in grid.slots.values() {
                        assert!(r.left >= area.x + 16 && r.top >= area.y + 16);
                        assert!(
                            r.right <= area.x + area.width - 16
                                && r.bottom <= area.y + area.height - 16
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn desktop_group_drag_keeps_offsets_and_avoids_occupied_cells() {
    let grid = Grid::new(
        (1440, 900),
        &Settings {
            text_size: TextSize::Normal,
            ..Default::default()
        },
        false,
    );
    let cells = BTreeMap::from([(0, [0, 0]), (1, [0, 1]), (2, [1, 1])]);
    let selected = BTreeSet::from([0, 1]);
    assert_eq!(
        grid.nearest_vacant((1256, 204), cells.values().copied()),
        Some([1, 0])
    );
    assert_eq!(
        grid.nearest_vacant((1256, 204), grid.order.iter().copied()),
        None
    );
    let result = grid.destination(&cells, &selected, 0, (-118, 0)).unwrap();
    assert_eq!(result[&0], [2, 0]);
    assert_eq!(result[&1], [2, 1]);
}
