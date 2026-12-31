#[test]
fn desktop_directory_respects_overrides_and_disabled_accounts() {
    let home = Path::new("/home/test");
    let dirs = "# location\nXDG_DESKTOP_DIR = \"$HOME/我的 桌面\"";
    assert_eq!(resolve(home, None, dirs), Some(home.join("我的 桌面")));
    assert_eq!(
        resolve(home, Some("/data/desk"), dirs),
        Some("/data/desk".into())
    );
    for bad in ["relative", "$HOME/../bad", "$HOME//etc"] {
        assert_eq!(resolve(home, Some(bad), dirs), Some(home.join("Desktop")));
    }
    for disabled in ["$HOME", "$HOME/", "/home/test", "/"] {
        assert_eq!(resolve(home, Some(disabled), dirs), None);
    }
    assert_eq!(resolve(home, None, ""), Some(home.join("Desktop")));
}
