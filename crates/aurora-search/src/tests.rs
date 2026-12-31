use std::sync::atomic::{AtomicUsize, Ordering};

use aurora_apps::{AppSource, Icon};

use super::*;

fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = env::temp_dir().join(format!(
        "aurora-search-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("temp dir");
    path
}

fn app(id: &str, name: &str, comment: &str, categories: &[&str]) -> AppEntry {
    AppEntry {
        id: id.to_string(),
        name: name.to_string(),
        comment: comment.to_string(),
        icon: Icon::None,
        startup_wm_class: None,
        exec: vec!["true".to_string()],
        source: AppSource::System {
            desktop_file: PathBuf::from(format!("/tmp/{id}.desktop")),
        },
        categories: categories.iter().map(|value| value.to_string()).collect(),
        mime_types: Vec::new(),
        terminal: false,
    }
}

fn recent(title: &str, path: &Path) -> RecentItem {
    RecentItem {
        title: title.to_string(),
        path: path.to_path_buf(),
        mime: "text/plain".to_string(),
        opened: None,
    }
}

fn total(groups: &[Group]) -> usize {
    groups.iter().map(|group| group.hits.len()).sum()
}

#[test]
fn apps_settings_and_files_come_back_in_sections() {
    let root = temp_dir("sections");
    fs::write(root.join("quarterly-report.txt"), b"notes").expect("write");
    let files = FileIndex::from_roots(std::slice::from_ref(&root));
    let apps = [app(
        "org.aurora.Report",
        "Report",
        "Write quarterly notes",
        &["Office"],
    )];
    let recents = [recent("Quarterly summary", &root.join("summary.txt"))];
    // A recent entry points at a file that is not on disk; the search must
    // still be able to return it (the shell opens paths, not index rows).
    let groups = search(
        &apps,
        &HashMap::new(),
        "quarterly",
        Category::All,
        &recents,
        Some(&files),
    );
    assert_eq!(
        groups.iter().map(|group| group.source).collect::<Vec<_>>(),
        vec![Source::App, Source::File]
    );
    assert_eq!(groups[0].hits[0].target, Target::App(0));
    assert_eq!(
        groups[1].hits[0].target,
        Target::File(root.join("summary.txt"))
    );
    assert!(
        groups[1]
            .hits
            .iter()
            .any(|hit| hit.target == Target::File(root.join("quarterly-report.txt"))),
        "the indexed file must be present too"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_recent_file_matches_its_filename_even_when_the_bookmark_has_a_title() {
    let path = PathBuf::from("/tmp/q3-report.pdf");
    let recents = [recent("Q3 review", &path)];
    let groups = search(
        &[],
        &HashMap::new(),
        "q3-report",
        Category::All,
        &recents,
        None,
    );
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].source, Source::File);
    assert_eq!(groups[0].hits[0].target, Target::File(path));
    assert_eq!(groups[0].hits[0].title, "Q3 review");
}

#[test]
fn settings_match_the_english_name_and_keywords() {
    let groups = search(&[], &HashMap::new(), "wifi", Category::All, &[], None);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].source, Source::Setting);
    assert_eq!(groups[0].hits[0].title, "网络");
    assert_eq!(groups[0].hits[0].subtitle, "连接与输入");
    match groups[0].hits[0].target {
        Target::Setting(index) => {
            assert_eq!(
                aurora_common::pages::PAGES[index].id,
                aurora_common::pages::PageId::Network
            );
        }
        ref other => panic!("unexpected target {other:?}"),
    }
}

#[test]
fn app_ranking_prefers_a_name_prefix_to_a_comment_match() {
    let apps = [
        app(
            "org.example.Notes",
            "Notes",
            "A wifi-free notebook",
            &["Office"],
        ),
        app(
            "org.example.Wifi",
            "Wifi",
            "Connect to networks",
            &["Network"],
        ),
    ];
    let groups = search(&apps, &HashMap::new(), "wifi", Category::All, &[], None);
    let hits = &groups[0].hits;
    assert_eq!(hits[0].target, Target::App(1), "the name match wins");
    assert_eq!(hits[1].target, Target::App(0));
}

#[test]
fn the_category_chip_only_filters_applications() {
    let apps = [
        app("org.example.Paint", "Paint", "Draw", &["Graphics"]),
        app("org.example.Writer", "Writer", "Write", &["Office"]),
    ];
    let groups = search(
        &apps,
        &HashMap::new(),
        "sound",
        Category::Creative,
        &[],
        None,
    );
    // No app matches "sound"; the settings page still does.
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].source, Source::Setting);
    assert_eq!(groups[0].hits[0].title, "声音");
}

