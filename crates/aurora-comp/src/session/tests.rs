use super::*;

fn window(app_id: &str, x: i32) -> SavedWindow {
    SavedWindow {
        app_id: app_id.to_string(),
        workspace: 0,
        x,
        y: 40,
        width: 800,
        height: 520,
        maximized: false,
    }
}

#[test]
fn remember_replaces_previous_geometry() {
    let mut session = SavedSession::default();
    session.remember(window("org.aurora.Term", 10));
    session.remember(window("org.aurora.Term", 300));
    assert_eq!(session.windows.len(), 1);
    assert_eq!(session.lookup("org.aurora.Term").map(|w| w.x), Some(300));
}

#[test]
fn forget_removes_the_app() {
    let mut session = SavedSession::default();
    session.remember(window("a", 1));
    session.remember(window("b", 2));
    session.forget("a");
    assert!(session.lookup("a").is_none());
    assert!(session.lookup("b").is_some());
}

#[test]
fn stored_session_is_capped() {
    let mut session = SavedSession::default();
    for index in 0..40 {
        session.remember(window(&format!("app{index}"), index));
    }
    assert_eq!(session.windows.len(), 32);
    // The newest entries survive.
    assert!(session.lookup("app39").is_some());
    assert!(session.lookup("app0").is_none());
}

#[test]
fn clamp_keeps_windows_on_screen() {
    let saved = SavedWindow {
        app_id: "a".into(),
        workspace: 1,
        x: 5000,
        y: -40,
        width: 4000,
        height: 3000,
        maximized: false,
    };
    let clamped = clamp_to_work_area(
        &saved,
        Rectangle::new(Point::from((88, 32)), Size::from((1352, 868))),
        Size::from((2, 36)),
        Size::from((0, 0)),
        Size::from((0, 0)),
    );
    assert_eq!(clamped.width, 1350);
    assert_eq!(clamped.height, 832);
    assert_eq!(clamped.x, 88);
    assert_eq!(clamped.y, 32);
    assert_eq!(clamped.workspace, 1);
}

#[test]
fn clamp_respects_min_and_max_size_hints() {
    let area = Rectangle::new(Point::from((0, 32)), Size::from((1440, 868)));
    let inset = Size::from((2, 36));
    let stale_small = SavedWindow {
        app_id: "org.aurora.Picker".into(),
        workspace: 0,
        x: 100,
        y: 100,
        width: 300,
        height: 194,
        maximized: false,
    };
    let raised = clamp_to_work_area(
        &stale_small,
        area,
        inset,
        Size::from((420, 320)),
        Size::from((640, 480)),
    );
    assert_eq!((raised.width, raised.height), (420, 320));

    let oversized = SavedWindow {
        width: 900,
        height: 700,
        ..stale_small.clone()
    };
    let capped = clamp_to_work_area(
        &oversized,
        area,
        inset,
        Size::from((420, 320)),
        Size::from((640, 480)),
    );
    assert_eq!((capped.width, capped.height), (640, 480));

    // A tiny output still clamps inside the work area without panicking.
    let tiny_area = Rectangle::new(Point::from((0, 0)), Size::from((300, 200)));
    let tiny = clamp_to_work_area(
        &stale_small,
        tiny_area,
        inset,
        Size::from((420, 320)),
        Size::from((640, 480)),
    );
    assert_eq!((tiny.width, tiny.height), (298, 164));
}

#[test]
fn retarget_preserves_relative_offset_across_outputs() {
    let saved = SavedWindow {
        app_id: "org.aurora.Files".into(),
        workspace: 0,
        x: 300,
        y: 200,
        width: 800,
        height: 520,
        maximized: false,
    };
    let same = retarget_to_output(&saved, Point::from((0, 0)), Point::from((0, 0)));
    assert_eq!((same.x, same.y), (300, 200));
    let shifted = retarget_to_output(&saved, Point::from((0, 0)), Point::from((1440, 128)));
    assert_eq!((shifted.x, shifted.y), (1740, 328));
    assert_eq!((shifted.width, shifted.height), (800, 520));
}

#[test]
fn store_deduplicates_and_tracks_dirtiness() {
    let mut store = SessionStore::from_windows(Vec::new());
    store.remember(window("a", 5));
    assert!(store.dirty);
    // The same geometry again must not mark the store dirty.
    store.flush();
    assert!(!store.dirty);
    store.remember(window("a", 5));
    assert!(!store.dirty);
    store.remember(window("a", 9));
    assert!(store.dirty);
}
