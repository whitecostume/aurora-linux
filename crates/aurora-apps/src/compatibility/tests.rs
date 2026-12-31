use super::*;

#[test]
fn checks_current_flatpak_deployments_without_overriding_native_refs() {
    let root = tempfile::tempdir().unwrap();
    let deploy = |name: &str, arch: &str| {
        let dir = root.path().join(name);
        let target = format!("{arch}/stable");
        std::fs::create_dir_all(dir.join(&target).join("active")).unwrap();
        std::os::unix::fs::symlink(target, dir.join("current")).unwrap();
        dir
    };
    let foreign = deploy("user", "foreign");
    let dirs = || std::iter::once(foreign.clone());
    assert_eq!(
        deployment_issue(dirs(), None),
        architecture_issue("foreign")
    );
    assert_eq!(deployment_issue(dirs(), Some("beta")), None);
    let native = deploy("system", HOST);
    assert_eq!(deployment_issue(dirs().chain([native]), None), None);
    std::fs::remove_file(foreign.join("current")).unwrap();
    std::os::unix::fs::symlink("../system", foreign.join("current")).unwrap();
    assert_eq!(deployment_issue(dirs(), None), None);
}

#[test]
fn checks_abi_and_collects_independent_failures() {
    let file = tempfile::tempfile().unwrap();
    assert_eq!(elf_issue(&file), Some(Issue::Damaged));
    let mut h = *b"\x7fELF\x02\x01\x01\0AI\x02\0\0\0\0\0\0\0\x3e\0";
    file.write_all_at(&h, 0).unwrap();
    assert_eq!(elf_issue(&file), architecture_issue("x86_64"));
    h[18] = 183;
    file.write_all_at(&h, 0).unwrap();
    assert_eq!(elf_issue(&file), architecture_issue("aarch64"));
    for (class, data) in [(1, 1), (2, 2)] {
        h[4] = class;
        h[5] = data;
        file.write_all_at(&h, 0).unwrap();
        assert!(matches!(elf_issue(&file), Some(Issue::Architecture(_))));
    }
    let mut issues = vec![elf_issue(&file).unwrap(), Issue::Damaged];
    check_space(&mut issues, Path::new("/tmp"), u64::MAX).unwrap();
    assert_eq!(issues.len(), 3);
}
