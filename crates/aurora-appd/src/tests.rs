use super::*;

#[test]
fn app_ids_are_validated() {
    assert!(AppId::parse("org.aurora.Terminal").is_ok());
    assert!(AppId::parse("com.example-app_2").is_ok());
    assert!(AppId::parse("").is_err());
    assert!(AppId::parse("../escape").is_err());
    assert!(AppId::parse("org/aurora").is_err());
    assert!(AppId::parse("org aurora").is_err());
    assert!(AppId::parse(".hidden").is_err());
}

#[test]
fn app_space_has_separate_directories() {
    let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
    assert_eq!(
        space.home(),
        Path::new("/tmp/aurora-appd-test/org.example.App/home")
    );
    assert_eq!(
        space.data(),
        Path::new("/tmp/aurora-appd-test/org.example.App/data")
    );
    assert_eq!(
        space.cache(),
        Path::new("/tmp/aurora-appd-test/org.example.App/cache")
    );
    assert_eq!(
        space.config(),
        Path::new("/tmp/aurora-appd-test/org.example.App/config")
    );
    assert_eq!(
        space.runtime(),
        Path::new("/tmp/aurora-appd-test/org.example.App/runtime")
    );
}

#[test]
fn default_policy_isolates_the_network_and_app_space() {
    let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
    let sandbox = Sandbox::new(space, AppPolicy::default());
    let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
    let arguments = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();

    assert!(arguments.contains(&"--unshare-net".to_string()));
    assert!(arguments.contains(&"--clearenv".to_string()));
    assert!(arguments.windows(3).any(|window| {
        window[0] == "--bind"
            && window[1] == "/tmp/aurora-appd-test/org.example.App/home"
            && window[2] == "/app/home"
    }));
    assert!(
        arguments
            .windows(2)
            .any(|window| window[0] == "--remount-ro" && window[1] == "/")
    );
    if Path::new("/etc/alternatives").exists() {
        assert!(arguments.windows(3).any(|w| {
            w[0] == "--ro-bind" && w[1] == "/etc/alternatives" && w[2] == "/etc/alternatives"
        }));
    }
}

#[test]
fn wayland_toolkit_hints_follow_wayland_socket_availability() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("wayland-0");
    fs::write(&sock, b"").unwrap();
    let space = AppSpace::at(dir.path().join("app"));
    let mut sandbox = Sandbox::new(space, AppPolicy::default());
    sandbox.host_runtime = Some(dir.path().to_path_buf());
    let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
    let args: Vec<String> = command
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    for (k, v) in [
        ("QT_QPA_PLATFORM", "wayland;xcb"),
        ("ELECTRON_OZONE_PLATFORM_HINT", "auto"),
        ("GDK_BACKEND", "wayland,x11"),
    ] {
        assert!(
            args.windows(3)
                .any(|w| w[0] == "--setenv" && w[1] == k && w[2] == v),
            "missing {k}={v} in {args:?}"
        );
    }
}

#[test]
fn policy_round_trips_through_disk() {
    let dir = std::env::temp_dir().join(format!("aurora-policy-test-{}", std::process::id()));
    let path = dir.join("org.example.App.json");
    let policy = AppPolicy {
        network: true,
        wayland: false,
        gpu: false,
        memory_max_mb: 768,
        pids_max: 128,
        cpu_quota_percent: 75,
        portals: true,
        dbus_talk: vec!["org.example.Service".to_string()],
        ..AppPolicy::default()
    };
    policy.save_to(&path).unwrap();
    assert_eq!(AppPolicy::load(&path).unwrap(), policy);
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    fs::remove_dir_all(dir).ok();
}

#[test]
fn portals_add_a_filtered_bus_bind() {
    let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
    let policy = AppPolicy {
        portals: true,
        dbus_talk: vec!["org.example.Service".to_string()],
        ..AppPolicy::default()
    };
    let sandbox = Sandbox::new(space, policy);
    let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
    let arguments = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(arguments.windows(3).any(|window| {
        window[0] == "--ro-bind"
            && window[1] == "/tmp/aurora-appd-test/org.example.App/runtime/bus"
            && window[2] == "/run/app/bus"
    }));
    assert!(
        arguments
            .iter()
            .any(|argument| argument == "unix:path=/run/app/bus")
    );
}

