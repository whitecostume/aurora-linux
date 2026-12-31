use super::*;
use std::process::Command;
#[test]
fn a_script_renamed_to_appimage_is_rejected_without_running_it() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("malicious.AppImage");
    fs::write(&path, "#!/bin/sh\ntouch /tmp/aurora-should-never-run\n").unwrap();
    assert!(Source::open(&path).is_err());
}
#[test]
fn a_failed_commit_restores_existing_payload_and_manifest() {
    let root = tempfile::tempdir().unwrap();
    let manifest = root.path().join("app.json");
    let payload = root.path().join("app.AppImage");
    let new = root.path().join("new.json");
    fs::write(&manifest, b"old manifest").unwrap();
    fs::write(&payload, b"old payload").unwrap();
    fs::write(&new, b"new manifest").unwrap();
    let files = vec![
        (new, manifest.clone()),
        (root.path().join("missing"), payload.clone()),
    ];
    assert!(commit(&files, root.path()).is_err());
    assert_eq!(fs::read(manifest).unwrap(), b"old manifest");
    assert_eq!(fs::read(payload).unwrap(), b"old payload");
}
#[test]
fn cancellation_prevents_any_install_directory_write() {
    let control = Control::default();
    control.cancelled.store(true, Ordering::Release);
    assert!(control.checkpoint().is_err());
}

fn fixture(root: &Path) -> PathBuf {
    let source = root.join("Notes.AppImage");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/make-test-appimage.py");
    assert!(
        Command::new("python3")
            .arg(script)
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    source
}

#[test]
fn cancelling_a_real_copy_preserves_the_previous_version_and_cleans_staging() {
    let root = tempfile::tempdir().unwrap();
    let path = fixture(root.path());
    let source = Source::open(&path).unwrap();
    let directory = root.path().join("installed");
    let control = Control::default();
    install(&source, &directory, false, &control, |_| {}).unwrap();
    let payload = source.destination(&directory);
    let manifest = appimage_manifest_path(&payload);
    let old = fs::read(&payload).unwrap();
    let old_manifest = fs::read(&manifest).unwrap();
    let result = install(&source, &directory, true, &control, |progress| {
        if matches!(progress.phase, Phase::Copy) && progress.fraction > 0.0 {
            control.cancelled.store(true, Ordering::Release);
        }
    });
    assert!(result.is_err());
    assert_eq!(fs::read(payload).unwrap(), old);
    assert_eq!(fs::read(manifest).unwrap(), old_manifest);
    assert!(!fs::read_dir(&directory).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".install-")
    }));
}

#[test]
fn a_corrupt_archive_does_not_replace_the_installed_app() {
    let root = tempfile::tempdir().unwrap();
    let path = fixture(root.path());
    let directory = root.path().join("installed");
    install(
        &Source::open(&path).unwrap(),
        &directory,
        false,
        &Control::default(),
        |_| {},
    )
    .unwrap();
    let original = fs::read(directory.join("Notes.AppImage")).unwrap();
    // Keep the Type 2 header/superblock so inspection succeeds; truncate
    // actual compressed data so the system reader reports corruption.
    let bytes = fs::read(&path).unwrap();
    let mut corrupted = bytes.clone();
    corrupted[4096 + 96..].fill(0xff);
    fs::write(&path, corrupted).unwrap();
    let result = install(
        &Source::open(&path).unwrap(),
        &directory,
        true,
        &Control::default(),
        |_| {},
    );
    assert!(result.is_err());
    assert_eq!(
        fs::read(directory.join("Notes.AppImage")).unwrap(),
        original
    );
}

#[test]
fn source_symlinks_are_rejected() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let path = fixture(root.path());
    let link = root.path().join("linked.AppImage");
    symlink(path, &link).unwrap();
    assert!(Source::open(&link).is_err());
}

#[test]
fn installation_uses_the_inspected_inode_if_the_source_path_is_replaced() {
    let root = tempfile::tempdir().unwrap();
    let path = fixture(root.path());
    let source = Source::open(&path).unwrap();
    let expected = fs::read(&path).unwrap();
    fs::rename(&path, root.path().join("original")).unwrap();
    fs::write(&path, b"replaced path").unwrap();
    let directory = root.path().join("installed");
    install(&source, &directory, false, &Control::default(), |_| {}).unwrap();
    assert_eq!(
        fs::read(directory.join("Notes.AppImage")).unwrap(),
        expected
    );
}
