use super::*;
use std::sync::Mutex;

static TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn the_default_is_the_desktop_s_language() {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(Language::default(), Language::ZhCn);
    assert_eq!(language(), Language::ZhCn);
}

#[test]
fn language_codes_and_labels_stay_intact() {
    assert_eq!(Language::ALL.len(), 9);
    assert_eq!(Language::ZhCn.code(), "zh-CN");
    assert_eq!(Language::En.code(), "en");
    assert_eq!(Language::ZhCn.label(), "简体中文");
}
