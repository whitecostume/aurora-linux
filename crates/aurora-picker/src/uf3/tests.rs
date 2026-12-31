use super::*;

#[test]
fn blender_glob_and_mime_filters_match_correctly_and_directory_mode_ignores_filters() {
    let blend = FilterSpec {
        label: "Blender files (*.blend)".into(),
        rules: vec![
            FilterRule {
                kind: 0,
                pattern: "*.blend".into(),
            },
            FilterRule {
                kind: 1,
                pattern: "application/x-blender".into(),
            },
        ],
    };
    let images = FilterSpec {
        label: "Images".into(),
        rules: vec![FilterRule {
            kind: 1,
            pattern: "image/*".into(),
        }],
    };
    assert!(blend.matches_file("scene.blend", Path::new("scene.blend")));
    assert!(blend.matches_file("SCENE.BLEND", Path::new("SCENE.BLEND")));
    assert!(!blend.matches_file("notes.txt", Path::new("notes.txt")));
    assert!(images.matches_file("render.png", Path::new("render.png")));
    assert!(images.matches_file("photo.JPG", Path::new("photo.JPG")));
    assert!(!images.matches_file("scene.blend", Path::new("scene.blend")));

    // Appending "All files" automatically and preserving caller's default index.
    let (list, active) = normalize_filters(
        FilterPayload {
            filters: vec![blend.clone(), images.clone()],
            current_filter: Some(0),
        },
        "All files",
        false,
    );
    assert_eq!(active, 0);
    assert_eq!(list.len(), 3);
    assert!(list[2].is_catch_all());

    // Directory mode ignores suffix filters completely.
    let (dir_list, _) = normalize_filters(
        FilterPayload {
            filters: vec![blend],
            current_filter: Some(0),
        },
        "All files",
        true,
    );
    assert!(dir_list.is_empty());
}

#[test]
fn breadcrumbs_and_directory_tree_stay_synchronized() {
    let crumbs = breadcrumbs(Path::new("/home/aurora/Projects/Blender"));
    assert_eq!(crumbs.len(), 5);
    assert_eq!(crumbs[0].path, PathBuf::from("/"));
    assert_eq!(crumbs[2].label, "aurora");
    assert_eq!(crumbs[2].path, PathBuf::from("/home/aurora"));
    assert_eq!(
        crumbs[4].path,
        PathBuf::from("/home/aurora/Projects/Blender")
    );

    let tmp = tempfile::tempdir().unwrap();
    let nested = tmp.path().join("alpha").join("beta");
    fs::create_dir_all(&nested).unwrap();
    let mut expanded = BTreeSet::new();
    expand_ancestors(tmp.path(), &nested, &mut expanded);
    let rows = build_tree_rows(tmp.path(), &expanded);
    assert!(rows.iter().any(|r| r.path == nested && r.depth == 2));
}

#[test]
fn navigating_keeps_siblings_in_name_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let alpha = root.join("alpha");
    let nested = root.join("Zulu/child");
    fs::create_dir(&alpha).unwrap();
    fs::create_dir_all(&nested).unwrap();
    let mut expanded = BTreeSet::new();
    expand_ancestors(root, &alpha, &mut expanded);
    let before = build_tree_rows(root, &expanded);

    expand_ancestors(root, &nested, &mut expanded);
    let after = build_tree_rows(root, &expanded);
    assert_eq!(
        &after[..before.len()],
        &[
            before[0].clone(),
            before[1].clone(),
            TreeRow {
                expanded: true,
                ..before[2].clone()
            },
        ]
    );
    assert_eq!(after[3].path, nested);

    for index in 0..160 {
        fs::create_dir(root.join(format!("folder-{index:03}"))).unwrap();
    }
    let capped = build_tree_rows(root, &expanded);
    assert_eq!(capped.len(), 160);
    assert_eq!(capped[1].path, alpha);
    assert_eq!(capped[158].path, root.join("Zulu"));
    assert_eq!(capped[159].path, nested);
}

#[test]
fn small_and_narrow_windows_keep_actions_and_filter_non_overlapping() {
    for (w, h) in [(420, 320), (480, 360), (640, 480), (760, 520)] {
        for save in [false, true] {
            let lay = compute_picker_layout(w, h, 16, 10, 26, 34, true, save, true, 96, 96, 180);
            // Primary and Cancel never overlap and stay inside window bounds.
            assert!(lay.cancel_btn.x >= 0);
            assert!(lay.cancel_btn.x + lay.cancel_btn.w <= lay.primary_btn.x);
            assert!(lay.primary_btn.x + lay.primary_btn.w <= w);
            assert!(lay.primary_btn.y + lay.primary_btn.h <= h);
            // Filter button never overlaps Cancel or Primary.
            let fb = lay.filter_btn.unwrap();
            let same_row = fb.y == lay.cancel_btn.y;
            if same_row {
                assert!(fb.x + fb.w <= lay.cancel_btn.x);
            } else {
                assert!(fb.y + fb.h <= lay.cancel_btn.y);
            }
            // List pane never overlaps filter, save bar, or actions.
            let top_footer = lay
                .save_name_bar
                .map(|r| r.y)
                .unwrap_or_else(|| if same_row { lay.cancel_btn.y } else { fb.y });
            assert!(lay.list_pane.y + lay.list_pane.h <= top_footer);
            assert!(lay.list_pane.w >= 120 && lay.list_pane.h >= 60);
        }
    }
}
