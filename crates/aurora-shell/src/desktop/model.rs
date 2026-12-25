use super::*;
use aurora_common::settings::data::DesktopSort;
use aurora_files_core::{Item, Sort, SortKey};
use std::os::unix::fs::MetadataExt;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub item: Item,
    pub key: String,
    pub identity: (u64, u64),
    pub stamp: (i64, i64),
    pub regular: bool,
}

impl Entry {
    pub fn icon(&self) -> &'static str {
        if self.item.is_dir {
            return "files";
        }
        match self.item.extension().as_str() {
            "flac" | "wav" | "mp3" | "ogg" | "m4a" => "music",
            _ if aurora_files_core::thumb::is_thumbnailable(&self.item.name) => "photos",
            _ => "editor",
        }
    }
}

pub(super) fn scan(dir: &Path, order: DesktopSort) -> std::io::Result<Vec<Entry>> {
    use std::os::unix::ffi::OsStrExt;
    let mut items = Vec::new();
    let list = match fs::read_dir(dir) {
        Ok(list) => list,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(items),
        Err(e) => return Err(e),
    };
    for file in list {
        let file = file?;
        let name = file.file_name();
        if name.as_bytes().starts_with(b".") {
            continue;
        }
        // Don't follow links to mounts or special files when populating icons.
        let meta = match file.metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        items.push(Entry {
            key: DesktopLayout::key(&name),
            identity: (meta.dev(), meta.ino()),
            stamp: (meta.mtime(), meta.mtime_nsec()),
            regular: meta.is_file(),
            item: Item {
                name: name.to_string_lossy().into_owned(),
                path: file.path(),
                is_dir: meta.is_dir(),
                size: meta.len(),
                modified: meta.mtime().try_into().ok(),
            },
        });
    }
    let key = match order {
        DesktopSort::Name => SortKey::Name,
        DesktopSort::Type => SortKey::Type,
        DesktopSort::Size => SortKey::Size,
        DesktopSort::Modified => SortKey::Modified,
    };
    let sort = Sort {
        key,
        descending: key.default_descending(),
    };
    items.sort_by(|a, b| {
        sort.compare(&a.item, &b.item)
            .then_with(|| a.key.cmp(&b.key))
    });
    Ok(items)
}

// Only transfer a saved cell across an unambiguous rename. Hard links share
// inodes and atomic saves replace the inode while preserving the basename.
pub(super) fn reconcile(layout: &mut DesktopLayout, old: &[Entry], new: &[Entry]) {
    let names: BTreeSet<_> = new.iter().map(|e| &e.key).collect();
    let mut identities = BTreeMap::new();
    for e in new {
        identities
            .entry(e.identity)
            .and_modify(|v| *v = None)
            .or_insert(Some(&e.key));
    }
    for e in old {
        if names.contains(&e.key) {
            continue;
        }
        let cell = layout.cells.remove(&e.key);
        let offset = layout.offsets.remove(&e.key);
        if let Some(Some(name)) = identities.get(&e.identity)
            && !old
                .iter()
                .any(|o| o.identity == e.identity && o.key != e.key)
        {
            if let Some(cell) = cell {
                layout.cells.entry((*name).clone()).or_insert(cell);
            }
            if let Some(offset) = offset {
                layout.offsets.entry((*name).clone()).or_insert(offset);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_live_create_replace_rename_remove_and_recreate() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Desktop");
        let watch = aurora_common::wake::directories([&dir]).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(aurora_common::wake::drain_changes(&watch).unwrap());
        let watch = aurora_common::wake::directories([&dir]).unwrap();
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        fs::write(&a, "a").unwrap();
        fs::write(dir.join(".tmp"), "bb").unwrap();
        let read = || {
            assert!(aurora_common::wake::drain_changes(&watch).unwrap());
            assert!(!aurora_common::wake::drain_changes(&watch).unwrap());
            scan(&dir, DesktopSort::Name).unwrap()
        };
        let first = read();
        assert_eq!(first.len(), 1);
        let mut layout = DesktopLayout::default();
        layout.cells.insert(first[0].key.clone(), [2, 1]);
        layout.offsets.insert(first[0].key.clone(), [-35, 14]);
        fs::rename(dir.join(".tmp"), &a).unwrap();
        let replaced = read();
        assert_eq!(replaced[0].item.size, 2);
        reconcile(&mut layout, &first, &replaced);
        fs::rename(&a, &b).unwrap();
        let renamed = read();
        reconcile(&mut layout, &replaced, &renamed);
        assert_eq!(layout.cells[&renamed[0].key], [2, 1]);
        assert_eq!(layout.offsets[&renamed[0].key], [-35, 14]);
        fs::remove_file(b).unwrap();
        reconcile(&mut layout, &renamed, &read());
        assert!(layout.cells.is_empty() && layout.offsets.is_empty());
        fs::remove_dir(&dir).unwrap();
        assert!(read().is_empty());
        let parent = aurora_common::wake::directories([&dir]).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(aurora_common::wake::drain_changes(parent).unwrap());
    }
}
