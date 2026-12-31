use super::*;
use std::sync::Mutex;

/// The language is process-global, so the tests that switch it must not
/// run at the same time as each other.
static LANGUAGE_LOCK: Mutex<()> = Mutex::new(());

fn lock_language() -> std::sync::MutexGuard<'static, ()> {
    LANGUAGE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The startup path and the mtime poll both go through
/// `apply_settings_language`; this pins that it actually selects the
/// catalogue row saved in `settings.json`.
#[test]
fn settings_language_points_the_catalogue_at_the_saved_language() {
    let _guard = lock_language();
    i18n::set_language(Language::ZhCn);
    let settings = Settings {
        language: Language::De,
        ..Settings::default()
    };
    apply_settings_language(&settings);
    assert_eq!(i18n::language(), Language::De);
    assert_eq!(files::t(files::Key::AppName), "Dateien");
    assert_eq!(items_phrase(3), "3 Elemente");
    assert_eq!(files::t(files::Key::ColumnDeleted), "Gelöscht");
    assert_ne!(
        files::t(files::Key::ColumnDeleted),
        files::t(files::Key::ColumnModified)
    );
    i18n::set_language(Language::ZhCn);
}

#[test]
fn status_phrases_follow_the_language_plural_rules() {
    let _guard = lock_language();
    i18n::set_pseudo_locale(false);
    // English: 1 -> one, 0/2/5/21 -> other
    i18n::set_language(Language::En);
    assert_eq!(items_phrase(0), "0 items");
    assert_eq!(items_phrase(1), "1 item");
    assert_eq!(items_phrase(2), "2 items");
    assert_eq!(items_phrase(5), "5 items");
    assert_eq!(items_phrase(21), "21 items");
    assert_eq!(files::drag_items(1), "1 item");
    assert_eq!(files::drag_items(2), "2 items");
    // French: 0 and 1 -> one, 2/5/21 -> other
    i18n::set_language(Language::Fr);
    assert_eq!(items_phrase(0), "0 élément");
    assert_eq!(items_phrase(1), "1 élément");
    assert_eq!(items_phrase(2), "2 éléments");
    assert_eq!(items_phrase(5), "5 éléments");
    assert_eq!(items_phrase(21), "21 éléments");
    assert_eq!(selected_phrase(0), "0 sélectionné");
    assert_eq!(selected_phrase(1), "1 sélectionné");
    assert_eq!(selected_phrase(2), "2 sélectionnés");
    assert_eq!(selected_phrase(5), "5 sélectionnés");
    assert_eq!(selected_phrase(21), "21 sélectionnés");
    assert_eq!(files::drag_items(0), "0 élément");
    assert_eq!(files::drag_items(1), "1 élément");
    assert_eq!(files::drag_items(2), "2 éléments");
    // German
    i18n::set_language(Language::De);
    assert_eq!(items_phrase(1), "1 Element");
    assert_eq!(items_phrase(2), "2 Elemente");
    // Russian: 1/21 -> one, 2 -> few, 0/5 -> many
    i18n::set_language(Language::Ru);
    assert_eq!(items_phrase(0), "0 элементов");
    assert_eq!(items_phrase(1), "1 элемент");
    assert_eq!(items_phrase(2), "2 элемента");
    assert_eq!(items_phrase(5), "5 элементов");
    assert_eq!(items_phrase(21), "21 элемент");
    assert_eq!(items_phrase(22), "22 элемента");
    assert_eq!(items_phrase(25), "25 элементов");
    assert_eq!(selected_phrase(0), "выбрано 0 элементов");
    assert_eq!(selected_phrase(1), "выбран 1 элемент");
    assert_eq!(selected_phrase(2), "выбрано 2 элемента");
    assert_eq!(selected_phrase(5), "выбрано 5 элементов");
    assert_eq!(selected_phrase(21), "выбран 21 элемент");
    assert_eq!(files::drag_items(0), "0 элементов");
    assert_eq!(files::drag_items(1), "1 элемент");
    assert_eq!(files::drag_items(2), "2 элемента");
    assert_eq!(files::drag_items(5), "5 элементов");
    assert_eq!(files::drag_items(21), "21 элемент");
    i18n::set_language(Language::ZhCn);
}

