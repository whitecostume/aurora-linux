//! Run the exact two in-sandbox entry points without requiring user namespaces.
use std::{fs, process::Command};

#[test]
fn detached_descendants_outlive_launcher_and_keep_its_exit_status() {
    let mut appimage = Command::new(env!("CARGO_BIN_EXE_aurora-appd"));
    appimage.args(["supervise", "--"]);
    let flatpak = Command::new(concat!(env!("OUT_DIR"), "/aurora-init"));
    for mut command in [flatpak, appimage] {
        let dir = tempfile::tempdir().unwrap();
        // A second generation replaces its parent in a fresh session. No
        // inherited output pipe should incidentally keep the test waiting.
        let status = command.current_dir(dir.path()).args(["sh", "-c", r#"
            setsid sh -c 'sleep .1; (sleep .1; echo done > result; exit 9) &' </dev/null >/dev/null 2>&1 &
            exit 23
        "#]).status().unwrap();
        assert_eq!(status.code(), Some(23));
        assert_eq!(
            fs::read_to_string(dir.path().join("result")).unwrap(),
            "done\n"
        );
    }
}
