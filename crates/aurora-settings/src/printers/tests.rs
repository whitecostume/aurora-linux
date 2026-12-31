use super::*;

#[test]
fn add_accepts_ipp_only_and_rejects_credentials() {
    assert!(valid_ipp("ipp://printer.local:631/ipp/print"));
    assert!(valid_ipp("ipps://[::1]:631/ipp/print"));
    for address in [
        "file:///tmp/foo",
        "ipp:///path",
        "ipp://user@host/ipp/print",
        "ipp://bad host/x",
    ] {
        assert!(!valid_ipp(address), "{address}");
    }
    assert!(valid_queue("Office-1"));
    assert!(!valid_queue("-d"));
    assert!(!valid_queue("a/b"));
}
