use super::*;
use crate::{AppSource, Icon};

fn entry(id: &str, name: &str, categories: &[&str]) -> AppEntry {
    AppEntry {
        id: id.to_string(),
        name: name.to_string(),
        comment: String::new(),
        icon: Icon::None,
        startup_wm_class: None,
        exec: vec!["true".to_string()],
        source: AppSource::System {
            desktop_file: PathBuf::from("/usr/share/applications/x.desktop"),
        },
        categories: categories.iter().map(|c| c.to_string()).collect(),
        mime_types: Vec::new(),
        terminal: false,
    }
}

#[test]
fn the_five_chips_are_the_designs_five() {
    assert_eq!(Category::CHOICES.len(), 5);
    let labels: Vec<String> = Category::CHOICES.iter().map(|c| c.label()).collect();
    assert_eq!(labels, ["全部", "常用", "效率", "创作", "系统"]);
}

#[test]
fn freedesktop_categories_fold_into_the_designs_four() {
    let cases: [(&[&str], Category); 8] = [
        (&["Office"], Category::Productivity),
        (&["Development"], Category::Productivity),
        (&["Graphics"], Category::Creative),
        (&["AudioVideo"], Category::Creative),
        (&["Game"], Category::Creative),
        (&["Settings"], Category::System),
        (&["System"], Category::System),
        (&["Utility"], Category::System),
    ];
    for (categories, expected) in cases {
        assert_eq!(
            category_of(&entry("x", "X", categories)),
            expected,
            "{categories:?} should be {expected:?}"
        );
    }
    // Several categories: the first that maps wins, which is why a
    // `Utility;TextEditor;` editor lands in System rather than vanishing.
    assert_eq!(
        category_of(&entry("e", "Editor", &["Utility", "TextEditor"])),
        Category::System
    );
    // An entry with no categories at all is still reachable.
    assert_eq!(category_of(&entry("n", "Nameless", &[])), Category::System);
    // An unknown main category does not hide the app.
    assert_eq!(
        category_of(&entry("w", "Weird", &["X-Aurora-Experiment"])),
        Category::System
    );
}

