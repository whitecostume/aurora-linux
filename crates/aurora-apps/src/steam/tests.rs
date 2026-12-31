use super::*;

#[test]
fn only_fixed_numeric_game_routes_are_imported() {
    for cmd in [
        "sh -c steam steam://rungameid/12",
        "/tmp/steam steam://rungameid/1",
        "steam steam://rungameid/12 %U",
        "steam steam://rungameid/1;id",
        "steam steam://rungameid/+1",
        "steam steam://install/1",
        "steam steam://rungameid/１２",
        "steam steam://rungameid/1\nExec=bad",
        "steam steam://rungameid/1\nTerminal=true",
    ] {
        assert_eq!(game_id(&format!("[Desktop Entry]\nExec={cmd}")), None);
    }
    let home = tempfile::tempdir().unwrap();
    let (dirs, icons) = paths(
        home.path(),
        home.path().join("Desktop"),
        home.path().join(".local/share"),
    );
    let read = || {
        let mut entries = vec![];
        scan_dirs(&mut entries, dirs.clone(), icons.clone());
        entries
    };
    fs::create_dir_all(&icons[0]).unwrap();
    let png = icons[0].join("steam_icon_42.png");
    fs::write(&png, []).unwrap();
    for d in &dirs {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join("test.desktop"),"[Desktop Entry]\nName=Test\nType=Application\nExec=steam steam://rungameid/42\nIcon=/tmp/untrusted.png").unwrap();
    }
    let games = read();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].id, "steam-game-42");
    assert_eq!(games[0].icon, Icon::Path(png));
    assert!(!autostart::supports_launch(&games[0]));
    assert_eq!(
        appd_args(42),
        ["flatpak", "--id", STEAM, "--", "steam://rungameid/42"]
    );
    for d in &dirs {
        fs::remove_file(d.join("test.desktop")).unwrap();
    }
    std::os::unix::fs::symlink("/dev/null", dirs[0].join("link.desktop")).unwrap();
    assert!(read().is_empty());
}
