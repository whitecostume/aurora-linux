use super::*;
use std::io::Read;

fn append_string_field(fields: &mut Vec<u8>, code: u8, value: &str) {
    pad_to(fields, 8);
    fields.push(code);
    fields.push(1u8);
    fields.push(b's');
    fields.push(0u8);
    pad_to(fields, 4);
    fields.extend_from_slice(&(value.len() as u32).to_le_bytes());
    fields.extend_from_slice(value.as_bytes());
    fields.push(0u8);
}

fn append_u32_field(fields: &mut Vec<u8>, code: u8, value: u32) {
    pad_to(fields, 8);
    fields.push(code);
    fields.push(1u8);
    fields.push(b'u');
    fields.push(0u8);
    pad_to(fields, 4);
    fields.extend_from_slice(&value.to_le_bytes());
}

fn build_method_call(
    serial: u32,
    dest: Option<&str>,
    member: &str,
    body: Vec<u8>,
    unix_fds: u32,
) -> Vec<u8> {
    let mut fields = Vec::new();
    append_string_field(&mut fields, 3, member);
    if let Some(dest) = dest {
        append_string_field(&mut fields, 6, dest);
    }
    if unix_fds > 0 {
        append_u32_field(&mut fields, 9, unix_fds);
    }

    let mut msg = vec![b'l', MSG_TYPE_METHOD_CALL, 0, 1];
    msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
    msg.extend_from_slice(&serial.to_le_bytes());
    msg.extend_from_slice(&(fields.len() as u32).to_le_bytes());
    msg.extend_from_slice(&fields);
    pad_to(&mut msg, 8);
    msg.extend_from_slice(&body);
    msg
}

fn build_request_name_call(serial: u32, name: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&(name.len() as u32).to_le_bytes());
    body.extend_from_slice(name.as_bytes());
    body.push(0);
    pad_to(&mut body, 4);
    body.extend_from_slice(&0u32.to_le_bytes());
    build_method_call(serial, Some("org.freedesktop.DBus"), "RequestName", body, 0)
}

#[test]
fn only_absolute_web_links_reach_the_browser() {
    for raw in [
        "https://example.invalid/a?x=1&y=2#section",
        "http://example.invalid",
    ] {
        assert!(web_url(raw));
    }
    for raw in [
        "file:///tmp/demo",
        "javascript:alert(1)",
        "https:///broken",
        "https://",
        "https://example.invalid/\nfile",
        "relative/path",
        "mailto:person@example.invalid",
    ] {
        assert!(!web_url(raw));
    }
}

#[test]
fn permits_only_strict_sni_item_names_under_org_kde() {
    let policy = SniGatePolicy {
        app_id: Some("com.qq.QQ".to_string()),
        extra_talk: Vec::new(),
        web_access: None,
    };

    let allowed = build_request_name_call(7, "org.kde.StatusNotifierItem-1234-1");
    assert_eq!(dbus_message_len(&allowed).unwrap(), Some(allowed.len()));
    assert!(
        check_disallowed_message(&allowed, parse_header_info(&allowed).as_ref(), &policy).is_none()
    );

    let allowed_mpris = build_request_name_call(8, "org.mpris.MediaPlayer2.qqmusic");
    assert!(
        check_disallowed_message(
            &allowed_mpris,
            parse_header_info(&allowed_mpris).as_ref(),
            &policy
        )
        .is_none()
    );

    let denied_watcher = build_request_name_call(9, "org.kde.StatusNotifierWatcher");
    let denied = check_disallowed_message(
        &denied_watcher,
        parse_header_info(&denied_watcher).as_ref(),
        &policy,
    )
    .unwrap();
    assert_eq!(denied.serial, 9);
    assert_eq!(denied.name, "org.kde.StatusNotifierWatcher");

    let denied_wallet = build_request_name_call(10, "org.kde.kwalletd5");
    assert!(
        check_disallowed_message(
            &denied_wallet,
            parse_header_info(&denied_wallet).as_ref(),
            &policy
        )
        .is_some()
    );

    // Talking to StatusNotifierWatcher is allowed; talking to kwalletd5 is denied.
    let watcher_call = build_method_call(
        11,
        Some("org.kde.StatusNotifierWatcher"),
        "RegisterStatusNotifierItem",
        Vec::new(),
        0,
    );
    assert!(
        check_disallowed_message(
            &watcher_call,
            parse_header_info(&watcher_call).as_ref(),
            &policy
        )
        .is_none()
    );

    let wallet_call = build_method_call(12, Some("org.kde.kwalletd5"), "open", Vec::new(), 0);
    let denied_call = check_disallowed_message(
        &wallet_call,
        parse_header_info(&wallet_call).as_ref(),
        &policy,
    )
    .unwrap();
    assert_eq!(denied_call.serial, 12);
    assert_eq!(denied_call.name, "org.kde.kwalletd5");

    // A KDE Flatpak may still own and talk to its own reverse-DNS app ID.
    let kde_policy = SniGatePolicy {
        app_id: Some("org.kde.okular".to_string()),
        extra_talk: Vec::new(),
        web_access: None,
    };
    let own_req = build_request_name_call(13, "org.kde.okular");
    let own_sub = build_request_name_call(14, "org.kde.okular.instance1");
    let other_kde = build_request_name_call(15, "org.kde.kwalletd5");
    assert!(
        check_disallowed_message(&own_req, parse_header_info(&own_req).as_ref(), &kde_policy)
            .is_none()
    );
    assert!(
        check_disallowed_message(&own_sub, parse_header_info(&own_sub).as_ref(), &kde_policy)
            .is_none()
    );
    assert!(
        check_disallowed_message(
            &other_kde,
            parse_header_info(&other_kde).as_ref(),
            &kde_policy
        )
        .is_some()
    );
}

