//! Treat Steam's writable shortcut directories as data, never as application roots.
use super::*;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;

const STEAM: &str = "com.valvesoftware.Steam";

const GAME_PREFIX: &str = "steam-game-";

pub fn is_game_id(id: &str) -> bool {
    id.strip_prefix(GAME_PREFIX).is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

pub fn appd_args(game: u64) -> [String; 5] {
    [
        "flatpak".into(),
        "--id".into(),
        STEAM.into(),
        "--".into(),
        format!("steam://rungameid/{game}"),
    ]
}

fn desktop(home: &Path) -> PathBuf {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let configured = env::var("XDG_DESKTOP_DIR").ok().or_else(|| {
        let text = fs::read_to_string(config.join("user-dirs.dirs")).ok()?;
        text.lines().find_map(|line| {
            line.trim()
                .strip_prefix("XDG_DESKTOP_DIR=")
                .map(|v| v.trim_matches('"').to_owned())
        })
    });
    if let Some(dir) = configured {
        let path = dir
            .strip_prefix("$HOME/")
            .map(|p| home.join(p))
            .unwrap_or_else(|| PathBuf::from(dir));
        if path.is_absolute()
            && !path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return path;
        }
    }
    home.join("Desktop")
}

fn paths(home: &Path, desktop: PathBuf, data: PathBuf) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let steam = home.join(".var/app").join(STEAM);
    let dirs = vec![
        desktop,
        steam.join("Desktop"),
        steam.join(".local/share/applications"),
    ];
    let mut icons = vec![];
    for root in [
        steam.join(".local/share/icons"),
        steam.join(".icons"),
        data.join("icons"),
        home.join(".icons"),
    ] {
        for size in [128, 256, 512, 96, 64, 48, 32, 24, 16] {
            icons.push(root.join(format!("hicolor/{size}x{size}/apps")));
        }
        icons.push(root);
    }
    (dirs, icons)
}

fn roots() -> Option<(Vec<PathBuf>, Vec<PathBuf>)> {
    let home = PathBuf::from(env::var_os("HOME")?);
    Some(paths(&home, desktop(&home), user_data_dir()?))
}

fn safe_dir(path: &Path) -> bool {
    path.ancestors().all(|p| !p.is_symlink())
}

pub fn watch_paths() -> Vec<PathBuf> {
    let Some((mut dirs, icons)) = roots() else {
        return vec![];
    };
    dirs.extend(icons);
    dirs.retain(|p| safe_dir(p));
    dirs
}

fn game_id(text: &str) -> Option<u64> {
    let mut exec = None;
    let mut group = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            if group || line != "[Desktop Entry]" {
                return None;
            }
            group = true;
        } else if group
            && !line.starts_with('#')
            && let Some((key, value)) = line.split_once('=')
        {
            match key.trim() {
                "Exec" if exec.is_none() => exec = Some(value.trim()),
                "Exec" | "MimeType" | "TryExec" | "Path" => return None,
                "Terminal" if value.trim() != "false" => return None,
                k if k.starts_with("Exec[") => return None,
                _ => {}
            }
        }
    }
    let words: Vec<_> = exec?.split_ascii_whitespace().collect();
    let uri = match words.as_slice() {
        ["steam", uri] | ["flatpak" | "/usr/bin/flatpak", "run", STEAM, uri] => *uri,
        _ => return None,
    };
    let digits = uri.strip_prefix("steam://rungameid/")?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

pub(super) fn scan(entries: &mut Vec<AppEntry>) {
    if let Some((dirs, icons)) = roots() {
        scan_dirs(entries, dirs, icons);
    }
}

fn scan_dirs(entries: &mut Vec<AppEntry>, dirs: Vec<PathBuf>, icons: Vec<PathBuf>) {
    for dir in dirs.into_iter().filter(|p| safe_dir(p)) {
        let Ok(files) = fs::read_dir(dir) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "desktop")
                || !file.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            let Ok(file) = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
            else {
                continue;
            };
            let mut text = String::new();
            if !matches!(file.take(65537).read_to_string(&mut text), Ok(1..=65536)) {
                continue;
            }
            let Some(game) = game_id(&text) else { continue };
            let id = format!("{GAME_PREFIX}{game}");
            if entries.iter().any(|e| e.id == id) {
                continue;
            }
            let Parsed::Show(raw) = parse_desktop_entry(&text, &id, &path) else {
                continue;
            };
            let png = format!("steam_icon_{game}.png");
            let icon = icons
                .iter()
                .map(|dir| dir.join(&png))
                .find(|p| p.is_file() && !p.is_symlink() && safe_dir(p))
                .map(Icon::Path)
                .unwrap_or_else(|| Icon::Named(STEAM.into()));
            entries.push(AppEntry {
                id,
                name: raw.name,
                comment: String::new(),
                icon,
                startup_wm_class: None,
                exec: vec![],
                source: AppSource::SteamGame { game },
                categories: vec!["Game".into()],
                mime_types: vec![],
                terminal: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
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
}
