use super::*;
use std::sync::Mutex;

/// The process language is global; the tests that change it take this lock
/// so they cannot observe each other's language.
pub(super) static LANGUAGE_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn update_commands_use_the_user_session_and_send_the_reboot_flag() {
    let apply = UpdateRequest::Apply.command(false, true);
    assert_eq!(apply.get_program(), "systemd-run");
    let args: Vec<_> = apply.get_args().collect();
    assert_eq!(args[0], "--user");
    assert!(args.contains(&std::ffi::OsStr::new("--property=NoNewPrivileges=yes")));
    assert!(args.ends_with(&[
        std::ffi::OsStr::new("org.aurora.Update1.Apply"),
        std::ffi::OsStr::new("boolean:true"),
    ]));
    let check = UpdateRequest::Check.command(false, true);
    assert_eq!(check.get_program(), "dbus-send");
    let session_test = UpdateRequest::Download.command(true, true);
    assert_eq!(session_test.get_program(), "dbus-send");
    assert_eq!(session_test.get_args().next().unwrap(), "--session");
}

#[test]
fn large_layer_progress_uses_bytes_and_hides_the_meter_outside_the_pull() {
    let _language = LANGUAGE_LOCK.lock().unwrap();
    let mut update = UpdateInfo::empty();
    update.phase = "downloading".into();
    update.progress = 0.05;
    update.download_stage = Some("pulling".into());
    update.download_bytes = Some(1_250_000_000);
    update.download_total = Some(3_125_000_000);
    assert_eq!(update.transfer_fraction(), Some(0.4));
    assert!(update.headline().1.contains("GB / "));
    update.download_total = Some(0);
    assert_eq!(update.transfer_fraction(), None);
    for stage in ["verifying", "deploying", "preparing"] {
        update.download_stage = Some(stage.into());
        assert!(!update.transfer_badge().contains('%'));
        assert_eq!(update.transfer_fraction(), None);
    }
}

#[test]
fn update_speed_uses_the_download_detail_without_changing_the_progress_label() {
    let _language = LANGUAGE_LOCK.lock().unwrap();
    let mut update = UpdateInfo::empty();
    update.phase = "downloading".into();
    update.progress = 0.62;
    update.message = "Starting download".into();
    let (label, detail) = update.headline();
    assert_eq!(detail, update.message);
    for (bytes, expected) in [
        (0, "0 B/s"),
        (963, "963 B/s"),
        (1_000, "1.0 KB/s"),
        (128_500, "128.5 KB/s"),
        (999_999, "1.0 MB/s"),
        (12_500_000, "12.5 MB/s"),
        (1_500_000_000, "1.5 GB/s"),
    ] {
        update.download_bytes_per_second = Some(bytes);
        assert_eq!(update.headline(), (label.clone(), expected.into()));
    }
    for phase in ["idle", "staged", "checking", "failed", "applying"] {
        update.phase = phase.into();
        assert!(!update.headline().1.contains("GB/s"));
    }
}

#[test]
fn update_authorization_error_is_visible_and_the_update_can_be_retried() {
    let _language = LANGUAGE_LOCK.lock().unwrap();
    let mut update = UpdateInfo::empty();
    update.phase = "idle".into();
    update.update_available = true;
    update.error = "download was not authorized by polkit".into();
    let (headline, detail) = update.headline();
    assert_eq!(headline, tr::t(tr::Key::UpdateFailed));
    assert_eq!(detail, update.error);
    assert!(update.update_available);
}

#[test]
fn a_partial_app_check_preserves_the_localized_system_result() {
    let _language = LANGUAGE_LOCK.lock().unwrap();
    let mut update = UpdateInfo::empty();
    update.phase = "idle".into();
    update.update_available = true;
    let expected = update.headline();
    update.apps.total = 1;
    update.apps.failed = true;
    assert_eq!(update.headline(), expected);
    let mut system = UpdateInfo::empty();
    system.phase = "idle".into();
    update.replace_system(system);
    assert_eq!(update.headline().0, tr::t(tr::Key::SystemUpToDate));
    assert_eq!(update.apps.total, 1);
    assert!(update.apps.failed);
    assert!(update.headline().1.contains(&update.display_version()));
}

