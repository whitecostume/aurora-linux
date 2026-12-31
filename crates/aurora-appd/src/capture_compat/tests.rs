use super::*;
use std::os::unix::fs::symlink;

#[test]
fn deployment_follows_selected_ref_and_invalidates_replacements() {
    let tmp = tempfile::tempdir().unwrap();
    let id = AppId::parse("org.example.Editor").unwrap();
    let base = tmp.path().join("app").join(id.as_str());
    for branch in ["stable", "testing"] {
        let path = base.join("x86_64").join(branch).join("active");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("deploy"), branch).unwrap();
    }
    symlink("x86_64/stable", base.join("current")).unwrap();
    let active = deployment(tmp.path(), &id, FlatpakTarget::default()).unwrap();
    let branch = |name| {
        deployment(
            tmp.path(),
            &id,
            FlatpakTarget {
                branch: Some(name),
                ..Default::default()
            },
        )
    };
    assert_ne!(active, branch("testing").unwrap());
    assert!(branch("../stable").is_none());
    assert!(branch("missing").is_none());
    let before = screenshot_grants::generation(&active).unwrap();
    assert!(before.starts_with("flatpak:"));
    let new = active.with_extension("new");
    fs::write(&new, "stable").unwrap();
    fs::rename(new, &active).unwrap();
    assert_ne!(screenshot_grants::generation(&active).unwrap(), before);
}

#[test]
fn launcher_uses_runtime_capabilities_and_preserves_package_environment() {
    let dir = tempfile::tempdir().unwrap();
    let metadata = dir.path().join("metadata");
    let bin = dir.path().join("files/bin");
    fs::create_dir_all(&bin).unwrap();
    let args = || {
        let tools = Tools::inspect(dir.path()).unwrap();
        let mut cmd = Command::new("flatpak");
        options(
            &mut cmd,
            Path::new("/run/user/1000/aurora-capture-test"),
            &tools,
        );
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    fs::write(
        &metadata,
        "[Context]\nsockets=wayland;\n[Environment]\nPATH=/custom/bin:/usr/bin\n",
    )
    .unwrap();
    let native = args();
    assert!(native.iter().any(|a| a.ends_with(":/custom/bin:/usr/bin")));
    assert!(
        native
            .iter()
            .all(|a| !a.contains("PRELOAD") && !a.contains("talk-name"))
    );
    fs::write(
        &metadata,
        "[Context]\nsockets=wayland;fallback-x11;\n[Environment]\nLD_PRELOAD=libexample.so\n",
    )
    .unwrap();
    assert!(
        args()
            .iter()
            .any(|a| a.starts_with("--env=LD_PRELOAD=")
                && a.ends_with("x11-capture.so:libexample.so"))
    );
    fs::write(&metadata, "[Context]\nsockets=wayland;\n").unwrap();
    fs::write(bin.join("Xvfb"), "").unwrap();
    fs::write(bin.join("zypak-helper"), "").unwrap();
    assert!(
        args()
            .iter()
            .any(|a| a.starts_with("--env=ZYPAK_LD_PRELOAD="))
    );
    for path in [
        "/run/user/1000/other",
        "/tmp/aurora-capture-test:rw",
        "relative/aurora-capture-test",
    ] {
        let mut cmd = Command::new("flatpak");
        options(&mut cmd, Path::new(path), &Tools::default());
        assert_eq!(cmd.get_args().count(), 0);
    }
}
