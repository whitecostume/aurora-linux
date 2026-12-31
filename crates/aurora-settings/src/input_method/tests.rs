use super::*;
#[test]
fn cleared_shortcut_is_editable_but_malformed_bindings_are_protected() {
    let mut hotkey = Map::new();
    for empty in [string(""), Map::new().into()] {
        hotkey.insert("TriggerKeys".into(), empty);
        assert!(trigger_keys(&hotkey).unwrap().is_empty());
    }
    hotkey.insert("TriggerKeys".into(), string("unexpected"));
    assert!(trigger_keys(&hotkey).is_err());
}
#[test]
#[ignore = "requires the isolated appd ime fixture"]
fn live_controller() {
    assert_eq!(std::env::var("AURORA_IME_TEST").as_deref(), Ok("isolated"));
    let initial = read().unwrap();
    assert_eq!(initial.active, ["keyboard-us", "pinyin"]);
    assert!(initial.available.iter().any(|id| id == "shuangpin"));
    for change in [
        Change::Shortcut,
        Change::Program,
        Change::Fuzzy,
        Change::Punctuation,
    ] {
        assert_ne!(apply(change.clone()).unwrap(), initial);
        assert_eq!(apply(change).unwrap(), initial);
    }
    if initial.conversion.is_some() {
        apply(Change::Conversion).unwrap();
        assert_eq!(apply(Change::Conversion).unwrap(), initial);
    }
    apply(Change::Count).unwrap();
    apply(Change::Add("shuangpin".into())).unwrap();
    assert_eq!(
        apply(Change::Move("shuangpin".into(), true))
            .unwrap()
            .active[1],
        "shuangpin"
    );
    assert_eq!(
        apply(Change::Remove("shuangpin".into())).unwrap().active,
        initial.active
    );
    let root = std::env::var("XDG_RUNTIME_DIR").unwrap();
    let input = format!("{root}/phrases");
    std::fs::write(&input, "abc,1=Example\n").unwrap();
    apply(Change::Dictionary(true, input)).unwrap();
    let output = format!("{root}/export");
    apply(Change::Dictionary(false, output.clone())).unwrap();
    assert_eq!(std::fs::read_to_string(output).unwrap(), "abc,1=Example\n");
}
