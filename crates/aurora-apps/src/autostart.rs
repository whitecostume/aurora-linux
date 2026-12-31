//! XDG autostart entries shared by Settings and the session's sandbox launcher.

use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use crate::{AppEntry, AppSource, Parsed, parse_desktop_entry_with_visibility, valid_id};

pub fn load() -> io::Result<Vec<AppEntry>> {
    let user = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    let system = env::var_os("XDG_CONFIG_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    let directories = user
        .into_iter()
        .chain(env::split_paths(&system).filter(|path| path.is_absolute()))
        .map(|path| path.join("autostart"));
    load_from(directories)
}

fn load_from(directories: impl IntoIterator<Item = PathBuf>) -> io::Result<Vec<AppEntry>> {
    let mut decided = BTreeSet::new();
    let mut entries = Vec::new();
    for directory in directories {
        let files = match fs::read_dir(directory) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for file in files {
            let path = file?.path();
            let Some(id) = path.file_stem().and_then(|id| id.to_str()) else {
                continue;
            };
            if path.extension().and_then(|extension| extension.to_str()) != Some("desktop")
                || !valid_id(id)
                || id.len() > 200
                || id.contains("..")
                || !decided.insert(id.to_owned())
            {
                continue;
            }
            if let Ok(text) = read_desktop(&path)
                && let Parsed::Show(entry) =
                    parse_desktop_entry_with_visibility(&text, id, &path, true)
                && !entry.terminal
            {
                entries.push(*entry);
            }
        }
    }
    entries.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(entries)
}

fn read_desktop(path: &Path) -> io::Result<String> {
    // A user entry can be a symlink, including a link to a non-regular file.
    // Check the opened file and avoid blocking when the target is a FIFO.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    const MAX_SIZE: u64 = 64 * 1024;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_SIZE {
        return Err(io::Error::other("invalid autostart file"));
    }
    let mut text = String::new();
    file.take(MAX_SIZE + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_SIZE {
        return Err(io::Error::other("autostart file is too large"));
    }
    Ok(text)
}

/// Installed desktop entries and XDG entries may refer to the same app.
pub fn target(app: &AppEntry) -> &str {
    match &app.source {
        AppSource::Flatpak { app_id } => app_id,
        _ => &app.id,
    }
}

/// Login applications always use the normal third-party sandbox. Entries
/// that require the shell's trusted direct launch are not candidates.
pub fn supports_launch(app: &AppEntry) -> bool {
    if matches!(app.source, AppSource::SteamGame { .. }) {
        return false;
    }
    let id = target(app);
    if app.terminal || !valid_id(id) || id.len() > 200 || id.contains("..") {
        return false;
    }
    if let AppSource::System { desktop_file } = &app.source
        && desktop_file.starts_with("/usr/share/applications")
        && matches!(
            app.id.as_str(),
            "aurora-files"
                | "aurora-settings"
                | "aurora-store"
                | "aurora-term"
                | "org.aurora.Calendar"
                | "org.gnome.NetworkDisplays"
        )
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests;
