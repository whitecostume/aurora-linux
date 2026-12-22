//! Exercise the login entry point with real, isolated XDG directories.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn login_splits_legacy_data_and_consumes_safe_mode_once() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config");
    let data = home.path().join("data");
    let prefs = config.join("aurora/settings.json");
    let state = home.path().join("state/aurora/session.json");
    fs::create_dir_all(prefs.parent().unwrap()).unwrap();
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::write(&state, r#"{"windows":[]}"#).unwrap();
    let old = json!({
        "dark": false, "future": 1,
        "calendar": [{"date":"2026-12-22","title":"Meeting","color":3}],
        "calendar_series": [{"id":1,"title":"Check-in","repeat":"weekly"}],
        "file_places": {"starred":["/a"], "recent":[{"path":"/b","opened":8}], "tags":[]},
        "launches":{"editor":42}, "unfinished_sessions":1, "safe_mode_next":true
    });
    fs::write(&prefs, old.to_string()).unwrap();
    let run = |verb| {
        let result = Command::new(env!("CARGO_BIN_EXE_aurora-appd"))
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_DATA_HOME", &data)
            .env("XDG_STATE_HOME", home.path().join("state"))
            .arg(verb)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let load = |file: &str| read(&data.join("aurora").join(file));
    assert_eq!(run("session-begin"), "1\n");
    assert_eq!(
        load("session.json"),
        json!({"unfinished_sessions":2, "safe_mode_next":false})
    );
    run("session-clean");
    assert_eq!(run("session-begin"), "0\n");
    assert_eq!(
        load("session.json"),
        json!({"unfinished_sessions":1, "safe_mode_next":false})
    );
    assert_eq!(read(&state), json!({"windows":[]}));
    assert_eq!(
        read(&prefs),
        json!({"dark":false,"future":1,"file_places":{"tags":[]}})
    );
    assert_eq!(
        load("calendar.json"),
        json!({"calendar":old["calendar"],"calendar_series":old["calendar_series"]})
    );
    assert_eq!(load("starred.json"), json!({"starred":["/a"]}));
    assert_eq!(
        load("recent.json"),
        json!({"recent":[{"path":"/b","opened":8}]})
    );
    assert_eq!(load("launches.json"), json!({"launches":{"editor":42}}));
}
