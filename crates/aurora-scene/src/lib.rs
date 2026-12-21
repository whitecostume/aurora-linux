//! Retained client geometry and immutable render snapshots.
//! Coordinates are logical pixels until the backend chooses a buffer scale.

use aurora_common::theme::Theme;
use serde::Serialize;

#[cfg(feature = "skia")]
pub mod raster;

/// Half-open bounds. Empty or inverted boxes clip the whole subtree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    fn translated(self, x: i32, y: i32) -> Self {
        Self::new(
            self.left.saturating_add(x),
            self.top.saturating_add(y),
            self.right.saturating_add(x),
            self.bottom.saturating_add(y),
        )
    }

    fn intersect(self, other: Self) -> Option<Self> {
        let r = Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (r.left < r.right && r.top < r.bottom).then_some(r)
    }

    fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Fill {
    Surface,
    Accent,
    AccentSoft,
}

impl Fill {
    fn resolve(self, theme: &Theme) -> [u8; 4] {
        match self {
            Self::Surface => theme.surface,
            Self::Accent => theme.accent,
            Self::AccentSoft => theme.accent_soft,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Semantics {
    pub role: String,
    pub label: String,
    pub disabled: bool,
}

pub struct Node {
    pub id: u64,
    /// Relative to the parent's original origin, even when partially clipped.
    pub bounds: Rect,
    pub fill: Option<Fill>,
    pub interactive: bool,
    pub semantics: Option<Semantics>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn new(id: u64, bounds: Rect) -> Self {
        Self {
            id,
            bounds,
            fill: None,
            interactive: false,
            semantics: None,
            children: Vec::new(),
        }
    }

    pub fn snapshot(&self, theme: &Theme) -> Snapshot {
        let mut items = Vec::new();
        self.record(theme, (0, 0), self.bounds, &mut items);
        Snapshot { items }
    }

    fn record(&self, theme: &Theme, origin: (i32, i32), clip: Rect, items: &mut Vec<Item>) {
        let bounds = self.bounds.translated(origin.0, origin.1);
        let Some(visible) = bounds.intersect(clip) else {
            return;
        };
        items.push(Item {
            id: self.id,
            bounds,
            visible,
            color: self.fill.map(|fill| fill.resolve(theme)),
            interactive: self.interactive && !self.semantics.as_ref().is_some_and(|s| s.disabled),
            semantics: self.semantics.clone(),
        });
        for child in &self.children {
            child.record(theme, (bounds.left, bounds.top), visible, items);
        }
    }
}

#[derive(Serialize)]
struct Item {
    id: u64,
    bounds: Rect,
    visible: Rect,
    color: Option<[u8; 4]>,
    interactive: bool,
    semantics: Option<Semantics>,
}

pub struct Snapshot {
    items: Vec<Item>,
}

impl Snapshot {
    pub fn layout_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.items)
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        self.items
            .iter()
            .rev()
            .find(|i| i.interactive && i.visible.contains(x, y))
            .map(|i| i.id)
    }

    /// Compare in paint order so a z-order change also dirties the overlap.
    /// A moved or removed primitive must uncover the previous background.
    pub fn damage_since(&self, previous: &Self) -> Vec<Rect> {
        let mut damage = Vec::new();
        let paint = |item: &Item| item.color.map(|color| (item.visible, color));
        for i in 0..self.items.len().max(previous.items.len()) {
            let old = previous.items.get(i).and_then(paint);
            let new = self.items.get(i).and_then(paint);
            if old != new {
                for (bounds, _) in old.into_iter().chain(new) {
                    merge(&mut damage, bounds);
                }
            }
        }
        damage
    }
}

// Restart after expanding a box: its union may now intersect an earlier box.
fn merge(regions: &mut Vec<Rect>, mut rect: Rect) {
    while let Some(i) = regions.iter().position(|r| r.intersect(rect).is_some()) {
        let other = regions.swap_remove(i);
        rect = Rect::new(
            rect.left.min(other.left),
            rect.top.min(other.top),
            rect.right.max(other.right),
            rect.bottom.max(other.bottom),
        );
    }
    regions.push(rect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_common::settings::Settings;

    #[test]
    fn clipped_parent_preserves_child_origin_and_frontmost_hit() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(1, Rect::new(10, 20, 100, 100));
        root.interactive = true;
        let mut parent = Node::new(2, Rect::new(-10, 0, 30, 30));
        let mut child = Node::new(3, Rect::new(5, 5, 20, 50));
        child.interactive = true;
        parent.children.push(child);
        root.children.push(parent);
        let snapshot = root.snapshot(&theme);
        let layout: serde_json::Value =
            serde_json::from_str(&snapshot.layout_json().unwrap()).unwrap();
        assert_eq!(layout[2]["bounds"]["left"], 5);
        assert_eq!(layout[2]["visible"]["left"], 10);
        assert_eq!(snapshot.hit_test(9, 25), None);
        assert_eq!(snapshot.hit_test(10, 25), Some(3));
        assert_eq!(snapshot.hit_test(20, 25), Some(1));
        assert_eq!(snapshot.hit_test(10, 50), Some(1));
        root.children[0].children[0].semantics = Some(Semantics {
            role: "button".into(),
            label: "Test".into(),
            disabled: true,
        });
        let disabled = root.snapshot(&theme);
        assert_eq!(disabled.hit_test(10, 25), Some(1));
        assert!(disabled.damage_since(&snapshot).is_empty());
    }

    #[test]
    fn moved_and_removed_nodes_damage_both_extents() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(1, Rect::new(0, 0, 10, 10));
        root.fill = Some(Fill::Surface);
        let a = root.snapshot(&theme);
        root.bounds = Rect::new(5, 5, 15, 15);
        let b = root.snapshot(&theme);
        assert_eq!(b.damage_since(&a), [Rect::new(0, 0, 15, 15)]);
        root.bounds = Rect::new(20, 5, 30, 15);
        assert_eq!(root.snapshot(&theme).damage_since(&b).len(), 2);
        root.fill = None;
        assert_eq!(
            root.snapshot(&theme).damage_since(&b),
            [Rect::new(5, 5, 15, 15)]
        );
    }
}
