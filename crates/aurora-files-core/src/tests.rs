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
