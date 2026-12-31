use super::*;

#[test]
fn appd_scope_is_recognized() {
    let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        aurora-app-org-aurora-Term-1234.scope\n";
    assert_eq!(
        app_scope_from_cgroup(contents).as_deref(),
        Some("aurora-app-org-aurora-Term-1234.scope")
    );
}

#[test]
fn flatpak_scope_is_recognized() {
    let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        app-flatpak-org.example.App-42.scope\n";
    assert_eq!(
        app_scope_from_cgroup(contents).as_deref(),
        Some("app-flatpak-org.example.App-42.scope")
    );
}

#[test]
fn session_components_are_not_app_scopes() {
    for contents in [
        "0::/user.slice/user-1000.slice/session-2.scope\n",
        "0::/user.slice/user-1000.slice/user@1000.service/aurora-shell.service\n",
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\n",
        "",
    ] {
        assert_eq!(app_scope_from_cgroup(contents), None, "{contents:?}");
    }
}

#[test]
fn cgroup_v1_lines_are_ignored() {
    let contents = "12:cpu,cpuacct:/user.slice\n4:memory:/user.slice\n0::/user.slice\n";
    assert_eq!(app_scope_from_cgroup(contents), None);
}

#[test]
fn nested_cgroups_under_a_scope_keep_the_identity() {
    let contents = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                        aurora-app-org-aurora-Term-1.scope/worker\n";
    assert_eq!(
        app_scope_from_cgroup(contents).as_deref(),
        Some("aurora-app-org-aurora-Term-1.scope")
    );
}

#[test]
fn distro_binaries_match_only_their_canonical_path() {
    let dir = std::env::temp_dir().join(format!("aurora-distro-bin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let real = dir.join("VBoxClient");
    std::fs::write(&real, b"\x7fELF").unwrap();
    let link = dir.join("vboxclient-link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let copy = dir.join("copy-of-VBoxClient");
    std::fs::copy(&real, &copy).unwrap();
    let candidate = real.to_str().unwrap();
    let canonical = real.canonicalize().unwrap();

    // The peer path is already canonical; a symlinked candidate resolves
    // to the same file.
    assert!(distro_binary_matches(&canonical, &[candidate]));
    assert!(distro_binary_matches(&canonical, &[link.to_str().unwrap()]));
    // Same bytes elsewhere (e.g. copied into an app space) is not trusted.
    assert!(!distro_binary_matches(
        &copy.canonicalize().unwrap(),
        &[candidate]
    ));
    // A candidate missing on this image never matches anything.
    let missing = dir.join("absent");
    assert!(!distro_binary_matches(
        &canonical,
        &[missing.to_str().unwrap()]
    ));
    assert!(!distro_binary_matches(
        &missing,
        &[missing.to_str().unwrap()]
    ));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn vboxclient_is_a_clipboard_bridge_and_nothing_else() {
    assert_eq!(TRUSTED_DISTRO_CLIPBOARD_BINARIES, ["/usr/bin/VBoxClient"]);
    for list in [
        TRUSTED_CAPTURE_BINARIES,
        TRUSTED_CLIPBOARD_BINARIES,
        TRUSTED_LOCK_BINARIES,
        TRUSTED_DISTRO_IME_BINARIES,
    ] {
        assert!(
            !list.iter().any(|name| name.contains("VBoxClient")),
            "{list:?}"
        );
    }
}
