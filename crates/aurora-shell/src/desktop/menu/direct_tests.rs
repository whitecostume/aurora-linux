#[test]
fn desktop_file_uris_escape_bytes_and_line_breaks() {
    use std::ffi::OsStr;
    let paths = [
        PathBuf::from(OsStr::from_bytes(b"/a #\xff")),
        PathBuf::from("/b\nc"),
    ];
    assert_eq!(uris(&paths), "file:///a%20%23%FF\r\nfile:///b%0Ac\r\n");
}
