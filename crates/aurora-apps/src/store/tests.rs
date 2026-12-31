use super::*;
use std::sync::Mutex;

#[test]
fn update_kinds_are_distinct_and_exact() {
    let input = "app/org.example.Editor/x86_64/stable\nruntime/org.example.Platform/x86_64/25.08\nruntime/org.example.Platform/x86_64/25.08\n";
    assert_eq!(pending_refs(input).len(), 2);
    for bad in [
        "app/org.example.Editor/x86_64/stable",
        "runtime/--help/x86_64/stable",
        "runtime/org.example.Platform",
        "runtime/app/foo/bar",
        "runtime/org.example.Platform/x86_64/../other",
    ] {
        assert!(runtime_ref(bad).is_none());
    }
    assert!(app_ref("runtime/org.example.Platform/x86_64/25.08").is_none());
}

/// Tests that change process-wide environment variables take this lock:
/// the store reads `AURORA_STORE_URL`, `AURORA_STORE_CACHE`,
/// `AURORA_STORE_BUILTIN` and `XDG_CONFIG_HOME` from the environment, and
/// Rust runs the tests in one process in parallel.
static ENV_LOCK: Mutex<()> = Mutex::new(());

const INDEX: &str = r#"{
      "featured": ["org.gnome.Loupe", "org.mozilla.firefox"],
      "apps": [
        {
          "id": "org.gnome.Loupe",
          "name": "Loupe",
          "summary": "View images",
          "categories": ["Graphics", "Utility"],
          "developer": "GNOME",
          "size_bytes": 25165824
        },
        {
          "id": "org.mozilla.firefox",
          "name": "Firefox",
          "summary": "Browse the web",
          "categories": ["Network"],
          "size_bytes": 268435456
        },
        {
          "id": "org.gnome.TextEditor",
          "name": "Text Editor",
          "summary": "Write text",
          "categories": ["Utility"],
          "size_bytes": 10485760
        }
      ]
    }"#;

fn catalog() -> Catalog {
    parse_index(INDEX).expect("the fixture parses")
}

#[test]
fn the_catalogue_parses_and_keeps_the_featured_order() {
    let catalog = catalog();
    assert_eq!(catalog.apps.len(), 3);
    assert_eq!(
        catalog
            .featured_apps()
            .iter()
            .map(|app| app.id.as_str())
            .collect::<Vec<_>>(),
        ["org.gnome.Loupe", "org.mozilla.firefox"]
    );
    assert_eq!(catalog.get("org.gnome.Loupe").unwrap().name, "Loupe");
    assert!(catalog.get("org.example.Absent").is_none());
}

#[test]
fn a_featured_id_that_is_not_in_the_catalogue_is_skipped() {
    let catalog = parse_index(
        r#"{"featured":["org.example.Gone","org.example.Here"],
                "apps":[{"id":"org.example.Here","name":"Here"}]}"#,
    )
    .unwrap();
    assert_eq!(catalog.featured_apps().len(), 1);
    assert_eq!(catalog.featured_apps()[0].id, "org.example.Here");
}

#[test]
fn invalid_duplicate_and_nameless_apps_are_dropped_not_fatal() {
    let catalog = parse_index(
        r#"{"apps":[
                {"id":"org.example.Good","name":"Good"},
                {"id":"not a ref","name":"Bad id"},
                {"id":"org.example.Good","name":"Duplicate"},
                {"id":"org.example.Nameless","name":"   "}
            ]}"#,
    )
    .expect("one good entry is enough");
    assert_eq!(catalog.apps.len(), 1);
    assert_eq!(catalog.apps[0].name, "Good");
}