#[test]
fn the_picker_shows_zh_hans_but_persists_zh_cn() {
    // The delivered BCP tag for the default row is zh-Hans; the stored
    // value has been "zh-CN" since the first nine-language commit and must
    // keep loading, or every existing settings.json would be stranded.
    assert_eq!(display_tag(Language::ZhCn), "zh-Hans");
    assert_eq!(Language::ZhCn.code(), "zh-CN");
    assert_eq!(
        serde_json::to_string(&Language::ZhCn).expect("serializing ZhCn"),
        "\"zh-CN\""
    );
    assert_eq!(
        serde_json::from_str::<Language>("\"zh-CN\"").expect("reading zh-CN"),
        Language::ZhCn
    );
    let settings: Settings =
        serde_json::from_str(r#"{"language":"zh-CN"}"#).expect("an existing file");
    assert_eq!(settings.language, Language::ZhCn);
    assert_eq!(
        serde_json::to_value(&settings).expect("writing")["language"],
        "zh-CN"
    );
    // A row click resolves through the stored value, not the display tag.
    assert_eq!(language_index("zh-Hans"), Some(0));
    assert_eq!(language_index("zh-CN"), Some(0));
}

#[test]
fn every_language_has_a_distinct_display_tag_and_native_name() {
    assert_eq!(Language::ALL.len(), 9);
    let mut tags = std::collections::HashSet::new();
    for language in Language::ALL {
        assert!(
            tags.insert(display_tag(language)),
            "duplicate display tag for {language:?}"
        );
        assert!(!language.label().is_empty(), "{language:?} has no name");
        assert_eq!(
            language_index(display_tag(language)),
            Some(language.index())
        );
    }
    // The longest delivered tag and name stay within the 788 px row; the
    // page does not translate either.
    assert_eq!(display_tag(Language::ZhCn), "zh-Hans");
    assert_eq!(display_tag(Language::PtBr), "pt-BR");
    assert_eq!(Language::PtBr.label(), "Português (Brasil)");
}

#[test]
fn the_settings_language_drives_the_process_language() {
    let _guard = LANGUAGE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let settings: Settings =
        serde_json::from_str(r#"{"language":"ru"}"#).expect("a Russian settings file");
    // This is the startup path: `Settings::load()` then
    // `i18n::set_language(settings.language)`.
    i18n::set_language(settings.language);
    assert_eq!(i18n::language(), Language::Ru);
    assert_eq!(tr::t(tr::Key::LanguageCardTitle), "Язык интерфейса");
    assert_eq!(
        tr::t(tr::Key::LanguageSubtitle),
        "Язык интерфейса и региональные форматы; изменения применяются сразу и сохраняются после повторного входа."
    );
    i18n::set_language(Language::ZhCn);
}

#[test]
fn the_language_catalogue_formats_dynamic_lines() {
    let _guard = LANGUAGE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    i18n::set_language(Language::ZhCn);
    assert_eq!(tr::one(tr::Key::Minutes, 15), "15 分钟");
    assert_eq!(
        tr::two(tr::Key::NetworkCount, 12, 8),
        "共 12 个 · 显示前 8 个"
    );
    assert_eq!(
        tr::two(tr::Key::ForgotNetwork, "Home", 2),
        "已忘记 Home（2 个配置）"
    );
    i18n::set_language(Language::En);
    assert_eq!(
        tr::two(tr::Key::ForgotNetwork, "Home", 2),
        "Removed Home (2 saved profiles)"
    );
    assert_eq!(
        tr::one(tr::Key::AppliedPointer, 2),
        "Applied to 2 pointer devices."
    );
    i18n::set_language(Language::ZhCn);
}

#[test]
fn a_changed_settings_file_yields_the_new_language() {
    let disk: Settings =
        serde_json::from_str(r#"{"language":"fr"}"#).expect("a French settings file");
    assert_eq!(
        language_from_disk(Language::ZhCn, &disk),
        Some(Language::Fr),
        "the mtime poll must adopt another client's language"
    );
    assert_eq!(
        language_from_disk(Language::Fr, &disk),
        None,
        "an unchanged file must not repaint the window"
    );
}

#[test]
fn the_language_hint_splits_its_inline_markers() {
    // The delivered hint bolds one phrase and sets the policy path in mono.
    let text = "a **b** `c` d";
    let runs = hint_runs(text);
    let plain: String = runs.iter().map(|(range, _)| &text[range.clone()]).collect();
    assert_eq!(plain, "a b c d");
    assert!(runs.iter().any(|(_, run)| *run == HintRun::Bold));
    assert!(runs.iter().any(|(_, run)| *run == HintRun::Mono));
    assert!(runs.iter().any(|(_, run)| *run == HintRun::Body));
    // Marker characters at a multi-byte boundary must not split a scalar.
    let ja = "日本語 **韓国語** `docs`";
    let ja_runs = hint_runs(ja);
    let plain: String = ja_runs
        .iter()
        .map(|(range, _)| &ja[range.clone()])
        .collect();
    assert_eq!(plain, "日本語 韓国語 docs");
    // Words keep the run they came from, so the style survives wrapping.
    let words = hint_words(ja, &ja_runs);
    assert!(
        words
            .iter()
            .any(|word| word.style == HintRun::Bold && word.text == "韓国語")
    );
    assert!(
        words
            .iter()
            .any(|word| word.style == HintRun::Mono && word.text == "docs")
    );
    assert!(
        words
            .iter()
            .any(|word| word.style == HintRun::Body && word.text == "日本語")
    );
}

#[test]
fn the_defaults_table_shows_the_four_design_categories() {
    // settings.html:356-365 defines 4 default-application categories plus
    // the Restore Defaults row inside one card on the 720 px reference page.
    assert_eq!(aurora_apps::DEFAULT_CATEGORIES.len(), 4);
    let available = layout::content_rect().height
        - layout::PAGE_HEADING_H
        - layout::card_height(0)
        - DEFAULTS_NOTE_H;
    let needed = 4 * 44 + layout::ROW_H + 6;
    assert!(
        needed <= available,
        "the 4-row defaults table needs {needed} px but has {available}"
    );
    for category in aurora_apps::DEFAULT_CATEGORIES {
        assert!(
            !default_category_label(&category).is_empty(),
            "no Settings label for {}",
            category.id
        );
        for &mime in category.mimes {
            if matches!(
                mime,
                "text/markdown"
                    | "text/plain"
                    | "image/png"
                    | "text/html"
                    | "x-scheme-handler/mailto"
            ) {
                assert!(
                    default_type_key(mime).is_some(),
                    "no Settings key for {mime}"
                );
            }
        }
    }
    // Keep verifying every legacy curated type still has a key.
    for (_, mime) in aurora_apps::DEFAULT_TYPES {
        assert!(
            default_type_key(mime).is_some(),
            "no Settings key for {mime}"
        );
    }
    let dummy = aurora_apps::DefaultRow {
        label: "Plain text",
        mime: "text/plain",
        current: None,
        candidates: Vec::new(),
    };
    assert!(!default_description(&dummy).is_empty());
}

#[test]
fn default_application_labels_are_not_chinese_in_other_languages() {
    fn contains_cjk(text: &str) -> bool {
        text.chars().any(|character| {
            matches!(
                character as u32,
                0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
            )
        })
    }
    let translated = [
        Language::En,
        Language::De,
        Language::Ru,
        Language::Fr,
        Language::Es,
        Language::It,
        Language::PtBr,
    ];
    for (_, mime) in aurora_apps::DEFAULT_TYPES {
        let key = default_type_key(mime).expect("a key for every curated type");
        let chinese = tr::text(Language::ZhCn, key);
        for language in translated {
            let label = tr::text(language, key);
            assert!(
                !contains_cjk(&label),
                "{mime} still shows a CJK label in {language:?}: {label}"
            );
        }
        // The Japanese labels use Japanese script, not the Chinese
        // default; PDF/JSON are the same word in both.
        if !matches!(mime, "application/pdf" | "application/json") {
            assert_ne!(
                tr::text(Language::Ja, key),
                chinese,
                "{mime} still shows the Chinese label in Japanese"
            );
        }
    }
    for key in [tr::Key::NoAppDefault, tr::Key::FirstMatch] {
        for language in translated {
            assert!(
                !contains_cjk(&tr::text(language, key)),
                "{key:?} in {language:?}"
            );
        }
    }
}

#[test]
fn processor_threads_and_decimal_separators_follow_the_language() {
    let _guard = LANGUAGE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cpuinfo = "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i7-1165G7\n".repeat(8);
    let processor = || machine::parse_processor(&cpuinfo).unwrap_or_default();
    i18n::set_language(Language::En);
    assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 threads");
    assert_eq!(machine::format_memory_kib(8_064_220), "7.7 GiB");
    i18n::set_language(Language::De);
    assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 Threads");
    assert_eq!(machine::format_memory_kib(8_064_220), "7,7 GiB");
    assert_eq!(machine::format_memory_kib(16_264_916), "16 GiB");
    i18n::set_language(Language::Ru);
    assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 потоков");
    assert_eq!(machine::format_memory_kib(8_064_220), "7,7 GiB");
    i18n::set_language(Language::PtBr);
    assert_eq!(machine::format_memory_kib(8_064_220), "7,7 GiB");
    i18n::set_language(Language::ZhCn);
    assert_eq!(processor(), "Intel(R) Core(TM) i7-1165G7 · 8 线程");
    assert_eq!(machine::format_memory_kib(8_064_220), "7.7 GiB");
}

#[test]
fn network_and_bluetooth_enum_labels_follow_the_language() {
    let _guard = LANGUAGE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    i18n::set_language(Language::De);
    assert_eq!(
        net_state_label(aurora_net::DeviceState::Connecting),
        "Verbinde"
    );
    assert_eq!(
        net_state_label(aurora_net::DeviceState::Disconnected),
        "Nicht verbunden"
    );
    assert_eq!(security_label(aurora_net::Security::Open), "Offen");
    assert_eq!(
        security_label(aurora_net::Security::Enterprise),
        "Unternehmen"
    );
    assert_eq!(default_type_label("text/html"), "Webseiten");
    assert_eq!(
        bt_kind_label(aurora_bt::DeviceKind::Headphones),
        "Kopfhörer"
    );
    let device = aurora_bt::BtDevice {
        path: "/org/bluez/hci0/dev".to_string(),
        address: "AA:BB:CC:DD:EE:FF".to_string(),
        name: "Headphones".to_string(),
        kind: aurora_bt::DeviceKind::Headphones,
        paired: false,
        connected: false,
        trusted: false,
        rssi: Some(-60),
    };
    assert_eq!(bt_device_detail(&device), "Verfügbar · -60 dBm");
    let adapter = aurora_bt::Adapter {
        path: "/org/bluez/hci0".to_string(),
        address: "AA:BB:CC:DD:EE:FF".to_string(),
        name: "hci0".to_string(),
        powered: true,
        discovering: true,
    };
    assert_eq!(bt_adapter_detail(&adapter), "hci0 · Suche läuft");
    i18n::set_language(Language::En);
    assert_eq!(
        net_state_label(aurora_net::DeviceState::Disconnected),
        "Not connected"
    );
    i18n::set_language(Language::ZhCn);
}

#[test]
fn every_nav_icon_paints_pixels() {
    // The nav no longer falls back to letter glyphs; each page's linear
    // icon must actually draw inside its 14 px box.
    let tabs = [
        Tab::Appearance,
        Tab::Wallpaper,
        Tab::Lock,
        Tab::Accounts,
        Tab::Display,
        Tab::Pointer,
        Tab::Keyboard,
        Tab::Sound,
        Tab::Power,
        Tab::Updates,
        Tab::Language,
        Tab::Accessibility,
        Tab::Network,
        Tab::Bluetooth,
        Tab::Permissions,
        Tab::Defaults,
        Tab::About,
    ];
    for tab in tabs {
        let mut canvas = GpuPainter::new(16, 16);
        draw_nav_icon(&mut canvas, tab, 1, 1, TextColor::rgb(0xFF, 0xFF, 0xFF));
        assert!(!canvas.nodes.is_empty(), "{tab:?} painted no icon nodes");
    }
}

#[test]
fn the_light_theme_uses_the_designs_ten_percent_accent_soft() {
    assert_eq!(accent_soft_alpha(true), 36);
    assert_eq!(accent_soft_alpha(false), 26);
}
