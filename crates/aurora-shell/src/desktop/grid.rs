//! Grid tracks come from desktop-v2.css .desk-file and desktop-v2.js point().
//! Persist cells measured from the chosen edge, never output coordinates.
use super::*;
use aurora_ui::flex::{Element as E, LayoutAlignItems, LayoutJustify, layout_to_scene};
use std::collections::BTreeSet;

pub(super) type Cell = [u32; 2];

#[derive(Default)]
pub(super) struct Grid {
    pub slots: BTreeMap<Cell, Rect>,
    pub order: Vec<Cell>,
    pub bounds: [i32; 4],
}

impl Grid {
    pub fn new((width, height): (i32, i32), settings: &Settings, left: bool) -> Self {
        let area = WorkArea::with_dock(0, 0, 0, width, height, Some(&settings.dock));
        let scale = settings.text_size.factor();
        let (w, h) = (104. * scale, 80. + 32. * scale);
        let cols = ((area.width as f32 - 32. + 12.) / (w + 12.)).floor() as u32;
        let rows = ((area.height as f32 - 32. + 8.) / (h + 8.)).floor() as u32;
        let mut order = Vec::new();
        let mut tracks = E::row()
            .size(width as f32, height as f32)
            .padding(
                (area.y + 16) as f32,
                (width - area.x - area.width + 16) as f32,
                (height - area.y - area.height + 16) as f32,
                (area.x + 16) as f32,
            )
            .justify_content(if left {
                LayoutJustify::START
            } else {
                LayoutJustify::END
            })
            .align_items(LayoutAlignItems::START)
            .gap(12.);
        for n in 0..cols {
            let col = if left { n } else { cols - 1 - n };
            let mut column = E::column().gap(8.).w(w);
            for row in 0..rows {
                column = column.child(E::box_().size(w, h).name(format!("{col}.{row}")));
                order.push([n, row]);
            }
            tracks = tracks.child(column);
        }
        let layout = layout_to_scene(tracks, width, height, None);
        let slots = order
            .iter()
            .map(|&[col, row]| ([col, row], layout.rect(&format!("{col}.{row}")).unwrap()))
            .collect();
        let bounds = [
            area.x + 16,
            area.y + 16,
            area.x + area.width - 16,
            area.y + area.height - 16,
        ];
        Self {
            slots,
            order,
            bounds,
        }
    }

    /// Reserve all valid user choices first. Reflow only the displaced icons,
    /// leaving the saved arrangement intact when a display temporarily shrinks.
    pub fn assign(&self, entries: &[Entry], layout: &DesktopLayout) -> BTreeMap<usize, Cell> {
        let mut taken = BTreeSet::new();
        let mut assigned = BTreeMap::new();
        for (i, e) in entries.iter().enumerate() {
            if let Some(&cell) = layout.cells.get(&e.key)
                && self.slots.contains_key(&cell)
                && taken.insert(cell)
            {
                assigned.insert(i, cell);
            }
        }
        let mut vacant = self.order.iter().filter(|c| !taken.contains(*c));
        for i in 0..entries.len() {
            if let std::collections::btree_map::Entry::Vacant(e) = assigned.entry(i)
                && let Some(cell) = vacant.next()
            {
                e.insert(*cell);
            }
        }
        assigned
    }

    pub fn nearest_vacant(
        &self,
        at: (i32, i32),
        occupied: impl Iterator<Item = Cell>,
    ) -> Option<Cell> {
        let taken: BTreeSet<_> = occupied.collect();
        self.order
            .iter()
            .copied()
            .filter(|c| !taken.contains(c))
            .min_by_key(|c| {
                let r = self.slots[c];
                let x = i64::from(r.left + r.width() / 2) - i64::from(at.0);
                let y = i64::from(r.top + r.height() / 2) - i64::from(at.1);
                x * x + y * y
            })
    }

    /// Resolve the entire group before changing a single saved cell.
    pub fn destination(
        &self,
        cells: &BTreeMap<usize, Cell>,
        selected: &BTreeSet<usize>,
        anchor: usize,
        delta: (i32, i32),
    ) -> Option<BTreeMap<usize, Cell>> {
        let start = *cells.get(&anchor)?;
        let origin = self.slots[&start];
        let busy: BTreeSet<_> = cells
            .iter()
            .filter(|(i, _)| !selected.contains(i))
            .map(|(_, c)| *c)
            .collect();
        let mut candidates = self.order.clone();
        candidates.sort_by_key(|cell| {
            let r = self.slots[cell];
            let x = i64::from(r.left - origin.left - delta.0);
            let y = i64::from(r.top - origin.top - delta.1);
            x * x + y * y
        });
        for candidate in candidates {
            let mut targets = BTreeMap::new();
            for i in selected {
                let old = cells.get(i)?;
                let next = [
                    old[0].wrapping_add(candidate[0]).wrapping_sub(start[0]),
                    old[1].wrapping_add(candidate[1]).wrapping_sub(start[1]),
                ];
                if !self.slots.contains_key(&next) || busy.contains(&next) {
                    break;
                }
                targets.insert(*i, next);
            }
            if targets.len() == selected.len() {
                return Some(targets);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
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
}
