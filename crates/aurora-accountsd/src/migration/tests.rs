use super::*;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let wants = root.join(SYSTEM).join("graphical.target.wants");
    fs::create_dir_all(&wants).unwrap();
    fs::create_dir(root.join("run")).unwrap();
    symlink(LEGACY, wants.join("aurora-session@alex.service")).unwrap();
    for file in PREREQUISITES
        .iter()
        .map(|s| s.to_string())
        .chain((1..=5).map(|i| format!("etc/greetd/aurora-tty{i}.toml")))
    {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "fixture").unwrap();
    }
    dir
}

#[test]
fn keeps_rescue_terminal_and_reports_pending_until_reboot() {
    let fixture = fixture();
    let root = fixture.path();
    let units = root.join(SYSTEM);
    let recovery = units.join("autovt@tty6.service");
    symlink("getty@.service", &recovery).unwrap();
    assert_eq!(status(root).unwrap(), (true, false));
    enable(root).unwrap();
    assert_eq!(status(root).unwrap(), (false, true));
    for vt in 2..=5 {
        assert_eq!(
            fs::read_link(units.join(format!("autovt@tty{vt}.service"))).unwrap(),
            Path::new(LOGIN)
        );
    }
    assert_eq!(
        fs::read_link(units.join("graphical.target.wants/aurora-login@tty1.service")).unwrap(),
        Path::new(LOGIN)
    );
    assert_eq!(
        fs::read_link(recovery).unwrap(),
        Path::new("getty@.service")
    );
    fs::remove_file(root.join(PENDING)).unwrap();
    assert_eq!(status(root).unwrap(), (false, false));
    assert!(enable(root).is_err());
}

#[test]
fn a_local_override_rolls_back_only_links_created_by_this_call() {
    let fixture = fixture();
    let root = fixture.path();
    let units = root.join(SYSTEM);
    symlink(LOGIN, units.join("autovt@tty2.service")).unwrap();
    symlink("/dev/null", units.join("autovt@tty5.service")).unwrap();
    assert!(enable(root).is_err());
    assert_eq!(status(root).unwrap(), (true, false));
    assert!(units.join("autovt@tty2.service").is_symlink());
    assert!(!units.join("autovt@tty3.service").is_symlink());
    assert_eq!(
        fs::read_link(units.join("autovt@tty5.service")).unwrap(),
        Path::new("/dev/null")
    );
}

#[test]
fn missing_login_configuration_keeps_the_legacy_boot_path() {
    let fixture = fixture();
    let root = fixture.path();
    fs::remove_file(root.join("etc/greetd/aurora-tty1.toml")).unwrap();
    assert!(enable(root).is_err());
    assert_eq!(status(root).unwrap(), (true, false));
}
