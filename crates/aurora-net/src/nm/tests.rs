use super::*;

#[test]
fn only_unknown_method_triggers_the_fallback() {
    assert!(is_unknown_method_name(
        "org.freedesktop.DBus.Error.UnknownMethod"
    ));
    assert!(!is_unknown_method_name(
        "org.freedesktop.DBus.Error.AccessDenied"
    ));
    assert!(!is_unknown_method_name(""));
}
