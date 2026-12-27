//! Open a file with the right application.
//!
//! `aurora-open` is the one entry point the file manager, the document portal
//! and the launcher use for "the user double-clicked this". It resolves the
//! file's MIME type, asks `aurora-apps` for the default handler and starts it
//! through `aurora-appd` so third-party applications stay in their sandboxes.
//!
//! ```text
//! aurora-open photo.png              # default handler
//! aurora-open --with org.gnome.Loupe photo.png
//! aurora-open --candidates photo.png # list handlers, one per line
//! aurora-open --mime photo.png       # print the detected type only
//! aurora-open --set-default text/plain org.example.Editor
//! ```
//!
//! When nothing claims a type, the exit status is 3 and the `--candidates`
//! output is empty: the caller (the file manager) turns that into the
//! "no application for this file" dialog with an Open With list, instead of
//! silently doing nothing.
//!
//! `--dry-run` prints the command that would run, which is what the tests use.

use std::{env, path::PathBuf, process::ExitCode};

use anyhow::{Context, Result, bail};
use aurora_apps::{AppEntry, AppSource, PackageInstaller, Registry};

/// Nothing on the system claims this file's type.
const EXIT_NO_HANDLER: u8 = 3;

fn main() -> Result<ExitCode> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let mut path: Option<PathBuf> = None;
    let mut with: Option<String> = None;
    let mut list_candidates = false;
    let mut print_mime = false;
    let mut dry_run = false;
    let mut set_default: Option<(String, String)> = None;
    let mut inspect_app: Option<String> = None;

    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--help" | "-h" => {
                print_help();
                return Ok(ExitCode::SUCCESS);
            }
            "--with" => {
                with = Some(
                    arguments
                        .get(index + 1)
                        .context("--with needs an application id")?
                        .clone(),
                );
                index += 2;
            }
            "--candidates" | "--list" => {
                list_candidates = true;
                index += 1;
            }
            "--mime" => {
                print_mime = true;
                index += 1;
            }
            "--dry-run" => {
                dry_run = true;
                index += 1;
            }
            "--inspect-app" => {
                inspect_app = Some(
                    arguments
                        .get(index + 1)
                        .context("--inspect-app needs an application id")?
                        .clone(),
                );
                index += 2;
            }
            "--set-default" => {
                let mime = arguments
                    .get(index + 1)
                    .context("--set-default needs a MIME type and an application id")?
                    .clone();
                let app_id = arguments
                    .get(index + 2)
                    .context("--set-default needs a MIME type and an application id")?
                    .clone();
                set_default = Some((mime, app_id));
                index += 3;
            }
            other if other.starts_with('-') => bail!("unknown argument {other:?}"),
            other => {
                path = Some(PathBuf::from(other));
                index += 1;
            }
        }
    }

    if let Some(app_id) = inspect_app {
        let registry = Registry::load();
        let entry = registry.get(&app_id).or_else(|| {
            registry
                .entries()
                .iter()
                .find(|entry| entry.matches_window_id(&app_id))
        });
        let report = match entry {
            Some(entry) => {
                let icon_path = registry.app_icon_path(entry, 64);
                let icon_exists = icon_path.as_ref().is_some_and(|p| p.is_file());
                let icon_bytes = icon_path
                    .as_ref()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len())
                    .unwrap_or(0);
                let icon_ext = icon_path
                    .as_ref()
                    .and_then(|p| p.extension())
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                serde_json::json!({
                    "found": true,
                    "id": entry.id,
                    "name": entry.name,
                    "comment": entry.comment,
                    "source": entry.source.label(),
                    "categories": entry.categories,
                    "startup_wm_class": entry.startup_wm_class,
                    "icon_path": icon_path.as_ref().map(|p| p.display().to_string()),
                    "icon_exists": icon_exists,
                    "icon_bytes": icon_bytes,
                    "icon_ext": icon_ext,
                    "terminal": entry.terminal,
                })
            }
            None => serde_json::json!({
                "found": false,
                "id": app_id,
            }),
        };
        println!("{}", serde_json::to_string(&report)?);
        return Ok(ExitCode::SUCCESS);
    }

    if let Some((mime, app_id)) = set_default {
        let written = Registry::set_default(&mime, &app_id)
            .with_context(|| format!("recording {app_id} as the default for {mime}"))?;
        println!("{}", written.display());
        return Ok(ExitCode::SUCCESS);
    }

    let Some(path) = path else {
        bail!("no file given; pass a path or --help");
    };
    if !path.exists() {
        bail!("{} does not exist", path.display());
    }
    let mime = Registry::mime_of(&path);
    if print_mime {
        println!("{mime}");
        return Ok(ExitCode::SUCCESS);
    }

    if !list_candidates && with.is_none() && aurora_apps::is_truetype_path(&path) {
        let registry = Registry::load();
        if registry.configured_default_app(&mime).is_none() {
            let command = font_installer_command(&absolute_path(&path)?);
            if dry_run {
                println!("{}", shell_join(&command));
            } else {
                std::process::Command::new(&command[0])
                    .args(&command[1..])
                    .spawn()
                    .context("opening the font installer")?;
            }
            return Ok(ExitCode::SUCCESS);
        }
    }

    // Resolve packages before MIME handlers so a desktop file cannot
    // substitute an executable for the fixed installer.
    if !list_candidates
        && let Some(installer) = PackageInstaller::for_path(&path)
        && with
            .as_deref()
            .is_none_or(|id| id == installer.desktop_id())
    {
        let command = vec![installer_path(), absolute_path(&path)?];
        if dry_run {
            println!("{}", shell_join(&command));
        } else {
            std::process::Command::new(&command[0])
                .arg(&command[1])
                .spawn()
                .context("opening the application installer")?;
        }
        return Ok(ExitCode::SUCCESS);
    }
    let registry = Registry::load();
    if list_candidates {
        for entry in registry.open_with_candidates(&mime) {
            // `id<TAB>name` so a caller can show the name and act on the id.
            println!("{}\t{}", entry.id, entry.name);
        }
        return Ok(if registry.open_with_candidates(&mime).is_empty() {
            ExitCode::from(EXIT_NO_HANDLER)
        } else {
            ExitCode::SUCCESS
        });
    }

    let entry = match with {
        Some(app_id) => registry
            .get(&app_id)
            .with_context(|| format!("no application with id {app_id:?}"))?,
        None => match registry.default_app(&mime) {
            Some(entry) => entry,
            None => {
                eprintln!(
                    "no application is registered for {mime} ({}); pass --with <id>",
                    path.display()
                );
                return Ok(ExitCode::from(EXIT_NO_HANDLER));
            }
        },
    };

    let command = launch_command(entry, &absolute_path(&path)?);
    if command.is_empty() {
        return Ok(ExitCode::from(EXIT_NO_HANDLER));
    }
    if dry_run {
        println!("{}", shell_join(&command));
        return Ok(ExitCode::SUCCESS);
    }
    let (program, arguments) = command
        .split_first()
        .context("the launch command is empty")?;
    match std::process::Command::new(program).args(arguments).spawn() {
        Ok(child) => {
            if path.is_file()
                && let Ok(absolute) = std::path::absolute(&path)
                && let Err(err) = aurora_common::settings::FilePlaces::record_recent_file(&absolute)
            {
                eprintln!("could not record recent file: {err}");
            }
            eprintln!(
                "opened {} with {} (pid {})",
                path.display(),
                entry.name,
                child.id()
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => {
            eprintln!("could not start {}: {err}", program.display());
            Ok(ExitCode::FAILURE)
        }
    }
}

fn print_help() {
    println!(
        "aurora-open [--with <app-id>] [--candidates] [--mime] [--dry-run] <file>\n\
         aurora-open --set-default <mime> <app-id>\n\
         \n\
         Opens a file with the application registered for its MIME type.\n\
         Third-party applications run in their sandbox through aurora-appd.\n\
         Exit status 3 means no application claims the file's type."
    );
}

/// The command that starts `entry` for `path`.
///
/// Flatpak's document portal supplies a sandbox-visible path for the selected
/// file, even when the application has no permission to read its directory.
pub fn launch_command(entry: &AppEntry, path: &std::path::Path) -> Vec<PathBuf> {
    // These image-shipped clients already run in the desktop session. Their
    // fixed binaries need the selected host path to edit a file or list a
    // directory. User desktop entries must still go through appd.
    if let AppSource::System { desktop_file } = &entry.source {
        let program = match entry.id.as_str() {
            "aurora-editor" if path.is_file() => Some("aurora-editor"),
            "aurora-files" if path.is_dir() => Some("aurora-files"),
            _ => None,
        };
        if let Some(program) = program
            && desktop_file.as_path()
                == std::path::Path::new("/usr/share/applications")
                    .join(format!("{program}.desktop"))
        {
            return vec![sibling(program), path.to_owned()];
        }
    }
    if entry.id == aurora_apps::FONT_INSTALLER_ID
        && aurora_apps::is_truetype_path(path)
        && matches!(&entry.source, AppSource::System { desktop_file }
            if desktop_file == &PathBuf::from("/usr/share/applications/aurora-font-install.desktop"))
    {
        return font_installer_command(path);
    }
    // Explicit Open With uses the same fixed system installer. A user desktop
    // file with a matching name or Exec= cannot opt out of the app sandbox.
    if let Some(installer) = [PackageInstaller::AppImage, PackageInstaller::Flatpak]
        .into_iter()
        .find(|installer| installer.desktop_id() == entry.id)
        && matches!(&entry.source, AppSource::System { desktop_file }
            if desktop_file == &PathBuf::from("/usr/share/applications")
                .join(format!("{}.desktop", installer.desktop_id())))
    {
        return vec![installer_path(), path.to_path_buf()];
    }
    let appd = appd_path();
    let mut command = vec![appd];
    match &entry.source {
        AppSource::SteamGame { .. } => return vec![],
        AppSource::Flatpak { app_id } => {
            command.push(PathBuf::from("flatpak"));
            command.push(PathBuf::from("--id"));
            command.push(PathBuf::from(app_id));
            command.push(PathBuf::from("--file"));
            command.push(path.to_path_buf());
        }
        AppSource::AppImage { .. } => {
            command.push(PathBuf::from("app-image"));
            command.push(PathBuf::from("--id"));
            command.push(PathBuf::from(&entry.id));
            command.push(PathBuf::from("--"));
            command.push(path.to_path_buf());
        }
        AppSource::System { .. } => {
            command.push(PathBuf::from("run"));
            command.push(PathBuf::from("--id"));
            command.push(PathBuf::from(&entry.id));
            command.push(PathBuf::from("--"));
            command.extend(entry.launch_parts().into_iter().map(PathBuf::from));
            command.push(path.to_path_buf());
        }
    }
    command
}

fn installer_path() -> PathBuf {
    sibling("aurora-app-installer")
}

fn font_installer_command(path: &std::path::Path) -> Vec<PathBuf> {
    vec![
        sibling("aurora-picker"),
        "--install-font".into(),
        path.to_owned(),
    ]
}

fn sibling(program: &str) -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(program)))
        .unwrap_or_else(|| PathBuf::from("/usr/bin").join(program))
}

