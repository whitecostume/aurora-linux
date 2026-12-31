use super::*;
fn desktop(uid: u32, vt: u32) -> Session {
    Session {
        id: format!("desktop-{uid}"),
        uid,
        vt,
        class: "user".into(),
        closing: false,
        service: "greetd".into(),
        locked: true,
        idle_since: u64::from(vt),
    }
}
fn login(uid: u32) -> Action {
    Action::Login(uid, "alice".into(), Zeroizing::new("demo".into()))
}

#[test]
fn switching_preserves_locked_desktops_and_reserves_a_way_back() {
    let mut list = vec![desktop(1000, 1), desktop(1001, 2)];
    assert_eq!(
        target(&list, &Action::Switch).unwrap(),
        Some(Target::VacantVt(3))
    );
    assert_eq!(
        target(&list, &Action::Back).unwrap(),
        Some(Target::Session("desktop-1001"))
    );
    list[0].idle_since = 42;
    assert_eq!(
        target(&list, &Action::Back).unwrap(),
        Some(Target::Session("desktop-1000"))
    );
    assert_eq!(
        target(&list, &login(1000)).unwrap(),
        Some(Target::Session("desktop-1000"))
    );
    assert_eq!(target(&list, &login(1002)).unwrap(), None);
    list[0].locked = false;
    assert!(target(&list, &Action::Resume(1000)).is_err());
    assert!(target(&list, &Action::Resume(1002)).is_err());
    assert_eq!(
        target(&list, &Action::Resume(1001)).unwrap(),
        Some(Target::Session("desktop-1001"))
    );
    assert!(target(&list, &login(1000)).is_err());
    list.extend([desktop(1002, 3), desktop(1003, 4)]);
    assert!(target(&list, &login(1004)).is_err());
    assert_eq!(
        target(&list, &Action::Switch).unwrap(),
        Some(Target::VacantVt(5))
    );
    list.push(Session {
        id: "greeter".into(),
        class: "greeter".into(),
        service: "greetd-greeter".into(),
        ..desktop(123, 5)
    });
    assert_eq!(
        target(&list, &Action::Switch).unwrap(),
        Some(Target::Session("greeter"))
    );
    list.last_mut().unwrap().closing = true;
    assert!(target(&list, &Action::Switch).is_err());
    list[1].closing = true;
    assert!(target(&list, &Action::Resume(1001)).is_err());
}

fn request(stream: &mut UnixStream) -> Value {
    let mut len = [0; 4];
    stream.read_exact(&mut len).unwrap();
    let mut bytes = vec![0; u32::from_ne_bytes(len) as usize];
    stream.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
#[test]
fn only_an_authenticated_conversation_starts_the_fixed_session() {
    for accepted in [false, true] {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let daemon = std::thread::spawn(move || {
            assert_eq!(
                request(&mut server),
                json!({"type":"create_session","username":"alice"})
            );
            send(
                &mut server,
                br#"{"type":"auth_message","auth_message_type":"secret"}"#,
            )
            .unwrap();
            assert_eq!(request(&mut server)["response"], "a\"b");
            if accepted {
                send(&mut server, br#"{"type":"success"}"#).unwrap();
                let start = request(&mut server);
                assert_eq!(start["type"], "start_session");
                assert_eq!(
                    start["cmd"],
                    json!(["/usr/bin/aurora-session --authenticated"])
                );
                send(&mut server, br#"{"type":"success"}"#).unwrap();
            } else {
                send(
                    &mut server,
                    br#"{"type":"error","error_type":"auth_error"}"#,
                )
                .unwrap();
                assert_eq!(request(&mut server)["type"], "cancel_session");
            }
        });
        let outcome = authenticate(&mut client, "alice", "a\"b").unwrap();
        assert_eq!(
            outcome,
            if accepted {
                Outcome::Started
            } else {
                Outcome::Rejected
            }
        );
        daemon.join().unwrap();
    }
}
#[test]
fn unsolicited_success_and_multiple_secrets_fail_closed() {
    for prompt in [false, true] {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let daemon = std::thread::spawn(move || {
            request(&mut server);
            let secret = br#"{"type":"auth_message","auth_message_type":"secret"}"#;
            if prompt {
                send(&mut server, secret).unwrap();
                request(&mut server);
                send(&mut server, secret).unwrap();
            } else {
                send(&mut server, br#"{"type":"success"}"#).unwrap();
            }
            assert_eq!(request(&mut server)["type"], "cancel_session");
        });
        assert!(authenticate(&mut client, "alice", "demo").is_err());
        daemon.join().unwrap();
    }
}
