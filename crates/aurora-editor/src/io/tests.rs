use super::*;

#[test]
fn disk_roundtrip_and_failed_conversion_preserve_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.txt");
    for encoding in crate::codec::ENCODINGS {
        let text = if encoding == Encoding::Gb18030 {
            "中文🙂\r\nabc\r\n"
        } else {
            "中文\r\nabc\r\n"
        };
        let bytes = encoding.encode(text).unwrap();
        fs::write(&path, &bytes).unwrap();
        let mut tab = Tab::read(&path, None).unwrap();
        assert!(tab.crlf);
        assert_eq!(tab.encoding, encoding);
        tab.write(&path, tab.stamp, encoding).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        tab.doc.insert("🙂");
        let other = dir.path().join("other.txt");
        assert!(tab.write(&other, None, Encoding::Gbk).is_err());
        assert!(!other.exists() && tab.dirty());
        assert_eq!(tab.path.as_ref(), Some(&path));
        assert_eq!(fs::read(&path).unwrap(), bytes)
    }
}
#[test]
fn shared_chinese_subset_round_trips_without_a_false_encoding_guarantee() {
    let bytes = Encoding::Gb18030.encode("中文").unwrap();
    assert_eq!(bytes, Encoding::Gbk.encode("中文").unwrap());
    let enc = Encoding::detect(&bytes);
    assert_eq!(enc.encode(&enc.decode(&bytes).unwrap()).unwrap(), bytes)
}
#[test]
fn external_change_blocks_even_a_previously_confirmed_write() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("file");
    fs::write(&p, "old").unwrap();
    let mut tab = Tab::read(&p, None).unwrap();
    tab.doc.insert("change");
    fs::write(&p, "external").unwrap();
    assert!(tab.write(&p, tab.stamp, tab.encoding).is_err());
    assert!(tab.dirty());
    assert_eq!(fs::read_to_string(&p).unwrap(), "external");
}
#[test]
fn uri_list_yields_only_local_paths() {
    let payload = "# a comment\r\nfile:///home/u/a%20b.txt\r\n\
                       file://localhost/home/u/c.txt\r\n\
                       file://server/share/d.txt\r\n\r\n";
    assert_eq!(
        parse_uri_list(payload),
        [
            PathBuf::from("/home/u/a b.txt"),
            PathBuf::from("/home/u/c.txt")
        ]
    );
}

#[test]
fn a_malformed_escape_is_skipped_not_guessed() {
    assert_eq!(parse_uri_list("file:///home/u/%zz"), Vec::<PathBuf>::new());
    assert_eq!(
        parse_uri_list("file:///home/u/%E6%96%87.txt"),
        [PathBuf::from("/home/u/文.txt")]
    );
}

#[test]
fn dropping_a_directory_switches_project_root_and_shows_sidebar() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("my-project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("README.md"), "hello").unwrap();
    let mut app = App::new(&aurora_common::settings::Settings::default(), None);
    app.side = false;
    let uri = format!("file://{}\r\n", project.display());
    app.apply_drop(aurora_ui::app::DropPayload {
        uri_list: true,
        mime: "text/uri-list".into(),
        text: uri,
        action: aurora_ui::app::AppDndAction::Copy,
        x: 120.0,
        y: 120.0,
    });
    assert_eq!(app.root, resolve(&project));
    assert!(app.side);
    assert!(!app.home);
    assert!(app.tree.iter().any(|row| row.name == "README.md"));
}