#[test]
fn a_catalogue_with_nothing_usable_is_an_error() {
    assert!(parse_index(r#"{"apps":[]}"#).is_err());
    assert!(parse_index("not json").is_err());
    assert!(parse_index(r#"{"apps":[{"id":"nope","name":""}]}"#).is_err());
}

#[test]
fn categories_are_deduplicated_with_all_first() {
    let catalog = catalog();
    let categories = catalog.categories();
    assert_eq!(categories[0], "All");
    // "Utility" appears on two apps but is listed once.
    assert_eq!(
        categories.iter().filter(|c| *c == "Utility").count(),
        1,
        "{categories:?}"
    );
    assert_eq!(categories.len(), 4, "{categories:?}");
}

#[test]
fn filtering_by_category_and_searching_compose() {
    let catalog = catalog();
    assert_eq!(catalog.in_category("").len(), 3, "empty means all");
    assert_eq!(catalog.in_category("All").len(), 3);
    assert_eq!(catalog.in_category("utility").len(), 2, "case-insensitive");
    assert_eq!(catalog.in_category("Network").len(), 1);

    // Search covers name, id, summary, developer and categories.
    for query in ["fire", "browse", "Mozilla", "network"] {
        let found = catalog.search(query);
        assert_eq!(
            found.iter().map(|app| app.id.as_str()).collect::<Vec<_>>(),
            ["org.mozilla.firefox"],
            "{query:?} should find Firefox"
        );
    }
    assert_eq!(catalog.search("").len(), 3);
    assert!(catalog.search("nothing matches this").is_empty());
}

#[test]
fn sizes_and_subtitles_read_like_a_store() {
    let app = &catalog().apps[0];
    assert_eq!(app.size_label(), "24 MB", "whole megabytes lose the .0");
    assert_eq!(app.remote(), "flathub");
    assert!(app.subtitle().contains("View images"));
    assert!(app.subtitle().contains("GNOME"));

    let big = StoreApp {
        id: "org.example.Big".to_string(),
        name: "Big".to_string(),
        summary: String::new(),
        description: String::new(),
        categories: Vec::new(),
        remote: Some("aurora-local".to_string()),
        developer: None,
        version: None,
        size_bytes: Some(2 * 1024 * 1024 * 1024),
        homepage: None,
        license: None,
        icon: None,
        screenshots: Vec::new(),
        locales: BTreeMap::new(),
    };
    assert_eq!(big.size_label(), "2.0 GB");
    assert_eq!(big.remote(), "aurora-local");

    let unknown = StoreApp {
        size_bytes: None,
        ..big.clone()
    };
    assert_eq!(unknown.size_label(), "");
}

#[test]
fn catalogue_text_follows_the_requested_locale_with_fallback() {
    let catalog = parse_index(
        r#"{"apps":[{
                "id":"org.example.Paint","name":"Paint","summary":"Draw",
                "description":"A drawing app.",
                "locales":{
                    "pt-BR":{"name":"Pintura","summary":"Desenhar"},
                    "pt":{"summary":"Desenhar em português"},
                    "de":{"name":"Farbe"},
                    "en":{"name":"Paint (English)","description":"An English drawing app."}
                }
            }]}"#,
    )
    .expect("the localized catalogue parses");
    let app = &catalog.apps[0];

    // The exact tag wins over its language.
    assert_eq!(app.name_in("pt-BR"), "Pintura");
    assert_eq!(app.summary_in("pt-BR"), "Desenhar");
    assert_eq!(app.description_in("pt-BR"), "An English drawing app.");

    // A regional variant falls back to the language, then English, then
    // the unlocalized field. A missing translation does not blank a field.
    assert_eq!(app.name_in("pt-PT"), "Paint (English)");
    assert_eq!(app.summary_in("pt-PT"), "Desenhar em português");
    assert_eq!(app.name_in("de-AT"), "Farbe");
    assert_eq!(
        app.summary_in("de-AT"),
        "Draw",
        "base summary is the last fallback"
    );
    assert_eq!(app.description_in("de"), "An English drawing app.");

    // The publisher's spelling (`pt_BR`) needs no special case in the
    // settings file's BCP-47 tag.
    assert_eq!(app.name_in("pt_br"), "Pintura");
}

#[test]
fn catalogue_text_without_locales_reads_as_before() {
    let app = &catalog().apps[0];
    assert_eq!(app.name_in("de"), "Loupe");
    assert_eq!(app.summary_in("de"), "View images");
    assert_eq!(app.description_in("de"), app.description);
    assert!(app.locales.is_empty());
}

/// The migration plan spells the map `locale`; both spellings must parse
/// so an older publisher document does not lose its translations.
#[test]
fn the_singular_locale_alias_is_accepted() {
    let catalog = parse_index(
        r#"{"apps":[{
                "id":"org.example.Paint","name":"Paint",
                "locale":{"de":{"name":"Farbe"}}
            }]}"#,
    )
    .unwrap();
    assert_eq!(catalog.apps[0].name_in("de"), "Farbe");
}

