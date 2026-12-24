use std::{collections::BTreeSet, env, path::Path, process::Command};

use anyhow::{Context, Result};
use aurora_apps::{AppEntry, AppSource, Registry, autostart};
use aurora_common::settings::Settings;

pub fn start() -> Result<()> {
    let settings = Settings::load();
    let registry = Registry::load();
    let xdg = autostart::load().context("reading XDG startup applications")?;
    let applications = xdg
        .iter()
        .filter(|app| !settings.disabled_autostart.contains(&app.id))
        .chain(
            settings
                .startup_apps
                .iter()
                .filter(|(_, enabled)| **enabled)
                .filter_map(|(id, _)| registry.get(id)),
        );
    let exe = env::current_exe()?;
    let mut started = BTreeSet::new();
    let mut children = Vec::new();
    for app in applications {
        let Some(mut command) = launch_command(&exe, app) else {
            continue;
        };
        if started.contains(autostart::target(app)) {
            continue;
        }
        match command.spawn() {
            Ok(child) => {
                started.insert(autostart::target(app));
                let id = app.id.clone();
                children.push(std::thread::spawn(move || wait_for_child(id, child)));
            }
            Err(error) => eprintln!("could not start login application {}: {error}", app.id),
        }
    }
    // Each appd process owns its payload. The reapers free short-lived
    // children while the session unit stays active for the long-lived ones.
    for child in children {
        let _ = child.join();
    }
    Ok(())
}

fn wait_for_child(id: String, mut child: std::process::Child) {
    match child.wait() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("login application {id} exited with {status}"),
        Err(error) => eprintln!("could not wait for login application {id}: {error}"),
    }
}

fn launch_command(exe: &Path, app: &AppEntry) -> Option<Command> {
    if !autostart::supports_launch(app) {
        return None;
    }
    let mut command = Command::new(exe);
    match &app.source {
        AppSource::SteamGame { .. } => return None,
        AppSource::Flatpak { app_id } => {
            command.args(["flatpak", "--id", app_id]);
        }
        AppSource::AppImage { .. } => {
            command.args(["app-image", "--id", &app.id]);
        }
        AppSource::System { .. } => {
            command.args(["run", "--id", &app.id, "--"]).args(&app.exec);
        }
    }
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_apps::Icon;

    #[test]
    fn login_launches_use_the_normal_sandboxes() {
        let exe = Path::new("/usr/bin/aurora-appd");
        let mut app = AppEntry {
            id: "org.example.Test".into(),
            name: "Test".into(),
            comment: String::new(),
            icon: Icon::None,
            startup_wm_class: None,
            exec: vec!["/usr/bin/test-client".into(), "--login".into()],
            source: AppSource::System {
                desktop_file: "/etc/xdg/autostart/org.example.Test.desktop".into(),
            },
            categories: vec![],
            mime_types: vec![],
            terminal: false,
        };
        let command = launch_command(exe, &app).unwrap();
        assert_eq!(command.get_program(), exe.as_os_str());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                "run",
                "--id",
                "org.example.Test",
                "--",
                "/usr/bin/test-client",
                "--login"
            ]
        );
        app.source = AppSource::Flatpak {
            app_id: "org.example.Flatpak".into(),
        };
        assert_eq!(
            launch_command(exe, &app)
                .unwrap()
                .get_args()
                .collect::<Vec<_>>(),
            ["flatpak", "--id", "org.example.Flatpak"]
        );
        app.source = AppSource::AppImage {
            path: "/some/image.AppImage".into(),
        };
        assert_eq!(
            launch_command(exe, &app)
                .unwrap()
                .get_args()
                .collect::<Vec<_>>(),
            ["app-image", "--id", "org.example.Test"]
        );
    }
}
