use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};

use super::*;

fn temp_dir(name: &str) -> PathBuf {
    let path = env::temp_dir().join(format!(
        "aurora-ai-{name}-{}-{}",
        std::process::id(),
        PLAN_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("temp dir");
    path
}

fn registry_with_editor(root: &Path) -> Registry {
    let applications = root.join("applications");
    fs::create_dir_all(&applications).expect("applications dir");
    fs::write(
        applications.join("org.example.Editor.desktop"),
        "[Desktop Entry]\nType=Application\nName=Editor\nExec=/usr/bin/true\n",
    )
    .expect("desktop entry");
    Registry::load_from(&[applications], None)
}

fn planner(settings: Settings) -> (Planner, PathBuf) {
    let root = temp_dir("planner");
    let registry = registry_with_editor(&root);
    (
        Planner::new(registry, settings, vec![root.join("Documents")]),
        root,
    )
}

/// A planner with the three XDG directories this task writes to.
fn file_planner(name: &str) -> (Planner, PathBuf, PathBuf, PathBuf) {
    let root = temp_dir(name);
    let downloads = root.join("Downloads");
    let documents = root.join("Documents");
    let pictures = root.join("Pictures");
    fs::create_dir_all(&downloads).expect("downloads");
    fs::create_dir_all(&documents).expect("documents");
    fs::create_dir_all(&pictures).expect("pictures");
    let registry = registry_with_editor(&root);
    (
        Planner::with_user_dirs(
            registry,
            Settings::default(),
            vec![documents.clone()],
            Some(downloads.clone()),
            Some(documents.clone()),
            Some(pictures.clone()),
        ),
        root,
        downloads,
        documents,
    )
}

#[test]
fn an_open_request_resolves_the_registry_entry() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("打开 Editor").expect("plan");
    assert_eq!(plan.summary, "打开 Editor");
    assert_eq!(
        plan.actions,
        vec![AiAction::OpenApp {
            id: "org.example.Editor".to_string()
        }]
    );
    assert_eq!(plan.steps[0].scope, "启动应用");
    assert!(plan.writes.is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_missing_app_is_a_refusal_not_a_guess() {
    let (planner, root) = planner(Settings::default());
    let error = planner.plan("打开 NoSuchApp").expect_err("no match");
    assert!(matches!(error, AiError::NoMatch(_)));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn setting_intents_turn_into_a_typed_toggle() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("切换到浅色主题").expect("plan");
    assert_eq!(
        plan.actions,
        vec![AiAction::ToggleSetting {
            key: SettingKey::Dark,
            value: false
        }]
    );
    assert_eq!(plan.steps[0].scope, "写入设置");
    assert!(plan.undo.is_some(), "the old value must be available");

    let motion = planner.plan("开启减少动效").expect("motion plan");
    assert_eq!(
        motion.actions,
        vec![AiAction::ToggleSetting {
            key: SettingKey::ReduceMotion,
            value: true
        }]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_search_request_carries_its_roots() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("搜索 发票").expect("plan");
    match &plan.actions[0] {
        AiAction::SearchFiles { query, roots } => {
            assert_eq!(query, "发票");
            assert_eq!(roots, &vec![root.join("Documents")]);
        }
        other => panic!("unexpected action {other:?}"),
    }
    assert_eq!(plan.steps[0].scope, "只读");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn an_unknown_task_is_refused_with_the_supported_set() {
    let (planner, root) = planner(Settings::default());
    let error = planner
        .plan("帮我写一封给供应商的邮件")
        .expect_err("unsupported");
    match error {
        AiError::Unsupported(message) => {
            assert!(message.contains("打开应用"));
            assert!(message.contains("帮我写一封给供应商的邮件"));
        }
        other => panic!("unexpected error {other:?}"),
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn plans_are_ordered_by_the_match_not_by_the_registry() {
    let root = temp_dir("order");
    let applications = root.join("applications");
    fs::create_dir_all(&applications).expect("applications");
    for (id, name) in [("org.example.Red", "Red"), ("org.example.Blue", "Blue")] {
        fs::write(
            applications.join(format!("{id}.desktop")),
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\n"),
        )
        .expect("desktop entry");
    }
    let registry = Registry::load_from(&[applications], None);
    let planner = Planner::new(registry, Settings::default(), Vec::new());
    let plan = planner.plan("open Blue").expect("plan");
    assert_eq!(
        plan.actions,
        vec![AiAction::OpenApp {
            id: "org.example.Blue".to_string()
        }]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_session_requires_the_plan_nonce_exactly_once() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("打开 Editor").expect("plan");
    let mut session = Session::new(History::default());
    let nonce = session.register(plan.clone());

    assert!(session.approve(&plan.id, "wrong").is_err());
    let approved = session.approve(&plan.id, &nonce).expect("approved");
    assert_eq!(approved.id, plan.id);
    assert_eq!(session.state(&plan.id), Some(PlanState::Executing));
    assert!(
        session.approve(&plan.id, &nonce).is_err(),
        "a consumed nonce must not execute twice"
    );
    assert!(!session.is_cancelled(&plan.id));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn cancelling_an_unapproved_plan_blocks_execution() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("打开 Editor").expect("plan");
    let mut session = Session::new(History::default());
    let nonce = session.register(plan.clone());
    session.cancel(&plan.id).expect("cancel");
    assert_eq!(session.state(&plan.id), Some(PlanState::Cancelled));
    assert!(session.approve(&plan.id, &nonce).is_err());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn finishing_a_plan_adds_one_history_row() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("打开 Editor").expect("plan");
    let mut session = Session::new(History::default());
    session.register(plan.clone());
    session.finish(&plan.id, "done", "已打开");
    assert_eq!(session.state(&plan.id), Some(PlanState::Done));
    let entries = session.history(10);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].summary, "打开 Editor");
    assert_eq!(entries[0].status, "done");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn history_is_newest_first_capped_and_owner_only() {
    let root = temp_dir("history");
    let path = root.join("ai-history.json");
    let mut history = History::default();
    for index in 0..(HISTORY_CAP + 5) {
        history.push(AiHistoryEntry {
            plan_id: format!("plan-{index}"),
            summary: format!("task {index}"),
            status: "done".to_string(),
            detail: String::new(),
            time: index as u64,
        });
    }
    assert_eq!(history.entries(usize::MAX).len(), HISTORY_CAP);
    assert_eq!(history.entries(1)[0].plan_id, "plan-54");
    history.save_to(&path).expect("save");
    let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let loaded = History::load_from(&path);
    assert_eq!(loaded.entries(3).len(), 3);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn plan_and_execution_entries_extend_the_audit_chain() {
    let root = temp_dir("audit");
    let path = root.join("apps.log");
    let (planner, planner_root) = planner(Settings::default());
    let plan = planner.plan("打开 Editor").expect("plan");
    record_plan(&path, &plan).expect("audit plan");
    record_execution_start(&path, &plan).expect("audit start");
    record_execution(&path, &plan, "done", "").expect("audit done");
    record_undo(&path, &plan, "done", "").expect("audit undo");
    let verification = aurora_appd::AuditLog::verify_file(&path).expect("verify");
    assert_eq!(verification.entries, 4);
    assert_eq!(verification.broken_at, None);
    let text = fs::read_to_string(&path).expect("read");
    assert!(text.contains("\"event\":\"ai\""));
    assert!(text.contains("\"phase\":\"plan\""));
    assert!(text.contains("\"phase\":\"undo\""));
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(planner_root);
}

#[test]
fn an_app_space_destination_must_be_under_its_root() {
    let root = Path::new("/home/aurora/.local/share/aurora/apps/aurora-ai");
    assert!(inside_app_space(root, &root.join("home/Documents")));
    assert!(!inside_app_space(root, Path::new("/home/aurora/Documents")));
    assert!(!inside_app_space(root, &root.join("../another-app/home")));
}

#[test]
fn a_plan_keeps_the_prompt_and_a_unique_id() {
    let (planner, root) = planner(Settings::default());
    let first = planner.plan("打开 Editor").expect("plan");
    let second = planner.plan("打开 Editor").expect("plan");
    assert_eq!(first.prompt, "打开 Editor");
    assert_ne!(first.id, second.id);
    assert!(first.id.starts_with("ai-"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn an_empty_prompt_is_rejected() {
    let (planner, root) = planner(Settings::default());
    assert!(matches!(planner.plan("   "), Err(AiError::EmptyPrompt)));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_icon_names_are_from_the_shipped_theme() {
    // The drawer paints these with `paint_system_icon`; a typo would leave
    // a blank step row rather than a failure.
    let (planner, root, downloads, _) = file_planner("icons");
    fs::write(downloads.join("note.txt"), b"x").expect("write");
    let plans = [
        planner.plan("打开 Editor").expect("open"),
        planner.plan("搜索 发票").expect("search"),
        planner.plan("开启减少动效").expect("setting"),
        planner.plan("整理下载文件夹").expect("tidy"),
        planner
            .plan("把 note.txt 重命名为 memo.txt")
            .expect("rename"),
        planner.plan("把 note.txt 移动到 项目").expect("move"),
        planner.plan("截屏并标注重点").expect("screenshot"),
        planner.plan("连接第二块屏幕").expect("display"),
    ];
    for plan in plans {
        for step in plan.steps {
            assert!(
                [
                    "arrow-right",
                    "search",
                    "settings",
                    "folder",
                    "download",
                    "shield",
                    "files",
                    "image",
                    "info",
                    "monitor",
                ]
                .contains(&step.icon.as_str()),
                "unknown icon {}",
                step.icon
            );
        }
    }
    let _ = fs::remove_dir_all(root);
}

// ---- P5: tidy Downloads, move, rename, screenshot, display and undo ----

#[test]
fn tidy_plans_one_move_per_top_level_file_and_skips_partial_downloads() {
    let (planner, root, downloads, documents) = file_planner("tidy");
    fs::write(downloads.join("a.txt"), b"a").expect("a");
    fs::write(downloads.join("b.pdf"), b"b").expect("b");
    fs::write(downloads.join("c.part"), b"partial").expect("part");
    fs::write(downloads.join(".hidden"), b"hidden").expect("hidden");
    fs::write(downloads.join("d.crdownload"), b"chrome").expect("crdownload");
    fs::create_dir(downloads.join("folder")).expect("dir");
    fs::write(downloads.join("folder").join("inside.txt"), b"x").expect("inside");
    std::os::unix::fs::symlink(downloads.join("a.txt"), downloads.join("link.txt"))
        .expect("symlink");

    let plan = planner.plan("整理下载文件夹，按项目归档").expect("tidy");
    assert_eq!(plan.summary, "整理下载文件夹");
    assert_eq!(plan.steps.len(), 4, "the design shows four steps");
    assert!(
        plan.steps[0].label.contains('2'),
        "the scan step counts the two complete files: {}",
        plan.steps[0].label
    );
    let destination = documents.join("项目");
    assert_eq!(plan.actions.len(), 2, "one action per file");
    for action in &plan.actions {
        assert_eq!(
            action,
            &AiAction::MoveFiles {
                items: vec![action_items(action)[0].clone()],
                destination: destination.clone(),
            }
        );
    }
    assert_eq!(plan.writes.len(), 2);
    assert!(
        plan.writes
            .iter()
            .all(|path| path.starts_with(&destination))
    );
    let names: Vec<String> = plan
        .actions
        .iter()
        .flat_map(|action| action_items(action).to_vec())
        .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, vec!["a.txt", "b.pdf"]);
    assert!(
        plan.undo.is_some(),
        "the plan promises an undo point in its fourth step"
    );
    assert!(is_partial_download("x.PART"));
    assert!(is_partial_download("x.download"));
    assert!(is_partial_download("x.tmp"));
    assert!(!is_partial_download("x.txt"));
    let _ = fs::remove_dir_all(root);
}

fn action_items(action: &AiAction) -> &[PathBuf] {
    match action {
        AiAction::MoveFiles { items, .. } => items,
        other => panic!("not a move action: {other:?}"),
    }
}

#[test]
fn tidy_is_recognized_in_every_chip_language_and_the_synonyms() {
    let (planner, root, downloads, _) = file_planner("tidy-locale");
    fs::write(downloads.join("a.txt"), b"a").expect("a");
    for language in Language::ALL {
        let label =
            aurora_i18n::common::text(language, aurora_i18n::common::Key::AiSuggestionArchive);
        assert!(
            planner.plan(&label).is_ok(),
            "{language:?} chip {label:?} was not recognized"
        );
    }
    for prompt in [
        "Tidy Downloads",
        "tidy downloads",
        "organize downloads",
        "整理下载",
    ] {
        assert!(
            planner.plan(prompt).is_ok(),
            "{prompt:?} was not recognized"
        );
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn tidy_writes_predict_an_existing_collision_name() {
    let (planner, root, downloads, documents) = file_planner("tidy-collision");
    fs::write(downloads.join("a.txt"), b"new").expect("download");
    let archive = documents.join("项目");
    fs::create_dir_all(&archive).expect("archive");
    fs::write(archive.join("a.txt"), b"old").expect("old");
    let plan = planner.plan("整理下载文件夹").expect("tidy");
    assert_eq!(plan.actions.len(), 1);
    assert_eq!(
        plan.writes,
        vec![archive.join("a 2.txt")],
        "the modal must show the name the move will take"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn tidy_with_nothing_to_do_is_an_error_not_an_empty_plan() {
    let (planner, root, downloads, _) = file_planner("tidy-empty");
    fs::write(downloads.join("x.part"), b"partial").expect("part");
    let error = planner.plan("整理下载文件夹").expect_err("empty");
    match error {
        AiError::Unsupported(message) => {
            assert_eq!(message, l10n::t(l10n::Key::AiTidyNothing));
        }
        other => panic!("unexpected error {other:?}"),
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn display_plans_a_typed_enable_second_action() {
    let (planner, root, _, _) = file_planner("display-plan");
    for prompt in [
        "连接第二块屏幕",
        "second display",
        "connect a second monitor",
        "双屏",
    ] {
        let plan = planner.plan(prompt).expect("display plan");
        assert_eq!(
            plan.actions,
            vec![AiAction::Display {
                action: DisplayAction::EnableSecond
            }],
            "{prompt}"
        );
        assert!(plan.writes.is_empty());
        assert_eq!(plan.steps[0].icon, "monitor");
    }
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_screenshot_plan_names_the_pictures_screenshots_folder() {
    let (planner, root, _, _) = file_planner("screenshot-plan");
    let plan = planner.plan("截屏").expect("screenshot");
    assert_eq!(
        plan.actions,
        vec![AiAction::Screenshot {
            mode: ScreenshotMode::Full,
            annotate: false
        }]
    );
    let expected = root.join("Pictures").join("Screenshots");
    assert_eq!(plan.writes.len(), 1);
    assert!(plan.writes[0].starts_with(&expected));
    assert_eq!(plan.writes[0].extension().unwrap(), "png");
    assert_eq!(plan.steps.len(), 1);

    let annotated = planner.plan("截屏并标注重点").expect("annotate");
    assert_eq!(
        annotated.actions,
        vec![AiAction::Screenshot {
            mode: ScreenshotMode::Full,
            annotate: true
        }]
    );
    assert_eq!(
        annotated.steps.len(),
        2,
        "the plan says annotation is not implemented"
    );
    assert_eq!(annotated.steps[1].icon, "info");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn rename_accepts_the_chinese_english_and_quoted_forms() {
    let (planner, root, downloads, _) = file_planner("rename");
    fs::write(downloads.join("report.txt"), b"x").expect("write");
    for prompt in [
        "把 report.txt 重命名为 summary.txt",
        "重命名 report.txt 为 summary.txt",
        "rename report.txt to summary.txt",
        "Rename “report.txt” to “summary.txt”",
    ] {
        let plan = planner.plan(prompt).expect(prompt);
        assert_eq!(
            plan.actions,
            vec![AiAction::RenameFile {
                path: downloads.join("report.txt"),
                name: "summary.txt".to_string()
            }],
            "{prompt}"
        );
        assert_eq!(plan.writes, vec![downloads.join("summary.txt")]);
    }
    let absolute = downloads.join("report.txt").display().to_string();
    let plan = planner
        .plan(&format!("rename {absolute} to absolute.txt"))
        .expect("absolute");
    assert_eq!(
        plan.actions,
        vec![AiAction::RenameFile {
            path: downloads.join("report.txt"),
            name: "absolute.txt".to_string()
        }]
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn rename_refuses_existing_invalid_and_outside_targets() {
    let (planner, root, downloads, _) = file_planner("rename-refuse");
    fs::write(downloads.join("a.txt"), b"a").expect("a");
    fs::write(downloads.join("b.txt"), b"b").expect("b");
    assert!(matches!(
        planner.plan("rename a.txt to b.txt"),
        Err(AiError::Rejected(_))
    ));
    for prompt in [
        "rename a.txt to ../escape.txt",
        "rename a.txt to new/inside.txt",
        "rename a.txt to .",
        "rename a.txt to ..",
    ] {
        assert!(
            matches!(planner.plan(prompt), Err(AiError::Rejected(_))),
            "{prompt} was accepted"
        );
    }
    assert!(matches!(
        planner.plan("rename missing.txt to x.txt"),
        Err(AiError::NoMatch(_))
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_general_move_requires_both_ends_inside_the_user_directories() {
    let (planner, root, downloads, documents) = file_planner("move");
    fs::write(downloads.join("a.txt"), b"a").expect("a");
    let plan = planner.plan("把 a.txt 移动到 项目").expect("move");
    assert_eq!(
        plan.actions,
        vec![AiAction::MoveFiles {
            items: vec![downloads.join("a.txt")],
            destination: documents.join("项目")
        }]
    );
    let english = planner.plan("move a.txt to Projects").expect("english");
    assert_eq!(
        english.actions,
        vec![AiAction::MoveFiles {
            items: vec![downloads.join("a.txt")],
            destination: documents.join("Projects")
        }]
    );
    assert!(matches!(
        planner.plan("把 /etc/passwd 移动到 项目"),
        Err(AiError::Rejected(_) | AiError::NoMatch(_))
    ));
    assert!(matches!(
        planner.plan("把 a.txt 移动到 /tmp"),
        Err(AiError::Rejected(_))
    ));
    assert!(matches!(
        planner.plan("把 ../outside.txt 移动到 项目"),
        Err(AiError::Rejected(_) | AiError::NoMatch(_))
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn file_names_containing_intent_words_are_still_files() {
    let (planner, root, downloads, documents) = file_planner("intent-words");
    fs::write(downloads.join("screenshot.png"), b"x").expect("screenshot file");
    fs::write(downloads.join("深色.png"), b"x").expect("dark file");
    let moved = planner
        .plan("move screenshot.png to Projects")
        .expect("move wins over screenshot");
    assert_eq!(
        moved.actions,
        vec![AiAction::MoveFiles {
            items: vec![downloads.join("screenshot.png")],
            destination: documents.join("Projects")
        }]
    );
    let renamed = planner
        .plan("rename screenshot.png to shot.png")
        .expect("rename wins over screenshot");
    assert!(matches!(
        renamed.actions.as_slice(),
        [AiAction::RenameFile { name, .. }] if name == "shot.png"
    ));
    let dark = planner
        .plan("把 深色.png 移动到 项目")
        .expect("move wins over the setting keyword");
    assert!(matches!(
        dark.actions.as_slice(),
        [AiAction::MoveFiles { .. }]
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_symlinked_source_or_parent_is_refused() {
    let (planner, root, downloads, _) = file_planner("symlink");
    let outside = root.join("outside.txt");
    fs::write(&outside, b"outside").expect("outside");
    std::os::unix::fs::symlink(&outside, downloads.join("link.txt")).expect("link");
    std::os::unix::fs::symlink(&root, downloads.join("linkdir")).expect("linkdir");
    let roots = vec![downloads.clone(), root.join("Documents")];
    assert!(matches!(
        safe_source(&roots, &downloads.join("link.txt")),
        Err(PathError::Symlink)
    ));
    assert!(matches!(
        safe_source(&roots, &downloads.join("linkdir").join("outside.txt")),
        Err(PathError::Symlink)
    ));
    assert!(matches!(
        planner.plan("rename link.txt to copied.txt"),
        Err(AiError::Rejected(_))
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_forged_out_of_bounds_plan_source_is_refused() {
    let root = temp_dir("forged");
    let downloads = root.join("Downloads");
    let documents = root.join("Documents");
    fs::create_dir_all(&downloads).expect("downloads");
    fs::create_dir_all(&documents).expect("documents");
    let roots = vec![downloads.clone(), documents.clone()];
    assert!(matches!(
        safe_source(&roots, Path::new("/etc/passwd")),
        Err(PathError::Outside)
    ));
    assert!(matches!(
        safe_source(&roots, &downloads.join("..").join("passwd")),
        Err(PathError::Outside)
    ));
    fs::write(root.join("outside.txt"), b"x").expect("outside");
    fs::write(downloads.join("dir"), b"not a dir").expect("file");
    assert!(matches!(
        safe_source(&roots, &downloads.join("dir").join("nested")),
        Err(PathError::NotRegular)
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_symlinked_destination_parent_is_refused_before_creating_anything() {
    let root = temp_dir("destination-symlink");
    let documents = root.join("Documents");
    let outside = root.join("outside");
    fs::create_dir_all(&documents).expect("documents");
    fs::create_dir_all(&outside).expect("outside");
    std::os::unix::fs::symlink(&outside, documents.join("link")).expect("symlink");
    assert!(matches!(
        ensure_directory(&documents, &documents.join("link").join("Projects")),
        Err(PathError::Symlink)
    ));
    assert!(
        !outside.join("Projects").exists(),
        "a refused destination must not be created through the link"
    );
    assert!(matches!(
        ensure_directory(&documents, &root.join("elsewhere")),
        Err(PathError::Outside)
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn move_destination_names_are_collision_safe() {
    let root = temp_dir("collision");
    let directory = root.join("out");
    fs::create_dir_all(&directory).expect("dir");
    fs::write(directory.join("a.txt"), b"one").expect("a");
    assert_eq!(
        unique_destination(&directory, "a.txt").expect("name"),
        directory.join("a 2.txt")
    );
    fs::write(directory.join("a 2.txt"), b"two").expect("a2");
    assert_eq!(
        unique_destination(&directory, "a.txt").expect("name"),
        directory.join("a 3.txt")
    );
    assert_eq!(
        unique_destination(&directory, "noext").expect("name"),
        directory.join("noext")
    );
    fs::write(directory.join("archive.tar.gz"), b"x").expect("tar");
    assert_eq!(
        unique_destination(&directory, "archive.tar.gz").expect("name"),
        directory.join("archive.tar 2.gz")
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn moving_and_undoing_round_trips_every_file() {
    let root = temp_dir("undo");
    let downloads = root.join("Downloads");
    let documents = root.join("Documents");
    fs::create_dir_all(&downloads).expect("downloads");
    fs::create_dir_all(&documents).expect("documents");
    let roots = vec![downloads.clone(), documents.clone()];
    let first = downloads.join("a.txt");
    let second = downloads.join("b.txt");
    fs::write(&first, b"a").expect("a");
    fs::write(&second, b"b").expect("b");
    let mut record = UndoRecord::default();
    for source in [&first, &second] {
        let safe = safe_source(&roots, source).expect("safe");
        let name = safe.file_name().unwrap().to_string_lossy();
        let target = unique_destination(&documents, &name).expect("target");
        move_path(&safe, &target).expect("move");
        record.push(UndoOp::Move {
            from: safe,
            to: target,
        });
    }
    assert!(!first.exists() && !second.exists());
    let outcome = rollback(&record);
    assert_eq!(outcome.restored, 2);
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(fs::read(&first).unwrap(), b"a");
    assert_eq!(fs::read(&second).unwrap(), b"b");
    assert!(fs::read_dir(&documents).unwrap().next().is_none());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn undo_is_collision_safe_and_reports_a_missing_destination() {
    let root = temp_dir("undo-collision");
    let downloads = root.join("Downloads");
    let documents = root.join("Documents");
    fs::create_dir_all(&downloads).expect("downloads");
    fs::create_dir_all(&documents).expect("documents");
    let source = downloads.join("a.txt");
    fs::write(&source, b"original").expect("write");
    let target = documents.join("a.txt");
    move_path(&source, &target).expect("move");
    fs::write(&source, b"new file").expect("new");
    let record = UndoRecord {
        ops: vec![UndoOp::Move {
            from: source.clone(),
            to: target.clone(),
        }],
    };
    let outcome = rollback(&record);
    assert_eq!(outcome.restored, 1);
    assert_eq!(fs::read(&source).unwrap(), b"new file");
    assert_eq!(fs::read(downloads.join("a 2.txt")).unwrap(), b"original");
    assert!(!target.exists());

    let missing = UndoRecord {
        ops: vec![UndoOp::Move {
            from: source.clone(),
            to: downloads.join("gone.txt"),
        }],
    };
    let failed = rollback(&missing);
    assert_eq!(failed.restored, 0);
    assert_eq!(failed.failures.len(), 1);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_setting_undo_hands_the_old_value_back() {
    let record = UndoRecord {
        ops: vec![UndoOp::Setting {
            key: SettingKey::Dark,
            value: true,
        }],
    };
    let outcome = rollback(&record);
    assert_eq!(outcome.restored, 0);
    assert_eq!(outcome.settings, vec![(SettingKey::Dark, true)]);
}

#[test]
fn the_session_keeps_a_bounded_undo_map_and_consumes_a_record_once() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("打开 Editor").expect("plan");
    let mut session = Session::new(History::default());
    for index in 0..(UNDO_CAP + 3) {
        let mut entry = plan.clone();
        entry.id = format!("undo-{index}");
        let mut record = UndoRecord::default();
        record.push(UndoOp::Setting {
            key: SettingKey::Dark,
            value: true,
        });
        session.remember_undo(&entry, record);
    }
    assert_eq!(session.undo.len(), UNDO_CAP);
    assert!(!session.has_undo("undo-0"), "the oldest record expires");
    assert!(session.has_undo(&format!("undo-{}", UNDO_CAP + 2)));
    let first = session.take_undo("undo-1");
    assert!(first.is_none(), "undo-1 was already evicted");
    let taken = session.take_undo(&format!("undo-{}", UNDO_CAP + 2));
    assert!(taken.is_some());
    assert!(!session.has_undo(&format!("undo-{}", UNDO_CAP + 2)));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn undo_replaces_the_history_row_for_the_plan() {
    let (planner, root) = planner(Settings::default());
    let plan = planner.plan("打开 Editor").expect("plan");
    let mut session = Session::new(History::default());
    session.register(plan.clone());
    session.finish(&plan.id, "done", "已打开");
    session.finish_undo(&plan, "已恢复 1 项操作");
    let entries = session.history(10);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].status, "undone");
    assert_eq!(entries[0].detail, "已恢复 1 项操作");
    let _ = fs::remove_dir_all(root);
}

fn accept_fake_control(
    listener: &UnixListener,
) -> (UnixStream, BufReader<UnixStream>, ControlRequest) {
    use aurora_common::ipc::{CONTROL_PROTOCOL_VERSION, ControlResponse};

    let (stream, _) = listener.accept().expect("accept");
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut hello_line = String::new();
    reader.read_line(&mut hello_line).expect("hello read");
    let hello: ControlRequest = serde_json::from_str(hello_line.trim()).expect("hello");
    assert!(matches!(hello, ControlRequest::Hello { .. }));
    let mut writer = &stream;
    serde_json::to_writer(
        &mut writer,
        &ControlResponse::ok_hello(CONTROL_PROTOCOL_VERSION),
    )
    .expect("hello response");
    writer.write_all(b"\n").expect("hello newline");
    writer.flush().expect("hello flush");

    let mut line = String::new();
    reader.read_line(&mut line).expect("read");
    let request: ControlRequest = serde_json::from_str(line.trim()).expect("request");
    (stream, reader, request)
}

#[test]
fn a_screenshot_is_written_by_the_fake_control_service_and_verified() {
    use aurora_common::ipc::ControlResponse;

    let root = temp_dir("shot-control");
    let socket = root.join("control.sock");
    let listener = UnixListener::bind(&socket).expect("bind");
    let target = root.join("shot.png");
    let server_target = target.clone();
    let server = std::thread::spawn(move || {
        let (stream, _reader, request) = accept_fake_control(&listener);
        let ControlRequest::Screenshot { path } = request else {
            panic!("expected screenshot request, got {request:?}");
        };
        fs::write(&path, b"\x89PNG\r\n\x1a\nfake").expect("write capture");
        let response = ControlResponse::ok();
        serde_json::to_writer(&stream, &response).expect("response");
        let mut writer = &stream;
        writer.write_all(b"\n").expect("newline");
    });
    request_screenshot(&socket, &server_target).expect("screenshot");
    server.join().expect("server");
    assert_eq!(fs::read(&target).unwrap(), b"\x89PNG\r\n\x1a\nfake");

    // A service that claims success but did not write the file is refused.
    let socket = root.join("control-missing.sock");
    let listener = UnixListener::bind(&socket).expect("bind");
    let server = std::thread::spawn(move || {
        let (stream, _reader, _request) = accept_fake_control(&listener);
        let response = ControlResponse::ok();
        serde_json::to_writer(&stream, &response).expect("response");
        let mut writer = &stream;
        writer.write_all(b"\n").expect("newline");
    });
    let error = request_screenshot(&socket, &root.join("absent.png")).expect_err("missing");
    assert_eq!(error, l10n::t(l10n::Key::AiScreenshotMissing));
    server.join().expect("server");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_second_display_is_read_then_rescaled_at_its_current_scale() {
    use aurora_common::ipc::ControlResponse;

    let root = temp_dir("display-control");
    let socket = root.join("control.sock");
    let listener = UnixListener::bind(&socket).expect("bind");
    let outputs = vec![
        OutputInfo {
            name: "eDP-1".to_string(),
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            mode_width: 1280,
            mode_height: 720,
            refresh_mhz: 60_000,
            scale: 1.0,
            available_modes: Vec::new(),
        },
        OutputInfo {
            name: "DP-2".to_string(),
            x: 1280,
            y: 0,
            width: 1280,
            height: 720,
            mode_width: 2560,
            mode_height: 1440,
            refresh_mhz: 60_000,
            scale: 2.0,
            available_modes: Vec::new(),
        },
    ];
    let data = serde_json::to_string(&outputs).expect("outputs");
    let server = std::thread::spawn(move || {
        for exchange in 0..2 {
            let (stream, _reader, request) = accept_fake_control(&listener);
            if exchange == 0 {
                assert_eq!(request, ControlRequest::DisplayList);
                let response = ControlResponse::ok_data(data.clone());
                serde_json::to_writer(&stream, &response).expect("response");
                let mut writer = &stream;
                writer.write_all(b"\n").expect("newline");
            } else {
                assert_eq!(
                    request,
                    ControlRequest::DisplayScale {
                        output: "DP-2".to_string(),
                        scale: 2.0,
                    }
                );
                let response = ControlResponse::ok();
                serde_json::to_writer(&stream, &response).expect("response");
                let mut writer = &stream;
                writer.write_all(b"\n").expect("newline");
            }
        }
    });
    let second = enable_second_display(&socket).expect("enable");
    assert_eq!(second.name, "DP-2");
    assert_eq!(second.mode_width, 2560);
    server.join().expect("server");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn one_display_is_a_localized_error_not_a_fake_success() {
    use aurora_common::ipc::ControlResponse;

    let root = temp_dir("display-one");
    let socket = root.join("control.sock");
    let listener = UnixListener::bind(&socket).expect("bind");
    let outputs = vec![OutputInfo {
        name: "eDP-1".to_string(),
        x: 0,
        y: 0,
        width: 1280,
        height: 720,
        mode_width: 1280,
        mode_height: 720,
        refresh_mhz: 60_000,
        scale: 1.0,
        available_modes: Vec::new(),
    }];
    let data = serde_json::to_string(&outputs).expect("outputs");
    let server = std::thread::spawn(move || {
        let (stream, _reader, _request) = accept_fake_control(&listener);
        let response = ControlResponse::ok_data(data);
        serde_json::to_writer(&stream, &response).expect("response");
        let mut writer = &stream;
        writer.write_all(b"\n").expect("newline");
    });
    let error = enable_second_display(&socket).expect_err("one output");
    assert_eq!(error, l10n::t(l10n::Key::AiDisplayOne));
    server.join().expect("server");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_missing_control_socket_is_reported_as_unavailable() {
    let root = temp_dir("control-missing");
    let error =
        request_screenshot(&root.join("no.sock"), &root.join("shot.png")).expect_err("unavailable");
    assert_eq!(error, l10n::t(l10n::Key::AiControlUnavailable));
    let _ = fs::remove_dir_all(root);
}
