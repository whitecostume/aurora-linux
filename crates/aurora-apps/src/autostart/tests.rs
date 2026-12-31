use super::*;

#[test]
fn xdg_precedence_respects_hidden_visibility_and_try_exec() {
    let scratch = tempfile::tempdir().unwrap();
    let user = scratch.path().join("user");
    let system = scratch.path().join("system");
    for directory in [&user, &system] {
        fs::create_dir(directory).unwrap();
    }
    const APP: &str = "[Desktop Entry]\nType=Application\nName=Visible\nExec=/bin/true\n";
    fs::write(system.join("masked.desktop"), APP).unwrap();
    fs::write(
        user.join("masked.desktop"),
        "[Desktop Entry]\nHidden=true\n",
    )
    .unwrap();
    fs::write(
        system.join("terminal.desktop"),
        format!("{APP}Terminal=true\n"),
    )
    .unwrap();
    fs::write(
        system.join("background.desktop"),
        format!("{APP}NoDisplay=true\n"),
    )
    .unwrap();
    fs::write(
        system.join("missing.desktop"),
        format!("{APP}TryExec=/does/not/exist\n"),
    )
    .unwrap();
    fs::write(
        system.join("foreign.desktop"),
        format!("{APP}OnlyShowIn=ForeignDesktop;\n"),
    )
    .unwrap();
    fs::write(
        system.join("disabled.desktop"),
        format!("{APP}X-GNOME-Autostart-enabled=false\n"),
    )
    .unwrap();
    let entries = load_from([user, system]).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "background");
}