#[test]
fn each_section_is_capped() {
    let apps: Vec<AppEntry> = (0..10)
        .map(|index| {
            app(
                &format!("org.example.App{index}"),
                &format!("App {index}"),
                "matches",
                &["Utility"],
            )
        })
        .collect();
    let groups = search(&apps, &HashMap::new(), "app", Category::All, &[], None);
    assert_eq!(groups[0].hits.len(), MAX_APPS);
    assert!(total(&groups) <= MAX_APPS + MAX_SETTINGS + MAX_FILES);
}

#[test]
fn the_development_client_is_never_a_result() {
    let apps = [app(
        "aurora-test-client",
        "aurora-test-client",
        "development binary",
        &["Utility"],
    )];
    let groups = search(&apps, &HashMap::new(), "test", Category::All, &[], None);
    assert!(groups.is_empty());
}

#[test]
fn a_query_that_matches_nothing_returns_no_groups() {
    let groups = search(&[], &HashMap::new(), "zzzzzz", Category::All, &[], None);
    assert!(groups.is_empty());
}

#[test]
fn the_file_index_skips_hidden_entries_and_symlinks() {
    let root = temp_dir("hidden");
    fs::write(root.join("visible.txt"), b"x").expect("write");
    fs::write(root.join(".hidden.txt"), b"x").expect("write");
    fs::create_dir(root.join(".private")).expect("dir");
    fs::write(root.join(".private").join("inside.txt"), b"x").expect("write");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&root, root.join("loop")).expect("symlink");
    let index = FileIndex::from_roots(std::slice::from_ref(&root));
    let names: Vec<&str> = index
        .entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, vec!["visible.txt"]);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_file_index_stops_at_its_depth_limit() {
    let root = temp_dir("depth");
    let mut directory = root.clone();
    for level in 0..5 {
        directory = directory.join(format!("level{level}"));
        fs::create_dir(&directory).expect("dir");
    }
    fs::write(directory.join("too-deep.txt"), b"x").expect("write");
    let index = FileIndex::from_roots(std::slice::from_ref(&root));
    assert!(
        index.entries().is_empty(),
        "a file five directories down is outside the index"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn user_dirs_are_quoted_and_expand_home() {
    let home = Path::new("/home/aurora");
    let text =
        "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/下载\"\nXDG_DOCUMENTS_DIR='/home/aurora/Docs'\n";
    let dirs = parse_user_dirs(text, home);
    assert_eq!(
        dirs,
        vec![
            (
                "XDG_DOWNLOAD_DIR".to_string(),
                PathBuf::from("/home/aurora/下载")
            ),
            (
                "XDG_DOCUMENTS_DIR".to_string(),
                PathBuf::from("/home/aurora/Docs")
            ),
        ]
    );
}

#[test]
fn a_home_prefix_is_shortened_only_at_a_path_boundary() {
    let home = Path::new("/home/aurora");
    assert_eq!(
        shorten_with_home(Path::new("/home/aurora/Documents"), home),
        "~/Documents"
    );
    assert_eq!(shorten_with_home(home, home), "~");
    assert_eq!(
        shorten_with_home(Path::new("/home/aurora2/Documents"), home),
        "/home/aurora2/Documents"
    );
}

#[test]
fn multi_token_queries_match_across_title_metadata_and_parent_path() {
    let apps = vec![app(
        "org.aurora.Editor",
        "Aurora Editor",
        "Modern markdown code editor",
        &["Utility", "TextEditor"],
    )];
    let root = temp_dir("multi");
    let docs = root.join("DesignDocs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("roadmap.md"), b"# roadmap\n").unwrap();
    let files = FileIndex::from_roots(std::slice::from_ref(&root));

    let app_groups = search(
        &apps,
        &HashMap::new(),
        "editor markdown",
        Category::All,
        &[],
        None,
    );
    assert!(
        app_groups
            .iter()
            .any(|g| g.source == Source::App && g.hits.len() == 1)
    );

    let file_groups = search(
        &apps,
        &HashMap::new(),
        "designdocs roadmap",
        Category::All,
        &[],
        Some(&files),
    );
    assert!(
        file_groups
            .iter()
            .any(|g| g.source == Source::File && g.hits.len() == 1)
    );

    let _ = fs::remove_dir_all(&root);
}
