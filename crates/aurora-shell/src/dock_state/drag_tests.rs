use super::*;

#[test]
fn reorder_dock_pins_moves_pinned_apps_and_keeps_settings_and_hidden_entries() {
    let existing = vec![
        "org.aurora.Files".into(),
        "org.aurora.Terminal".into(),
        "steam_440".into(),
        "org.aurora.Editor".into(),
        "org.aurora.Settings".into(),
    ];
    let dock_apps = vec![
        "org.aurora.Editor".into(),
        "org.aurora.Files".into(),
        "org.aurora.Terminal".into(),
    ];
    let next = reorder_dock_pins(&existing, &dock_apps, "org.aurora.Editor");
    assert_eq!(
        next,
        vec![
            "org.aurora.Editor",
            "org.aurora.Files",
            "steam_440",
            "org.aurora.Terminal",
            "org.aurora.Settings",
        ]
    );
}

#[test]
fn reorder_dock_pins_pins_reordered_unpinned_running_app() {
    let existing = vec![
        "org.aurora.Files".into(),
        "org.aurora.Editor".into(),
        "org.aurora.Settings".into(),
    ];
    let dock_apps = vec![
        "org.aurora.Files".into(),
        "org.example.Runner".into(),
        "org.aurora.Editor".into(),
    ];
    let next = reorder_dock_pins(&existing, &dock_apps, "org.example.Runner");
    assert_eq!(
        next,
        vec![
            "org.aurora.Files",
            "org.example.Runner",
            "org.aurora.Editor",
            "org.aurora.Settings",
        ]
    );
}

#[test]
fn dock_drag_slot_tracks_vertical_and_horizontal_rails() {
    let left = chrome::dock_layout(4, true);
    for (idx, cell) in left.apps.iter().enumerate() {
        let r = cell.region.rect();
        assert_eq!(
            dock_drag_slot(&left, f64::from(r.center_x()), f64::from(r.center_y())),
            Some(idx)
        );
    }
    assert_eq!(dock_drag_slot(&left, 30.0, 0.0), Some(0));
    assert_eq!(dock_drag_slot(&left, 30.0, 999.0), Some(3));

    let bottom_prefs = aurora_common::settings::DockSettings {
        position: aurora_common::settings::DockPosition::Bottom,
        ..Default::default()
    };
    let bottom = chrome::dock_for_output(4, true, (1440, 900), &bottom_prefs);
    for (idx, cell) in bottom.apps.iter().enumerate() {
        let r = cell.region.rect();
        assert_eq!(
            dock_drag_slot(&bottom, f64::from(r.center_x()), f64::from(r.center_y())),
            Some(idx)
        );
    }
    assert_eq!(dock_drag_slot(&bottom, 0.0, 30.0), Some(0));
    assert_eq!(dock_drag_slot(&bottom, 999.0, 30.0), Some(3));
}
