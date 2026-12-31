use super::*;

#[test]
fn release_uses_the_booted_tag_or_packaged_tag_never_the_fedora_base() {
    let packaged = Some("v1.2.3-beta.10");
    assert_eq!(resolve_release(Some("v2.0.0"), packaged), Some("2.0.0"));
    for current in [
        None,
        Some("44.20261227.0"),
        Some("v1.2.3-beta."),
        Some("v1.2.3.4"),
    ] {
        assert_eq!(resolve_release(current, packaged), Some("1.2.3-beta.10"));
        assert_eq!(resolve_release(current, None), None);
    }
    assert_eq!(
        available_release_version(Some("v0.0.5-beta.12")),
        Some("0.0.5-beta.12".into())
    );
    assert_eq!(available_release_version(Some("44.20261227.0")), None);
    assert_eq!(available_release_version(None), None);
}

#[test]
fn available_update_detail_shows_the_available_system_version() {
    let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
    aurora_common::i18n::set_language(aurora_common::i18n::Language::ZhCn);
    let mut update = UpdateInfo::empty();
    update.phase = "idle".into();
    update.current = release_version(Some("v0.0.5-beta.11"));
    update.available = available_release_version(Some("v0.0.5-beta.12"));
    update.update_available = true;
    let (_, headline_detail) = update.headline();
    assert_eq!(headline_detail, "可用版本：0.0.5-beta.12");
    assert_eq!(
        update_detail(&update, true, false, false, false, &headline_detail),
        "当前镜像：0.0.5-beta.11 · 可用版本：0.0.5-beta.12"
    );
    update.available = None;
    let (_, fallback_detail) = update.headline();
    assert_eq!(fallback_detail, "当前镜像：0.0.5-beta.11");
    assert_eq!(
        update_detail(&update, true, false, false, false, &fallback_detail),
        "当前镜像：0.0.5-beta.11"
    );
}

#[test]
fn unified_about_layout_renders_all_five_cards_and_controls() {
    let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
    aurora_common::i18n::set_language(aurora_common::i18n::Language::ZhCn);
    let settings = aurora_common::settings::Settings::default();
    let theme = Theme::from(&settings);
    let fonts = TextRenderer::new();
    let machine = Machine {
        fedora_version: Some("44".into()),
        ..Machine::default()
    };
    let mut update = UpdateInfo::empty();
    update.current = release_version(Some("v1.2.3-beta.10"));
    update.phase = "idle".into();
    assert!(update.headline().1.contains("1.2.3-beta.10"));
    let info = format_system_info("Aurora", &update, &machine, None, &[]);
    assert!(
        info.contains("OS: Aurora Linux 1.2.3-beta.10（基于 Fedora 44）"),
        "{info}"
    );
    assert_eq!(
        release_label(&update, &Machine::default()),
        "Aurora Linux 1.2.3-beta.10"
    );
    let storage = vec![system_storage::Entry {
        name: "/dev/nvme0n1p2".into(),
        mountpoint: "/".into(),
        filesystem: "xfs".into(),
        total: 100 * 1024 * 1024 * 1024,
        available: 58 * 1024 * 1024 * 1024,
    }];
    let data = AboutData {
        device_name: "Aurora Workstation",
        renaming: false,
        machine: &machine,
        display: None,
        update: &update,
        storage: &storage,
        advanced_open: false,
        copied: false,
        compact: false,
        text_size: TextSize::Normal,
        output_scale: 1.0,
    };
    let bounds = Rect {
        x: 28,
        y: 93,
        width: 822,
        height: 0,
    };
    let layout = build_overview(&data, &theme, &fonts, bounds);
    assert!(layout.height > 400, "height={}", layout.height);
    for key in [
        "about.hero",
        "about.emblem",
        "about.updates",
        "about.apps",
        "about.apps_check",
        "about.hardware",
        "about.legal",
        "about.copy",
        "about.drivers_link",
        "about.storage_link",
        "about.licenses_link",
    ] {
        assert!(
            layout.dump_rects.iter().any(|(k, _)| k == key),
            "missing named rect {key}"
        );
    }
    assert!(
        layout
            .controls
            .iter()
            .any(|(_, a)| *a == Action::AboutRenameStart)
    );
    assert!(
        layout
            .controls
            .iter()
            .any(|(_, a)| *a == Action::AboutCopyInfo)
    );
    assert!(
        layout
            .controls
            .iter()
            .any(|(_, a)| *a == Action::AboutSubpage(AboutSubpage::Drivers))
    );
    assert!(
        layout
            .controls
            .iter()
            .any(|(_, a)| *a == Action::AboutSubpage(AboutSubpage::Storage))
    );
    assert!(
        layout
            .controls
            .iter()
            .any(|(_, a)| *a == Action::AboutSubpage(AboutSubpage::Licenses))
    );
}

#[test]
fn sub_tab_bar_lays_out_merged_tabs_without_overlap() {
    let _lock = crate::tests::LANGUAGE_LOCK.lock().unwrap();
    let settings = aurora_common::settings::Settings::default();
    let theme = Theme::from(&settings);
    let fonts = TextRenderer::new();
    let tabs = crate::layout::sub_tabs(crate::Tab::Permissions);
    assert_eq!(tabs.len(), 3);
    let (_node, controls, h) = build_sub_tabs(
        tabs,
        crate::Tab::Defaults,
        &theme,
        &fonts,
        Rect {
            x: 28,
            y: 80,
            width: 820,
            height: 0,
        },
        TextSize::Normal,
        1.0,
    );
    assert_eq!(controls.len(), 3);
    assert!(h >= 30);
    assert!(controls[0].0.x + controls[0].0.width <= controls[1].0.x);
    assert!(controls[1].0.x + controls[1].0.width <= controls[2].0.x);
}