#[test]
fn sizes_use_the_locales_decimal_separator_and_subtitles_follow_it() {
    let app = StoreApp {
        size_bytes: Some(2 * 1024 * 1024 * 1024),
        summary: "Draw".to_string(),
        developer: Some("Example".to_string()),
        ..catalog().apps[0].clone()
    };
    assert_eq!(app.size_label_in("en"), "2.0 GB");
    assert_eq!(app.size_label_in("de"), "2,0 GB");
    assert_eq!(app.size_label_in("ru"), "2,0 GB");
    assert_eq!(app.size_label_in("pt-BR"), "2,0 GB");
    assert_eq!(app.size_label_in("fr"), "2,0 GB");
    assert_eq!(app.size_label_in("ja"), "2.0 GB");
    assert!(app.subtitle_in("de").contains("2,0 GB"));

    let small = StoreApp {
        size_bytes: Some(12 * 1024 * 1024),
        ..app
    };
    assert_eq!(
        small.size_label_in("en"),
        "12 MB",
        "whole MB has no decimal"
    );
}

#[test]
fn search_also_matches_translated_catalogue_fields() {
    let catalog = parse_index(
        r#"{"apps":[{
                "id":"org.example.Paint","name":"Paint","summary":"Draw",
                "locales":{"de":{"name":"Farbe","summary":"Zeichnen"}}
            }]}"#,
    )
    .unwrap();
    for query in ["Farbe", "Zeichnen", "paint", "draw"] {
        assert_eq!(catalog.search(query).len(), 1, "{query:?}");
    }
    assert!(catalog.search("nichts").is_empty());
}

#[test]
fn the_flatpak_commands_are_what_an_install_needs() {
    let app = &catalog().apps[1];
    let (program, args) = install_command(app);
    assert_eq!(program, "flatpak");
    assert_eq!(
        args,
        [
            "--user",
            "install",
            "-y",
            "--noninteractive",
            "--or-update",
            "flathub",
            &format!("app/org.mozilla.firefox/{}/stable", env::consts::ARCH)
        ]
    );
}

#[test]
fn removal_targets_the_installation_the_app_lives_in() {
    let app = &catalog().apps[1];
    let (program, args) = uninstall_command(app, Scope::User);
    assert_eq!(program, "flatpak");
    assert_eq!(
        args,
        [
            "--user",
            "uninstall",
            "-y",
            "--noninteractive",
            "org.mozilla.firefox"
        ],
        "the ref-removal command must not carry --unused"
    );
    // A default app installed by the image belongs to the system
    // installation; removal must name that one or Flatpak reports it as
    // missing.
    let (_, args) = uninstall_command(app, Scope::System);
    assert_eq!(args[0], "--system");
    assert_eq!(args[1], "uninstall");

    // `--unused` takes no refs: it is the second, separate transaction.
    let (_, args) = unused_command(Scope::User);
    assert_eq!(
        args,
        ["--user", "uninstall", "-y", "--noninteractive", "--unused"]
    );
    let (_, args) = unused_command(Scope::System);
    assert_eq!(
        args,
        [
            "--system",
            "uninstall",
            "-y",
            "--noninteractive",
            "--unused"
        ]
    );
}

