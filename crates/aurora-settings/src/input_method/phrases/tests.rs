use super::*;
#[test]
fn plain_phrases_only() {
    assert_eq!(
        merge("ab,1=One", "ab,1=One\r\ncd,2=Two").unwrap(),
        "ab,1=One\ncd,2=Two\n"
    );
    for bad in [
        "",
        "a,1=#command",
        "a,1=\"escaped\"",
        "a,0=zero",
        "abc,1=",
        "invalid",
        "a,1=ok\nother",
    ] {
        assert!(merge("", bad).is_err());
    }
}
