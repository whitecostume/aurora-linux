//! The file browser's view state: sorting, selection and navigation history.
//!
//! Pure state with no Wayland and no rendering, so every rule is unit testable:
//! how a directory sorts under each key, what Ctrl/Shift clicking does to the
//! selection, where "back" goes after a branch, and which entries a rename or
//! a delete affects.
//!
//! The UI (`aurora-files`) owns the window and the filesystem calls; this crate
//! owns what the list looks like and what is selected.

use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
};

pub mod ops;
pub mod thumb;

/// One directory entry, as both the list and the operations see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    /// Seconds since the Unix epoch; `None` for an entry whose metadata could
    /// not be read (a dangling symlink, a racing delete).
    pub modified: Option<u64>,
}

impl Item {
    /// The extension without the dot, lower-cased. Used for type sorting and
    /// for the type column.
    pub fn extension(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        self.name
            .rsplit_once('.')
            .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
            .map(|(_, extension)| extension.to_lowercase())
            .unwrap_or_default()
    }

    /// A human type label for the detail column.
    /// The type column's label. Chinese because the file manager is the only
    /// consumer: the design's 类型 column reads 文件夹 / Markdown, and an
    /// English "Folder" in a Chinese window is the one string that gives away
    /// a half-finished translation.
    pub fn kind(&self) -> String {
        use aurora_i18n::common::{self, Key};
        if self.is_dir {
            return common::t(Key::FileKindFolder);
        }
        match self.extension().as_str() {
            "" => common::t(Key::FileKindText),
            extension => common::file_kind_extension(extension.to_uppercase()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Type,
}

impl SortKey {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Size => "Size",
            Self::Modified => "Modified",
            Self::Type => "Type",
        }
    }

    /// Clicking the active column toggles the direction; another column starts
    /// ascending (descending for size and date, where "biggest"/"newest first"
    /// is what people expect).
    pub fn default_descending(self) -> bool {
        matches!(self, Self::Size | Self::Modified)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            descending: false,
        }
    }
}

impl Sort {
    /// Sort by `key`, or flip the direction when it is already active.
    pub fn clicking(self, key: SortKey) -> Self {
        if self.key == key {
            Self {
                key,
                descending: !self.descending,
            }
        } else {
            Self {
                key,
                descending: key.default_descending(),
            }
        }
    }

    /// Order two items. Folders always come first, whatever the key: a list
    /// that mixes files and folders by size is unusable.
    pub fn compare(&self, a: &Item, b: &Item) -> Ordering {
        if a.is_dir != b.is_dir {
            return if a.is_dir {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let ordering = match self.key {
            SortKey::Name => a
                .name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name)),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Modified => a.modified.unwrap_or(0).cmp(&b.modified.unwrap_or(0)),
            SortKey::Type => a
                .extension()
                .cmp(&b.extension())
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        };
        // The tie-break keeps the order stable for equal sizes/dates, so the
        // list does not jump between frames.
        let ordering = ordering.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        if self.descending {
            ordering.reverse()
        } else {
            ordering
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    List,
    Grid,
}

/// Where the browser is and how it got there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    Directory(PathBuf),
    Recent,
    Starred,
}

#[derive(Clone, Debug)]
pub struct History {
    back: Vec<Location>,
    forward: Vec<Location>,
    current: Location,
}

impl History {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
            current: Location::Directory(root.into()),
        }
    }

    pub fn current(&self) -> &Location {
        &self.current
    }

    /// Navigate somewhere new. A back/forward move must use `back`/`forward`
    /// instead, or the branch would be recorded as a new history entry.
    pub fn visit(&mut self, path: impl Into<PathBuf>) {
        self.visit_location(Location::Directory(path.into()));
    }

    pub fn visit_location(&mut self, location: Location) {
        if location == self.current {
            return;
        }
        self.back
            .push(std::mem::replace(&mut self.current, location));
        self.forward.clear();
    }

    /// Go back. Returns the new current directory, or `None` at the start.
    pub fn back(&mut self) -> Option<&Location> {
        let previous = self.back.pop()?;
        self.forward
            .push(std::mem::replace(&mut self.current, previous));
        Some(&self.current)
    }

    /// Go forward. Returns the new current directory, or `None` at the end.
    pub fn forward(&mut self) -> Option<&Location> {
        let next = self.forward.pop()?;
        self.back.push(std::mem::replace(&mut self.current, next));
        Some(&self.current)
    }

    /// Go up one level, recording it as a normal visit so Back returns.
    pub fn parent(&mut self) -> Option<&Location> {
        let Location::Directory(path) = &self.current else {
            return None;
        };
        let parent = path.parent()?.to_path_buf();
        self.visit(parent);
        Some(&self.current)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// The path split into clickable crumbs, each with its full path.
    pub fn crumbs(&self) -> Vec<(String, PathBuf)> {
        let Location::Directory(directory) = &self.current else {
            return Vec::new();
        };
        let mut crumbs: Vec<(String, PathBuf)> = Vec::new();
        let mut path = PathBuf::new();
        for component in directory.components() {
            path.push(component);
            let label = match component {
                std::path::Component::RootDir => "/".to_string(),
                other => other.as_os_str().to_string_lossy().into_owned(),
            };
            crumbs.push((label, path.clone()));
        }
        if crumbs.is_empty() {
            crumbs.push(("/".to_string(), PathBuf::from("/")));
        }
        crumbs
    }
}

