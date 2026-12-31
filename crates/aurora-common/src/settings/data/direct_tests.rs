#[test]
fn workspace_list_normalizes_and_preserves_unknown_fields() {
    let temp = tempfile::tempdir().unwrap();
    let prefs = temp.path().join("settings.json");
    let data = temp.path().join(WorkspaceList::FILE);
    assert_eq!(
        WorkspaceList::load_at(&data, &prefs)
            .unwrap()
            .normalized_names(),
        vec![String::new(); DEFAULT_WORKSPACES]
    );
    fs::write(&data, r#"{"names":["  Dev\t",""],"future":42}"#).unwrap();
    let loaded = WorkspaceList::load_at(&data, &prefs).unwrap();
    assert_eq!(loaded.normalized_names(), vec!["Dev", ""]);
    WorkspaceList::edit_at(&data, &prefs, |stored| {
        stored.names = vec![
            normalize_workspace_name("  Design  "),
            normalize_workspace_name(&"a".repeat(40)),
        ];
        Ok(())
    })
    .unwrap();
    let raw = WorkspaceList::read(&data).unwrap().unwrap();
    assert_eq!(raw["future"], 42);
    let saved = WorkspaceList::load_at(&data, &prefs).unwrap();
    assert_eq!(saved.names.len(), 2);
    assert_eq!(saved.names[0], "Design");
    assert_eq!(saved.names[1].chars().count(), MAX_WORKSPACE_NAME_CHARS);
}

#[test]
fn desktop_layout_is_independent_and_preserves_unknown_fields() {
    let temp = tempfile::tempdir().unwrap();
    let prefs = temp.path().join("settings.json");
    let data = temp.path().join(DesktopLayout::FILE);
    let change = |layout: &mut DesktopLayout| {
        layout.cells.insert("61".into(), [1, 2]);
        Ok(())
    };
    DesktopLayout::edit_at(&data, &prefs, change).unwrap();
    assert!(!prefs.exists());
    assert_eq!(
        DesktopLayout::load_at(&data, &prefs).unwrap().cells["61"],
        [1, 2]
    );
    fs::write(&prefs, "{").unwrap();
    fs::write(&data, r#"{"future":42}"#).unwrap();
    DesktopLayout::edit_at(&data, &prefs, change).unwrap();
    assert_eq!(DesktopLayout::read(&data).unwrap().unwrap()["future"], 42);
    fs::write(&data, "{").unwrap();
    assert!(DesktopLayout::edit_at(&data, &prefs, change).is_err());
    assert_eq!(fs::read_to_string(&data).unwrap(), "{");
}