#[test]
fn dbus_names_are_validated() {
    assert!(validate_bus_name("org.example.Service").is_ok());
    assert!(validate_bus_name("").is_err());
    assert!(validate_bus_name(":1.42").is_err());
    assert!(validate_bus_name("org example").is_err());
    assert!(validate_bus_name("--talk=everything").is_err());
}

#[test]
fn network_policy_can_opt_out_of_network_namespace() {
    let space = AppSpace::at("/tmp/aurora-appd-test/org.example.App");
    let policy = AppPolicy {
        network: true,
        ..AppPolicy::default()
    };
    let sandbox = Sandbox::new(space, policy);
    let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
    let arguments = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(!arguments.contains(&"--unshare-net".to_string()));
    if Path::new("/etc/hosts").exists() {
        assert!(
            arguments
                .windows(3)
                .any(|w| { w[0] == "--ro-bind" && w[1] == "/etc/hosts" && w[2] == "/etc/hosts" })
        );
    }
    if Path::new("/etc/ssl").exists() {
        assert!(
            arguments
                .windows(3)
                .any(|w| { w[0] == "--ro-bind" && w[1] == "/etc/ssl" && w[2] == "/etc/ssl" })
        );
    }
    if Path::new("/etc/resolv.conf").exists() {
        assert!(arguments.windows(3).any(|w| {
            w[0] == "--ro-bind" && w[1] == "/etc/resolv.conf" && w[2] == "/etc/resolv.conf"
        }));
    }
}

#[test]
fn offline_policy_omits_network_etc_files() {
    let space = AppSpace::at("/tmp/aurora-appd-test/org.example.Offline");
    let sandbox = Sandbox::new(space, AppPolicy::default());
    let command = sandbox.command(OsStr::new("/bin/sh"), &[]).unwrap();
    let arguments = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(arguments.contains(&"--unshare-net".to_string()));
    assert!(!arguments.iter().any(|arg| arg == "/etc/resolv.conf"));
    assert!(!arguments.iter().any(|arg| arg == "/etc/ssl"));
    assert!(!arguments.iter().any(|arg| arg == "/etc/pki/ca-trust"));
}

#[test]
fn policy_signatures_round_trip_and_detect_tampering() {
    // Fixed seed so the test is deterministic; the signature is over the
    // exact manifest bytes.
    let seed = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let manifest = br#"{"tier":"system","network":true}"#;
    let (signature, public_key) = AppPolicy::sign_manifest(seed, manifest).unwrap();
    assert_eq!(signature.len(), 128);
    assert_eq!(public_key.len(), 64);
    AppPolicy::verify_signed(manifest, &signature, &public_key).unwrap();

    let tampered = br#"{"tier":"system","network":false}"#;
    assert!(AppPolicy::verify_signed(tampered, &signature, &public_key).is_err());
    assert!(AppPolicy::verify_signed(manifest, &signature, "00").is_err());
}

#[test]
fn flatpak_command_follows_network_policy() {
    let id = AppId::parse("org.example.Flatpak").unwrap();
    let command = flatpak_command(
        &id,
        &AppPolicy::default(),
        &[],
        None,
        FlatpakTarget::default(),
    );
    let arguments = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(arguments.contains(&"run".to_string()));
    assert!(arguments.contains(&"--unshare=network".to_string()));
    assert!(arguments.contains(&"--socket=wayland".to_string()));
    assert!(arguments.contains(&"--die-with-parent".to_string()));
    assert!(arguments.contains(&"org.example.Flatpak".to_string()));
    assert!(!arguments.iter().any(|argument| argument == "--unshare-net"));

    let policy = AppPolicy {
        network: true,
        ..AppPolicy::default()
    };
    let command = flatpak_command(&id, &policy, &[], None, FlatpakTarget::default());
    let arguments = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(arguments.contains(&"--share=network".to_string()));
    assert!(!arguments.contains(&"--unshare=network".to_string()));
    assert!(arguments.contains(&"--talk-name=org.kde.StatusNotifierWatcher".to_string()));
}

