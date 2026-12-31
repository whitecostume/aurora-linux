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
