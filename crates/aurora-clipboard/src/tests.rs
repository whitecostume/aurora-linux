use super::*;

#[test]
fn the_newest_entry_is_first_and_whitespace_is_not_history() {
    let mut history = History::default();
    assert!(history.push("alpha".to_string(), 100));
    assert!(history.push("beta".to_string(), 200));
    assert_eq!(history.entries()[0].text, "beta");
    assert_eq!(history.len(), 2);
    // Whitespace-only text is a selection glitch, not a clip.
    assert!(!history.push("   \n\t ".to_string(), 300));
    assert!(!history.push(String::new(), 300));
    assert_eq!(history.len(), 2);
}

#[test]
fn an_oversized_paste_is_refused() {
    let mut history = History::default();
    let huge = "x".repeat(MAX_BYTES + 1);
    assert!(!history.push(huge, 100));
    // Exactly at the limit is allowed: the rule is a ceiling, not a guess.
    let edge = "y".repeat(MAX_BYTES);
    assert!(history.push(edge, 100));
    assert_eq!(history.len(), 1);
}

#[test]
fn recopying_the_newest_entry_refreshes_it_rather_than_duplicating() {
    let mut history = History::default();
    history.push("alpha".to_string(), 100);
    history.push("alpha".to_string(), 200);
    assert_eq!(history.len(), 1, "copy twice is one entry");
    assert_eq!(history.entries()[0].at, 200, "its age was refreshed");
}

#[test]
fn recopying_an_older_entry_moves_it_to_the_front() {
    let mut history = History::default();
    history.push("alpha".to_string(), 100);
    history.push("beta".to_string(), 200);
    history.push("alpha".to_string(), 300);
    assert_eq!(history.len(), 2, "still two distinct strings");
    assert_eq!(history.entries()[0].text, "alpha");
    assert_eq!(history.entries()[0].at, 300);
    assert_eq!(history.entries()[1].text, "beta");
}

#[test]
fn the_list_is_capped_at_fifty() {
    let mut history = History::default();
    for index in 0..MAX_ENTRIES + 10 {
        history.push(format!("entry-{index}"), 100);
    }
    assert_eq!(history.len(), MAX_ENTRIES);
    // The newest survived, the oldest were evicted.
    assert_eq!(
        history.entries()[0].text,
        format!("entry-{}", MAX_ENTRIES + 9)
    );
    assert!(
        history
            .entries()
            .iter()
            .all(|entry| entry.text != "entry-0")
    );
}

#[test]
fn entries_older_than_a_week_are_dropped() {
    let mut history = History::default();
    history.push("old".to_string(), 1_000);
    // One second past the limit: exactly `MAX_AGE_SECONDS` old is still
    // "within a week", which is the boundary the rule draws.
    history.push("new".to_string(), 1_000 + MAX_AGE_SECONDS + 1);
    // Adding the new entry prunes the old one.
    assert_eq!(history.len(), 1);
    assert_eq!(history.entries()[0].text, "new");
    // And a prune with a later clock removes the rest.
    history.prune(1_000 + 3 * MAX_AGE_SECONDS);
    assert!(history.is_empty());
}

#[test]
fn the_age_label_reads_as_the_design_writes_it() {
    let entry = Entry {
        text: "x".to_string(),
        png: Vec::new(),
        at: 1_000,
    };
    assert_eq!(entry.age_label(1_000), "刚刚");
    assert_eq!(entry.age_label(1_030), "刚刚");
    assert_eq!(entry.age_label(1_120), "2 分钟前");
    assert_eq!(entry.age_label(1_000 + 3 * 3600), "3 小时前");
    assert_eq!(entry.age_label(1_000 + 2 * 86_400), "2 天前");
    // A clock that went backwards does not produce a negative age.
    assert_eq!(entry.age_label(900), "刚刚");
}

#[test]
fn the_kind_is_classified_from_the_content() {
    let entry = |text: &str| Entry {
        text: text.to_string(),
        png: Vec::new(),
        at: 0,
    };
    assert_eq!(entry("https://aurora.design/studio").kind(), Kind::Link);
    assert_eq!(entry("  http://example.com").kind(), Kind::Link);
    assert_eq!(entry("/home/aurora/notes.md").kind(), Kind::Path);
    assert_eq!(entry("~/Documents").kind(), Kind::Path);
    assert_eq!(entry("aurora@aurora ~ % git status").kind(), Kind::Command);
    assert_eq!(entry("$ ls -la").kind(), Kind::Command);
    assert_eq!(entry("设计评审 16:00").kind(), Kind::Text);
    // A Windows-style path is not a POSIX path, so it stays text.
    assert_eq!(entry("C:\\Users").kind(), Kind::Text);
}

#[test]
fn a_multiline_preview_is_one_line() {
    let entry = Entry {
        text: "第一行\n\n第二行\r\n第三行".to_string(),
        png: Vec::new(),
        at: 0,
    };
    assert_eq!(entry.preview(), "第一行 · 第二行 · 第三行");
    // A single-line entry is unchanged.
    let one = Entry {
        text: "alpha".to_string(),
        png: Vec::new(),
        at: 0,
    };
    assert_eq!(one.preview(), "alpha");
}

#[test]
fn clear_and_remove_drop_what_they_say() {
    let mut history = History::default();
    history.push("alpha".to_string(), 100);
    history.push("beta".to_string(), 200);
    history.remove(0);
    assert_eq!(history.len(), 1);
    assert_eq!(history.entries()[0].text, "alpha");
    // An out-of-range remove is a no-op, not a panic: a row can be removed
    // twice if a click races a prune.
    history.remove(9);
    assert_eq!(history.len(), 1);
    history.clear();
    assert!(history.is_empty());
}

#[test]
fn the_file_is_private_and_round_trips() {
    let dir = env::temp_dir().join(format!(
        "aurora-clipboard-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let file = dir.join("clipboard.json");
    let mut history = History::default();
    history.push("alpha".to_string(), 100);
    history.push("beta".to_string(), 200);

    // Save through the real writer: set XDG_STATE_HOME for the duration.
    // SAFETY: the test process is single-threaded here and no other test
    // reads this variable.
    unsafe { env::set_var("XDG_STATE_HOME", &dir) };
    history.save().unwrap();
    let written = dir.join("aurora").join("clipboard.json");
    let mode = fs::metadata(&written).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "a clipboard file is private");
    let dir_mode = fs::metadata(written.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700, "and so is its directory");

    let loaded = History::load_at(Some(&written), 300);
    assert_eq!(loaded.entries(), history.entries());
    let _ = fs::remove_dir_all(&dir);
    let _ = file;
}

#[test]
fn a_corrupt_file_is_an_empty_history_not_a_crash() {
    let dir = env::temp_dir().join(format!("aurora-clipboard-bad-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clipboard.json");
    fs::write(&file, "{ this is not json").unwrap();
    assert!(History::load_at(Some(&file), 100).is_empty());
    // A file with entries that are too old loads as empty.
    fs::write(&file, r#"{"entries":[{"text":"old","at":1}]}"#).unwrap();
    assert!(History::load_at(Some(&file), 1 + MAX_AGE_SECONDS + 1).is_empty());
    // And a missing path is empty.
    assert!(History::load_at(Some(&dir.join("nope.json")), 100).is_empty());
    let _ = fs::remove_dir_all(&dir);
}