#[test]
fn flatpak_command_forwards_policy_dbus_talk_except_when_isolated() {
    let id = AppId::parse("org.example.TrayApp").unwrap();
    let policy = AppPolicy {
        dbus_talk: vec!["org.example.Helper".to_string()],
        ..AppPolicy::default()
    };
    let normal = flatpak_command(&id, &policy, &[], None, FlatpakTarget::default());
    let normal_args: Vec<String> = normal
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(normal_args.contains(&"--talk-name=org.kde.StatusNotifierWatcher".to_string()));
    assert!(normal_args.contains(&"--talk-name=org.example.Helper".to_string()));
    assert!(!normal_args.contains(&"--own-name=org.kde.*".to_string()));

    let isolated = isolated_flatpak_command(&id, &policy, &[], None, FlatpakTarget::default());
    let isolated_args: Vec<String> = isolated
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(isolated_args.contains(&"--talk-name=org.kde.StatusNotifierWatcher".to_string()));
    assert!(!isolated_args.contains(&"--talk-name=org.example.Helper".to_string()));
    assert!(!isolated_args.contains(&"--own-name=org.kde.*".to_string()));
    assert!(!isolated_args.contains(&"--bus-address".to_string()));
}

#[test]
fn flatpak_command_prefers_wgpu_vulkan_on_vmwgfx_unless_overridden() {
    use std::os::unix::fs::symlink;

    let vmwgfx_dir = policy_test_dir("flatpak-vmwgfx");
    fs::create_dir_all(vmwgfx_dir.join("card0/device")).unwrap();
    symlink(
        "../../../bus/pci/drivers/vmwgfx",
        vmwgfx_dir.join("card0/device/driver"),
    )
    .unwrap();

    let amd_dir = policy_test_dir("flatpak-amdgpu");
    fs::create_dir_all(amd_dir.join("card0/device")).unwrap();
    symlink(
        "../../../bus/pci/drivers/amdgpu",
        amd_dir.join("card0/device/driver"),
    )
    .unwrap();

    let id = AppId::parse("ai.storyteller.artcraft-launcher").unwrap();
    let command = build_flatpak_command_with_drm(
        &id,
        &AppPolicy::default(),
        &[],
        None,
        FlatpakTarget::default(),
        false,
        None,
        &vmwgfx_dir,
    );
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let env_pos = args
        .iter()
        .position(|arg| arg == "--env=WGPU_BACKEND=vulkan")
        .expect("vmwgfx Wayland Flatpak must pass --env=WGPU_BACKEND=vulkan");
    let id_pos = args
        .iter()
        .position(|arg| arg == id.as_str())
        .expect("app id must appear in flatpak run args");
    assert!(
        env_pos < id_pos,
        "--env=WGPU_BACKEND=vulkan must be a flatpak run option before the app id"
    );

    // Explicit caller override, non-Wayland policy, and non-vmwgfx DRM must not inject it.
    for (wayland, override_env, drm_dir) in [
        (true, Some(OsStr::new("gl")), &vmwgfx_dir),
        (false, None, &vmwgfx_dir),
        (true, None, &amd_dir),
    ] {
        let policy = AppPolicy {
            wayland,
            ..AppPolicy::default()
        };
        let command = build_flatpak_command_with_drm(
            &id,
            &policy,
            &[],
            None,
            FlatpakTarget::default(),
            false,
            override_env,
            drm_dir,
        );
        assert!(
            !command
                .get_args()
                .any(|arg| arg == "--env=WGPU_BACKEND=vulkan")
        );
    }

    fs::remove_dir_all(&vmwgfx_dir).unwrap();
    fs::remove_dir_all(&amd_dir).unwrap();
}

const TEST_SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn policy_test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aurora-appd-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Write a manifest, optionally signing it. The public key is written
/// next to it so the returned inputs can point at it.
fn write_manifest(
    dir: &Path,
    id: &AppId,
    policy: &AppPolicy,
    key_path: &Path,
    seed: Option<&str>,
) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{id}.json"));
    let bytes = serde_json::to_vec(policy).unwrap();
    fs::write(&path, &bytes).unwrap();
    if let Some(seed) = seed {
        let (signature, public) = AppPolicy::sign_manifest(seed, &bytes).unwrap();
        fs::write(path.with_extension("sig"), signature).unwrap();
        fs::write(key_path, public).unwrap();
    }
    path
}