#[test]
fn synthesized_error_message_has_valid_framing() {
    let err = build_access_denied_error(100, 9, "denied");
    assert_eq!(err[0], b'l');
    assert_eq!(err[1], MSG_TYPE_ERROR);
    assert_eq!(dbus_message_len(&err).unwrap(), Some(err.len()));
}

#[test]
fn parses_unix_session_bus_addresses() {
    assert_eq!(
        parse_unix_session_bus_path("unix:path=/run/user/1000/bus"),
        Some(PathBuf::from("/run/user/1000/bus"))
    );
    assert_eq!(
        parse_unix_session_bus_path("unix:path=/tmp/my%20bus/sock,guid=1234"),
        Some(PathBuf::from("/tmp/my bus/sock"))
    );
    assert_eq!(parse_unix_session_bus_path("unix:abstract=/tmp/foo"), None);
    assert_eq!(
        parse_unix_session_bus_path("tcp:host=127.0.0.1,port=99"),
        None
    );
}

#[test]
fn unix_fd_passthrough_round_trips_through_gate() {
    let dir = tempfile::Builder::new()
        .prefix("aurora-sni-gate-fd-")
        .tempdir()
        .unwrap();
    let upstream_path = dir.path().join("upstream.sock");
    let gate_path = dir.path().join("gate.sock");
    let upstream_listener = UnixListener::bind(&upstream_path).unwrap();

    let _gate =
        SniBusGate::start(gate_path.clone(), upstream_path, SniGatePolicy::default()).unwrap();

    let server = thread::spawn(move || {
        let (mut conn, _) = upstream_listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let mut got = Vec::new();
        let mut fds = Vec::new();
        let mut agreed = false;
        let begin_end = loop {
            if !agreed && got.windows(19).any(|w| w == b"NEGOTIATE_UNIX_FD\r\n") {
                conn.write_all(b"AGREE_UNIX_FD\r\n").unwrap();
                agreed = true;
            }
            if let Some(pos) = got.windows(7).position(|w| w == b"BEGIN\r\n") {
                break pos + 7;
            }
            let (n, chunk_fds) = recv_with_fds(&conn, &mut buf).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&buf[..n]);
            fds.extend(chunk_fds);
        };
        // Receive client D-Bus frame with 1 attached Unix FD.
        let mut frame = got.split_off(begin_end);
        while fds.is_empty() || frame.is_empty() {
            let (n, chunk_fds) = recv_with_fds(&conn, &mut buf).unwrap();
            assert!(n > 0);
            frame.extend_from_slice(&buf[..n]);
            fds.extend(chunk_fds);
        }
        assert!(!frame.is_empty());
        assert_eq!(fds.len(), 1);
        let mut file = fs::File::from(fds.into_iter().next().unwrap());
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "portal-fd-ok");

        // Send a reply back with a new Unix FD to verify Server -> Client.
        let (r_end, mut w_end) = UnixStream::pair().unwrap();
        w_end.write_all(b"reply-fd-ok").unwrap();
        drop(w_end);
        let reply_fd: OwnedFd = r_end.into();
        send_all_with_fds(&conn, b"OK", &[reply_fd]).unwrap();
    });

    let mut client = UnixStream::connect(&gate_path).unwrap();
    client.write_all(b"\0NEGOTIATE_UNIX_FD\r\n").unwrap();
    let mut resp = [0u8; 32];
    let n = client.read(&mut resp).unwrap();
    assert_eq!(&resp[..n], b"AGREE_UNIX_FD\r\n");
    client.write_all(b"BEGIN\r\n").unwrap();

    let (r_end, mut w_end) = UnixStream::pair().unwrap();
    w_end.write_all(b"portal-fd-ok").unwrap();
    drop(w_end);
    let fd: OwnedFd = r_end.into();
    let call = build_method_call(
        1,
        Some("org.freedesktop.portal.Desktop"),
        "OpenFile",
        Vec::new(),
        1,
    );
    send_all_with_fds(&client, &call, &[fd]).unwrap();

    let mut reply_buf = [0u8; 32];
    let (rn, rfds) = recv_with_fds(&client, &mut reply_buf).unwrap();
    assert_eq!(&reply_buf[..rn], b"OK");
    assert_eq!(rfds.len(), 1);
    let mut reply_file = fs::File::from(rfds.into_iter().next().unwrap());
    let mut reply_text = String::new();
    reply_file.read_to_string(&mut reply_text).unwrap();
    assert_eq!(reply_text, "reply-fd-ok");

    server.join().unwrap();
}

#[test]
fn own_kde_app_bus_name_allows_kdbusservice_pid_suffix_and_blocks_reserved() {
    assert!(is_own_app_bus_name(
        "org.kde.kdenlive",
        Some("org.kde.kdenlive")
    ));
    assert!(is_own_app_bus_name(
        "org.kde.kdenlive-42",
        Some("org.kde.kdenlive")
    ));
    assert!(is_own_app_bus_name(
        "org.kde.kdenlive.helper",
        Some("org.kde.kdenlive")
    ));
    assert!(!is_own_app_bus_name(
        "org.kde.kdenlive-abc",
        Some("org.kde.kdenlive")
    ));
    assert!(!is_own_app_bus_name(
        "org.kde.kwalletd5",
        Some("org.kde.kdenlive")
    ));
    assert!(!is_own_app_bus_name(
        "org.kde.StatusNotifierWatcher",
        Some("org.kde.StatusNotifierWatcher")
    ));
    assert!(!is_own_app_bus_name(
        "org.kde.impanel",
        Some("org.kde.impanel")
    ));
    assert!(!is_own_app_bus_name(
        "org.kde.kwalletd6",
        Some("org.kde.kwalletd6")
    ));
}
