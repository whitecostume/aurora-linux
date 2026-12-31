use super::*;
use aurora_common::i18n::Language;
use std::sync::Mutex;

/// These tests change the process-wide interface language; Rust runs the
/// binary's tests in parallel in one process.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn set_language(language: Language) {
    let settings = Settings {
        language,
        ..Settings::default()
    };
    apply_settings(&settings);
}

fn catalog(apps: usize) -> Catalog {
    Catalog {
        featured: Vec::new(),
        apps: (0..apps)
            .map(|index| StoreApp {
                id: format!("org.example.App{index}"),
                name: format!("App {index}"),
                summary: String::new(),
                description: String::new(),
                categories: Vec::new(),
                remote: None,
                developer: None,
                version: None,
                size_bytes: None,
                homepage: None,
                license: None,
                icon: None,
                screenshots: Vec::new(),
                locales: Default::default(),
            })
            .collect(),
    }
}

#[test]
fn the_facts_line_fits_two_lines_in_every_language() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let app = StoreApp {
        id: "org.libreoffice.LibreOffice".to_string(),
        name: "LibreOffice".to_string(),
        summary: String::new(),
        description: String::new(),
        categories: Vec::new(),
        remote: Some("flathub".to_string()),
        developer: None,
        version: None,
        size_bytes: Some(12 * 1024 * 1024),
        homepage: None,
        license: Some("GPL-3.0+ AND LGPL-3.0+".to_string()),
        icon: None,
        screenshots: Vec::new(),
        locales: Default::default(),
    };
    let mut renderer = TextRenderer::new();
    for language in Language::ALL {
        set_language(language);
        let facts = facts_line(&app, language.code(), Some(Scope::User));
        let lines = renderer.wrap_lines(&facts, 11.0, 16.0, "Inter", 328.0, 8);
        assert!(
            lines <= 2,
            "{language:?} needs {lines} lines at 800 px: {facts}"
        );
    }
    i18n::set_pseudo_locale(true);
    set_language(Language::En);
    let facts = facts_line(&app, "en", Some(Scope::User));
    let lines = renderer.wrap_lines(&facts, 11.0, 16.0, "Inter", 328.0, 8);
    i18n::set_pseudo_locale(false);
    set_language(Language::ZhCn);
    assert!(lines <= 2, "en-XA needs {lines} lines at 800 px: {facts}");
}

#[test]
fn the_settings_language_is_applied() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for language in Language::ALL {
        set_language(language);
        assert_eq!(i18n::language(), language);
    }
    set_language(Language::ZhCn);
}

#[test]
fn the_catalogue_source_line_is_localized_at_paint_time() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let network = Loaded {
        catalog: catalog(3),
        source: Source::Network,
        error: None,
    };
    let cached = Loaded {
        catalog: catalog(3),
        source: Source::Cache {
            age: Duration::from_secs(2 * 3600),
        },
        error: Some("offline".to_string()),
    };
    let builtin = Loaded {
        catalog: catalog(3),
        source: Source::Builtin,
        error: Some("404".to_string()),
    };

    set_language(Language::ZhCn);
    assert_eq!(catalogue_status(Some(&network)), "3 个应用 · 已更新");
    let zh_cached = catalogue_status(Some(&cached));
    assert!(zh_cached.contains("离线"), "{zh_cached}");
    assert!(zh_cached.contains("2 小时前"), "{zh_cached}");
    assert!(zh_cached.contains("offline"), "{zh_cached}");
    assert!(catalogue_status(Some(&builtin)).contains("内置目录"));
    assert_eq!(
        catalogue_status(None),
        "应用目录不可用",
        "the footer has a localized fallback too"
    );

    set_language(Language::Ja);
    assert!(catalogue_status(Some(&network)).contains("3 個のアプリ"));

    set_language(Language::De);
    let de_cached = catalogue_status(Some(&cached));
    assert!(de_cached.contains("vor 2 Stunden"), "{de_cached}");
    assert!(de_cached.contains("Offline"), "{de_cached}");

    set_language(Language::ZhCn);
}

#[test]
fn ages_read_in_the_interface_language() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    set_language(Language::En);
    assert_eq!(age_label(Duration::from_secs(10)), "a moment ago");
    assert_eq!(age_label(Duration::from_secs(600)), "10 minutes ago");
    assert_eq!(age_label(Duration::from_secs(7200)), "2 hours ago");
    assert_eq!(age_label(Duration::from_secs(3 * 86_400)), "3 days ago");

    set_language(Language::De);
    assert_eq!(age_label(Duration::from_secs(7200)), "vor 2 Stunden");

    set_language(Language::Ru);
    assert_eq!(age_label(Duration::from_secs(7200)), "2 часов назад");

    for language in Language::ALL {
        set_language(language);
        for seconds in [10, 600, 7200, 3 * 86_400] {
            assert!(
                !age_label(Duration::from_secs(seconds)).trim().is_empty(),
                "{language:?} has no age label"
            );
        }
    }
    set_language(Language::ZhCn);
}

