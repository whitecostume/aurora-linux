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

#[cfg(test)]
include!("desktop/direct_tests.rs");