fn test_inputs(
    system: &Path,
    admin: Option<&Path>,
    user: Option<&Path>,
    key: &Path,
) -> PolicyInputs {
    PolicyInputs {
        system_dir: system.to_path_buf(),
        admin_dir: admin.map(Path::to_path_buf),
        public_key: key.to_path_buf(),
        user_policy: user.map(Path::to_path_buf),
        check_admin_ownership: false,
    }
}

#[test]
fn an_admin_manifest_overrides_the_image_manifest() {
    let root = policy_test_dir("admin-override");
    let system = root.join("image");
    let admin = root.join("admin");
    let key = root.join("policy.pub");
    let id = AppId::parse("org.example.App").unwrap();
    write_manifest(
        &system,
        &id,
        &AppPolicy {
            network: false,
            ..AppPolicy::default()
        },
        &key,
        Some(TEST_SEED),
    );
    let admin_path = write_manifest(
        &admin,
        &id,
        &AppPolicy {
            tier: TrustTier::System,
            network: true,
            ..AppPolicy::default()
        },
        &key,
        Some(TEST_SEED),
    );
    let inputs = test_inputs(&system, Some(&admin), None, &key);
    let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
    assert!(resolved.policy.network, "the admin manifest must win");
    assert_eq!(resolved.policy.tier, TrustTier::System);
    assert_eq!(resolved.source.as_deref(), Some(admin_path.as_path()));
    assert!(resolved.signature.is_valid());
    assert!(!resolved.tier_denied);
    fs::remove_dir_all(root).ok();
}

#[test]
fn an_unsigned_admin_manifest_is_ignored() {
    let root = policy_test_dir("admin-unsigned");
    let system = root.join("image");
    let admin = root.join("admin");
    let key = root.join("policy.pub");
    let id = AppId::parse("org.example.App").unwrap();
    let image_path = write_manifest(
        &system,
        &id,
        &AppPolicy {
            network: false,
            ..AppPolicy::default()
        },
        &key,
        Some(TEST_SEED),
    );
    write_manifest(
        &admin,
        &id,
        &AppPolicy {
            tier: TrustTier::System,
            network: true,
            ..AppPolicy::default()
        },
        &key,
        None,
    );
    let inputs = test_inputs(&system, Some(&admin), None, &key);
    let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
    assert!(
        !resolved.policy.network,
        "an unsigned admin manifest grants nothing"
    );
    assert_eq!(resolved.source.as_deref(), Some(image_path.as_path()));
    assert!(
        resolved.signature.is_valid(),
        "the image manifest is still the winner"
    );
    assert!(
        resolved.tier_denied,
        "the admin request for system tier is recorded"
    );
    fs::remove_dir_all(root).ok();
}

#[test]
fn a_malformed_admin_manifest_keeps_the_image_policy() {
    let root = policy_test_dir("admin-malformed");
    let system = root.join("image");
    let admin = root.join("admin");
    let key = root.join("policy.pub");
    let id = AppId::parse("org.example.App").unwrap();
    write_manifest(
        &system,
        &id,
        &AppPolicy {
            network: false,
            ..AppPolicy::default()
        },
        &key,
        Some(TEST_SEED),
    );
    fs::create_dir_all(&admin).unwrap();
    fs::write(admin.join(format!("{id}.json")), b"{ not json").unwrap();
    let inputs = test_inputs(&system, Some(&admin), None, &key);
    let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
    assert!(!resolved.policy.network);
    assert!(resolved.signature.is_valid());
    fs::remove_dir_all(root).ok();
}

#[test]
fn a_user_manifest_cannot_promote_the_trust_tier() {
    let root = policy_test_dir("user-tier");
    let system = root.join("image");
    let key = root.join("policy.pub");
    let id = AppId::parse("org.example.App").unwrap();
    let user_path = root.join("user.json");
    fs::write(
        &user_path,
        serde_json::to_vec(&AppPolicy {
            tier: TrustTier::System,
            network: true,
            ..AppPolicy::default()
        })
        .unwrap(),
    )
    .unwrap();
    // No system manifest and no key: the user file is the only source.
    let inputs = test_inputs(&system, None, Some(&user_path), &key);
    let resolved = AppPolicy::resolve_with(&id, None, &inputs).unwrap();
    assert_eq!(resolved.policy.tier, TrustTier::User);
    assert!(resolved.tier_denied);
    assert!(
        resolved.policy.network,
        "ordinary permissions in the user file still apply"
    );
    fs::remove_dir_all(root).ok();
}

