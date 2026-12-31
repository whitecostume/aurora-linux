use super::*;
use std::{fs, os::unix::fs::PermissionsExt, sync::Mutex, time::Duration};

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn helper_lines_parse_into_the_dialog_events() {
    assert_eq!(
        parse_helper_line("PAM_PROMPT_ECHO_OFF Password: "),
        Some(HelperEvent::Prompt {
            echo: false,
            text: "Password: ".to_string()
        })
    );
    assert_eq!(
        parse_helper_line("PAM_PROMPT_ECHO_ON Username:"),
        Some(HelperEvent::Prompt {
            echo: true,
            text: "Username:".to_string()
        })
    );
    assert_eq!(
        parse_helper_line("PAM_ERROR_MSG Wrong password"),
        Some(HelperEvent::Error("Wrong password".to_string()))
    );
    assert_eq!(
        parse_helper_line("PAM_TEXT_INFO Checking"),
        Some(HelperEvent::Info("Checking".to_string()))
    );
    assert_eq!(parse_helper_line("SUCCESS"), Some(HelperEvent::Success));
    assert_eq!(parse_helper_line("FAILURE"), Some(HelperEvent::Failure));
    assert_eq!(parse_helper_line("something else"), None);
}

#[test]
fn the_process_start_time_is_read_from_proc() {
    let pid = std::process::id();
    let start = process_start_time(pid).expect("the current process has a stat line");
    assert!(start > 0, "start time {start}");
    // A second read must agree with the first.
    assert_eq!(process_start_time(pid), Some(start));
    assert!(process_start_time(u32::MAX).is_none());
}

#[test]
fn the_identity_is_the_unix_user_entry() {
    let root = username_for_uid(0).expect("uid 0 exists");
    assert!(!root.is_empty());
    let value = OwnedValue::from(0u32);
    let identities = vec![(
        "unix-user".to_string(),
        HashMap::from([("uid".to_string(), value)]),
    )];
    assert_eq!(
        identity_from_request(&identities, 1000),
        Some(Identity {
            uid: 0,
            username: root
        })
    );
    // Unknown identity kinds and requests without a uid are skipped.
    assert!(identity_from_request(&[("unix-group".to_string(), HashMap::new())], 0).is_none());
    assert!(identity_from_request(&[("unix-user".to_string(), HashMap::new())], 0).is_none());
}

#[test]
fn the_desktop_account_wins_over_another_admin_if_offered() {
    let identities = ["nobody", "root"].map(|name| {
        let uid = if name == "root" { 0 } else { 65534 };
        assert_eq!(username_for_uid(uid).as_deref(), Some(name));
        (
            "unix-user".to_string(),
            HashMap::from([("uid".to_string(), OwnedValue::from(uid))]),
        )
    });
    assert_eq!(identity_from_request(&identities, 0).unwrap().uid, 0);
    assert_eq!(identity_from_request(&identities, 1000).unwrap().uid, 65534);
}

/// The real helper is setuid and talks to polkitd; a fake one proves the
/// conversation (cookie, prompt, password, verdict) without either.
fn fake_helper(root: &std::path::Path) -> PathBuf {
    let path = root.join("helper.sh");
    fs::write(
        &path,
        "#!/bin/sh\n\
             read -r cookie\n\
             [ \"$cookie\" = \"the-cookie\" ] || { echo FAILURE; exit 1; }\n\
             echo 'PAM_PROMPT_ECHO_OFF Password:'\n\
             read -r password\n\
             if [ \"$password\" = \"secret\" ]; then\n\
                 echo SUCCESS\n\
             else\n\
                 echo 'PAM_ERROR_MSG Wrong password'\n\
                 echo FAILURE\n\
                 exit 1\n\
             fi\n",
    )
    .unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).unwrap();
    path
}

#[test]
fn the_helper_conversation_sends_the_cookie_and_the_password() {
    let _guard = ENV_LOCK.lock().unwrap();
    let root = std::env::temp_dir().join(format!(
        "aurora-polkit-helper-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let helper = fake_helper(&root);
    let previous = env::var_os("AURORA_POLKIT_HELPER");
    // SAFETY: the environment lock serialises the tests that change it.
    unsafe { env::set_var("AURORA_POLKIT_HELPER", &helper) };

    let mut conversation = Helper::start("aurora", "the-cookie").expect("the fake starts");
    let prompt = conversation
        .wait_next(Duration::from_secs(5))
        .expect("the prompt arrives");
    assert!(matches!(prompt, HelperEvent::Prompt { echo: false, .. }));
    conversation.send_password("secret").unwrap();
    let verdict = conversation
        .wait_next(Duration::from_secs(5))
        .expect("the verdict arrives");
    assert_eq!(verdict, HelperEvent::Success);

    let mut failed = Helper::start("aurora", "the-cookie").expect("the fake starts");
    assert!(matches!(
        failed.wait_next(Duration::from_secs(5)),
        Some(HelperEvent::Prompt { .. })
    ));
    failed.send_password("wrong").unwrap();
    assert_eq!(
        failed.wait_next(Duration::from_secs(5)),
        Some(HelperEvent::Error("Wrong password".to_string()))
    );
    assert_eq!(
        failed.wait_next(Duration::from_secs(5)),
        Some(HelperEvent::Failure)
    );

    match previous {
        Some(value) => unsafe { env::set_var("AURORA_POLKIT_HELPER", value) },
        None => unsafe { env::remove_var("AURORA_POLKIT_HELPER") },
    }
    let _ = fs::remove_dir_all(&root);
}
