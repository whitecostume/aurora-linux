use super::*;

fn temp_root(name: &str) -> PathBuf {
    let path = env::temp_dir().join(format!("aurora-firstrun-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn a_locale_selects_the_supported_interface_language() {
    use aurora_common::i18n::Language;
    assert_eq!(ui_language("zh_CN.UTF-8"), Language::ZhCn);
    assert_eq!(ui_language("zh_TW.UTF-8"), Language::ZhCn);
    assert_eq!(ui_language("en_US.UTF-8"), Language::En);
    assert_eq!(ui_language("ja_JP.UTF-8"), Language::Ja);
    assert_eq!(ui_language("it_IT.UTF-8"), Language::It);
    assert_eq!(ui_language("de_DE.UTF-8"), Language::De);
    assert_eq!(ui_language("fr_FR.UTF-8"), Language::Fr);
    assert_eq!(ui_language("es_ES.UTF-8"), Language::Es);
    assert_eq!(ui_language("ru_RU.UTF-8"), Language::Ru);
    assert_eq!(ui_language("pt_BR.UTF-8"), Language::PtBr);
    assert_eq!(
        ui_language("nl_NL.UTF-8"),
        Language::En,
        "an unsupported locale falls back to English"
    );
    assert_eq!(Plan::default().language, "zh_CN.UTF-8");
}

#[test]
fn steps_move_forward_and_back() {
    assert_eq!(Step::Language.next(), Step::Keyboard);
    assert_eq!(Step::Ready.next(), Step::Ready);
    assert_eq!(Step::Language.previous(), Step::Language);
    assert_eq!(Step::Appearance.previous(), Step::Keyboard);
    for (index, _) in STEPS.iter().enumerate() {
        assert_eq!(Step::from_index(index).index(), index);
    }
}

#[test]
fn enter_finishes_on_the_ready_page() {
    assert_eq!(return_action(Step::Language), Action::Next);
    assert_eq!(return_action(Step::Keyboard), Action::Next);
    assert_eq!(return_action(Step::Appearance), Action::Next);
    assert_eq!(return_action(Step::Ready), Action::Finish);
}

#[test]
fn a_valid_plan_writes_locale_keymap_and_state() {
    let root = temp_root("apply");
    let plan = Plan {
        language: "zh_CN.UTF-8".to_string(),
        keyboard: "cn".to_string(),
        dark: false,
        accent: 2,
        reduce_motion: true,
        hostname: Some("aurora-test".to_string()),
    };
    plan.validate().unwrap();
    let applied = plan.apply(&root).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("etc/locale.conf")).unwrap(),
        "LANG=zh_CN.UTF-8\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("etc/vconsole.conf")).unwrap(),
        "KEYMAP=cn\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("etc/hostname")).unwrap(),
        "aurora-test\n"
    );
    let state: Plan = serde_json::from_str(
        &fs::read_to_string(root.join("var/lib/aurora/firstrun.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(state, plan);
    assert_eq!(applied.written.len(), 4);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invalid_choices_are_rejected_before_writing() {
    let root = temp_root("invalid");
    let plan = Plan {
        language: "xx_XX.UTF-8".to_string(),
        ..Plan::default()
    };
    assert!(plan.validate().is_err());
    assert!(plan.apply(&root).is_err());
    assert!(!root.join("etc/locale.conf").exists());

    let plan = Plan {
        keyboard: "not-a-layout".to_string(),
        ..Plan::default()
    };
    assert!(plan.validate().is_err());

    let plan = Plan {
        accent: 99,
        ..Plan::default()
    };
    assert!(plan.validate().is_err());

    for hostname in ["-bad", ""] {
        let plan = Plan {
            hostname: Some(hostname.to_string()),
            ..Plan::default()
        };
        assert!(plan.validate().is_err(), "{hostname} was accepted");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_staged_install_plan_prefills_the_wizard() {
    let root = temp_root("install-plan");
    let path = root.join("install-plan.json");
    let plan = Plan {
        language: "zh_CN.UTF-8".to_string(),
        keyboard: "cn".to_string(),
        dark: false,
        accent: 2,
        reduce_motion: true,
        hostname: Some("aurora-test".to_string()),
    };
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    assert_eq!(load_install_plan(&path), Some(plan));

    // A corrupt or unsupported plan must be ignored, not crash the wizard.
    fs::write(&path, b"{ not json").unwrap();
    assert_eq!(load_install_plan(&path), None);
    let invalid = Plan {
        language: "xx_XX.UTF-8".to_string(),
        ..Plan::default()
    };
    fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert_eq!(load_install_plan(&path), None);
    let _ = fs::remove_dir_all(&root);
}