#[test]
fn only_root_owned_directories_are_admin_policy_directories() {
    assert!(admin_metadata_trusted(0, 0o644));
    assert!(admin_metadata_trusted(0, 0o755));
    assert!(!admin_metadata_trusted(1000, 0o644));
    assert!(!admin_metadata_trusted(0, 0o664));
    assert!(!admin_metadata_trusted(0, 0o646));
    assert!(!admin_metadata_trusted(0, 0o777));
}

#[test]
fn concurrent_launches_extend_one_audit_chain() {
    let root = policy_test_dir("audit-concurrent");
    let path = root.join("apps.log");
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                start.wait();
                for _ in 0..32 {
                    AuditLog::append_to(&path, serde_json::Map::new()).unwrap();
                }
            });
        }
    });
    let report = AuditLog::verify_file(&path).unwrap();
    assert!(report.is_ok(), "{report:?}");
    assert_eq!(report.entries, 256);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(AuditLog::append_to(&path, serde_json::Map::new()).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_audit_chain_detects_edits() {
    let root = policy_test_dir("audit-chain");
    let path = root.join("apps.log");
    let entry = |event: &str| {
        let mut map = serde_json::Map::new();
        map.insert("event".into(), serde_json::json!(event));
        map
    };
    AuditLog::append_to(&path, entry("first")).unwrap();
    AuditLog::append_to(&path, entry("second")).unwrap();
    let report = AuditLog::verify_file(&path).unwrap();
    assert!(report.is_ok());
    assert_eq!(report.entries, 2);

    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("\"second\"", "\"third\"")).unwrap();
    let report = AuditLog::verify_file(&path).unwrap();
    assert!(!report.is_ok());
    assert_eq!(report.broken_at, Some(2));

    // A corrupted tail stops the chain instead of being papered over.
    fs::write(&path, "{ not json\n").unwrap();
    assert!(AuditLog::append_to(&path, entry("fourth")).is_err());
    fs::remove_dir_all(root).ok();
}

#[test]
fn an_audit_entry_is_forwarded_to_the_journal_socket() {
    use std::os::unix::net::UnixDatagram;

    let root = policy_test_dir("audit-journal");
    let socket_path = root.join("journal.sock");
    let socket = UnixDatagram::bind(&socket_path).unwrap();
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    AuditLog::forward_to(&socket_path, br#"{"event":"launch"}"#).unwrap();
    let mut buffer = [0u8; 1024];
    let read = socket.recv(&mut buffer).unwrap();
    let datagram = String::from_utf8_lossy(&buffer[..read]);
    assert!(datagram.starts_with("MESSAGE={\"event\":\"launch\"}"));
    assert!(datagram.contains("SYSLOG_IDENTIFIER=aurora-appd"));
    assert!(datagram.contains("AURORA_AUDIT=1"));
    fs::remove_dir_all(root).ok();
}

#[test]
fn appimage_own_dbus_name_allows_app_ids_and_blocks_system_services() {
    assert!(is_safe_own_app_bus_name("com.mitchellh.ghostty"));
    assert!(is_safe_own_app_bus_name("io.github.example_app"));
    assert!(is_safe_own_app_bus_name("org.gnome.Loupe"));

    // Must never allow non-reverse-DNS or reserved system/desktop names.
    assert!(!is_safe_own_app_bus_name("ghostty"));
    assert!(!is_safe_own_app_bus_name("com.1bad.app"));
    assert!(!is_safe_own_app_bus_name("org.freedesktop.portal.Desktop"));
    assert!(!is_safe_own_app_bus_name("org.freedesktop.secrets"));
    assert!(!is_safe_own_app_bus_name("org.aurora.Settings"));
    assert!(!is_safe_own_app_bus_name("org.kde.kwalletd6"));
    assert!(!is_safe_own_app_bus_name("org.gnome.Shell"));
    assert!(!is_safe_own_app_bus_name("org.gnome.keyring"));
    assert!(!is_safe_own_app_bus_name("org.fcitx.Fcitx5"));
    assert!(!is_safe_own_app_bus_name("org.gtk.vfs.Daemon"));
}
