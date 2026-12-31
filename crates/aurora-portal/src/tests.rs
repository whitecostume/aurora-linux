use super::*;
use std::sync::atomic::AtomicU32;

static TEST_ID: AtomicU32 = AtomicU32::new(1);

fn temp_dir() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "aurora-portal-test-{}-{}",
        std::process::id(),
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn write_back_creates_a_missing_save_target() {
    let dir = temp_dir();
    let copy = dir.join("copy");
    fs::write(&copy, b"saved contents").unwrap();
    let target = dir.join("new-file.txt");
    write_back(&target, &copy).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"saved contents");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn delivery_names_stay_inside_the_portal_directory() {
    assert_eq!(delivery_name(Path::new("/tmp/a b.txt")), "a_b.txt");
    assert_eq!(delivery_name(Path::new("/tmp/..")), "file");
    assert_eq!(delivery_name(Path::new("/")), "file");
}

#[test]
fn file_chooser_parses_blender_filters_and_encodes_current_filter_response() {
    let mut options = HashMap::new();
    let filters: Vec<(String, Vec<(u32, String)>)> = vec![
        (
            "Blender files".to_string(),
            vec![
                (0, "*.blend".to_string()),
                (1, "application/x-blender".to_string()),
            ],
        ),
        ("All files".to_string(), vec![(0, "*".to_string())]),
    ];
    options.insert(
        "filters".to_string(),
        OwnedValue::try_from(Value::from(filters.clone())).unwrap(),
    );
    options.insert(
        "current_filter".to_string(),
        OwnedValue::try_from(Value::from(filters[0].clone())).unwrap(),
    );
    let (parsed, current_idx, _) = parse_file_chooser_filters(&options);
    assert_eq!(parsed.len(), 2);
    assert_eq!(current_idx, Some(0));
    assert_eq!(parsed[0].label, "Blender files");
    assert_eq!(parsed[0].rules[0], (0, "*.blend".to_string()));

    let (code, resp) = response(0, Some("file:///tmp/scene.blend".into()), Some(&parsed[0]));
    assert_eq!(code, 0);
    assert!(resp.contains_key("uris"));
    let ret_filter =
        <(String, Vec<(u32, String)>)>::try_from(resp.get("current_filter").unwrap().clone())
            .unwrap();
    assert_eq!(ret_filter.0, "Blender files");
    assert_eq!(ret_filter.1[0], (0, "*.blend".to_string()));
}
