use super::*;
use aurora_ai_proto::{DisplayAction, SettingKey};

fn one_action(action: AiAction) -> AiPlan {
    AiPlan {
        id: "test-plan".to_string(),
        prompt: "test".to_string(),
        summary: "test".to_string(),
        actions: vec![action],
        steps: Vec::new(),
        writes: Vec::new(),
        network: false,
        undo: None,
        created: 0,
    }
}

#[test]
fn file_plans_promise_the_real_folders_not_the_app_space() {
    let moving = one_action(AiAction::MoveFiles {
        items: vec![PathBuf::from("/home/aurora/下载/设计笔记.md")],
        destination: PathBuf::from("/home/aurora/文稿/项目"),
    });
    assert_eq!(ai_modal_scope_key(&moving), l10n::Key::AiModalScopeFiles);
    let renaming = one_action(AiAction::RenameFile {
        path: PathBuf::from("/home/aurora/下载/路线图.txt"),
        name: "路线图-最终.txt".to_string(),
    });
    assert_eq!(ai_modal_scope_key(&renaming), l10n::Key::AiModalScopeFiles);
}

#[test]
fn settings_and_read_only_plans_keep_the_app_space_line() {
    let setting = one_action(AiAction::ToggleSetting {
        key: SettingKey::Dark,
        value: false,
    });
    assert_eq!(ai_modal_scope_key(&setting), l10n::Key::AiModalScope);
    let display = one_action(AiAction::Display {
        action: DisplayAction::EnableSecond,
    });
    assert_eq!(ai_modal_scope_key(&display), l10n::Key::AiModalScope);
}

#[test]
fn shell_count_messages_follow_cldr_plural_rules() {
    use aurora_common::i18n::Language;
    // English: 1 -> one, 0/2/5/21 -> other
    assert_eq!(l10n::launcher_app_count_for(Language::En, 0), "0 apps");
    assert_eq!(l10n::launcher_app_count_for(Language::En, 1), "1 app");
    assert_eq!(l10n::launcher_app_count_for(Language::En, 2), "2 apps");
    assert_eq!(l10n::launcher_app_count_for(Language::En, 5), "5 apps");
    assert_eq!(l10n::launcher_app_count_for(Language::En, 21), "21 apps");

    // French: 0 and 1 -> one, 2/5/21 -> other
    assert_eq!(
        l10n::launcher_app_count_for(Language::Fr, 0),
        "0 application"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Fr, 1),
        "1 application"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Fr, 2),
        "2 applications"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Fr, 5),
        "5 applications"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Fr, 21),
        "21 applications"
    );

    // Russian: 1/21 -> one, 2 -> few, 0/5 -> many
    assert_eq!(
        l10n::launcher_app_count_for(Language::Ru, 0),
        "0 приложений"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Ru, 1),
        "1 приложение"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Ru, 2),
        "2 приложения"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Ru, 5),
        "5 приложений"
    );
    assert_eq!(
        l10n::launcher_app_count_for(Language::Ru, 21),
        "21 приложение"
    );
}