#[test]
fn the_flathub_remote_and_the_appstream_refresh_are_user_scoped() {
    let (program, args) = remote_add_command("flathub");
    assert_eq!(program, "flatpak");
    assert_eq!(args[0], "--user");
    assert_eq!(args[1], "remote-add");
    assert_eq!(args[2], "--if-not-exists");
    assert_eq!(args[3], "flathub");
    assert!(
        args[4].ends_with("flathub.flatpakrepo"),
        "the source is a descriptor, not a bare URL: {:?}",
        args[4]
    );

    let (program, args) = appstream_refresh_command();
    assert_eq!(program, "flatpak");
    assert_eq!(
        args,
        ["--user", "update", "--appstream", "--noninteractive"]
    );
}

#[test]
fn remote_listing_ignores_blanks() {
    assert_eq!(
        parse_remotes("flathub\n\n  aurora-local  \n"),
        ["flathub", "aurora-local"]
    );
    assert!(parse_remotes("").is_empty());
}

#[test]
fn installed_parsing_ignores_blanks_and_the_header() {
    assert_eq!(
        parse_installed("Application\norg.gnome.Loupe\n\norg.mozilla.firefox\n"),
        ["org.gnome.Loupe", "org.mozilla.firefox"]
    );
    assert!(parse_installed("").is_empty());
}

#[test]
fn inventory_preserves_scope_refs_and_empty_versions() {
    let apps = parse_inventory(
        "Ref\tName\tVersion\tOrigin\norg.example.Paint/x86_64/beta\tPaint\t\tflathub\napp/org.example.Paint/x86_64/stable\t\t1.1\tremote\n",
        Scope::System,
    );
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].reference, "app/org.example.Paint/x86_64/beta");
    assert_eq!(apps[0].version, "");
    assert_eq!(apps[1].name, "org.example.Paint");
    assert_eq!(apps[1].version, "1.1");
    assert_eq!(apps[1].origin, "remote");
    assert_eq!(apps[1].scope, Scope::System);
    for reference in [
        "--all",
        "runtime/org.example.Platform/x86_64/stable",
        "app/org.example.Paint/x86_64/../stable",
        "org.example.Paint/x86_64/--reinstall",
    ] {
        assert_eq!(app_ref(reference), None);
    }
}

#[test]
fn the_loaded_catalogue_keeps_its_source_and_error_for_the_window() {
    let catalog = catalog();
    let network = Loaded {
        catalog: catalog.clone(),
        source: Source::Network,
        error: None,
    };
    assert_eq!(network.source(), Source::Network);
    assert!(network.error.is_none());

    let cached = Loaded {
        catalog: catalog.clone(),
        source: Source::Cache {
            age: Duration::from_secs(3 * 3600),
        },
        error: Some("Could not resolve host".to_string()),
    };
    assert_eq!(
        cached.source(),
        Source::Cache {
            age: Duration::from_secs(3 * 3600)
        }
    );
    assert_eq!(cached.error.as_deref(), Some("Could not resolve host"));

    let builtin = Loaded {
        catalog,
        source: Source::Builtin,
        error: Some("404 Not Found".to_string()),
    };
    assert_eq!(builtin.source(), Source::Builtin);
    assert_eq!(builtin.error.as_deref(), Some("404 Not Found"));
}

#[test]
fn the_cache_goes_stale_after_a_day() {
    assert!(!cache_is_stale(Duration::from_secs(23 * 3600)));
    assert!(cache_is_stale(Duration::from_secs(25 * 3600)));
}

