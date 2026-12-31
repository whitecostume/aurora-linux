use super::*;

#[test]
fn decoder_cannot_read_app_files_or_open_sockets() {
    // Both restrictions are irreversible. Use a fresh test process.
    const CHILD: &str = "AURORA_TEST_GLYCIN_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let file = tempfile::NamedTempFile::new().unwrap();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "glycin::tests::decoder_cannot_read_app_files_or_open_sockets"
                ])
                .env(CHILD, file.path())
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let path = std::env::var_os(CHILD).unwrap();
    File::open(&path).unwrap();
    restrict_decoder().unwrap();
    File::open("/usr").unwrap();
    assert_eq!(
        File::open(path).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EPERM)
    );
}

#[test]
fn only_system_decoders_with_separate_descriptors() {
    let mut args = [
        "--unshare-all",
        "--seccomp",
        "361",
        "/usr/libexec/glycin-loaders/2+/glycin-svg",
        "--dbus-fd",
        "360",
    ]
    .map(OsString::from);
    assert!(decoder(&args).is_some());
    args[5] = "361".into();
    assert!(decoder(&args).is_none());
    args[5] = "360".into();
    args[3] = "/usr/libexec/glycin-loaders/2+/glycin-../../program".into();
    assert!(decoder(&args).is_none());
}