/// `.trashinfo` stores DeletionDate as local wall time; the parse and the
/// display must round-trip 10:00/11:30 unchanged in any time zone.
#[test]
fn trash_dates_stay_in_local_wall_time() {
    for (stamp, expected) in [
        ("2026-01-02T10:00:00", (2026, 1, 2, 10, 0)),
        ("2026-01-03T11:30:00", (2026, 1, 3, 11, 30)),
    ] {
        let local = local_time(deleted_seconds(stamp)).expect("local time");
        assert_eq!(
            (local.year, local.month, local.day, local.hour, local.minute),
            expected,
            "{stamp} was shifted"
        );
    }
}

#[test]
fn older_dates_use_the_locale_short_format() {
    let _guard = lock_language();
    i18n::set_pseudo_locale(false);
    assert_eq!(
        aurora_i18n::short_date_for(Language::En, 2026, 1, 2),
        "Jan 2, 2026"
    );
    assert_eq!(
        aurora_i18n::short_date_for(Language::De, 2026, 1, 2),
        "02.01.2026"
    );
    assert_eq!(
        aurora_i18n::short_date_for(Language::Ru, 2026, 1, 2),
        "02.01.2026"
    );
    assert_eq!(
        aurora_i18n::short_date_for(Language::ZhCn, 2026, 1, 2),
        "2026/01/02"
    );
    assert_eq!(
        aurora_i18n::short_date_for(Language::Ja, 2026, 1, 2),
        "2026/01/02"
    );
}

#[test]
fn human_size_uses_the_locale_decimal_separator() {
    let _guard = lock_language();
    i18n::set_language(Language::En);
    assert_eq!(human_size(1536), "1.5 KiB");
    i18n::set_language(Language::De);
    assert_eq!(human_size(1536), "1,5 KiB");
    i18n::set_language(Language::Ru);
    assert_eq!(human_size(1536), "1,5 KiB");
    i18n::set_language(Language::PtBr);
    assert_eq!(human_size(1536), "1,5 KiB");
    i18n::set_language(Language::ZhCn);
}

#[test]
fn prompt_names_share_one_validation_rule() {
    assert!(validate_name("").is_some());
    assert!(validate_name("a/b").is_some());
    assert!(validate_name(".").is_some());
    assert!(validate_name("..").is_some());
    assert!(validate_name("notes.txt").is_none());
}

/// The design's `.files-head`/`.frow` grid at the 800 px reference window:
/// content_width is 622 after the 178 px sidebar. `.files-rows` contributes
/// a 6 px inset and `.frow` 8 px, so the row grid must land on the same
/// content+14 columns as the header.
#[test]
fn the_list_grid_matches_the_prototype_columns() {
    let header = list_columns(0, 622, HEADER_PADDING, false);
    assert_eq!(header, [(14, 315), (338, 64), (411, 116), (536, 72)]);
    let row = list_columns(ROWS_INSET, 622 - ROWS_INSET * 2, ROW_PADDING, false);
    assert_eq!(row, header, "row and header columns must align");
    // The name column is the `1fr`; the three fixed columns and gaps must
    // fit inside the padding.
    assert_eq!(row[3].0 + row[3].1 + HEADER_PADDING, 622);
}

#[test]
fn the_new_button_is_label_width_plus_padding() {
    assert_eq!(new_button_width(20), 40);
    assert_eq!(new_button_width(40), 60);
    assert_eq!(new_button_width(63), 83);
}

