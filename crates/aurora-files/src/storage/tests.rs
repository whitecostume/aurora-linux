use super::*;

#[test]
fn network_locations_accept_only_supported_schemes_without_inline_credentials() {
    for input in [
        "smb://server/share",
        "smb://server/share/some%20folder",
        "sftp://host:2222/home",
        "sftp://[2001:db8::1]/",
    ] {
        assert!(address(input).is_some(), "{input}");
    }
    for input in [
        "smb:///",
        "smb://server/",
        "smb://me:secret@server/share",
        "sftp://me@host/",
        "file:///tmp",
        "http://server/share",
        "smb://server/share?a=b",
    ] {
        assert!(address(input).is_none(), "{input}");
    }
}

#[test]
fn archive_names_match_the_complete_suffix_case_insensitively() {
    assert_eq!(archive_stem("Notes.TAR.GZ"), Some("Notes"));
    assert_eq!(archive_stem("foo.zip"), Some("foo"));
    assert_eq!(archive_stem(".zip"), None);
    assert_eq!(archive_stem("zip.txt"), None);
}
