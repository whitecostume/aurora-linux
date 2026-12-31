use super::*;

#[test]
fn pseudo_ftl_expands_words_and_keeps_named_placeholders() {
    let src = "greeting = Hello { $name }, { $count ->\n    [one] { $count } file\n   *[other] { $count } files\n}\n";
    let out = pseudo_ftl(src);
    assert!(out.contains("{ $name }"), "{out}");
    assert!(out.contains("{ $count ->"), "{out}");
    assert!(out.contains("[one] { $count } "), "{out}");
    assert!(out.contains("·"), "{out}");
    assert!(!out.contains("Hello"), "{out}");
}

#[test]
fn pseudo_plain_matches_design_xa_map() {
    assert_eq!(pseudo_plain("Files"), "Ƒíļéš··");
    assert_eq!(pseudo_plain("Set"), "Šéţ·");
    assert_eq!(pseudo_plain("Language"), "Ļáñĝúáĝé···");
    assert_eq!(pseudo_plain("12 月"), "12 月");
    assert_eq!(pseudo_plain("已锁定"), "已锁定");
}