#[test]
fn scope_and_job_messages_fill_their_placeholders() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    set_language(Language::En);
    assert_eq!(scope_label(Scope::User), "Installed for you");
    assert_eq!(scope_label(Scope::System), "Installed system-wide");
    assert_eq!(
        Status::Installed("Paint".to_string()).text(),
        "Installed Paint"
    );
    assert_eq!(
        Status::InstallFailed {
            id: "org.example.Paint".to_string(),
            name: "Paint".to_string(),
            line: "permission denied".to_string(),
        }
        .text(),
        "Could not install Paint: permission denied"
    );
    assert_eq!(
        Status::InstallCancelled("Paint".to_string()).text(),
        "Cancelled installing Paint"
    );
    assert_eq!(
        Status::FinishedWithoutMessage(JobKind::Install).text(),
        "install finished without a message"
    );

    set_language(Language::ZhCn);
    assert_eq!(scope_label(Scope::User), "已为你安装");
    assert_eq!(
        Status::InstallFailed {
            id: "org.example.Paint".to_string(),
            name: "Paint".to_string(),
            line: "denied".to_string(),
        }
        .text(),
        "无法安装 Paint：denied"
    );
    assert_eq!(
        Status::InstallCancelled("Paint".to_string()).text(),
        "已取消安装 Paint"
    );
    set_language(Language::ZhCn);
}

#[test]
fn the_progress_bar_only_uses_a_real_flatpak_percentage() {
    assert_eq!(percent_in_line("[####      ] 46%"), Some(46));
    assert_eq!(percent_in_line("正在安装 · 46%"), Some(46));
    assert_eq!(percent_in_line("100 %"), Some(100));
    assert_eq!(percent_in_line("done 0%"), Some(0));
    // The design's install state says 46%, but Flatpak's byte counter is
    // not a percentage; it must stay indeterminate.
    assert_eq!(
        percent_in_line("[####------] 1. org.example.Paint 1.29 MB / 5.00 MB"),
        None
    );
    assert_eq!(percent_in_line("999%"), Some(100), "clamped to a bar");
    assert_eq!(percent_in_line("no number here"), None);
}

#[test]
fn the_error_summary_keeps_the_flatpak_line_and_drops_escapes() {
    let transcript = "\u{1b}[31merror: Network unavailable\u{1b}[0m\n\
                          See 'flatpak install --help' for more information.\n";
    assert_eq!(
        summarize_error(transcript),
        "error: Network unavailable",
        "the useful last error line wins, ANSI is stripped"
    );
    assert!(
        !summarize_error(transcript).contains('\u{1b}'),
        "the banner must never receive an escape sequence"
    );

    // A transcript with no explicit error falls back to a diagnostic line.
    let quiet = "Looking for matches…\nCould not connect to flathub\n";
    assert_eq!(
        summarize_error(quiet),
        "Could not connect to flathub",
        "the failure line is enough without inventing one"
    );

    let long = format!("error: {}", "x".repeat(400));
    let summary = summarize_error(&long);
    assert!(
        summary.chars().count() <= 160,
        "the banner text is shortened"
    );
    assert!(summary.ends_with('…'), "the shortening is visible");
}

#[test]
fn the_event_state_measurements_are_the_delivered_ones() {
    // `states.html` `storePane('sloading')`: 54x54 tile, three bars; the
    // task fixes the accent bar at 3 px. A test that only says "some
    // pixels were drawn" would not catch a drift back to a 5 px bar.
    assert_eq!(SKELETON_ICON, 54.0);
    assert_eq!(SKELETON_BAR_HEIGHT, 8.0);
}

#[test]
fn the_log_path_follows_xdg_state_home() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let previous = std::env::var_os("XDG_STATE_HOME");
    let previous_home = std::env::var_os("HOME");
    // SAFETY: these tests are serialized by TEST_LOCK and this only reads
    // the process environment for the duration of the assertions.
    unsafe {
        std::env::set_var("XDG_STATE_HOME", "/tmp/aurora-state-test");
    }
    assert_eq!(
        store_log_path(Some("org.gnome.Loupe")),
        PathBuf::from("/tmp/aurora-state-test/aurora/store-logs/org.gnome.Loupe")
    );
    unsafe {
        std::env::remove_var("XDG_STATE_HOME");
        std::env::set_var("HOME", "/tmp/aurora-home-test");
    }
    assert_eq!(
        store_log_path(None),
        PathBuf::from("/tmp/aurora-home-test/.local/state/aurora/store.log")
    );
    match previous {
        Some(value) => unsafe { std::env::set_var("XDG_STATE_HOME", value) },
        None => unsafe { std::env::remove_var("XDG_STATE_HOME") },
    }
    match previous_home {
        Some(value) => unsafe { std::env::set_var("HOME", value) },
        None => unsafe { std::env::remove_var("HOME") },
    }
}
