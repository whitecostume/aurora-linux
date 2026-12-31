use super::*;

#[test]
fn sandbox_denies_network_and_desktop_resources_by_default() {
    let rec = EngineRecord {
        id: "rime".into(),
        name: "Rime".into(),
        binary: PathBuf::from("/usr/bin/rime-engine"),
        version: "1.2.0".into(),
        network_allowed: false,
        ..Default::default()
    };
    let args = build_engine_sandbox_args(
        &rec,
        Path::new("/tmp/ime-data"),
        Path::new("/tmp/bridge.sock"),
        &[],
    );
    let strings: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(strings.iter().any(|a| a == "--unshare-net"));
    assert!(strings.iter().any(|a| a == "--clearenv"));
    assert!(!strings.iter().any(|a| a.contains("WAYLAND_DISPLAY")));
    assert!(
        !strings
            .iter()
            .any(|a| a.contains("DBUS_SESSION_BUS_ADDRESS"))
    );
    assert!(!strings.iter().any(|a| a.contains("/tmp/.X11-unix")));
    assert!(strings.iter().any(|a| a == "/run/ime-bridge/engine.sock"));

    // Explicit network opt-in removes --unshare-net.
    let mut net_rec = rec;
    net_rec.network_allowed = true;
    let net_args = build_engine_sandbox_args(
        &net_rec,
        Path::new("/tmp/ime-data"),
        Path::new("/tmp/bridge.sock"),
        &[],
    );
    assert!(!net_args.iter().any(|a| a == "--unshare-net"));
}

#[test]
fn key_timeout_passes_through_above_100ms() {
    assert_eq!(evaluate_key_latency(Duration::from_millis(50)), None);
    assert_eq!(evaluate_key_latency(Duration::from_millis(100)), None);
    assert_eq!(
        evaluate_key_latency(Duration::from_millis(101)),
        Some(FaultAction::PassThrough)
    );
}

#[test]
fn three_crashes_disable_engine_and_fallback_to_pinyin() {
    let mut reg = EngineRegistry::default();
    reg.register("rime", "Rime", "1.0.0", PathBuf::from("/usr/bin/rime"))
        .unwrap();
    assert_eq!(
        reg.record_crash("rime", false).unwrap(),
        FaultAction::Restart { crashes: 1 }
    );
    assert_eq!(
        reg.record_crash("rime", false).unwrap(),
        FaultAction::Restart { crashes: 2 }
    );
    assert!(matches!(
        reg.record_crash("rime", false).unwrap(),
        FaultAction::DisabledFallback {
            fallback_engine: BUILTIN_FALLBACK_ENGINE,
            ..
        }
    ));
    assert!(!reg.engines["rime"].enabled);
    assert_eq!(reg.resolve_active_engine("rime", false), "pinyin");
    // Five consecutive login attempts still resolve cleanly to built-in Pinyin.
    for _ in 0..5 {
        assert_eq!(reg.resolve_active_engine("rime", false), "pinyin");
    }
}

#[test]
fn startup_crash_on_new_version_rolls_back_to_previous() {
    let mut reg = EngineRegistry::default();
    reg.register("rime", "Rime", "1.0.0", PathBuf::from("/usr/bin/rime-1.0"))
        .unwrap();
    reg.register("rime", "Rime", "2.0.0", PathBuf::from("/usr/bin/rime-2.0"))
        .unwrap();
    let action = reg.record_crash("rime", true).unwrap();
    assert_eq!(
        action,
        FaultAction::RolledBack {
            from_version: "2.0.0".into(),
            to_version: "1.0.0".into(),
        }
    );
    assert_eq!(reg.engines["rime"].version, "1.0.0");
    assert_eq!(
        reg.engines["rime"].binary,
        PathBuf::from("/usr/bin/rime-1.0")
    );
    assert!(reg.engines["rime"].enabled);
}

#[test]
fn commit_guard_sanitizes_caps_rate_limits_and_binds_focus() {
    let mut guard = CommitGuard::default();
    let t0 = Instant::now();
    // Wrong focus serial is dropped.
    assert_eq!(guard.accept("你好", 1, 2, t0), None);
    // Control chars, ESC and bidi overrides are stripped.
    let cleaned = guard
        .accept("你\x1b[31m好\r\n\u{202E}世界\0", 2, 2, t0)
        .unwrap();
    assert_eq!(cleaned, "你[31m好世界");
    // Length capped at MAX_COMMIT_CHARS.
    let long = "汉".repeat(500);
    let capped = guard.accept(&long, 2, 2, t0).unwrap();
    assert_eq!(capped.chars().count(), MAX_COMMIT_CHARS);
    // Rate limit enforced at MAX_COMMITS_PER_SECOND (we already accepted 2).
    for _ in 0..(MAX_COMMITS_PER_SECOND - 2) {
        assert!(guard.accept("词", 2, 2, t0).is_some());
    }
    assert_eq!(guard.accept("overflow", 2, 2, t0), None);
    // After 1 second passes, commits succeed again.
    assert!(
        guard
            .accept("恢复", 2, 2, t0 + Duration::from_secs(2))
            .is_some()
    );
}

#[test]
fn offline_data_validator_accepts_rime_and_rejects_elf_and_traversal() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("luna_pinyin.schema.yaml"),
        "schema:\n  schema_id: luna_pinyin\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("luna_pinyin.dict.yaml"),
        "name: luna_pinyin\nversion: '1.0'\n...\n你好\tni hao\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("rime.lua"),
        "function date_translator() end\n",
    )
    .unwrap();
    let report = validate_engine_data(dir.path()).unwrap();
    assert_eq!(report.schemas, 1);
    assert_eq!(report.dictionaries, 1);
    assert_eq!(report.sandbox_scripts, 1);

    // ELF binary disguised as .dict must fail.
    let bad = tempfile::tempdir().unwrap();
    fs::write(bad.path().join("evil.dict"), b"\x7fELF\x02\x01\x01\x00").unwrap();
    assert!(validate_engine_data(bad.path()).is_err());

    // Symlink escaping directory must fail.
    let esc = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        esc.path().join("link.txt"),
    )
    .unwrap();
    assert!(validate_engine_data(esc.path()).is_err());
}
