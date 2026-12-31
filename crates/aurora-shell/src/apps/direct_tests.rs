#[test]
fn packaged_apps_use_scopes_and_terminal_uses_a_service() {
    let terminal = session_app_command(Path::new("/usr/bin/aurora-term"));
    assert_eq!(terminal.get_program(), "/usr/bin/systemd-run");
    let args: Vec<_> = terminal
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    assert!(args.contains(&"--user"));
    assert!(!args.contains(&"--scope"));
    assert!(args.contains(&"--property=NoNewPrivileges=no"));
    assert!(args.contains(&"--property=PartOf=aurora-session.target"));
    assert!(args.ends_with(&["--", "/usr/bin/aurora-term"]));

    for app in [
        "aurora-files",
        "aurora-settings",
        "aurora-calendar",
        "aurora-store",
        "aurora-appd",
    ] {
        let path = Path::new("/usr/bin").join(app);
        let command = session_app_command(&path);
        assert_eq!(command.get_program(), "/usr/bin/systemd-run");
        assert!(command.get_args().any(|arg| arg == "--scope"));
        assert!(
            command
                .get_args()
                .any(|arg| arg == "--property=PartOf=aurora-session.target")
        );
        assert_eq!(command.get_args().last(), Some(path.as_os_str()));
    }
    for app in ["/usr/bin/other", "/tmp/development/aurora-term"] {
        let command = session_app_command(Path::new(app));
        assert_eq!(command.get_program(), app);
        assert_eq!(command.get_args().len(), 0);
    }
}
