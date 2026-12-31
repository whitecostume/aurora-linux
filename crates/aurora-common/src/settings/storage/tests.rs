use super::*;
use crate::settings::{DockPosition, DockSettings};
use serde_json::json;

#[test]
fn dock_preferences_default_and_round_trip_independently_of_pins() {
    let (defaults, _) = Settings::decode_document(b"{}").unwrap();
    assert_eq!(
        serde_json::to_value(defaults).unwrap()["dock"],
        json!({"position": "left", "size": 100, "hide_on_maximize": true})
    );
    for position in [
        DockPosition::Left,
        DockPosition::Bottom,
        DockPosition::Right,
    ] {
        let dock = DockSettings {
            position,
            size: 120,
            hide_on_maximize: false,
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&json!({"dock": dock, "dock_pins": ["a", "b"]})).unwrap();
        let (settings, _) = Settings::decode_document(&bytes).unwrap();
        assert_eq!(settings.dock, dock);
        assert_eq!(settings.dock_pins.unwrap(), ["a", "b"]);
    }
}

#[test]
fn legacy_dock_switch_moves_only_on_a_successful_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let old = br#"{"hide_dock_on_maximize":false,"dock_pins":["a","b"]}"#;
    fs::write(&path, old).unwrap();
    let (settings, _) = Settings::read_document(&path).unwrap();
    assert!(!settings.dock.hide_on_maximize);
    assert!(!settings.extra.contains_key(LEGACY_DOCK_HIDE));
    assert_eq!(fs::read(&path).unwrap(), old);
    let failed = Settings::edit_at(&path, |settings| {
        settings.dock.hide_on_maximize = true;
        Err::<(), _>(io::Error::other("cancelled"))
    });
    assert!(failed.is_err());
    assert_eq!(fs::read(&path).unwrap(), old);
    Settings::edit_at(&path, |settings| {
        settings.dark = false;
        Ok(())
    })
    .unwrap();
    let (reloaded, raw) = Settings::read_document(&path).unwrap();
    assert!(!reloaded.dock.hide_on_maximize);
    assert_eq!(
        raw,
        json!({"dock":{"hide_on_maximize":false},"dock_pins":["a","b"],"dark":false})
    );
}

#[test]
fn dock_migration_respects_explicit_values_and_preserves_future_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    for explicit in [false, true] {
        let mut dock = json!({"position":"floating","future":5});
        if explicit {
            dock["hide_on_maximize"] = json!(true);
        }
        let old = json!({"hide_dock_on_maximize":false, "dock":dock});
        fs::write(&path, old.to_string()).unwrap();
        Settings::edit_at(&path, |s| {
            assert_eq!(s.dock.position, DockPosition::Left);
            assert_eq!(s.dock.hide_on_maximize, explicit);
            s.dock.size = 110;
            Ok(())
        })
        .unwrap();
        dock["hide_on_maximize"] = json!(explicit);
        dock["size"] = json!(110);
        assert_eq!(
            Settings::read_document(&path).unwrap().1,
            json!({"dock": dock})
        );
    }
}

#[test]
fn invalid_dock_types_block_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    for bad in [
        json!({"hide_dock_on_maximize":"false"}),
        json!({"dock":[], "hide_dock_on_maximize":false}),
        json!({"dock":{"position":1}}),
        json!({"dock":{"size":-1}}),
        json!({"dock":{"hide_on_maximize":null}}),
    ] {
        fs::write(&path, bad.to_string()).unwrap();
        assert!(Settings::edit_at::<()>(&path, |_| panic!("must not run")).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), bad.to_string());
    }
}

#[test]
fn rollback_preserves_future_fields_enums_and_calendar() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut future = json!({"language":"xx","wallpaper":"video","future":{"a":[1,2]},
        "calendar":[{"title":"meeting","color":12}],
        "calendar_series":[{"id":3,"repeat":"hourly","title":"alarm","sound":"bell"}],
        "displays":[{"name":"DP","hdr":true}],"pointer":{"gesture":1}});
    fs::write(&path, future.to_string()).unwrap();
    Settings::edit_at(&path, |settings| {
        assert_eq!(settings.language, Default::default());

        assert!(settings.extra.contains_key("future"));
        settings.displays[0].scale = Some(1.5);
        settings.pointer.speed = 0.5;

        Ok(())
    })
    .unwrap();
    future["displays"][0]["scale"] = json!(1.5);
    future["pointer"]["speed"] = json!(0.5);

    assert_eq!(Settings::read_document(&path).unwrap().1, future);
}

#[test]
fn absent_is_writable_but_corruption_is_preserved_and_blocks_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    Settings::edit_at(&path, |_| Ok(())).unwrap();
    let broken = b"{\"calendar\":[";
    fs::write(&path, broken).unwrap();
    assert!(Settings::read_document(&path).is_err());
    assert!(Settings::edit_at::<()>(&path, |_| panic!("must not run")).is_err());
    assert_eq!(fs::read(&path).unwrap(), broken);
    let copies: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("settings.json.bad-")
        })
        .collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(fs::read(copies[0].path()).unwrap(), broken);
}

#[test]
fn concurrent_edits_keep_all_increments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                Settings::edit_at(&path, |s| {
                    s.accent += 1;
                    Ok(())
                })
                .unwrap()
            });
        }
    });
    assert_eq!(
        Settings::read_document(&path).unwrap().0.accent,
        Settings::default().accent + 8
    );
}