/// Restore/permanent-delete only exist in the trash menu, so the fixture
/// path and the menu construction both need a unit test.
#[test]
fn context_menus_carry_the_translated_verbs() {
    let _guard = lock_language();
    i18n::set_pseudo_locale(false);
    let trash = ContextMenu::trash(0.0, 0.0, Some(0));
    assert_eq!(
        trash.items,
        vec![
            MenuAction::Restore,
            MenuAction::DeleteForever,
            MenuAction::EmptyTrash,
        ]
    );
    let item = ContextMenu::new(0.0, 0.0, Some(0), false);
    assert_eq!(
        item.items,
        vec![
            MenuAction::Open,
            MenuAction::OpenWith,
            MenuAction::Copy,
            MenuAction::Cut,
            MenuAction::Rename,
            MenuAction::Trash,
        ]
    );
    let actions = [
        MenuAction::Open,
        MenuAction::OpenWith,
        MenuAction::Copy,
        MenuAction::Cut,
        MenuAction::Paste,
        MenuAction::Rename,
        MenuAction::NewFolder,
        MenuAction::Trash,
        MenuAction::Restore,
        MenuAction::DeleteForever,
        MenuAction::EmptyTrash,
    ];
    assert!(menu_destructive(MenuAction::Trash));
    assert!(menu_destructive(MenuAction::DeleteForever));
    assert!(menu_destructive(MenuAction::EmptyTrash));
    assert!(!menu_destructive(MenuAction::Open));
    assert!(!menu_destructive(MenuAction::Restore));
    for language in Language::ALL {
        i18n::set_language(language);
        for action in actions {
            assert!(
                !menu_label(action).trim().is_empty(),
                "{action:?} is empty in {language:?}"
            );
        }
    }
    i18n::set_language(Language::ZhCn);
}

#[test]
fn modified_times_use_today_and_yesterday_labels() {
    let _guard = lock_language();
    i18n::set_pseudo_locale(false);
    i18n::set_language(Language::ZhCn);
    assert_eq!(
        relative_day_label(100, 100, 14, 32).as_deref(),
        Some("今天 14:32")
    );
    assert_eq!(
        relative_day_label(99, 100, 18, 4).as_deref(),
        Some("昨天 18:04")
    );
    assert_eq!(relative_day_label(98, 100, 18, 4), None);
    i18n::set_language(Language::De);
    assert_eq!(
        relative_day_label(100, 100, 8, 5).as_deref(),
        Some("Heute 08:05")
    );
    // Every language renders both relative rows with the clock value.
    for language in Language::ALL {
        i18n::set_language(language);
        let today = relative_day_label(100, 100, 14, 32)
            .unwrap_or_else(|| panic!("{language:?} has no today label"));
        assert!(today.contains("14:32"), "{language:?}: {today}");
        let yesterday = relative_day_label(99, 100, 18, 4)
            .unwrap_or_else(|| panic!("{language:?} has no yesterday label"));
        assert!(yesterday.contains("18:04"), "{language:?}: {yesterday}");
    }
    i18n::set_language(Language::ZhCn);
}

#[test]
fn civil_day_numbers_round_trip() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
}

#[test]
fn open_with_never_offers_files_itself() {
    assert!(!keep_open_with_candidate(SELF_APP_ID));
    assert!(keep_open_with_candidate("org.aurora.Editor"));
}

#[test]
fn drag_uri_percent_encodes_the_path() {
    let uri_for_path = |path: &Path| ops::drop::uris(&[path.to_owned()]).trim_end().to_owned();
    assert_eq!(
        uri_for_path(Path::new("/home/u/notes.txt")),
        "file:///home/u/notes.txt"
    );
    // A space and a fragment marker would otherwise be re-interpreted by
    // whichever client reads the list.
    assert_eq!(
        uri_for_path(Path::new("/home/u/a b#c.txt")),
        "file:///home/u/a%20b%23c.txt"
    );
    assert_eq!(
        uri_for_path(Path::new("/home/u/文档.txt")),
        "file:///home/u/%E6%96%87%E6%A1%A3.txt"
    );
}

#[test]
fn drop_uri_list_decodes_local_files_and_rejects_remote_hosts() {
    let payload = concat!(
        "# comment\r\n",
        "file:///home/u/a%20b.txt\r\n",
        "\r\n",
        "file://localhost/home/u/%E6%96%87%E6%A1%A3.txt\r\n",
        "file://remote.example/home/u/c.txt\r\n",
        "https://example.com/d.txt\r\n",
        "/home/u/plain path.txt\r\n",
        "file:///home/u/escaped%23hash.txt#fragment\r\n",
    );
    assert_eq!(
        parse_drop_payload("text/uri-list", payload),
        vec![
            PathBuf::from("/home/u/a b.txt"),
            PathBuf::from("/home/u/文档.txt"),
            PathBuf::from("/home/u/plain path.txt"),
            PathBuf::from("/home/u/escaped#hash.txt"),
        ]
    );
}

