use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

static TEST_ID: AtomicU32 = AtomicU32::new(1);

fn temp_dir() -> PathBuf {
    let path = env::temp_dir().join(format!(
        "aurora-doc-test-{}-{}",
        std::process::id(),
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn names_are_sanitized_and_bounded() {
    assert_eq!(sanitize_name(OsStr::new("a/b")), OsString::from("a_b"));
    assert_eq!(sanitize_name(OsStr::new("..")), OsString::from("file"));
    assert_eq!(sanitize_name(OsStr::new("")), OsString::from("file"));
    let long = OsString::from("x".repeat(400));
    assert!(sanitize_name(&long).len() <= MAX_NAME_BYTES);
}

#[test]
fn duplicates_get_unique_names() {
    let dir = temp_dir();
    let store = DocStore::new("test".into(), dir.join("bindings"));
    let first = dir.join("report.txt");
    fs::write(&first, b"one").unwrap();
    let name = store.share("org.example.App", &first).unwrap();
    assert_eq!(name, OsString::from("report.txt"));
    // Sharing the same inode again is idempotent.
    assert_eq!(store.share("org.example.App", &first).unwrap(), name);

    let second = dir.join("other.txt");
    fs::write(&second, b"two").unwrap();
    let other = store.share("org.example.App", &second).unwrap();
    assert_eq!(other, OsString::from("other.txt"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn binding_markers_distinguish_mount_instances() {
    let dir = temp_dir();
    let bindings = dir.join("bindings");
    fs::create_dir_all(&bindings).unwrap();
    let store = DocStore::new("mount-1".into(), bindings.clone());

    assert_eq!(store.binding("org.example.App"), Binding::Absent);
    fs::write(bindings.join("org.example.App"), "mount-1\n").unwrap();
    assert_eq!(store.binding("org.example.App"), Binding::Current);
    // A restart changes the mount id; the old sandbox bind is now dead.
    fs::write(bindings.join("org.example.App"), "mount-0\n").unwrap();
    assert_eq!(store.binding("org.example.App"), Binding::Stale);
    let _ = fs::remove_dir_all(&dir);
}
