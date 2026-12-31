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
        desktop_file: PathBuf::from("/home/user/.local/share/applications/aurora-editor.desktop"),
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
