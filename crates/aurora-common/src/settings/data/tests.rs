use super::*;
#[test]
fn watch_detects_same_timestamp_replacement_and_filters_other_documents() {
    let tmp = tempfile::tempdir().unwrap();
    let live = tmp.path().join("calendar.json");
    let staged = tmp.path().join(".new");
    fs::write(&live, b"{}").unwrap();
    let paths = vec![live.clone()];
    let mut watch = Watch {
        fd: Some(crate::wake::directories([tmp.path()]).unwrap()),
        stamps: Watch::stamps(&paths),
        paths,
    };
    fs::write(tmp.path().join("launches.json"), b"{}").unwrap();
    assert!(!watch.changed());
    fs::write(&staged, br#"{"calendar":[]}"#).unwrap();
    fs::File::options()
        .write(true)
        .open(&staged)
        .unwrap()
        .set_modified(fs::metadata(&live).unwrap().modified().unwrap())
        .unwrap();
    fs::rename(staged, &live).unwrap();
    assert!(watch.changed());
    assert!(!watch.changed());
    fs::remove_file(live).unwrap();
    assert!(watch.changed());
}

#[test]
fn migration_is_restartable_and_preserves_unknown_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let prefs = tmp.path().join("settings.json");
    let data = tmp.path().join("data/recent.json");
    let old = json!({"file_places":{"recent":[{"path":"/a","opened":2,"future":7}],"starred":["/a"],"other":1},"accent":1});
    fs::write(&prefs, old.to_string()).unwrap();
    assert_eq!(Visits::load_at(&data, &prefs).unwrap().recent.len(), 1);
    assert!(!data.exists());
    Visits::edit_at(&data, &prefs, |_| Ok(())).unwrap();
    fs::write(&prefs, old.to_string()).unwrap();
    Visits::edit_at(&data, &prefs, |v| {
        v.recent[0].opened = 3;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        Visits::read(&data).unwrap().unwrap()["recent"][0]["future"],
        7
    );
    assert_eq!(
        Visits::read(&prefs).unwrap().unwrap(),
        json!({"file_places":{"starred":["/a"],"other":1},"accent":1})
    );
    for bad in ["{", "null", r#"{"recent":[]}"#] {
        fs::write(&prefs, old.to_string()).unwrap();
        fs::write(&data, bad).unwrap();
        assert!(Visits::edit_at(&data, &prefs, |_| Ok(())).is_err());
        assert_eq!(fs::read_to_string(&data).unwrap(), bad);
        assert_eq!(Visits::read(&prefs).unwrap().unwrap(), old);
    }
}
#[test]
fn damaged_preferences_do_not_block_migrated_data() {
    let tmp = tempfile::tempdir().unwrap();
    let prefs = tmp.path().join("settings.json");
    let data = tmp.path().join("data/recent.json");
    fs::write(&prefs, "{").unwrap();
    assert!(Visits::edit_at(&data, &prefs, |_| Ok(())).is_err());
    fs::write(&data, r#"{"recent":[{"path":"/a","opened":1}]}"#).unwrap();
    Visits::edit_at(&data, &prefs, |v| {
        v.recent.clear();
        Ok(())
    })
    .unwrap();
    assert!(Visits::load_at(&data, &prefs).unwrap().recent.is_empty());
    assert_eq!(fs::read_to_string(prefs).unwrap(), "{");
}
#[test]
fn concurrent_first_writes_do_not_lose_legacy_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let prefs = tmp.path().join("settings.json");
    let data = tmp.path().join("data/launches.json");
    fs::write(&prefs, r#"{"launches":{"app":2}}"#).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                Counts::edit_at(&data, &prefs, |v| {
                    *v.launches.get_mut("app").unwrap() += 1;
                    Ok(())
                })
                .unwrap()
            });
        }
    });
    assert_eq!(Counts::load_at(&data, &prefs).unwrap().launches["app"], 10);
}
