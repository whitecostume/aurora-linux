use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn replacement_and_other_ids_do_not_inherit_grants() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("test.AppImage");
    let id = AppId::parse("test").unwrap();
    let mut settings = Settings::default();
    let install = || {
        let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))
            .unwrap();
        file.persist(&image).unwrap();
        generation(&image).unwrap()
    };
    let initial = install();
    settings
        .screenshot_grants
        .insert(id.to_string(), initial.clone());
    assert!(matches(&settings, &id, &initial));
    assert!(!matches(
        &settings,
        &AppId::parse("other").unwrap(),
        &initial
    ));
    assert!(!matches(&settings, &id, &install()));
    let link = dir.path().join("link");
    symlink(image, &link).unwrap();
    assert!(generation(&link).is_err());
}

#[test]
fn legacy_grant_requires_the_original_regular_executable() {
    let root = tempfile::tempdir().unwrap();
    let active = root.path().join("active");
    let folder = active.join("files/extra/bundle");
    fs::create_dir_all(&folder).unwrap();
    let executable = folder.join("photo-editor");
    let marker = active.join("deploy");
    fs::write(&marker, "data").unwrap();
    fs::write(&executable, "test").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let id = AppId::parse("org.example.Photos").unwrap();
    let mut settings = Settings::default();
    settings
        .screenshot_grants
        .insert(id.to_string(), generation(&executable).unwrap());
    let stamp = generation(&marker).unwrap();
    assert!(matches_installation(&settings, &id, &marker, &stamp));
    assert!(!matches_installation(
        &settings,
        &AppId::parse("another").unwrap(),
        &marker,
        &stamp
    ));
    let moved = root.path().join("old");
    fs::rename(&executable, &moved).unwrap();
    symlink(&moved, &executable).unwrap();
    settings
        .screenshot_grants
        .insert(id.to_string(), generation(&moved).unwrap());
    assert!(!matches_installation(&settings, &id, &marker, &stamp));
}
