use super::*;
use std::os::unix::fs::PermissionsExt as _;

fn tempdir(tag: &str) -> PathBuf {
    let path = env::temp_dir().join(format!(
        "aurora-apps-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn isolated_mimeapps(test_name: &str) -> Option<PathBuf> {
    const FIXTURE_DIR: &str = "AURORA_APPS_TEST_MIMEAPPS_DIR";
    if let Some(root) = env::var_os(FIXTURE_DIR) {
        return Some(root.into());
    }

    // Set the override at process startup so parallel tests cannot see it.
    let root = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env::current_exe().unwrap())
        .args(["--exact", test_name])
        .env(FIXTURE_DIR, root.path())
        .env("AURORA_MIMEAPPS", root.path().join("mimeapps.list"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{test_name} in isolated environment:\n{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    None
}

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
}

#[test]
fn exec_splitting_drops_field_codes_and_keeps_quotes() {
    assert_eq!(
        split_exec("firefox %u"),
        vec!["firefox".to_string()],
        "%u is a placeholder, not an argument"
    );
    assert_eq!(
        split_exec("env FOO=bar /usr/bin/app --flag %F"),
        vec![
            "env".to_string(),
            "FOO=bar".to_string(),
            "/usr/bin/app".to_string(),
            "--flag".to_string()
        ]
    );
    assert_eq!(
        split_exec(r#""/opt/My App/run" --name "hello world""#),
        vec![
            "/opt/My App/run".to_string(),
            "--name".to_string(),
            "hello world".to_string()
        ]
    );
    assert!(
        split_exec("%U").is_empty(),
        "a line of placeholders is empty"
    );
}

#[test]
fn parsing_extracts_the_launcher_fields() {
    let dir = tempdir("parse");
    let path = dir.join("org.example.App.desktop");
    write(
        &path,
        "[Desktop Entry]\n\
             Type=Application\n\
             Name=Example\n\
             Comment=Does example things\n\
             Exec=/usr/bin/example %U\n\
             Icon=example\n\
             Categories=Utility;Development;\n\
             MimeType=text/plain;text/x-example;\n",
    );
    let text = fs::read_to_string(&path).unwrap();
    let Parsed::Show(entry) = parse_desktop_entry(&text, "org.example.App", &path) else {
        panic!("the entry should be shown");
    };
    assert_eq!(entry.name, "Example");
    assert_eq!(entry.comment, "Does example things");
    assert_eq!(entry.exec, vec!["/usr/bin/example".to_string()]);
    assert_eq!(entry.icon, Icon::Named("example".to_string()));
    assert_eq!(entry.categories, vec!["Utility", "Development"]);
    assert_eq!(entry.mime_types, vec!["text/plain", "text/x-example"]);
    assert_eq!(entry.program(), "example");
    assert!(matches!(entry.source, AppSource::System { .. }));
}

#[test]
fn hidden_no_display_and_non_application_entries_are_not_shown() {
    let dir = tempdir("hidden");
    let cases = [
        (
            "hidden.desktop",
            "Type=Application\nHidden=true\nName=X\nExec=x\n",
            "hidden",
        ),
        (
            "nodisplay.desktop",
            "Type=Application\nNoDisplay=true\nName=X\nExec=x\n",
            "nodisplay",
        ),
        (
            "link.desktop",
            "Type=Link\nName=X\nURL=https://example.com\n",
            "link",
        ),
        ("noexec.desktop", "Type=Application\nName=X\n", "noexec"),
    ];
    for (name, body, tag) in cases {
        let path = dir.join(name);
        write(&path, &format!("[Desktop Entry]\n{body}"));
        let text = fs::read_to_string(&path).unwrap();
        match parse_desktop_entry(&text, tag, &path) {
            Parsed::Show(_) => panic!("{name} must not be shown"),
            Parsed::Hidden | Parsed::Skip => {}
        }
    }
}

#[test]
fn a_flatpak_exec_line_is_recognised() {
    let dir = tempdir("flatpak");
    let path = dir.join("com.example.App.desktop");
    write(
        &path,
        "[Desktop Entry]\nType=Application\nName=Flat\nExec=/usr/bin/flatpak run --branch=stable com.example.App\n",
    );
    let text = fs::read_to_string(&path).unwrap();
    let Parsed::Show(entry) = parse_desktop_entry(&text, "com.example.App", &path) else {
        panic!("the entry should be shown");
    };
    assert_eq!(
        entry.source,
        AppSource::Flatpak {
            app_id: "com.example.App".to_string()
        }
    );
    assert_eq!(entry.program(), "com.example.App");
}

#[test]
fn the_first_application_directory_wins_and_hidden_masks() {
    let root = tempdir("precedence");
    let system = root.join("system");
    let user = root.join("user");
    write(
        &system.join("dup.desktop"),
        "[Desktop Entry]\nType=Application\nName=System Copy\nExec=/usr/bin/dup\n",
    );
    write(
        &user.join("dup.desktop"),
        "[Desktop Entry]\nType=Application\nName=User Copy\nExec=/home/u/dup\n",
    );
    write(
        &user.join("removed.desktop"),
        "[Desktop Entry]\nHidden=true\n",
    );
    write(
        &system.join("removed.desktop"),
        "[Desktop Entry]\nType=Application\nName=Removed\nExec=/usr/bin/removed\n",
    );
    let registry = Registry::load_from(&[user, system], None);
    let entry = registry.get("dup").expect("the user copy wins");
    assert_eq!(entry.name, "User Copy");
    assert!(
        registry.get("removed").is_none(),
        "Hidden=true in the user directory removes the system entry"
    );
}

#[test]
fn search_matches_name_id_and_category() {
    let root = tempdir("search");
    write(
        &root.join("apps/org.mozilla.firefox.desktop"),
        "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox\nCategories=Network;WebBrowser;\n",
    );
    write(
        &root.join("apps/org.gnome.TextEditor.desktop"),
        "[Desktop Entry]\nType=Application\nName=Text Editor\nExec=gnome-text-editor\nCategories=Utility;TextEditor;\n",
    );
    let registry = Registry::load_from(&[root.join("apps")], None);
    assert_eq!(registry.len(), 2);
    assert_eq!(registry.search("fire").len(), 1);
    assert_eq!(registry.search("TEXT EDITOR").len(), 1);
    assert_eq!(registry.search("browser").len(), 1, "category search");
    assert_eq!(
        registry.search("").len(),
        2,
        "an empty query lists everything"
    );
    assert_eq!(registry.search("nothing-matches").len(), 0);
}

#[test]
fn mime_lookup_and_the_configured_default() {
    let Some(root) = isolated_mimeapps("tests::mime_lookup_and_the_configured_default") else {
        return;
    };
    write(
        &root.join("apps/org.example.Plain.desktop"),
        "[Desktop Entry]\nType=Application\nName=Plain\nExec=/usr/bin/plain\nMimeType=text/plain;\n",
    );
    write(
        &root.join("apps/org.example.Fancy.desktop"),
        "[Desktop Entry]\nType=Application\nName=Fancy\nExec=/usr/bin/fancy\nMimeType=text/plain;text/markdown;\n",
    );
    let mimeapps = root.join("mimeapps.list");
    write(
        &mimeapps,
        "[Default Applications]\ntext/plain=org.example.Plain.desktop;\n\n[Added Associations]\ntext/plain=org.example.Fancy.desktop;\n",
    );
    let registry = Registry::load_from(&[root.join("apps")], None);
    assert_eq!(registry.for_mime("text/plain").len(), 2);
    assert_eq!(
        registry
            .default_app("text/plain")
            .map(|entry| entry.id.as_str()),
        Some("org.example.Plain"),
        "mimeapps.list takes precedence over the first registry entry"
    );
    // Without a configured default the first registry entry is used.
    assert_eq!(
        registry
            .default_app("text/markdown")
            .map(|entry| entry.id.as_str()),
        Some("org.example.Fancy")
    );
    assert!(registry.default_app("image/png").is_none());
}

#[test]
fn mimeapps_parsing_ignores_other_sections() {
    let text = "[Added Associations]\ntext/plain=bad.desktop;\n[Default Applications]\ntext/plain=good.desktop;other.desktop;\n";
    assert_eq!(
        default_from_mimeapps(text, "text/plain").as_deref(),
        Some("good.desktop")
    );
    assert_eq!(
        default_from_mimeapps("[Default Applications]\ntext/plain=\n", "text/plain"),
        None
    );
    assert_eq!(default_from_mimeapps("", "text/plain"), None);
}

#[test]
fn appimages_are_discovered_from_the_install_directory() {
    let root = tempdir("appimage");
    let apps = root.join("apps");
    write(
        &apps.join("keep.desktop"),
        "[Desktop Entry]\nType=Application\nName=Keep\nExec=/usr/bin/keep\n",
    );
    let appimages = root.join("appimages");
    fs::create_dir_all(&appimages).unwrap();
    let image = appimages.join("Fancy Tool.AppImage");
    fs::write(&image, b"#!/bin/sh\n").unwrap();
    fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
    // A non-executable file in the directory is not an application.
    fs::write(appimages.join("notes.txt"), b"hi").unwrap();
    let registry = Registry::load_from(&[apps], Some(&appimages));
    assert_eq!(registry.len(), 2);
    let entry = registry
        .get("fancy-tool")
        .expect("the AppImage is registered");
    assert_eq!(entry.name, "Fancy Tool");
    assert_eq!(
        entry.exec,
        vec![
            image.to_string_lossy().into_owned(),
            "--appimage-extract-and-run".to_string()
        ]
    );
    assert!(matches!(entry.source, AppSource::AppImage { .. }));
}

#[test]
fn a_manifest_supplies_the_appimage_name_icon_and_mime_types() {
    let root = tempdir("appimage-manifest");
    let appimages = root.join("appimages");
    fs::create_dir_all(&appimages).unwrap();
    let image = appimages.join("tool-1.2.AppImage");
    fs::write(&image, b"#!/bin/sh\n").unwrap();
    fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
    // The installer extracts an icon next to the image and records the
    // payload's own metadata.
    fs::write(appimages.join("tool-1.2.png"), b"icon").unwrap();
    let manifest = AppImageManifest {
        name: Some("Fancy Tool".to_string()),
        comment: Some("A fancy tool".to_string()),
        icon: Some("tool-1.2.png".to_string()),
        categories: vec!["Utility".to_string()],
        mime_types: vec!["text/plain".to_string()],
        version: Some("1.2".to_string()),
        ..Default::default()
    };
    write_appimage_manifest(&image, &manifest).unwrap();
    assert_eq!(
        appimage_manifest_path(&image),
        appimages.join("tool-1.2.json")
    );

    let registry = Registry::load_from(&[], Some(&appimages));
    assert_eq!(registry.len(), 1, "the manifest itself is not an app");
    let entry = registry
        .get("tool-1.2")
        .expect("registered from the image name");
    assert!(entry.matches_window_id("Fancy Tool"));
    assert_eq!(entry.name, "Fancy Tool", "the manifest name wins");
    assert_eq!(entry.comment, "A fancy tool");
    assert_eq!(
        entry.icon,
        Icon::Path(appimages.join("tool-1.2.png")),
        "a relative icon resolves beside the image"
    );
    assert_eq!(entry.categories, vec!["Utility"]);
    assert_eq!(entry.mime_types, vec!["text/plain"]);
    assert_eq!(registry.for_mime("text/plain").len(), 1);
}

#[test]
fn a_corrupt_manifest_falls_back_to_the_filename() {
    let root = tempdir("appimage-bad-manifest");
    let appimages = root.join("appimages");
    fs::create_dir_all(&appimages).unwrap();
    let image = appimages.join("Broken App.AppImage");
    fs::write(&image, b"#!/bin/sh\n").unwrap();
    fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(appimages.join("Broken App.json"), b"not json").unwrap();
    let registry = Registry::load_from(&[], Some(&appimages));
    let entry = registry.get("broken-app").expect("still registered");
    assert_eq!(entry.name, "Broken App");
    assert_eq!(entry.comment, "AppImage");
    assert_eq!(entry.icon, Icon::None);
}

#[test]
fn localized_names_prefer_the_language_then_fall_back() {
    let values = vec![
        ("".to_string(), "Files".to_string()),
        ("zh_CN".to_string(), "文件".to_string()),
    ];
    // The test process' own locale decides; both answers are valid, but a
    // localized hit must never be the empty string.
    let chosen = localized(&values).unwrap();
    assert!(chosen == "Files" || chosen == "文件");
    assert_eq!(
        localized(&[("".to_string(), "Only".to_string())]).as_deref(),
        Some("Only")
    );
    assert_eq!(localized(&[]), None);
}

#[test]
fn tile_colour_and_initial_are_stable() {
    let root = tempdir("tile");
    write(
        &root.join("apps/org.example.Zebra.desktop"),
        "[Desktop Entry]\nType=Application\nName=zebra\nExec=/usr/bin/zebra\n",
    );
    let registry = Registry::load_from(&[root.join("apps")], None);
    let entry = &registry.entries()[0];
    assert_eq!(entry.initial(), "Z");
    assert_eq!(entry.tile_index(), entry.tile_index());
    assert!(entry.tile_index() < 8);
}

#[test]
fn icons_are_resolved_through_the_theme_directories() {
    let root = tempdir("icons");
    let png = root.join("share/icons/hicolor/128x128/apps/example.png");
    write(&png, "not really a png");
    let found = find_icon("example", &[root.join("share")]).expect("the icon is found");
    assert_eq!(found, png);
    assert!(find_icon("missing", &[root.join("share")]).is_none());
}

#[test]
fn the_aurora_theme_wins_over_the_system_themes() {
    // P0 installs the design's icon theme at icons/Aurora. A first-party
    // icon must come from there even when hicolor also has a file with the
    // same legacy name, or the redesign would never show up.
    let root = tempdir("aurora-icons");
    let share = root.join("share");
    let legacy = share.join("icons/hicolor/48x48/apps/system-file-manager.png");
    write(&legacy, "hicolor copy");
    let design = share.join("icons/Aurora/48x48/apps/system-file-manager.png");
    write(&design, "aurora copy");

    let found = find_icon("system-file-manager", std::slice::from_ref(&share)).unwrap();
    assert_eq!(found, design, "the Aurora theme must be searched first");
}

#[test]
fn status_icons_are_found_too() {
    // The system/UI icons (wifi, battery, ...) live in a `status`
    // subdirectory; the shell looks them up by plain name.
    let root = tempdir("status-icons");
    let share = root.join("share");
    let icontheme = share.join("icons/Aurora");
    let icon = icontheme.join("24x24/status/wifi.png");
    write(&icon, "png");
    let found = find_icon("wifi", std::slice::from_ref(&share)).expect("status icon found");
    assert_eq!(found, icon);
}

#[test]
fn a_larger_size_beats_the_scalable_directory() {
    // The launcher draws 56 px icons: a 512 px PNG looks better than an
    // SVG the caller cannot decode. The order is a contract, not taste.
    let root = tempdir("icon-sizes");
    let share = root.join("share");
    let theme = share.join("icons/Aurora");
    let scalable = theme.join("scalable/apps/files.svg");
    write(&scalable, "svg");
    let large = theme.join("512x512/apps/files.png");
    write(&large, "png");
    let found = find_icon("files", std::slice::from_ref(&share)).unwrap();
    assert_eq!(found, large);
}

#[test]
fn a_size_request_picks_the_nearest_raster_that_is_not_smaller() {
    // The Dock draws 38 px cells and the launcher 56 px tiles. Selecting
    // the 512 px master and shrinking it nearest-neighbour destroys thin
    // strokes, so the pick must be the next size up from the request.
    let root = tempdir("icon-for-size");
    let share = root.join("share");
    for size in [16, 24, 32, 48, 64, 128, 256, 512] {
        let path = share
            .join("icons/Aurora")
            .join(format!("{size}x{size}/apps/files.png"));
        write(&path, "png");
    }
    let dirs = std::slice::from_ref(&share);
    assert_eq!(
        icon_for_size("files", dirs, 38),
        Some(share.join("icons/Aurora/48x48/apps/files.png")),
        "38 px must come from the 48 px master, not the 512 px one"
    );
    assert_eq!(
        icon_for_size("files", dirs, 56),
        Some(share.join("icons/Aurora/64x64/apps/files.png")),
        "56 px must come from the 64 px master"
    );
    assert_eq!(
        icon_for_size("files", dirs, 16),
        Some(share.join("icons/Aurora/16x16/apps/files.png")),
        "an exact size wins outright"
    );
    assert_eq!(
        icon_for_size("files", dirs, 14),
        Some(share.join("icons/Aurora/16x16/apps/files.png")),
        "below the smallest size, the smallest is used"
    );
    assert_eq!(
        icon_for_size("files", dirs, 1024),
        Some(share.join("icons/Aurora/512x512/apps/files.png")),
        "above the largest size, the largest is used"
    );
}

#[test]
fn a_size_request_falls_back_to_whatever_the_theme_has() {
    let root = tempdir("icon-for-size-fallback");
    let share = root.join("share");
    let scalable = share.join("icons/hicolor/scalable/apps/third.svg");
    write(&scalable, "svg");
    assert_eq!(
        icon_for_size("third", std::slice::from_ref(&share), 38),
        Some(scalable),
        "a PNG-less theme must still answer through the SVG fallback"
    );
    assert_eq!(
        icon_for_size("missing", std::slice::from_ref(&share), 38),
        None
    );
}

#[test]
fn extensions_map_to_mime_types() {
    let cases = [
        ("notes.txt", "text/plain"),
        ("README.md", "text/plain"),
        ("photo.PNG", "image/png"),
        (
            "document.DOCX",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (
            "sheet.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        (
            "slides.pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        ("report.odt", "application/vnd.oasis.opendocument.text"),
        ("archive.tar.gz", "application/x-compressed-tar"),
        ("archive.tar", "application/x-tar"),
        ("song.flac", "audio/flac"),
        ("clip.mp4", "video/mp4"),
        ("tool.AppImage", "application/vnd.appimage"),
        ("tool.bin", "application/octet-stream"),
        ("app.desktop", "application/x-desktop"),
        ("no-extension", "application/octet-stream"),
    ];
    for (name, expected) in cases {
        assert_eq!(
            mime_from_extension(Path::new(name)),
            expected,
            "{name} should be {expected}"
        );
    }
}

#[test]
fn writing_a_default_preserves_other_sections() {
    let original = "[Added Associations]\ntext/plain=old.desktop;\n\n[Default Applications]\nimage/png=viewer.desktop;\n";
    let updated = rewritten_mimeapps(original, "text/plain", "org.example.Editor");
    assert!(updated.contains("[Added Associations]\ntext/plain=old.desktop;"));
    assert!(updated.contains("image/png=viewer.desktop;"));
    assert!(updated.contains("text/plain=org.example.Editor;"));
    // Replacing an existing key keeps one line.
    let replaced = rewritten_mimeapps(&updated, "image/png", "org.example.Viewer");
    assert_eq!(replaced.matches("image/png=").count(), 1);
    assert!(replaced.contains("image/png=org.example.Viewer;"));
}

#[test]
fn writing_a_default_creates_the_section_when_missing() {
    let updated = rewritten_mimeapps("", "text/plain", "org.example.Editor.desktop");
    assert_eq!(
        updated,
        "[Default Applications]\ntext/plain=org.example.Editor.desktop;\n"
    );
    let from_other =
        rewritten_mimeapps("[Added Associations]\na/b=x.desktop;\n", "c/d", "y.desktop");
    assert!(from_other.starts_with("[Added Associations]"));
    assert!(from_other.contains("[Default Applications]\nc/d=y.desktop;"));
}

#[test]
fn the_configured_default_round_trips_through_the_file() {
    let Some(root) =
        isolated_mimeapps("tests::the_configured_default_round_trips_through_the_file")
    else {
        return;
    };
    let mimeapps = root.join("mimeapps.list");
    write(
        &root.join("apps/org.example.Editor.desktop"),
        "[Desktop Entry]\nType=Application\nName=Editor\nExec=/usr/bin/editor\nMimeType=text/plain;\n",
    );
    let registry = Registry::load_from(&[root.join("apps")], None);
    assert!(registry.default_app("text/plain").is_some());
    let path = Registry::set_default("text/plain", "org.example.Editor").unwrap();
    let before = fs::read(&path).unwrap();
    for (mime, id) in [
        ("text/plain\nimage/png", "org.example.Other"),
        ("text/plain", "other.desktop;forged"),
        ("text/plain=other", "org.example.Other"),
    ] {
        assert_eq!(
            Registry::set_default(mime, id).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        desktop_file_id("org.example.Editor.desktop"),
        "org.example.Editor.desktop"
    );
    assert_eq!(path, mimeapps);
    let text = fs::read_to_string(&mimeapps).unwrap();
    // The spec's form is the desktop file name, so other desktops and
    // `xdg-mime` can read what Aurora wrote.
    assert!(text.contains("text/plain=org.example.Editor.desktop;"));
    assert_eq!(
        default_from_mimeapps(&text, "text/plain").as_deref(),
        Some("org.example.Editor.desktop")
    );
    assert_eq!(
        registry
            .configured_default_app("text/plain")
            .map(|entry| entry.id.as_str()),
        Some("org.example.Editor"),
        "a spec-form default resolves to the entry"
    );
}

#[test]
fn a_default_written_by_another_desktop_is_honoured() {
    let Some(root) = isolated_mimeapps("tests::a_default_written_by_another_desktop_is_honoured")
    else {
        return;
    };
    // GNOME and Xfce write the desktop file name; a registry whose ids are
    // stems must still find that entry.
    write(
        &root.join("apps/org.example.Viewer.desktop"),
        "[Desktop Entry]\nType=Application\nName=Viewer\nExec=/usr/bin/viewer\nMimeType=text/plain;\n",
    );
    write(
        &root.join("mimeapps.list"),
        "[Default Applications]\ntext/plain=org.example.Viewer.desktop;\n",
    );
    let registry = Registry::load_from(&[root.join("apps")], None);
    assert_eq!(
        registry
            .configured_default_app("text/plain")
            .map(|entry| entry.id.as_str()),
        Some("org.example.Viewer")
    );
}

#[test]
fn open_with_lists_every_claiming_app() {
    let root = tempdir("open-with");
    write(
        &root.join("apps/one.desktop"),
        "[Desktop Entry]\nType=Application\nName=One\nExec=/usr/bin/one\nMimeType=text/plain;\n",
    );
    write(
        &root.join("apps/two.desktop"),
        "[Desktop Entry]\nType=Application\nName=Two\nExec=/usr/bin/two\nMimeType=text/plain;image/png;\n",
    );
    let registry = Registry::load_from(&[root.join("apps")], None);
    let candidates = registry.open_with_candidates("text/plain");
    assert_eq!(candidates.len(), 2);
    assert_eq!(registry.open_with_candidates("image/png").len(), 1);
    assert!(registry.open_with_candidates("audio/mpeg").is_empty());
}

#[test]
fn a_claiming_entry_is_not_a_configured_default() {
    let Some(root) = isolated_mimeapps("tests::a_claiming_entry_is_not_a_configured_default")
    else {
        return;
    };
    // The file manager must be able to tell "the user chose this" from
    // "this app merely claims the type", otherwise its Open With dialog is
    // unreachable.
    write(
        &root.join("apps/only.desktop"),
        "[Desktop Entry]\nType=Application\nName=Only\nExec=/usr/bin/only\nMimeType=text/plain;\n",
    );
    let registry = Registry::load_from(&[root.join("apps")], None);
    assert!(registry.default_app("text/plain").is_some(), "fallback");
    assert!(
        registry.configured_default_app("text/plain").is_none(),
        "nothing was configured yet"
    );
}

#[test]
fn mime_aliases_resolve_to_the_page_row() {
    // The same type under catalogue aliases must land on one row, or the
    // page would offer two settings for the same thing.
    assert_eq!(
        default_type_for_mime("image/x-png"),
        Some(("Images", "image/png"))
    );
    assert_eq!(
        default_type_for_mime("image/pjpeg"),
        Some(("Photos (JPEG)", "image/jpeg"))
    );
    assert_eq!(
        default_type_for_mime("application/xhtml+xml"),
        Some(("Web pages", "text/html"))
    );
    assert_eq!(
        default_type_for_mime("text/x-shellscript"),
        Some(("Scripts", "application/x-shellscript"))
    );
    // An exact hit works, and a type the page does not offer is None.
    assert_eq!(
        default_type_for_mime("application/pdf"),
        Some(("PDF", "application/pdf"))
    );
    assert_eq!(default_type_for_mime("inode/blockdevice"), None);
    assert_eq!(default_type_for_mime("application/x-nonsense"), None);
}

#[test]
fn every_page_row_has_a_unique_mime_and_label() {
    let mut mimes = std::collections::HashSet::new();
    let mut labels = std::collections::HashSet::new();
    for (label, mime) in DEFAULT_TYPES {
        assert!(mimes.insert(mime), "duplicate mime {mime}");
        assert!(labels.insert(label), "duplicate label {label}");
        assert!(!label.is_empty());
        // A row whose type cannot be found again is dead weight.
        assert_eq!(
            default_type_for_mime(mime).map(|(_, found)| found),
            Some(mime),
            "{mime} does not resolve back to its own row"
        );
    }
}

#[test]
fn a_row_says_what_would_actually_open_the_file() {
    let configured = DefaultRow {
        label: "Plain text",
        mime: "text/plain",
        current: Some("Editor".to_string()),
        candidates: vec!["Editor".to_string(), "Viewer".to_string()],
    };
    assert_eq!(configured.description(), "Editor");
    assert!(configured.is_configured());

    // Nothing configured: the first claimant still opens it, and saying
    // "None" would be a lie.
    let fallback = DefaultRow {
        label: "Plain text",
        mime: "text/plain",
        current: None,
        candidates: vec!["First".to_string(), "Second".to_string()],
    };
    assert_eq!(fallback.description(), "First（第一个匹配）");
    assert!(!fallback.is_configured());

    let nothing = DefaultRow {
        label: "Fonts",
        mime: "font/ttf",
        current: None,
        candidates: Vec::new(),
    };
    assert_eq!(nothing.description(), "没有应用");
}

#[test]
fn the_page_rows_come_from_the_registry() {
    let Some(dir) = isolated_mimeapps("tests::the_page_rows_come_from_the_registry") else {
        return;
    };
    let apps = dir.join("apps");
    std::fs::create_dir_all(&apps).unwrap();
    write_entry(
        &apps,
        "org.example.Editor",
        "Type=Application\nName=Editor\nExec=editor %f\nMimeType=text/plain;\n",
    );
    write_entry(
        &apps,
        "org.example.Viewer",
        "Type=Application\nName=Viewer\nExec=viewer %f\nMimeType=text/plain;\n",
    );
    let registry = Registry::load_from(&[apps], None);
    let rows = default_rows(&registry);
    assert_eq!(rows.len(), DEFAULT_TYPES.len());
    let text = rows
        .iter()
        .find(|row| row.mime == "text/plain")
        .expect("the plain-text row exists");
    assert_eq!(
        text.candidates,
        vec!["Editor".to_string(), "Viewer".to_string()]
    );
    assert!(text.current.is_none(), "nothing is configured yet");
    // A type nobody claims still gets a row, so the page is a stable list.
    let fonts = rows
        .iter()
        .find(|row| row.mime == "font/ttf")
        .expect("the font row exists");
    assert!(fonts.candidates.is_empty());
    assert_eq!(fonts.description(), "没有应用");
}

#[test]
fn default_categories_set_and_restore_preserve_unrelated_entries() {
    let Some(dir) =
        isolated_mimeapps("tests::default_categories_set_and_restore_preserve_unrelated_entries")
    else {
        return;
    };
    let apps = dir.join("apps");
    std::fs::create_dir_all(&apps).unwrap();
    write_entry(
        &apps,
        "org.example.Editor",
        "Type=Application\nName=Editor\nExec=editor %f\nMimeType=text/plain;text/markdown;\n",
    );
    write_entry(
        &apps,
        "org.example.Viewer",
        "Type=Application\nName=Viewer\nExec=viewer %f\nMimeType=text/plain;text/markdown;\n",
    );
    let mimeapps = dir.join("mimeapps.list");
    std::fs::write(
        &mimeapps,
        "[Default Applications]\napplication/pdf=org.example.Pdf.desktop;\n\n[Added Associations]\ntext/plain=org.example.Editor.desktop;\n",
    )
    .unwrap();

    let registry = Registry::load_from(std::slice::from_ref(&apps), None);
    let rows = default_category_rows(&registry);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].category.id, "markdown");
    assert_eq!(rows[0].candidates.len(), 2);

    set_default_category(&DEFAULT_CATEGORIES[0], "org.example.Viewer").unwrap();
    let after_set = Registry::load_from(std::slice::from_ref(&apps), None);
    let rows_set = default_category_rows(&after_set);
    assert_eq!(rows_set[0].current_name.as_deref(), Some("Viewer"));
    assert_eq!(
        after_set
            .configured_default_app("text/markdown")
            .map(|e| e.id.as_str()),
        Some("org.example.Viewer")
    );
    assert_eq!(
        after_set
            .configured_default_app("text/plain")
            .map(|e| e.id.as_str()),
        Some("org.example.Viewer")
    );

    restore_default_categories().unwrap();
    let content = std::fs::read_to_string(&mimeapps).unwrap();
    assert!(
        !content.contains("text/markdown="),
        "markdown override should be removed: {content}"
    );
    assert!(
        content.contains("application/pdf=org.example.Pdf.desktop;"),
        "unrelated defaults must be preserved: {content}"
    );
    assert!(
        content.contains("[Added Associations]\ntext/plain=org.example.Editor.desktop;"),
        "other sections must be preserved: {content}"
    );
}

#[test]
fn empty_txt_file_refines_zerosize_to_text_plain() {
    assert_eq!(
        refine_detected_mime(
            Path::new("/home/u/Desktop/3.txt"),
            "application/x-zerosize\n"
        ),
        Some("text/plain".to_string())
    );
    assert_eq!(
        refine_detected_mime(Path::new("/home/u/Desktop/3.txt"), "inode/x-empty"),
        Some("text/plain".to_string())
    );
    assert_eq!(
        refine_detected_mime(
            Path::new("/home/u/Desktop/gbk.txt"),
            "application/octet-stream"
        ),
        Some("text/plain".to_string())
    );
    assert_eq!(
        refine_detected_mime(
            Path::new("/home/u/Desktop/3.txt"),
            "text/plain; charset=utf-8"
        ),
        Some("text/plain".to_string())
    );
    // Unknown empty files must stay unhandled so the Open With dialog still opens.
    assert_eq!(
        refine_detected_mime(
            Path::new("/home/u/Desktop/B.aurora-unknown"),
            "application/x-zerosize"
        ),
        Some("application/x-zerosize".to_string())
    );
}

#[test]
fn configured_default_app_falls_through_missing_entries() {
    let Some(dir) =
        isolated_mimeapps("tests::configured_default_app_falls_through_missing_entries")
    else {
        return;
    };
    let apps = dir.join("apps");
    std::fs::create_dir_all(&apps).unwrap();
    write_entry(
        &apps,
        "aurora-editor",
        "Type=Application\nName=Text Editor\nExec=/usr/bin/aurora-editor %f\nMimeType=text/plain;\n",
    );
    let mimeapps = dir.join("mimeapps.list");
    std::fs::write(
        &mimeapps,
        "[Default Applications]\ntext/plain=missing.app.desktop;aurora-editor.desktop;\n",
    )
    .unwrap();
    let registry = Registry::load_from(&[apps], None);
    assert_eq!(
        registry
            .configured_default_app("text/plain")
            .map(|entry| entry.id.as_str()),
        Some("aurora-editor")
    );
}

/// Write one desktop entry, creating the directory.
fn write_entry(directory: &std::path::Path, id: &str, body: &str) {
    std::fs::write(
        directory.join(format!("{id}.desktop")),
        format!("[Desktop Entry]\n{body}"),
    )
    .unwrap();
}