fn absolute_path(path: &std::path::Path) -> Result<PathBuf> {
    // Preserve the selected leaf so the installer's O_NOFOLLOW check can
    // reject a substituted symlink instead of silently following its target.
    Ok(if path.is_absolute() {
        path.to_owned()
    } else {
        env::current_dir()?.join(path)
    })
}

/// `aurora-appd` next to this binary, or on PATH.
fn appd_path() -> PathBuf {
    if let Some(sibling) = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("aurora-appd")))
        .filter(|path| path.is_file())
    {
        return sibling;
    }
    PathBuf::from("aurora-appd")
}

/// Quote arguments that contain whitespace so `--dry-run` output can be read
/// (and copied into a shell) without ambiguity.
fn shell_join(command: &[PathBuf]) -> String {
    command
        .iter()
        .map(|argument| {
            let text = argument.to_string_lossy();
            if text.is_empty() || text.contains([' ', '\t', '"', '\'']) {
                format!("{:?}", text)
            } else {
                text.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_apps::{AppEntry, AppSource, Icon};

    fn entry(source: AppSource, exec: &[&str]) -> AppEntry {
        AppEntry {
            id: "org.example.App".to_string(),
            name: "Example".to_string(),
            comment: String::new(),
            icon: Icon::None,
            startup_wm_class: None,
            exec: exec.iter().map(|part| part.to_string()).collect(),
            source,
            categories: Vec::new(),
            mime_types: vec!["text/plain".to_string()],
            terminal: false,
        }
    }

    #[test]
    fn a_system_app_is_started_through_appd_with_the_path() {
        let app = entry(
            AppSource::System {
                desktop_file: PathBuf::from("/usr/share/applications/x.desktop"),
            },
            &["/usr/bin/editor"],
        );
        let command = launch_command(&app, std::path::Path::new("/tmp/notes.txt"));
        let text = command
            .iter()
            .map(|part| part.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains("run --id org.example.App -- /usr/bin/editor"),
            "{text}"
        );
        assert!(text.ends_with("/tmp/notes.txt"), "{text}");
        assert!(
            text.contains("aurora-appd"),
            "the launch must go through aurora-appd: {text}"
        );
    }

    #[test]
    fn only_image_shipped_entries_open_fixed_installers() {
        for (installer, path) in [
            (PackageInstaller::AppImage, "/tmp/notes.AppImage"),
            (PackageInstaller::Flatpak, "/tmp/notes.flatpakref"),
        ] {
            let path = std::path::Path::new(path);
            let desktop = format!("{}.desktop", installer.desktop_id());
            let mut app = entry(
                AppSource::System {
                    desktop_file: PathBuf::from("/usr/share/applications").join(&desktop),
                },
                &["/tmp/untrusted-program"],
            );
            app.id = installer.desktop_id().to_owned();
            assert_eq!(
                launch_command(&app, path),
                vec![installer_path(), path.to_owned()]
            );
            app.source = AppSource::System {
                desktop_file: PathBuf::from("/home/user/.local/share/applications").join(desktop),
            };
            assert!(launch_command(&app, path)[0].ends_with("aurora-appd"));
        }
    }

    #[test]
    fn a_flatpak_is_started_through_the_flatpak_command() {
        let app = entry(
            AppSource::Flatpak {
                app_id: "org.example.Flat".to_string(),
            },
            &["/usr/bin/flatpak", "run", "org.example.Flat"],
        );
        let command = launch_command(&app, std::path::Path::new("/tmp/a b.png"));
        let text = command
            .iter()
            .map(|part| part.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains("flatpak --id org.example.Flat --file"),
            "{text}"
        );
        assert!(text.ends_with("/tmp/a b.png"));
    }

    #[test]
    fn the_packaged_editor_opens_the_selected_file_in_the_session() {
        let mut app = entry(
            AppSource::System {
                desktop_file: PathBuf::from("/usr/share/applications/aurora-editor.desktop"),
            },
            &["/usr/bin/untrusted"],
        );
        app.id = "aurora-editor".to_string();
        let file = env::current_exe().unwrap();
        assert_eq!(
            launch_command(&app, &file),
            vec![sibling("aurora-editor"), file.clone()]
        );

        app.source = AppSource::System {
            desktop_file: PathBuf::from(
                "/home/user/.local/share/applications/aurora-editor.desktop",
            ),
        };
        assert_eq!(launch_command(&app, &file)[0], appd_path());
    }

    #[test]
    fn shell_join_quotes_paths_with_spaces() {
        let command = vec![
            PathBuf::from("/usr/bin/appd"),
            PathBuf::from("run"),
            PathBuf::from("/tmp/a b.txt"),
        ];
        assert_eq!(shell_join(&command), "/usr/bin/appd run \"/tmp/a b.txt\"");
    }
}
