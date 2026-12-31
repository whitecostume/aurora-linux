use super::*;
use std::sync::Mutex;

/// The trash path comes from `XDG_DATA_HOME`, which is process-global, so
/// the tests that redirect it must not run concurrently with each other.
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Run `body` with `XDG_DATA_HOME` pointed at a private directory.
fn with_data_home<T>(data: &Path, body: impl FnOnce() -> T) -> T {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let previous = std::env::var_os("XDG_DATA_HOME");
    // SAFETY: guarded by ENV_LOCK, so no other test reads or writes the
    // variable while this closure runs.
    unsafe { std::env::set_var("XDG_DATA_HOME", data) };
    let result = body();
    match previous {
        Some(value) => unsafe { std::env::set_var("XDG_DATA_HOME", value) },
        None => unsafe { std::env::remove_var("XDG_DATA_HOME") },
    }
    result
}

fn tempdir(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "aurora-files-ops-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn unique_name_appends_a_counter_before_the_extension() {
    let dir = tempdir("unique");
    assert_eq!(
        unique_name(&dir, "a.txt"),
        "a.txt",
        "free name is untouched"
    );
    fs::write(dir.join("a.txt"), b"1").unwrap();
    assert_eq!(unique_name(&dir, "a.txt"), "a (2).txt");
    fs::write(dir.join("a (2).txt"), b"2").unwrap();
    assert_eq!(unique_name(&dir, "a.txt"), "a (3).txt");
    assert_eq!(unique_name(&dir, "README"), "README");
    fs::write(dir.join("README"), b"x").unwrap();
    assert_eq!(unique_name(&dir, "README"), "README (2)");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn copy_copies_files_and_directories_without_overwriting() {
    let root = tempdir("copy");
    let source = root.join("src");
    let destination = root.join("dst");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::create_dir_all(&destination).unwrap();
    fs::write(source.join("a.txt"), b"hello").unwrap();
    fs::write(source.join("nested/b.txt"), b"world").unwrap();

    // A directory copies as a whole under its own name.
    let report = copy_into(std::slice::from_ref(&source), &destination);
    assert!(report.ok(), "{report:?}");
    assert_eq!(
        fs::read_to_string(destination.join("src/a.txt")).unwrap(),
        "hello"
    );
    assert_eq!(
        fs::read_to_string(destination.join("src/nested/b.txt")).unwrap(),
        "world"
    );

    // A second copy of the same directory gets a free name instead of
    // merging into the first one.
    let report = copy_into(std::slice::from_ref(&source), &destination);
    assert!(report.ok(), "{report:?}");
    assert_eq!(
        fs::read_to_string(destination.join("src (2)/nested/b.txt")).unwrap(),
        "world"
    );

    // A file copy collides by name and is renamed, leaving the original
    // alone. `copy_into` reports the path it actually wrote.
    fs::write(destination.join("note.txt"), b"original").unwrap();
    let report = copy_into(&[source.join("a.txt")], &destination);
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.done.len(), 1);
    let copied = report.done[0].clone();
    assert_ne!(copied, destination.join("a.txt"), "the copy was renamed");
    assert_eq!(fs::read_to_string(&copied).unwrap(), "hello");
    assert_eq!(
        fs::read_to_string(destination.join("note.txt")).unwrap(),
        "original",
        "an unrelated file is untouched"
    );
    assert!(report.message.contains("Copied"), "{}", report.message);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn copy_reports_missing_sources_without_aborting_the_batch() {
    let root = tempdir("copy-missing");
    let destination = root.join("dst");
    fs::create_dir_all(&destination).unwrap();
    let present = root.join("present.txt");
    fs::write(&present, b"x").unwrap();
    let missing = root.join("gone.txt");
    let report = copy_into(&[missing.clone(), present.clone()], &destination);
    assert_eq!(report.done.len(), 1);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, missing);
    assert!(report.message.contains("1 failed"), "{}", report.message);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn move_moves_the_source_and_refuses_self_nesting() {
    let root = tempdir("move");
    let source = root.join("a");
    let destination = root.join("dst");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&destination).unwrap();
    fs::write(source.join("f.txt"), b"data").unwrap();

    // Moving a folder into itself is refused.
    let report = move_into(std::slice::from_ref(&source), &source.join("inner"));
    assert!(!report.ok());
    assert!(
        report.failed[0].1.contains("into itself"),
        "{:?}",
        report.failed
    );

    let report = move_into(std::slice::from_ref(&source), &destination);
    assert!(report.ok(), "{report:?}");
    assert!(!source.exists(), "the source is gone");
    assert_eq!(
        fs::read_to_string(destination.join("a/f.txt")).unwrap(),
        "data"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rename_validates_and_reports_collisions() {
    let root = tempdir("rename");
    let path = root.join("old.txt");
    fs::write(&path, b"x").unwrap();

    assert!(
        rename(&path, "").message.contains("required"),
        "an empty name is refused"
    );
    assert!(rename(&path, "a/b").message.contains("cannot contain"));
    assert!(rename(&path, "..").message.contains("cannot contain"));

    fs::write(root.join("taken.txt"), b"y").unwrap();
    let report = rename(&path, "taken.txt");
    assert!(!report.ok());
    assert!(report.message.contains("already exists"));

    let broken = root.join("broken");
    std::os::unix::fs::symlink("missing", &broken).unwrap();
    assert!(!rename(&path, "broken").ok());
    assert!(broken.is_symlink());
    let report = rename(&path, "new.txt");
    assert!(report.ok(), "{report:?}");
    assert!(root.join("new.txt").is_file());
    assert!(!path.exists());

    // Renaming to the same name is a no-op, not an error.
    let report = rename(&root.join("new.txt"), "new.txt");
    assert!(report.ok());
    assert_eq!(report.message, "Name unchanged");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn create_folder_picks_a_free_name() {
    let root = tempdir("mkdir");
    let first = create_folder(&root);
    assert!(first.ok(), "{first:?}");
    assert!(root.join("New folder").is_dir());
    let second = create_folder(&root);
    assert!(root.join("New folder (2)").is_dir(), "{:?}", second.done);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn trash_writes_the_record_and_parts_the_file() {
    let root = tempdir("trash");
    // The trash location is derived from XDG_DATA_HOME; point it at the
    // fixture so the host's real trash is untouched.
    let data = root.join("data");
    let file = root.join("note.txt");
    fs::write(&file, b"content").unwrap();
    let report = with_data_home(&data, || trash(&file));

    assert!(report.ok(), "{report:?}");
    assert!(!file.exists(), "the file left its directory");
    let parked = data.join("Trash/files/note.txt");
    assert_eq!(fs::read_to_string(&parked).unwrap(), "content");
    let record = data.join("Trash/info/note.txt.trashinfo");
    let body = fs::read_to_string(&record).unwrap();
    assert!(body.starts_with("[Trash Info]"), "{body}");
    let path_line = body
        .lines()
        .find(|line| line.starts_with("Path="))
        .expect("a Path= line");
    assert_eq!(
        percent_decode(path_line.trim_start_matches("Path=")),
        file.to_string_lossy(),
        "the original path is recorded"
    );
    assert!(
        body.lines().any(|line| line.starts_with("DeletionDate=")
            && line.len() == "DeletionDate=YYYY-MM-DDThh:mm:ss".len()),
        "the deletion date is well formed: {body}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn trashing_two_files_with_the_same_name_keeps_both() {
    let root = tempdir("trash-collide");
    let data = root.join("data");
    let a = root.join("a");
    let b = root.join("b");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("same.txt"), b"first").unwrap();
    fs::write(b.join("same.txt"), b"second").unwrap();
    let (first, second) = with_data_home(&data, || {
        (trash(&a.join("same.txt")), trash(&b.join("same.txt")))
    });

    assert!(first.ok() && second.ok());
    assert_eq!(
        fs::read_to_string(data.join("Trash/files/same.txt")).unwrap(),
        "first"
    );
    assert_eq!(
        fs::read_to_string(data.join("Trash/files/same (2).txt")).unwrap(),
        "second",
        "the second one is parked under a free name"
    );
    assert!(data.join("Trash/info/same (2).txt.trashinfo").is_file());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn trashing_a_directory_removes_the_tree() {
    let root = tempdir("trash-dir");
    let data = root.join("data");
    let directory = root.join("folder");
    fs::create_dir_all(directory.join("inner")).unwrap();
    fs::write(directory.join("inner/f.txt"), b"x").unwrap();
    let report = with_data_home(&data, || trash(&directory));
    assert!(report.ok(), "{report:?}");
    assert!(!directory.exists());
    assert!(data.join("Trash/files/folder/inner/f.txt").is_file());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn trash_and_restore_preserve_the_record_across_filesystems() {
    let source = tempfile::tempdir_in("/dev/shm").unwrap();
    let data = tempfile::tempdir_in("/tmp").unwrap();
    let source = source.path().join("folder");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("note.txt"), b"recover me").unwrap();
    std::os::unix::fs::symlink("missing", source.join("dangling")).unwrap();
    // Assert this is a copy-and-remove test even on systems with unusual
    // temporary directory mounts.
    assert_eq!(
        rename_without_replacing(&source, &data.path().join("probe"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::CrossesDevices
    );
    with_data_home(data.path(), || {
        let report = trash(&source);
        assert!(report.ok(), "{report:?}");
        assert!(!source.exists());
        let listed = list_trash();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].original, source);
        let report = restore(&listed[0]);
        assert!(report.ok(), "{report:?}");
        assert!(list_trash().is_empty());
    });
    assert_eq!(fs::read(source.join("note.txt")).unwrap(), b"recover me");
    assert_eq!(
        fs::read_link(source.join("dangling")).unwrap(),
        Path::new("missing")
    );
}

#[test]
fn failed_cross_filesystem_copy_keeps_source_and_leaves_no_record() {
    use std::os::unix::net::UnixListener;
    let source = tempfile::tempdir_in("/dev/shm").unwrap();
    let data = tempfile::tempdir_in("/tmp").unwrap();
    let folder = source.path().join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("ordinary"), b"keep me").unwrap();
    let _socket = UnixListener::bind(folder.join("socket")).unwrap();
    let report = with_data_home(data.path(), || trash(&folder));
    assert!(!report.ok(), "{report:?}");
    assert_eq!(fs::read(folder.join("ordinary")).unwrap(), b"keep me");
    for subdir in ["files", "info"] {
        assert_eq!(
            fs::read_dir(data.path().join("Trash").join(subdir))
                .unwrap()
                .count(),
            0
        );
    }
}

#[test]
fn trash_and_restore_keep_dangling_name_collisions() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let parked_dir = data.join("Trash/files");
    fs::create_dir_all(&parked_dir).unwrap();
    let file = root.path().join("same.txt");
    fs::write(&file, b"keep me").unwrap();
    let link = parked_dir.join("same.txt");
    std::os::unix::fs::symlink("absent", &link).unwrap();
    with_data_home(&data, || {
        let report = trash(&file);
        assert!(report.ok(), "{report:?}");
        let listed = list_trash();
        assert_eq!(listed[0].parked_name, "same (2).txt");
        assert_eq!(fs::read_link(link).unwrap(), Path::new("absent"));
        std::os::unix::fs::symlink("also-absent", &file).unwrap();
        let report = restore(&listed[0]);
        assert!(report.ok(), "{report:?}");
    });
    assert_eq!(fs::read_link(file).unwrap(), Path::new("also-absent"));
    assert_eq!(
        fs::read(root.path().join("same (2).txt")).unwrap(),
        b"keep me"
    );
}

#[test]
fn a_private_trash_preserves_non_utf8_file_names() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let name = OsString::from_vec(b"note-\xff.txt".to_vec());
    let path = root.path().join(name);
    fs::write(&path, b"original").unwrap();
    with_data_home(&data, || {
        let report = trash(&path);
        assert!(report.ok(), "{report:?}");
        let listed = list_trash();
        assert_eq!(listed[0].original, path);
        assert_eq!(
            fs::metadata(data.join("Trash"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        let record = data
            .join("Trash/info")
            .join(format!("{}.trashinfo", listed[0].parked_name));
        assert_eq!(
            fs::metadata(record).unwrap().permissions().mode() & 0o077,
            0
        );
        let report = restore(&listed[0]);
        assert!(report.ok(), "{report:?}");
    });
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn trash_rejects_mounted_directories() {
    let error = reject_mounts(Path::new("/dev/shm")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ResourceBusy);
    assert_eq!(
        decode_mount_path(br"/name\040with\011space\012line\134slash"),
        OsString::from("/name with\tspace\nline\\slash")
    );
}

#[test]
fn trash_all_trashes_every_path() {
    let root = tempdir("trash-all");
    let data = root.join("data");
    let one = root.join("one.txt");
    let two = root.join("two.txt");
    fs::write(&one, b"1").unwrap();
    fs::write(&two, b"2").unwrap();
    let report = with_data_home(&data, || trash_all(&[one.clone(), two.clone()]));
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.done.len(), 2);
    assert!(report.message.contains("2 items"), "{}", report.message);
    assert!(!one.exists() && !two.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn trash_records_are_parsed_back_into_the_original_path() {
    let text = "[Trash Info]\nPath=/home/u/a%20b.txt\nDeletionDate=2024-05-01T12:34:56\n";
    let (path, deleted) = parse_trashinfo(text).expect("the record parses");
    assert_eq!(path, PathBuf::from("/home/u/a b.txt"));
    assert_eq!(deleted, "2024-05-01T12:34:56");
    // A record outside `[Trash Info]`, or one missing a key, is rejected.
    assert!(parse_trashinfo("Path=/x\nDeletionDate=y\n").is_none());
    assert!(parse_trashinfo("[Trash Info]\nPath=/x\n").is_none());
}

#[test]
fn the_trash_lists_what_was_deleted_and_restores_it() {
    let root = tempdir("trash-list");
    let data = root.join("data");
    let source = root.join("work");
    fs::create_dir_all(&source).unwrap();
    let file = source.join("report.txt");
    fs::write(&file, b"contents").unwrap();
    let directory = source.join("folder");
    fs::create_dir_all(directory.join("inner")).unwrap();
    fs::write(directory.join("inner/deep.txt"), b"deep").unwrap();

    let (listed_after_file, listed_after_dir) = with_data_home(&data, || {
        trash(&file);
        let after_file = list_trash();
        trash(&directory);
        let after_dir = list_trash();
        (after_file, after_dir)
    });
    assert_eq!(listed_after_file.len(), 1);
    let entry = &listed_after_file[0];
    assert_eq!(entry.original, file, "the original path is recorded");
    assert!(!entry.is_dir);
    assert_eq!(entry.size, 8);
    assert_eq!(entry.parked_name, "report.txt");

    assert_eq!(listed_after_dir.len(), 2);
    // Both entries are present, with the right shapes. The order is by
    // deletion date, which has one-second resolution, so two deletions in
    // the same second are not ordered by which came first.
    let folder = listed_after_dir
        .iter()
        .find(|entry| entry.parked_name == "folder")
        .expect("the folder is listed");
    assert!(folder.is_dir);
    let report_entry = listed_after_dir
        .iter()
        .find(|entry| entry.parked_name == "report.txt")
        .expect("the file is listed");
    assert!(!report_entry.is_dir);

    // Restore both; the files reappear at their original paths and the
    // records go away.
    let report = with_data_home(&data, || {
        let entries = list_trash();
        let mut report = Report::default();
        for entry in &entries {
            let one = restore(entry);
            report.done.extend(one.done);
            report.failed.extend(one.failed);
        }
        report
    });
    assert!(report.ok(), "{report:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "contents");
    assert_eq!(
        fs::read_to_string(directory.join("inner/deep.txt")).unwrap(),
        "deep"
    );
    let remaining = with_data_home(&data, list_trash);
    assert!(remaining.is_empty(), "the records were removed");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn restoring_recreates_a_vanished_parent() {
    let root = tempdir("trash-restore-parent");
    let data = root.join("data");
    let doomed = root.join("gone");
    fs::create_dir_all(&doomed).unwrap();
    let file = doomed.join("kept.txt");
    fs::write(&file, b"kept").unwrap();
    let entry = with_data_home(&data, || {
        trash(&file);
        fs::remove_dir_all(&doomed).unwrap();
        list_trash().into_iter().next().expect("one entry")
    });
    let report = with_data_home(&data, || restore(&entry));
    assert!(report.ok(), "{report:?}");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "kept",
        "the parent was recreated"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn restoring_onto_an_existing_name_uses_a_free_one() {
    let root = tempdir("trash-restore-collide");
    let data = root.join("data");
    let file = root.join("same.txt");
    fs::write(&file, b"deleted").unwrap();
    let entry = with_data_home(&data, || {
        trash(&file);
        list_trash().into_iter().next().expect("one entry")
    });
    // Something new took the name in the meantime.
    fs::write(&file, b"new").unwrap();
    let report = with_data_home(&data, || restore(&entry));
    assert!(report.ok(), "{report:?}");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "new",
        "the new file survives"
    );
    let restored = root.join("same (2).txt");
    assert_eq!(fs::read_to_string(&restored).unwrap(), "deleted");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn deleting_permanently_and_emptying_remove_files_and_records() {
    let root = tempdir("trash-empty");
    let data = root.join("data");
    let one = root.join("one.txt");
    let two = root.join("two.txt");
    fs::write(&one, b"1").unwrap();
    fs::write(&two, b"2").unwrap();

    // Permanently delete one entry.
    let report = with_data_home(&data, || {
        trash(&one);
        trash(&two);
        let entries = list_trash();
        delete_permanently(&entries[0])
    });
    assert!(report.ok(), "{report:?}");
    let left = with_data_home(&data, list_trash);
    assert_eq!(left.len(), 1, "only one record remains");
    assert_eq!(left[0].parked_name, "one.txt");

    // Empty the rest.
    let report = with_data_home(&data, empty_trash);
    assert!(report.ok(), "{report:?}");
    assert!(with_data_home(&data, list_trash).is_empty());
    // The trash directories still exist but are empty of files.
    let files = data.join("Trash/files");
    assert_eq!(
        fs::read_dir(&files)
            .map(|entries| entries.count())
            .unwrap_or(0),
        0
    );
    assert_eq!(
        fs::read_dir(data.join("Trash/info"))
            .map(|entries| entries.count())
            .unwrap_or(0),
        0
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_empty_trash_lists_nothing() {
    let root = tempdir("trash-empty-list");
    let data = root.join("data");
    let listed = with_data_home(&data, list_trash);
    assert!(listed.is_empty());
    // A stale record with no file behind it is not shown.
    let info = data.join("Trash/info");
    fs::create_dir_all(&info).unwrap();
    fs::write(
        info.join("ghost.txt.trashinfo"),
        "[Trash Info]\nPath=/gone/ghost.txt\nDeletionDate=2024-01-01T00:00:00\n",
    )
    .unwrap();
    assert!(with_data_home(&data, list_trash).is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn percent_encoding_round_trips() {
    for value in ["/home/u/a b.txt", "/home/u/中文.rs", "/tmp/a%b#c"] {
        assert_eq!(percent_decode(&percent_encode(value.as_bytes())), value);
    }
    assert_eq!(percent_encode(b"a b"), "a%20b");
    assert_eq!(percent_encode(b"/x/y"), "/x/y", "slashes stay readable");
    assert_eq!(percent_decode("%中"), "%中");
    let info = "[Trash Info]\nPath=/home/%FF/file\nDeletionDate=2024-05-01T12:34:56\n";
    let (path, _) = parse_trashinfo(info).unwrap();
    assert_eq!(path.as_os_str().as_bytes(), b"/home/\xff/file");
}

#[test]
fn the_timestamp_is_the_specified_shape() {
    let stamp = timestamp();
    assert_eq!(stamp.len(), 19, "{stamp}");
    let (date, time) = stamp.split_once('T').expect("a T separator");
    assert_eq!(date.len(), 10);
    assert_eq!(time.len(), 8);
    assert!(date.starts_with("20"), "a plausible year: {date}");
}
