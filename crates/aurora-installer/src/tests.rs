use super::*;

#[test]
fn the_dry_run_uses_the_install_script() {
    let argv = install_argv("/dev/sdb");
    assert!(argv[0].ends_with("aurora-install"), "{}", argv[0]);
    assert_eq!(&argv[1..], ["--target", "/dev/sdb", "--dry-run"]);
}

#[test]
fn the_install_command_passes_the_password_by_file() {
    let disk = Disk {
        name: "sdb".into(),
        path: "/dev/sdb".into(),
        size: 512,
        model: String::new(),
        removable: false,
        sequence: Some(5),
    };
    let argv =
        install_command(&disk, "alice", Path::new("/run/pw"), PartitionLayout::Full).unwrap();
    assert!(argv[0].ends_with("aurora-install"), "{}", argv[0]);
    assert_eq!(
        &argv[1..],
        [
            "--target",
            "/dev/sdb",
            "--disk-sequence",
            "5",
            "--account",
            "alice",
            "--password-file",
            "/run/pw"
        ]
    );
    assert!(!argv.iter().any(|argument| argument.contains("secret")));
}

#[test]
fn account_rules_are_shared_with_the_installer_script() {
    assert!(valid_account_name("alice"));
    assert!(valid_account_name("jan_doe-1"));
    assert!(!valid_account_name("Alice"));
    assert!(!valid_account_name("1alice"));
    assert!(!valid_account_name("root"));
    assert!(!valid_account_name("systemd-resolve"));
    assert!(!valid_account_name(""));
    assert!(!valid_account_name("a".repeat(33).as_str()));

    assert!(valid_password("correct horse"));
    assert!(!valid_password("short"));
    assert!(!valid_password("has:colon"));
    assert!(!valid_password("has\nnewline"));

    assert!(account_ready("alice", "correct horse", "correct horse"));
    assert!(!account_ready("alice", "correct horse", "wrong horse"));
    assert!(account_error("alice", "short", "short").is_some());
    assert!(account_error("alice", "correct horse", "correct horse").is_none());
}

#[test]
fn focus_cycles_through_the_account_fields() {
    assert_eq!(Field::Account.next(false), Field::Password);
    assert_eq!(Field::Password.next(false), Field::Confirm);
    assert_eq!(Field::Confirm.next(false), Field::Account);
    assert_eq!(Field::Account.next(true), Field::Confirm);
    assert_eq!(Field::Confirm.next(true), Field::Password);
}

#[test]
fn progress_is_read_from_bootc_output() {
    assert_eq!(parse_progress("Writing 42%"), Some(0.42));
    assert_eq!(parse_progress("Writing layer 7 of 107: 42%"), Some(0.42));
    assert_eq!(
        parse_progress("layers already present: 0; layers needed: 107 (3.7 GB)"),
        None
    );
    assert_eq!(parse_progress("done"), None);
    assert_eq!(parse_progress("500%"), None);
}

#[test]
fn sizes_use_decimal_units() {
    assert_eq!(human_size(512), "512 B");
    assert_eq!(human_size(1000), "1.0 kB");
    assert_eq!(human_size(500_000_000_000), "500 GB");
    assert_eq!(human_size(1_000_000_000_000), "1.0 TB");
}

#[test]
fn a_typed_name_must_match_exactly() {
    let disk = Disk {
        name: "sdb".to_string(),
        path: "/dev/sdb".to_string(),
        size: 100,
        model: String::new(),
        removable: false,
        sequence: Some(5),
    };
    assert!(confirmation_matches(Some(&disk), "sdb"));
    assert!(!confirmation_matches(Some(&disk), "sdbx"));
    assert!(!confirmation_matches(Some(&disk), "SDB"));
    assert!(!confirmation_matches(Some(&disk), ""));
    assert!(!confirmation_matches(None, "sdb"));
}

#[test]
fn the_disk_field_accepts_only_a_device_name() {
    // The confirmation field is the shared widget with an alphanumeric
    // filter, so a name like `nvme0n1` is typeable and nothing else is.
    let mut field = TextInput::new()
        .with_filter(CharFilter::Alphanumeric)
        .with_max_chars(64);
    for character in "nvme0n1".chars() {
        assert!(field.insert(character));
    }
    assert!(!field.insert(' '));
    assert!(!field.insert('/'));
    assert_eq!(field.text(), "nvme0n1");
}
