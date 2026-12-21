//! Retained client geometry and immutable render snapshots.
//! Coordinates are logical pixels until the backend chooses a buffer scale.

use aurora_common::theme::Theme;
use serde::Serialize;
use std::sync::Arc;
#[cfg(feature = "skia")]
pub mod text;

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

#[cfg(feature = "skia")]
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub style: aurora_text::TextStyle,
}

pub struct Node {
    #[cfg(feature = "skia")]
    pub label: Option<Label>,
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
            #[cfg(feature = "skia")]
            label: None,
            bounds,
            fill: None,
            interactive: false,
            semantics: None,
            children: Vec::new(),
        }
    }

    pub fn snapshot(&self, theme: &Theme) -> Snapshot {
        Snapshot(self.record(theme, (0, 0), self.bounds))
    }

    fn record(&self, theme: &Theme, origin: (i32, i32), clip: Rect) -> Branch {
        let bounds = self.bounds.translated(origin.0, origin.1);
        let visible = bounds.intersect(clip)?;
        Some(Arc::new(Item {
            id: self.id,
            bounds,
            visible,
            interactive: self.interactive && !self.semantics.as_ref().is_some_and(|s| s.disabled),
            semantics: self.semantics.clone(),
            color: self.fill.map(|fill| fill.resolve(theme)),
            #[cfg(feature = "skia")]
            label: self.label.clone().map(|l| (l, theme.text)),
            children: self
                .children
                .iter()
                .map(|child| child.record(theme, (bounds.left, bounds.top), visible))
                .collect(),
        }))
    }
}

// Keep empty slots for fully clipped children so edit paths remain stable.
type Branch = Option<Arc<Item>>;

#[derive(Clone, Serialize)]
struct Item {
    id: u64,
    bounds: Rect,
    visible: Rect,
    color: Option<[u8; 4]>,
    interactive: bool,
    semantics: Option<Semantics>,
    #[cfg(feature = "skia")]
    #[serde(skip)]
    label: Option<(Label, [u8; 4])>,
    #[serde(skip)]
    children: Vec<Branch>,
}

impl Item {
    fn visit<'a>(&'a self, f: &mut impl FnMut(&'a Self)) {
        f(self);
        for child in self.children.iter().flatten() {
            child.visit(f);
        }
    }
    fn hit(&self, x: i32, y: i32) -> Option<u64> {
        if !self.visible.contains(x, y) {
            return None;
        }
        self.children
            .iter()
            .rev()
            .flatten()
            .find_map(|i| i.hit(x, y))
            .or_else(|| self.interactive.then_some(self.id))
    }
}

#[derive(Clone)]
pub struct Snapshot(Branch);

impl Snapshot {
    pub fn layout_json(&self) -> serde_json::Result<String> {
        let mut items = Vec::new();
        if let Some(root) = &self.0 {
            root.visit(&mut |i| items.push(i));
        }
        serde_json::to_string(&items)
    }
    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        self.0.as_ref()?.hit(x, y)
    }

    pub fn damage_since(&self, previous: &Self) -> Vec<Rect> {
        let mut damage = Vec::new();
        compare(&self.0, &previous.0, &mut damage);
        damage
    }
}

fn compare(a: &Branch, b: &Branch, damage: &mut Vec<Rect>) {
    let (Some(a), Some(b)) = (a, b) else {
        if let Some(item) = a.as_ref().or(b.as_ref()) {
            merge(damage, item.visible);
        }
        return;
    };
    if Arc::ptr_eq(a, b) {
        return;
    }
    let changed = a.color != b.color || (a.color.is_some() && a.visible != b.visible);
    #[cfg(feature = "skia")]
    let changed = changed
        || a.label != b.label
        || (a.label.is_some() && (a.bounds != b.bounds || a.visible != b.visible));
    if changed {
        for item in [a, b] {
            let painted = item.color.is_some();
            #[cfg(feature = "skia")]
            let painted = painted || item.label.is_some();
            if painted {
                merge(damage, item.visible);
            }
        }
    }
    for i in 0..a.children.len().max(b.children.len()) {
        compare(
            a.children.get(i).unwrap_or(&None),
            b.children.get(i).unwrap_or(&None),
            damage,
        );
    }
}

/// UI-thread owner. Snapshots can outlive any edit, including buffers still
/// attached to the compositor. Only the edited subtree is re-recorded.
pub struct Scene {
    root: Node,
    theme: Theme,
    snapshot: Snapshot,
}

impl Scene {
    pub fn new(root: Node, theme: Theme) -> Self {
        let snapshot = root.snapshot(&theme);
        Self {
            root,
            theme,
            snapshot,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.clone()
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if theme != self.theme {
            self.theme = theme;
            self.snapshot = self.root.snapshot(&theme);
        }
    }

    /// Child indices relative to the root. An empty path replaces the root.
    pub fn edit(&mut self, path: &[usize], f: impl FnOnce(&mut Node)) -> Result<(), &'static str> {
        let mut node = &mut self.root;
        let mut branch = Some(&mut self.snapshot.0);
        let mut parent = None;
        for &index in path {
            node = node.children.get_mut(index).ok_or("invalid scene path")?;
            branch = branch.and_then(|slot| {
                let p = Arc::make_mut(slot.as_mut()?);
                parent = Some(((p.bounds.left, p.bounds.top), p.visible));
                p.children.get_mut(index)
            });
        }
        f(node);
        if let Some(branch) = branch {
            let (origin, clip) = parent.unwrap_or(((0, 0), node.bounds));
            *branch = node.record(&self.theme, origin, clip);
        }
        Ok(())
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
    fn edit_shares_clean_siblings_and_preserves_old_buffers() {
        let theme = Theme::from(&Settings::default());
        let mut root = Node::new(0, Rect::new(10, 10, 100, 100));
        root.children.push(Node::new(1, Rect::new(0, 0, 19, 19)));
        root.children.push(Node::new(2, Rect::new(20, 20, 40, 40)));
        let mut scene = Scene::new(root, theme);
        let old = scene.snapshot();
        scene.edit(&[1], |n| n.fill = Some(Fill::Accent)).unwrap();
        let new = scene.snapshot();
        assert!(Arc::ptr_eq(
            old.0.as_ref().unwrap().children[0].as_ref().unwrap(),
            new.0.as_ref().unwrap().children[0].as_ref().unwrap()
        ));
        assert_eq!(new.damage_since(&old), [Rect::new(30, 30, 50, 50)]);
        assert!(scene.edit(&[9], |_| panic!()).is_err());
        scene
            .edit(&[1], |n| n.bounds = Rect::new(120, 120, 150, 150))
            .unwrap();
        assert_eq!(
            scene.snapshot().damage_since(&new),
            [Rect::new(30, 30, 50, 50)]
        );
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
