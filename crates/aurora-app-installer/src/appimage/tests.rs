use super::*;

fn tempdir(tag: &str) -> PathBuf {
    let path = env::temp_dir().join(format!(
        "aurora-appimage-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn desktop_fields_are_read_from_an_extracted_root() {
    let root = tempdir("fields");
    fs::create_dir_all(root.join("usr/share/applications")).unwrap();
    fs::write(
        root.join("usr/share/applications/fancy.desktop"),
        "[Desktop Entry]
             Type=Application
             Name=Fancy Tool
             Comment=Does fancy things
             Icon=fancy
             Version=1.2
             Categories=Utility;Graphics;
             MimeType=image/png;
",
    )
    .unwrap();
    let metadata = read_extracted(&root).unwrap();
    let manifest = metadata.manifest;
    assert_eq!(manifest.name.as_deref(), Some("Fancy Tool"));
    assert_eq!(manifest.comment.as_deref(), Some("Does fancy things"));
    assert_eq!(manifest.version.as_deref(), Some("1.2"));
    assert_eq!(manifest.categories, vec!["Utility", "Graphics"]);
    assert_eq!(manifest.mime_types, vec!["image/png"]);
    // The icon is not present, so none is recorded.
    assert_eq!(manifest.icon, None);
    assert!(metadata.icon_source.is_none());
}

#[test]
fn an_icon_is_found_beside_the_desktop_file_or_in_a_theme_directory() {
    let root = tempdir("icon");
    fs::create_dir_all(root.join("usr/share/applications")).unwrap();
    fs::create_dir_all(root.join("usr/share/icons/hicolor/256x256/apps")).unwrap();
    fs::write(
        root.join("usr/share/applications/fancy.desktop"),
        "[Desktop Entry]
Type=Application
Name=Fancy
Icon=fancy
",
    )
    .unwrap();
    fs::write(
        root.join("usr/share/icons/hicolor/256x256/apps/fancy.png"),
        b"png",
    )
    .unwrap();
    let metadata = read_extracted(&root).unwrap();
    assert_eq!(metadata.manifest.icon.as_deref(), Some("fancy.png"));
    assert_eq!(
        metadata.icon_source.as_deref(),
        Some(
            root.join("usr/share/icons/hicolor/256x256/apps/fancy.png")
                .as_path()
        )
    );

    // An absolute Icon= inside the tree also resolves.
    let root2 = tempdir("icon-abs");
    fs::create_dir_all(root2.join("usr/share/applications")).unwrap();
    fs::create_dir_all(root2.join("opt/fancy")).unwrap();
    fs::write(
        root2.join("usr/share/applications/fancy.desktop"),
        "[Desktop Entry]
Type=Application
Name=Fancy
Icon=/opt/fancy/logo.png
",
    )
    .unwrap();
    fs::write(root2.join("opt/fancy/logo.png"), b"png").unwrap();
    let metadata = read_extracted(&root2).unwrap();
    assert_eq!(metadata.manifest.icon.as_deref(), Some("logo.png"));
    assert_eq!(
        metadata.icon_source.as_deref(),
        Some(root2.join("opt/fancy/logo.png").as_path())
    );
}

#[test]
fn an_appimage_without_a_desktop_file_reports_why() {
    let root = tempdir("no-desktop");
    fs::create_dir_all(root.join("usr/bin")).unwrap();
    let err = read_extracted(&root).unwrap_err().to_string();
    assert!(err.contains("no .desktop"), "{err}");
}

#[test]
fn installing_rejects_a_renamed_shell_script() {
    let root = tempdir("invalid-install");
    let source = root.join("fake.AppImage");
    fs::write(&source, b"#!/bin/sh\nexit 0\n").unwrap();
    assert!(install(&source, false).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn metadata_symlinks_and_icon_traversal_cannot_read_host_files() {
    use std::os::unix::fs::symlink;
    let root = tempdir("host-paths");
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.png");
    fs::write(&secret, b"host marker").unwrap();
    symlink(&secret, root.join("icon.png")).unwrap();
    assert!(locate_icon(&root, "icon").is_none());
    assert!(
        locate_icon(
            &root,
            &format!(
                "../{}/secret.png",
                outside.path().file_name().unwrap().to_string_lossy()
            )
        )
        .is_none()
    );
    symlink(&secret, root.join("bad.desktop")).unwrap();
    assert!(read_extracted(&root).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn svg_icons_and_desktop_id_are_extracted_with_png_preferred() {
    let root = tempdir("svg-icon");
    fs::create_dir_all(root.join("usr/share/applications")).unwrap();
    fs::create_dir_all(root.join("usr/share/icons/hicolor/scalable/apps")).unwrap();
    fs::write(
        root.join("usr/share/applications/org.kde.kdenlive.desktop"),
        "[Desktop Entry]\nType=Application\nName=Kdenlive\nIcon=org.kde.kdenlive\n",
    )
    .unwrap();
    fs::write(
        root.join("usr/share/icons/hicolor/scalable/apps/org.kde.kdenlive.svg"),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    )
    .unwrap();
    let metadata = read_extracted(&root).unwrap();
    assert_eq!(
        metadata.manifest.desktop_id.as_deref(),
        Some("org.kde.kdenlive")
    );
    assert_eq!(
        metadata.manifest.icon.as_deref(),
        Some("org.kde.kdenlive.svg")
    );
    assert_eq!(
        detect_icon_extension(metadata.icon_source.as_deref().unwrap()),
        Some("svg")
    );
    fs::remove_dir_all(root).unwrap();
}
