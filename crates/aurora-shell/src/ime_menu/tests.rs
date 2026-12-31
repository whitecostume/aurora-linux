use super::*;

#[test]
fn english_ime_menu_hides_chinese_punctuation_and_script_toggles() {
    let methods = vec![
        "keyboard-us".to_string(),
        "rime".to_string(),
        "pinyin".to_string(),
    ];
    let mut status = ImeStatus::default_for(i18n::Language::ZhCn);
    let zh_entries = build_ime_menu_entries(methods.clone(), &status, i18n::Language::ZhCn);
    assert!(
        zh_entries
            .iter()
            .any(|e| e.item == ImeMenuItem::TogglePunct)
    );
    assert!(zh_entries.iter().any(|e| e.item == ImeMenuItem::ToggleTrad));
    assert_eq!(
        zh_entries
            .iter()
            .filter(|e| e.item == ImeMenuItem::Separator)
            .count(),
        2
    );

    status.current_im = "keyboard-us".to_string();
    status.chinese_active = false;
    let en_entries = build_ime_menu_entries(methods, &status, i18n::Language::ZhCn);
    assert!(
        !en_entries
            .iter()
            .any(|e| matches!(e.item, ImeMenuItem::TogglePunct | ImeMenuItem::ToggleTrad))
    );
    assert_eq!(
        en_entries
            .iter()
            .filter(|e| e.item == ImeMenuItem::Separator)
            .count(),
        1
    );
    assert_eq!(
        en_entries.last().map(|e| &e.item),
        Some(&ImeMenuItem::OpenSettings)
    );
    assert!(
        en_entries
            .iter()
            .any(|e| e.item == ImeMenuItem::SelectIm("keyboard-us".into()) && e.active)
    );
}