#[test]
fn drop_prefers_uri_list_over_plain_text() {
    let types = ["text/plain".to_string(), "text/uri-list".to_string()];
    assert_eq!(
        preferred_drop_mime(&types).as_deref(),
        Some("text/uri-list")
    );
    // A source that only offers plain text is still accepted; anything
    // else (an image drag, say) is refused so the compositor cancels.
    assert_eq!(
        preferred_drop_mime(&["text/plain".to_string()]).as_deref(),
        Some("text/plain")
    );
    assert_eq!(preferred_drop_mime(&["image/png".to_string()]), None);
    assert_eq!(preferred_drop_mime(&[]), None);
}

#[test]
fn drop_copy_refuses_a_folder_that_contains_the_destination() {
    let root = std::env::temp_dir().join(format!(
        "aurora-files-drop-guard-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("inside")).unwrap();
    fs::write(root.join("inside/keep.txt"), b"keep").unwrap();
    fs::write(root.join("file.txt"), b"file").unwrap();
    let destination = root.join("inside");

    // The folder contains the destination, so copying it would recurse
    // into the newly created copy; the entry is reported, not attempted.
    let report = copy_drop_sources(vec![root.clone()], &destination);
    assert!(!report.ok());
    assert!(report.done.is_empty());
    assert_eq!(report.failed.len(), 1);
    assert!(!destination.join(root.file_name().unwrap()).exists());

    // A sibling file in the same payload is still copied.
    let report = copy_drop_sources(vec![root.join("file.txt")], &destination);
    assert!(report.ok());
    assert_eq!(fs::read(destination.join("file.txt")).unwrap(), b"file");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn drop_plain_text_accepts_absolute_paths_only() {
    let payload = "/home/u/a.txt\nrelative.txt\n\n file:///home/u/b.txt \n";
    assert_eq!(
        parse_drop_payload("text/plain", payload),
        vec![
            PathBuf::from("/home/u/a.txt"),
            PathBuf::from("/home/u/b.txt"),
        ]
    );
    // A payload with no absolute path yields no sources instead of
    // resolving names against this process's working directory.
    assert!(parse_drop_payload("text/plain", "a.txt\nb.txt").is_empty());
    // Root is refused: copying `/` recursively is never a drop.
    assert!(parse_drop_payload("text/uri-list", "file:///").is_empty());
    assert!(parse_drop_payload("text/plain", "/").is_empty());
}

/// The design's error sentence is about a permission failure. A file, a
/// missing path or a generic I/O error must not borrow it; the ENOTDIR
/// case is the one the state capture drives.
#[test]
fn the_permission_copy_only_appears_for_permission_errors() {
    let _guard = lock_language();
    i18n::set_pseudo_locale(false);
    i18n::set_language(Language::ZhCn);
    let load = |kind| LoadError {
        kind,
        message: "Permission denied (os error 13)".to_string(),
    };
    assert_eq!(
        error_body(&load(ErrorKind::PermissionDenied)),
        files::t(files::Key::ErrorPermissionBody)
    );
    let not_directory = error_body(&load(ErrorKind::NotADirectory));
    assert_eq!(not_directory, "这不是文件夹。");
    assert_ne!(not_directory, files::t(files::Key::ErrorPermissionBody));
    assert_eq!(error_body(&load(ErrorKind::NotFound)), "此位置不存在。");
    assert_eq!(
        error_body(&LoadError {
            kind: ErrorKind::Other,
            message: "EIO".to_string(),
        }),
        "系统错误：EIO"
    );
}

#[test]
fn list_row_icons_center_with_text_at_every_text_size() {
    for text_size in TextSize::ALL {
        let factor = text_size.factor();
        let row_height = (ROW_HEIGHT as f32 * factor).round() as i32;
        let label_height = (16.0_f32 * factor).round() as i32;
        let row_y = 100;
        let label_y = row_y + (row_height - label_height) / 2;
        let label_center = label_y as f32 + label_height as f32 / 2.0;

        for icon_height in [FOLDER_ICON_HEIGHT, FILE_ICON_HEIGHT] {
            let icon_y = list_row_icon_top(row_y, row_height, icon_height);
            let icon_center = icon_y as f32 + icon_height as f32 / 2.0;
            assert!(
                (icon_center - label_center).abs() <= 0.5,
                "text_size={text_size:?} icon_height={icon_height}: icon_center={icon_center} label_center={label_center}"
            );
        }
    }
}
