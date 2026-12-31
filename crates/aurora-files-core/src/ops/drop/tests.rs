use super::*;
#[test]
fn drop_uri_round_trip_and_rejections() {
    let files = [
        PathBuf::from("/dir/a #%?\n.txt"),
        PathBuf::from(OsString::from_vec(b"/raw\xff".to_vec())),
    ];
    assert_eq!(paths(&uris(&files)).unwrap(), files);
    assert_eq!(
        paths("# comment\nfile://localhost/a%20b\nfile:///a%20b").unwrap(),
        [PathBuf::from("/a b")]
    );
    for line in [
        "file:///",
        "file://remote/document",
        "file:///a/%2E%2e/b",
        "file:///a%00",
        "file:///a%0Z",
        "file:///a%2fb",
        "/plain",
        "https://example.org",
    ] {
        assert!(paths(line).is_err(), "{line}");
    }
}
#[test]
fn clipboard_paste_duplicates_in_place_and_rejects_recursive_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("notes.txt");
    fs::write(&file, b"notes").unwrap();
    let report = paste(vec![file.clone(), tmp.path().to_owned()], tmp.path());
    assert_eq!(report.done, [file]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(
        fs::read(tmp.path().join("notes (2).txt")).unwrap(),
        b"notes"
    );
}

#[test]
fn drop_cross_device_defers_to_copy_and_preserves_source() {
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    if tmp.path().metadata().unwrap().dev() == other.path().metadata().unwrap().dev() {
        return;
    }
    let path = tmp.path().join("cross.txt");
    fs::write(&path, b"cross volume").unwrap();
    assert_eq!(move_or_defer(&path, other.path()).unwrap(), path);
    let dest = copy(&path, other.path()).unwrap();
    assert_eq!(fs::read(dest).unwrap(), fs::read(&path).unwrap());
}

#[test]
fn drop_copies_without_clobbering_and_moves_only_with_consent() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("desk");
    fs::create_dir(&dir).unwrap();
    let a = tmp.path().join("a.txt");
    fs::write(&a, b"abc").unwrap();
    std::os::unix::fs::symlink("missing", dir.join("a.txt")).unwrap();
    assert_eq!(copy(&a, &dir).unwrap(), dir.join("a (2).txt"));
    assert!(a.exists() && dir.join("a.txt").is_symlink());
    assert!(move_or_defer(tmp.path(), &dir).is_err());
    assert_eq!(move_or_defer(&a, &dir).unwrap(), dir.join("a (3).txt"));
    assert!(!a.exists());
    fs::write(&a, b"read only").unwrap();
    let mut mode = a.metadata().unwrap().permissions();
    mode.set_readonly(true);
    fs::set_permissions(&a, mode).unwrap();
    assert_eq!(
        fs::read(copy(&move_or_defer(&a, &dir).unwrap(), &dir).unwrap()).unwrap(),
        b"read only"
    );
    assert!(a.exists());
}

#[test]
fn validate_trash_target_blocks_escapes_and_allows_safe_files_and_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("safe.txt");
    fs::write(&file, b"ok").unwrap();
    assert!(validate_trash_target(&file).is_ok());

    // Symlink inside a safe dir pointing at /etc/passwd: trashing moves
    // the symlink itself, not /etc/passwd, so validating the link succeeds.
    let link = tmp.path().join("link-to-etc");
    std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
    assert!(validate_trash_target(&link).is_ok());

    // A symlinked parent directory escaping into /etc must be rejected.
    let escape_dir = tmp.path().join("etc-alias");
    std::os::unix::fs::symlink("/etc", &escape_dir).unwrap();
    assert!(validate_trash_target(&escape_dir.join("hosts")).is_err());

    // Direct system roots, parent traversal, and relative paths fail.
    for bad in [
        Path::new("/"),
        Path::new("/home"),
        Path::new("/var/home"),
        Path::new("/var/log"),
        Path::new("/etc/hosts"),
        Path::new("/usr/bin"),
        Path::new("relative.txt"),
        &tmp.path().join("../safe.txt"),
    ] {
        assert!(validate_trash_target(bad).is_err(), "{}", bad.display());
    }

    // On bootc systems `/home` symlinks to `/var/home`: files inside
    // `/var/home/<user>/...` must not be rejected as protected `/var` paths,
    // while `/var`, `/var/home` itself, and `/var/log/...` remain blocked.
    assert!(!is_protected_system_path(Path::new(
        "/var/home/alice/Desktop/3.txt"
    )));
    assert!(is_protected_system_path(Path::new("/var")));
    assert!(is_protected_system_path(Path::new("/var/home")));
    assert!(is_protected_system_path(Path::new("/home")));
    assert!(is_protected_system_path(Path::new("/var/log/messages")));
}