#[test]
fn the_url_precedence_is_env_then_settings_then_default() {
    let _guard = ENV_LOCK.lock().unwrap();
    // This test owns the two environment variables it touches.
    let previous_url = env::var_os("AURORA_STORE_URL");
    let previous_config = env::var_os("XDG_CONFIG_HOME");
    let root = std::env::temp_dir().join(format!(
        "aurora-store-url-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("aurora")).unwrap();

    // SAFETY: this test is the only one touching these variables.
    unsafe { env::remove_var("AURORA_STORE_URL") };
    unsafe { env::set_var("XDG_CONFIG_HOME", &root) };
    assert_eq!(
        index_url(),
        DEFAULT_INDEX_URL,
        "default when nothing is set"
    );

    fs::write(
        root.join("aurora/settings.json"),
        r#"{"dark":true,"store":{"url":"https://example.com/own.json"}}"#,
    )
    .unwrap();
    assert_eq!(index_url(), "https://example.com/own.json");

    unsafe { env::set_var("AURORA_STORE_URL", "file:///tmp/test-index.json") };
    assert_eq!(index_url(), "file:///tmp/test-index.json", "env wins");

    unsafe { env::remove_var("AURORA_STORE_URL") };
    match previous_url {
        Some(value) => unsafe { env::set_var("AURORA_STORE_URL", value) },
        None => unsafe { env::remove_var("AURORA_STORE_URL") },
    }
    match previous_config {
        Some(value) => unsafe { env::set_var("XDG_CONFIG_HOME", value) },
        None => unsafe { env::remove_var("XDG_CONFIG_HOME") },
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_file_url_loads_and_writes_the_cache() {
    let _guard = ENV_LOCK.lock().unwrap();
    // `curl file://` is how the integration test avoids the network, so
    // this checks the same path without needing the binary.
    let root = std::env::temp_dir().join(format!(
        "aurora-store-load-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let source = root.join("index.json");
    fs::write(&source, INDEX).unwrap();
    let cache = root.join("cache.json");

    let previous_cache = env::var_os("AURORA_STORE_CACHE");
    // SAFETY: the environment lock serialises this test with the others.
    unsafe { env::set_var("AURORA_STORE_CACHE", &cache) };
    let result = load(&format!("file://{}", source.display()));
    match previous_cache {
        Some(value) => unsafe { env::set_var("AURORA_STORE_CACHE", value) },
        None => unsafe { env::remove_var("AURORA_STORE_CACHE") },
    }

    let loaded = result.expect("a file:// catalogue loads");
    assert_eq!(loaded.source, Source::Network);
    assert_eq!(loaded.catalog.apps.len(), 3);
    assert!(cache.is_file(), "the successful fetch was cached");
    let _ = fs::remove_dir_all(&root);
}

/// A fresh install has no cache, and the default URL may be unreadable
/// (the repository is private). The copy in the image must still produce
/// a usable catalogue instead of an empty window.
#[test]
fn an_unreachable_catalogue_falls_back_to_the_built_in_copy() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = std::env::temp_dir().join(format!(
        "aurora-store-builtin-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let builtin = root.join("index.json");
    fs::write(&builtin, INDEX).unwrap();

    let previous_builtin = env::var_os("AURORA_STORE_BUILTIN");
    let previous_cache = env::var_os("AURORA_STORE_CACHE");
    // SAFETY: the environment lock serialises this test with the others.
    unsafe { env::set_var("AURORA_STORE_BUILTIN", &builtin) };
    unsafe { env::set_var("AURORA_STORE_CACHE", root.join("absent-cache.json")) };
    let result = load(&format!("file://{}", root.join("missing.json").display()));
    match previous_builtin {
        Some(value) => unsafe { env::set_var("AURORA_STORE_BUILTIN", value) },
        None => unsafe { env::remove_var("AURORA_STORE_BUILTIN") },
    }
    match previous_cache {
        Some(value) => unsafe { env::set_var("AURORA_STORE_CACHE", value) },
        None => unsafe { env::remove_var("AURORA_STORE_CACHE") },
    }

    let loaded = result.expect("the built-in catalogue answers a failed fetch");
    assert_eq!(loaded.source, Source::Builtin);
    assert_eq!(loaded.catalog.apps.len(), 3);
    assert!(loaded.error.is_some(), "the fetch error is still reported");
    assert!(!root.join("absent-cache.json").exists());
    let _ = fs::remove_dir_all(&root);
}
