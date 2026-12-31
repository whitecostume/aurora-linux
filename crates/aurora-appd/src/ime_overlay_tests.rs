use super::*;

#[test]
fn skips_seeding_stock_overlays_and_cleans_unbuilt_duplicates_when_prebuilt() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("overlays");
    let shared = tmp.path().join("rime-data");
    let dst = tmp.path().join("user-rime");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(shared.join("build")).unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    std::fs::write(
        src.join("default.custom.yaml"),
        b"patch:\n  menu/page_size: 7\n",
    )
    .unwrap();
    std::fs::write(src.join("rime_ice.custom.yaml"), b"patch:\n  a: 1\n").unwrap();
    for name in [
        "default.yaml",
        "rime_ice.schema.yaml",
        "rime_ice.prism.bin",
        "rime_ice.table.bin",
    ] {
        std::fs::write(shared.join("build").join(name), b"prebuilt").unwrap();
    }
    // Unmodified stock copy from a prior incomplete deploy is cleaned up;
    // customized user overlay is preserved.
    std::fs::write(
        dst.join("default.custom.yaml"),
        b"patch:\n  menu/page_size: 7\n",
    )
    .unwrap();
    std::fs::write(
        dst.join("rime_ice.custom.yaml"),
        b"patch:\n  custom: true\n",
    )
    .unwrap();

    seed_rime_overlays_in(&src, &shared, &dst);

    assert!(!dst.join("default.custom.yaml").exists());
    assert_eq!(
        std::fs::read(dst.join("rime_ice.custom.yaml")).unwrap(),
        b"patch:\n  custom: true\n"
    );
}

#[test]
fn seeds_stock_overlays_when_prebuilt_artifacts_are_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("overlays");
    let shared = tmp.path().join("rime-data");
    let dst = tmp.path().join("user-rime");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(src.join("default.custom.yaml"), b"patch:\n").unwrap();

    seed_rime_overlays_in(&src, &shared, &dst);

    assert_eq!(
        std::fs::read(dst.join("default.custom.yaml")).unwrap(),
        b"patch:\n"
    );
}