#[test]
fn recent_items_come_out_newest_first() {
    let xbel = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0">
  <bookmark href="file:///tmp/older.txt" added="2026-12-01T10:00:00Z" modified="2026-12-01T10:00:00Z" visited="2026-12-01T10:00:00Z">
    <info><metadata owner="http://freedesktop.org">
      <mime:mime-type type="text/plain"/>
      <bookmark:applications><bookmark:application name="Editor" exec="&apos;editor %u&apos;" count="1"/></bookmark:applications>
    </metadata></info>
    <title>Older</title>
  </bookmark>
  <bookmark href="file:///tmp/newer.md" added="2026-12-04T09:00:00Z" modified="2026-12-04T09:00:00Z" visited="2026-12-04T09:00:00Z">
    <info><metadata owner="http://freedesktop.org">
      <mime:mime-type type="text/markdown"/>
    </metadata></info>
    <title>Newer &amp; Better</title>
  </bookmark>
</xbel>"#;
    let items = parse_recent_xbel(xbel);
    // Neither path exists in the test sandbox, so the parser's own
    // "skip deleted files" rule removes both. Use real paths instead.
    assert!(items.is_empty(), "a deleted file must not become a card");

    let root = std::env::temp_dir().join(format!("aurora-recent-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let older = root.join("older.txt");
    let newer = root.join("newer.md");
    std::fs::write(&older, b"x").unwrap();
    std::fs::write(&newer, b"y").unwrap();
    let older_uri = format!("file://{}", older.display());
    let newer_uri = format!("file://{}", newer.display());
    let xbel = xbel
        .replace("file:///tmp/older.txt", &older_uri)
        .replace("file:///tmp/newer.md", &newer_uri);
    let items = parse_recent_xbel(&xbel);
    assert_eq!(items.len(), 2, "both files exist now");
    assert_eq!(items[0].path, newer, "newest first");
    assert_eq!(items[0].title, "Newer & Better", "entities are decoded");
    assert_eq!(items[0].mime, "text/markdown");
    assert_eq!(items[1].path, older);
    assert_eq!(items[1].title, "Older");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_malformed_entry_is_skipped_not_fatal() {
    let root = std::env::temp_dir().join(format!("aurora-recent-bad-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let good = root.join("good.txt");
    std::fs::write(&good, b"x").unwrap();
    let xbel = format!(
        r#"<xbel>
  <bookmark href="ftp://example.com/file.txt"><title>Remote</title></bookmark>
  <bookmark><title>No href</title></bookmark>
  <bookmark href="file://{}"><title>Good</title></bookmark>
  <bookmark href="file:///nonexistent/aurora/ghost.txt"><title>Ghost</title></bookmark>
</xbel>"#,
        good.display()
    );
    let items = parse_recent_xbel(&xbel);
    assert_eq!(items.len(), 1, "only the local, existing file survives");
    assert_eq!(items[0].title, "Good");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn percent_escapes_and_local_paths_decode() {
    assert_eq!(
        file_uri_to_path("file:///home/u/My%20Notes.md"),
        Some(PathBuf::from("/home/u/My Notes.md"))
    );
    assert_eq!(
        file_uri_to_path("file:///tmp/%E4%B8%AD%E6%96%87.txt"),
        Some(PathBuf::from("/tmp/中文.txt"))
    );
    assert_eq!(file_uri_to_path("ftp://host/x"), None);
    assert_eq!(file_uri_to_path("/not/a/uri"), None);
    // A malformed escape is kept rather than swallowed.
    assert_eq!(
        file_uri_to_path("file:///tmp/100%zz"),
        Some(PathBuf::from("/tmp/100%zz"))
    );
}

#[test]
fn the_location_line_is_the_parent_folder() {
    let item = RecentItem {
        title: String::new(),
        path: PathBuf::from("/home/u/Documents/proposal.md"),
        mime: "text/markdown".to_string(),
        opened: None,
    };
    assert_eq!(item.location(), "Documents");
    assert_eq!(item.display_name(), "proposal.md", "no title falls back");
    let named = RecentItem {
        title: "Proposal".to_string(),
        path: PathBuf::from("/home/u/Documents/proposal.md"),
        mime: String::new(),
        opened: None,
    };
    assert_eq!(named.display_name(), "Proposal");
}

#[test]
fn launching_an_app_raises_its_frequency_and_the_order_is_stable() {
    let mut counts = LaunchCounts::new();
    let files = entry("org.aurora.Files", "Files", &[]);
    let term = entry("org.aurora.Terminal", "Terminal", &[]);
    let editor = entry("org.aurora.Editor", "Editor", &[]);

    let mut list = vec![&files, &term, &editor];
    sort_by_frequency(&mut list, &counts);
    assert_eq!(
        list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        [
            "org.aurora.Editor",
            "org.aurora.Files",
            "org.aurora.Terminal"
        ],
        "with no history the order is the id, not the input order"
    );

    record_launch(&mut counts, "org.aurora.Terminal");
    record_launch(&mut counts, "org.aurora.Terminal");
    record_launch(&mut counts, "org.aurora.Files");
    let mut list = vec![&files, &term, &editor];
    sort_by_frequency(&mut list, &counts);
    assert_eq!(
        list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        [
            "org.aurora.Terminal",
            "org.aurora.Files",
            "org.aurora.Editor"
        ]
    );
}

#[test]
fn unknown_entities_survive_unescaping() {
    assert_eq!(unescape_xml("a &amp; b &lt;c&gt;"), "a & b <c>");
    assert_eq!(unescape_xml("&#65;&#x42;"), "AB");
    assert_eq!(unescape_xml("5 & 6"), "5 & 6");
    assert_eq!(unescape_xml("trailing &"), "trailing &");
    assert_eq!(unescape_xml("&bogus;"), "&bogus;");
}
