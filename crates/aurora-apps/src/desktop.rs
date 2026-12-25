//! One desktop directory for the Shell, search index and Steam shortcuts.
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
};

pub fn desktop_dir() -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let dirs = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    resolve(&home, env::var("XDG_DESKTOP_DIR").ok().as_deref(), &dirs)
}

fn resolve(home: &Path, explicit: Option<&str>, dirs: &str) -> Option<PathBuf> {
    if !home.is_absolute() {
        return None;
    }
    let value = explicit
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dirs.lines().find_map(|line| {
                let (key, val) = line.split_once('=')?;
                (key.trim() == "XDG_DESKTOP_DIR").then(|| val.trim().trim_matches('"'))
            })
        })
        .unwrap_or("$HOME/Desktop");
    // xdg-user-dirs uses HOME itself to disable a location. Never expose
    // every file in a user's home as a side effect of that setting.
    if value == "$HOME" || value == "${HOME}" {
        return None;
    }
    let path = value
        .strip_prefix("$HOME/")
        .or_else(|| value.strip_prefix("${HOME}/"))
        .filter(|rest| !rest.starts_with('/'))
        .map_or_else(|| PathBuf::from(value), |rest| home.join(rest));
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Some(home.join("Desktop"));
    }
    (path != home && path.parent().is_some()).then_some(path)
}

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