/// Which entries are selected. The list holds indices into the sorted view, so
/// it must be rebuilt when the order changes; the browser does that through
/// [`Selection::retain`].
#[derive(Clone, Debug, Default)]
pub struct Selection {
    indices: Vec<usize>,
    /// The index Shift-clicking extends from.
    anchor: Option<usize>,
}

impl Selection {
    pub fn single(index: usize) -> Self {
        Self {
            indices: vec![index],
            anchor: Some(index),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn len(&self) -> usize {
        self.indices.len()
    }

    pub fn contains(&self, index: usize) -> bool {
        self.indices.contains(&index)
    }

    /// The selection as a sorted list of indices.
    pub fn indices(&self) -> &[usize] {
        &self.indices
    }

    /// The primary entry (the one a detail panel describes): the last anchor,
    /// or the first selected index.
    pub fn primary(&self) -> Option<usize> {
        self.anchor.or_else(|| self.indices.first().copied())
    }

    /// Plain click: select exactly this entry and make it the anchor.
    pub fn click(&mut self, index: usize) {
        self.indices = vec![index];
        self.anchor = Some(index);
    }

    /// Ctrl-click: add or remove one entry without touching the rest. The
    /// anchor follows the click so a following Shift-click extends from here.
    pub fn toggle(&mut self, index: usize) {
        if let Some(position) = self.indices.iter().position(|selected| *selected == index) {
            self.indices.remove(position);
        } else {
            self.indices.push(index);
            self.indices.sort_unstable();
        }
        self.anchor = Some(index);
    }

    /// Shift-click: select the whole range from the anchor to `index`.
    pub fn extend(&mut self, index: usize) {
        let anchor = self.anchor.unwrap_or(index);
        let (low, high) = if anchor <= index {
            (anchor, index)
        } else {
            (index, anchor)
        };
        self.indices = (low..=high).collect();
        self.anchor = Some(anchor);
    }

    /// `Ctrl+Shift+click`: extend without discarding what was already chosen.
    pub fn extend_adding(&mut self, index: usize) {
        let anchor = self.anchor.unwrap_or(index);
        let (low, high) = if anchor <= index {
            (anchor, index)
        } else {
            (index, anchor)
        };
        for candidate in low..=high {
            if !self.indices.contains(&candidate) {
                self.indices.push(candidate);
            }
        }
        self.indices.sort_unstable();
        self.anchor = Some(anchor);
    }

    /// Ctrl+A.
    pub fn select_all(&mut self, count: usize) {
        self.indices = (0..count).collect();
        self.anchor = if count == 0 { None } else { Some(0) };
    }

    pub fn clear(&mut self) {
        self.indices.clear();
        self.anchor = None;
    }

    pub fn add_indices(&mut self, indices: impl IntoIterator<Item = usize>) {
        self.indices.extend(indices);
        self.indices.sort_unstable();
        self.indices.dedup();
        if self.anchor.is_none() {
            self.anchor = self.indices.first().copied();
        }
    }

    /// Re-point the anchor without changing which entries are selected (used
    /// after a re-sort, where the primary entry's index changes).
    pub fn set_anchor(&mut self, index: usize) {
        if self.indices.contains(&index) {
            self.anchor = Some(index);
        }
    }

    /// Move the primary selection by `delta`, dropping everything else. Used by
    /// the arrow keys.
    pub fn step(&mut self, delta: isize, count: usize) -> Option<usize> {
        if count == 0 {
            self.clear();
            return None;
        }
        let current = self.primary().unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, count as isize - 1) as usize;
        self.click(next);
        Some(next)
    }

    /// Keep only indices that still exist after a reload, and re-point the
    /// anchor. A selection of vanished rows collapses to nothing.
    pub fn retain(&mut self, count: usize) {
        self.indices.retain(|index| *index < count);
        match self.anchor {
            Some(index) if index < count => {}
            _ => self.anchor = self.indices.first().copied(),
        }
    }
}

/// The whole browser. `items` is always in sorted order.
pub struct Browser {
    history: History,
    sort: Sort,
    mode: ViewMode,
    /// Unsorted entries; `items` is this list sorted.
    items: Vec<Item>,
    selection: Selection,
    /// Paths cut with Ctrl+X; a paste moves them instead of copying.
    clipboard: Vec<PathBuf>,
    clipboard_cuts: bool,
}

impl Browser {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            history: History::new(root),
            sort: Sort::default(),
            mode: ViewMode::List,
            items: Vec::new(),
            selection: Selection::default(),
            clipboard: Vec::new(),
            clipboard_cuts: false,
        }
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }

    pub fn sort(&self) -> Sort {
        self.sort
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
    }

    /// Click a column header.
    pub fn sort_by(&mut self, key: SortKey) {
        self.sort = self.sort.clicking(key);
        // The order changes under the selection, so the indices are re-derived
        // from the paths instead of being carried over.
        let selected_paths: Vec<PathBuf> = self
            .selection
            .indices()
            .iter()
            .filter_map(|index| self.items.get(*index).map(|item| item.path.clone()))
            .collect();
        let primary_path = self
            .selection
            .primary()
            .and_then(|index| self.items.get(index))
            .map(|item| item.path.clone());
        self.items.sort_by(|a, b| self.sort.compare(a, b));
        let anchor =
            primary_path.and_then(|path| self.items.iter().position(|item| item.path == path));
        self.selection.clear();
        for path in selected_paths {
            if let Some(index) = self.items.iter().position(|item| item.path == path) {
                self.selection.toggle(index);
            }
        }
        // `toggle` moved the anchor to the last re-added item; point it back at
        // the entry that was primary before the sort.
        if let Some(index) = anchor {
            self.selection.set_anchor(index);
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn selection_mut(&mut self) -> &mut Selection {
        &mut self.selection
    }

    /// Replace the directory content (after a reload).
    pub fn set_items(&mut self, mut items: Vec<Item>) {
        items.sort_by(|a, b| self.sort.compare(a, b));
        self.set_ordered_items(items);
    }

    pub fn set_ordered_items(&mut self, items: Vec<Item>) {
        self.items = items;
        self.selection.retain(self.items.len());
    }

    pub fn item(&self, index: usize) -> Option<&Item> {
        self.items.get(index)
    }

    /// The selected items, in list order.
    pub fn selected_items(&self) -> Vec<&Item> {
        self.selection
            .indices()
            .iter()
            .filter_map(|index| self.items.get(*index))
            .collect()
    }

    /// Remember paths for a copy (Ctrl+C) or cut (Ctrl+X).
    pub fn set_clipboard(&mut self, paths: Vec<PathBuf>, cut: bool) {
        self.clipboard = paths;
        self.clipboard_cuts = cut;
    }

    pub fn clipboard(&self) -> (&[PathBuf], bool) {
        (&self.clipboard, self.clipboard_cuts)
    }

    /// After a cut has been pasted, the clipboard is consumed.
    pub fn clear_clipboard(&mut self) {
        self.clipboard.clear();
        self.clipboard_cuts = false;
    }

    /// Detect a paste that would overwrite one of its own sources (copying a
    /// folder into itself, or pasting into the directory the items came from).
    /// Returns the conflicting names.
    pub fn paste_conflicts(&self, destination: &Path) -> Vec<String> {
        self.clipboard
            .iter()
            .filter_map(|source| {
                let name = source.file_name()?;
                let target = destination.join(name);
                // A cut into the same directory would otherwise delete a file
                // it just moved onto itself.
                if target.exists() {
                    return Some(name.to_string_lossy().into_owned());
                }
                // Copying a directory into its own subtree can never finish.
                if destination.starts_with(source) {
                    return Some(name.to_string_lossy().into_owned());
                }
                None
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, is_dir: bool, size: u64, modified: Option<u64>) -> Item {
        Item {
            name: name.to_string(),
            path: PathBuf::from("/tmp").join(name),
            is_dir,
            size,
            modified,
        }
    }

    fn names(browser: &Browser) -> Vec<&str> {
        browser
            .items()
            .iter()
            .map(|item| item.name.as_str())
            .collect()
    }

    #[test]
    fn folders_sort_first_under_every_key() {
        let items = vec![
            item("b.txt", false, 100, Some(1)),
            item("a-folder", true, 4096, Some(2)),
            item("a.txt", false, 50, Some(3)),
        ];
        for key in [
            SortKey::Name,
            SortKey::Size,
            SortKey::Modified,
            SortKey::Type,
        ] {
            let mut browser = Browser::new("/tmp");
            browser.sort = Sort {
                key,
                descending: false,
            };
            browser.set_items(items.clone());
            assert_eq!(
                browser.items()[0].name,
                "a-folder",
                "{key:?} put a file first: {:?}",
                names(&browser)
            );
        }
    }

    #[test]
    fn each_key_orders_its_own_way() {
        let items = vec![
            item("z.md", false, 10, Some(300)),
            item("a.txt", false, 200, Some(100)),
            item("m.rs", false, 50, Some(200)),
        ];
        let order = |key: SortKey, descending: bool| {
            let mut browser = Browser::new("/tmp");
            browser.sort = Sort { key, descending };
            browser.set_items(items.clone());
            names(&browser)
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(SortKey::Name, false), ["a.txt", "m.rs", "z.md"]);
        assert_eq!(order(SortKey::Size, false), ["z.md", "m.rs", "a.txt"]);
        assert_eq!(order(SortKey::Modified, true), ["z.md", "m.rs", "a.txt"]);
        // Type sorts by extension: md, rs, txt.
        assert_eq!(order(SortKey::Type, false), ["z.md", "m.rs", "a.txt"]);
    }

    #[test]
    fn clicking_the_active_column_flips_the_direction() {
        let mut sort = Sort::default();
        assert_eq!(sort.key, SortKey::Name);
        sort = sort.clicking(SortKey::Name);
        assert!(sort.descending, "the active column flips");
        sort = sort.clicking(SortKey::Size);
        assert_eq!(sort.key, SortKey::Size);
        assert!(
            sort.descending,
            "size starts descending: biggest first is the useful default"
        );
        sort = sort.clicking(SortKey::Modified);
        assert!(sort.descending, "date starts newest first");
        sort = sort.clicking(SortKey::Type);
        assert!(!sort.descending, "type starts ascending");
    }

    #[test]
    fn selecting_reorders_with_the_list() {
        let items = vec![
            item("c.txt", false, 30, Some(1)),
            item("a.txt", false, 10, Some(3)),
            item("b.txt", false, 20, Some(2)),
        ];
        let mut browser = Browser::new("/tmp");
        browser.set_items(items.clone());
        // Name order: a, b, c. Select "b" (index 1).
        browser.selection_mut().click(1);
        assert_eq!(browser.item(1).unwrap().name, "b.txt");
        // Clicking a new column starts at its natural direction. Size sorts
        // biggest-first, so c, b, a; "b" is still the middle row.
        browser.sort_by(SortKey::Size);
        assert_eq!(browser.sort().key, SortKey::Size);
        assert!(browser.sort().descending, "size starts biggest first");
        assert_eq!(names(&browser), ["c.txt", "b.txt", "a.txt"]);
        let selected = browser.selected_items();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].name, "b.txt", "the selection followed the file");
        assert_eq!(
            browser.selection().primary(),
            Some(1),
            "the primary entry is still b"
        );
    }

    #[test]
    fn plain_click_replaces_the_selection() {
        let mut selection = Selection::default();
        selection.click(2);
        assert_eq!(selection.indices(), [2]);
        selection.click(5);
        assert_eq!(selection.indices(), [5], "a plain click replaces");
        assert_eq!(selection.primary(), Some(5));
    }

    #[test]
    fn ctrl_click_toggles_one_entry() {
        let mut selection = Selection::default();
        selection.click(1);
        selection.toggle(3);
        selection.toggle(5);
        assert_eq!(selection.indices(), [1, 3, 5]);
        selection.toggle(3);
        assert_eq!(selection.indices(), [1, 5], "ctrl-click removes");
        assert_eq!(selection.primary(), Some(3), "the anchor follows the click");
    }

    #[test]
    fn shift_click_selects_the_range_from_the_anchor() {
        let mut selection = Selection::default();
        selection.click(2);
        selection.extend(5);
        assert_eq!(selection.indices(), [2, 3, 4, 5]);
        // Extending backwards from the same anchor.
        selection.extend(0);
        assert_eq!(selection.indices(), [0, 1, 2]);
        // Ctrl+Shift keeps what was already chosen outside the range. After the
        // last `extend(0)` the anchor is 0; `toggle(7)` moves it to 7.
        selection.toggle(7);
        assert_eq!(selection.indices(), [0, 1, 2, 7]);
        selection.extend_adding(9);
        // The range is 7..=9; 0..2 from before is kept.
        assert_eq!(selection.indices(), [0, 1, 2, 7, 8, 9]);
    }

    #[test]
    fn ctrl_shift_adds_without_dropping_the_rest() {
        let mut selection = Selection::default();
        selection.click(2);
        selection.toggle(8);
        selection.extend_adding(4);
        // Anchor is 8 after the toggle, so the range is 4..=8; 2 is kept.
        assert_eq!(selection.indices(), [2, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn select_all_and_clear() {
        let mut selection = Selection::default();
        selection.select_all(4);
        assert_eq!(selection.indices(), [0, 1, 2, 3]);
        assert_eq!(selection.len(), 4);
        selection.clear();
        assert!(selection.is_empty());
        selection.select_all(0);
        assert!(selection.is_empty());
        assert_eq!(selection.primary(), None);
    }

    #[test]
    fn arrow_keys_step_the_primary_selection() {
        let mut selection = Selection::default();
        selection.click(1);
        selection.toggle(3);
        // The anchor is 3 after the toggle, so stepping continues from there.
        assert_eq!(selection.step(1, 5), Some(4));
        assert_eq!(selection.indices(), [4], "stepping drops the rest");
        assert_eq!(selection.step(-5, 5), Some(0), "clamped at the start");
        assert_eq!(selection.step(10, 5), Some(4), "clamped at the end");
        assert_eq!(selection.step(1, 0), None);
    }

    #[test]
    fn a_reload_keeps_only_surviving_indices() {
        let mut selection = Selection::default();
        selection.select_all(5);
        selection.retain(3);
        assert_eq!(selection.indices(), [0, 1, 2]);
        selection.retain(0);
        assert!(selection.is_empty());
        assert_eq!(selection.primary(), None);
    }

    #[test]
    fn history_records_visits_and_branches() {
        let mut history = History::new("/home/user");
        history.visit_location(Location::Recent);
        history.visit("/home/user/docs/work");
        assert_eq!(
            history.current(),
            &Location::Directory("/home/user/docs/work".into())
        );
        assert!(history.can_go_back());
        assert!(!history.can_go_forward());

        assert_eq!(history.back(), Some(&Location::Recent));
        assert_eq!(
            history.back(),
            Some(&Location::Directory("/home/user".into()))
        );
        assert!(!history.can_go_back());
        assert_eq!(history.back(), None);

        assert_eq!(history.forward(), Some(&Location::Recent));
        // A new visit from the middle drops the forward branch.
        history.visit("/home/user/music");
        assert!(!history.can_go_forward());
        assert_eq!(
            history.current(),
            &Location::Directory("/home/user/music".into())
        );
    }

    #[test]
    fn revisiting_the_current_directory_is_a_no_op() {
        let mut history = History::new("/a");
        history.visit("/a");
        assert!(!history.can_go_back());
        assert_eq!(history.current(), &Location::Directory("/a".into()));
    }

    #[test]
    fn parent_is_a_normal_visit() {
        let mut history = History::new("/a/b");
        assert_eq!(history.parent(), Some(&Location::Directory("/a".into())));
        assert!(history.can_go_back());
        assert_eq!(
            history.back(),
            Some(&Location::Directory("/a/b".into())),
            "Back returns down"
        );
        let mut root = History::new("/");
        assert_eq!(root.parent(), None, "the root has no parent");
    }

    #[test]
    fn breadcrumbs_split_the_path() {
        let history = History::new("/home/user/docs");
        let crumbs = history.crumbs();
        assert_eq!(
            crumbs
                .iter()
                .map(|(label, _)| label.as_str())
                .collect::<Vec<_>>(),
            ["/", "home", "user", "docs"]
        );
        assert_eq!(crumbs[3].1, PathBuf::from("/home/user/docs"));
        let root = History::new("/");
        assert_eq!(root.crumbs().len(), 1);
        assert_eq!(root.crumbs()[0].0, "/");
    }

    #[test]
    fn a_paste_onto_an_existing_name_is_a_conflict() {
        let dir = std::env::temp_dir().join(format!(
            "aurora-files-core-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("taken.txt");
        std::fs::write(&source, b"x").unwrap();
        let mut browser = Browser::new(&dir);
        browser.set_clipboard(vec![source.clone()], false);
        assert_eq!(
            browser.paste_conflicts(&dir),
            vec!["taken.txt".to_string()],
            "pasting into the directory it came from collides"
        );
        let elsewhere = dir.join("sub");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert!(browser.paste_conflicts(&elsewhere).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pasting_a_directory_into_itself_is_a_conflict() {
        let dir = std::env::temp_dir().join(format!(
            "aurora-files-core-sub-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let inside = dir.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        let mut browser = Browser::new(&dir);
        browser.set_clipboard(vec![dir.clone()], false);
        assert_eq!(
            browser.paste_conflicts(&inside),
            vec![dir.file_name().unwrap().to_string_lossy().into_owned()],
            "copying a folder into its own subtree would never finish"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extension_and_kind_are_display_friendly() {
        assert_eq!(item("photo.JPG", false, 1, None).extension(), "jpg");
        assert_eq!(item("photo.JPG", false, 1, None).kind(), "JPG 文件");
        assert_eq!(item("README", false, 1, None).kind(), "文本");
        assert_eq!(item(".bashrc", false, 1, None).extension(), "");
        assert_eq!(item("docs", true, 1, None).kind(), "文件夹");
        assert_eq!(item("docs", true, 1, None).extension(), "");
    }

    #[test]
    fn the_clipboard_records_whether_it_was_a_cut() {
        let mut browser = Browser::new("/tmp");
        browser.set_clipboard(vec![PathBuf::from("/tmp/a")], true);
        let (paths, cut) = browser.clipboard();
        assert_eq!(paths.len(), 1);
        assert!(cut);
        browser.clear_clipboard();
        assert!(browser.clipboard().0.is_empty());
        assert!(!browser.clipboard().1);
    }
}
