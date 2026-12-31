use super::*;
use std::os::unix::fs::PermissionsExt;
use std::sync::OnceLock;

#[test]
fn update_state_is_private_but_keeps_the_flatpak_repo_accessible() {
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let path = root.path().join("update-status.json");
    persist(&path, &UpdateStatus::default());
    assert_eq!(
        root.path().metadata().unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn startup_refreshes_the_booted_version_without_consuming_pending_updates() {
    let mut status = UpdateStatus::default();
    let mut host = serde_json::json!({"status":{"booted":{"image":{"version":"44.20261227.0"}}}});
    assert!(refresh_deployment(&mut status, &host));
    assert_eq!(status.current.as_deref(), Some("44.20261227.0"));
    assert!(!refresh_deployment(&mut status, &host));
    status.phase = Phase::Staged;
    status.staged = Some("v3".into());
    host["status"]["staged"] = serde_json::json!({"image":{"version":"v3"}});
    host["status"]["booted"] = serde_json::json!({"image":{"version":null},"version":"v2"});
    assert!(refresh_deployment(&mut status, &host));
    assert!(!refresh_deployment(&mut status, &serde_json::json!({})));
    assert_eq!(status.current.as_deref(), Some("v2"));
    assert_eq!(status.staged.as_deref(), Some("v3"));
    assert_eq!(status.phase, Phase::Staged);
}

#[test]
fn restart_waits_for_bootc_and_reports_a_missed_deployment() {
    let mut status = UpdateStatus {
        phase: Phase::Rebooting,
        current: Some("v1".into()),
        staged: Some("v2".into()),
        progress: 1.0,
        ..UpdateStatus::default()
    };
    let mut host = serde_json::json!({"status":{"booted":{"version":"v1"}}});
    assert!(!reconcile_deployment(&mut status, &host));
    host["status"]["staged"] = serde_json::Value::Null;
    host["status"]["rollbackQueued"] = true.into();
    assert!(!reconcile_deployment(&mut status, &host));
    host["status"]["rollbackQueued"] = false.into();
    host["spec"]["bootOrder"] = "rollback".into();
    assert!(!reconcile_deployment(&mut status, &host));
    assert_eq!(status.phase, Phase::Rebooting);
    host["spec"]["bootOrder"] = "default".into();
    assert!(reconcile_deployment(&mut status, &host));
    assert_eq!(status.phase, Phase::Failed);
    assert_eq!(status.current.as_deref(), Some("v1"));
    assert!(status.staged.is_none());
    assert_eq!(status.progress, 0.0);
}

#[test]
fn release_updates_require_the_installed_channel_and_a_staged_digest() {
    use std::os::unix::process::ExitStatusExt;

    let repository = "ghcr.io/whitecostume/aurora";
    let channels = [
        "latest",
        "beta",
        "latest-nvidia-580",
        "beta-nvidia-580",
        "latest-nvidia-open",
        "beta-nvidia-open",
        "latest-virtualbox",
        "beta-virtualbox",
    ];
    for channel in channels {
        let update = ReleaseUpdate::from_reference(&format!("{repository}:{channel}")).unwrap();
        assert_eq!(update.channel, channel);
        let digest = format!("sha256:{}", "a".repeat(64));
        let mut status = serde_json::json!({
            "spec": { "image": { "image": update.reference, "transport": "registry" } },
            "status": {
                "booted": { "image": { "image": { "image": "ghcr.io/machine-id/aurora:build-1" } } },
                "staged": { "image": { "imageDigest": digest } }
            }
        });
        let output = |status: &serde_json::Value| std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: serde_json::to_vec(status).unwrap(),
            stderr: Vec::new(),
        };

        let data = update.check_origin(&output(&status)).unwrap();
        assert_eq!(
            update.staged_image(&data).unwrap(),
            Some(format!("{repository}@{digest}"))
        );
        for other in channels.into_iter().filter(|other| *other != channel) {
            status["spec"]["image"]["image"] = format!("{repository}:{other}").into();
            assert!(update.check_origin(&output(&status)).is_err());
        }
        status["spec"]["image"]["image"] = update.reference.clone().into();
        status["spec"]["image"]["transport"] = "oci".into();
        assert!(update.check_origin(&output(&status)).is_err());
        status["status"]["staged"]["image"]["imageDigest"] = "sha256:invalid".into();
        assert!(update.staged_image(&status).is_err());
        status["status"]["staged"] = serde_json::Value::Null;
        assert_eq!(update.staged_image(&status).unwrap(), None);
    }
    assert!(ReleaseUpdate::from_reference(&format!("{repository}:latest-nvidia-unknown")).is_err());
}

#[test]
fn status_round_trips_through_json() {
    let status = UpdateStatus {
        phase: Phase::Staged,
        current: Some("v1".to_string()),
        available: Some("v2".to_string()),
        staged: Some("v2".to_string()),
        update_available: true,
        flatpak_updates: 2,
        flatpak_runtime_updates: 0,
        flatpak_checked: true,
        apps_phase: None,
        apps_message: String::new(),
        flatpak_check_failed: true,
        flatpak_message: "2 application updates".to_string(),
        progress: 1.0,
        download: None,
        download_bytes_per_second: None,
        message: "Update staged".to_string(),
        last_checked: Some(42),
    };
    let json = status.json();
    assert!(json.contains("\"phase\":\"staged\""));
    let parsed: UpdateStatus = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.phase, Phase::Staged);
    assert_eq!(parsed.available.as_deref(), Some("v2"));
    assert_eq!(parsed.staged.as_deref(), Some("v2"));
    assert_eq!(parsed.last_checked, Some(42));
    assert_eq!(parsed.flatpak_updates, 2);
    assert!(parsed.flatpak_check_failed);
}

#[test]
fn older_status_json_defaults_the_flatpak_fields() {
    let parsed: UpdateStatus = serde_json::from_str(r#"{"phase":"idle"}"#).unwrap();
    assert_eq!(parsed.flatpak_updates, 0);
    assert!(!parsed.flatpak_check_failed);
    assert_eq!(parsed.flatpak_message, "");
}

#[test]
fn flatpak_check_counts_and_errors_belong_to_the_authenticated_uid() {
    let service = UpdateService::new(BusKind::Session);
    *service.inner.status.lock().unwrap() = UpdateStatus {
        current: Some("v1".into()),
        ..UpdateStatus::default()
    };
    let mut checks = service.inner.flatpak_checks.lock().unwrap();
    checks.system = Some(Ok([
        "app/org.example.Test/x86_64/stable".into(),
        "runtime/org.example.Platform/x86_64/25.08".into(),
    ]
    .into()));
    checks.users.insert(
        1000,
        Ok((0..4)
            .map(|i| format!("app/org.example.Test{i}/x86_64/stable"))
            .collect()),
    );
    checks.users.insert(1001, Err("private remote name".into()));
    drop(checks);

    let status_for = |uid| -> UpdateStatus {
        serde_json::from_str(&service.inner.status_json_for(uid)).unwrap()
    };
    assert_eq!(status_for(1000).flatpak_updates, 6);
    assert_eq!(status_for(1000).flatpak_runtime_updates, 1);
    let failed = status_for(1001);
    assert_eq!(failed.flatpak_updates, 2);
    assert!(failed.flatpak_check_failed);
    assert_eq!(failed.flatpak_message, "user: private remote name");
    let unfamiliar = status_for(1002);
    assert_eq!(unfamiliar.current.as_deref(), Some("v1"));
    assert_eq!(unfamiliar.flatpak_updates, 2);
    assert!(!unfamiliar.flatpak_check_failed);

    let broadcast = service.inner.status_json();
    let public: UpdateStatus = serde_json::from_str(&broadcast).unwrap();
    assert_eq!(public.current.as_deref(), Some("v1"));
    assert_eq!(public.flatpak_updates, 0);
    assert!(!public.flatpak_check_failed);
    assert!(public.flatpak_message.is_empty());
}

#[test]
fn a_legacy_status_keeps_os_state_and_drops_unattributed_flatpak_results() {
    let directory =
        std::env::temp_dir().join(format!("aurora-update-state-{}", std::process::id()));
    fs::create_dir(&directory).unwrap();
    let path = directory.join("status.json");
    let legacy = UpdateStatus {
        staged: Some("v2".into()),
        phase: Phase::Staged,
        flatpak_updates: 2,
        flatpak_runtime_updates: 0,
        flatpak_checked: true,
        apps_phase: None,
        apps_message: String::new(),
        flatpak_check_failed: true,
        flatpak_message: "previous user diagnostics".into(),
        ..UpdateStatus::default()
    };
    persist(&path, &legacy);
    let status = load_status(&path).unwrap();
    fs::remove_file(path).unwrap();
    fs::remove_dir(directory).unwrap();
    assert_eq!(status.phase, Phase::Staged);
    assert_eq!(status.staged.as_deref(), Some("v2"));
    assert_eq!(status.flatpak_updates, 0);
    assert!(!status.flatpak_check_failed);
    assert!(status.flatpak_message.is_empty());
}

#[test]
fn the_deployed_image_reference_is_read_from_bootc_status() {
    let json = r#"{
            "apiVersion": "v1",
            "status": {
                "booted": {
                    "image": {
                        "image": "localhost:5000/aurora:latest",
                        "version": "v1"
                    }
                },
                "staged": null
            }
        }"#;
    assert_eq!(
        image_ref_from_status(json).as_deref(),
        Some("localhost:5000/aurora:latest")
    );
    // Other bootc versions name the field `reference`.
    assert_eq!(
        image_ref_from_status(
            r#"{"status":{"booted":{"image":{"reference":"quay.io/example/os:1"}}}}"#
        )
        .as_deref(),
        Some("quay.io/example/os:1")
    );
    assert_eq!(image_ref_from_status("{}"), None);
}

#[test]
fn the_booted_origin_is_named_by_the_deployment_checksum_and_serial() {
    let json = r#"{
            "status": {
                "booted": {
                    "ostree": {
                        "checksum": "68790656aba65d8a717ce7520c2ad7",
                        "stateroot": "default"
                    }
                }
            }
        }"#;
    assert_eq!(
        booted_origin_path(json),
        Some(PathBuf::from(
            "/ostree/deploy/default/deploy/68790656aba65d8a717ce7520c2ad7.0.origin"
        ))
    );
    // A switch that deploys the same commit again bumps the serial; the
    // origin file follows it.
    let serial_one = r#"{
            "status": {
                "booted": {
                    "ostree": {
                        "checksum": "881d78f8ff2fb8270f504f476bbc99a6c259f894821f93c076e4b004103f1b85",
                        "stateroot": "default",
                        "deploySerial": 1
                    }
                }
            }
        }"#;
    assert_eq!(
        booted_origin_path(serial_one),
        Some(PathBuf::from(
            "/ostree/deploy/default/deploy/881d78f8ff2fb8270f504f476bbc99a6c259f894821f93c076e4b004103f1b85.1.origin"
        ))
    );
    assert_eq!(booted_origin_path("{}"), None);
}

/// The origin is authoritative: a synthetic `bootc status` reference must
/// not replace the registry the system actually upgrades from.
#[test]
fn the_origin_container_image_reference_wins() {
    let origin = "[origin]\nref=10.0.2.2:5000/aurora:latest\ncontainer-image-reference=ostree-unverified-registry:10.0.2.2:5000/aurora:latest\n";
    assert_eq!(
        image_ref_from_origin(origin).as_deref(),
        Some("10.0.2.2:5000/aurora:latest")
    );
    assert_eq!(
        image_ref_from_origin(
            "[origin]\ncontainer-image-reference=unverified-registry:10.0.2.2:5000/aurora:latest\n"
        )
        .as_deref(),
        Some("10.0.2.2:5000/aurora:latest")
    );
    assert_eq!(
        image_ref_from_origin(
            "[origin]\ncontainer-image-reference=registry:quay.io/example/os:1\n"
        )
        .as_deref(),
        Some("quay.io/example/os:1")
    );
    assert_eq!(image_ref_from_origin("[origin]\nref=foo\n"), None);
}

#[test]
fn the_synthetic_status_reference_is_rejected() {
    let machine_id = "0123456789abcdef0123456789abcdef";
    let synthetic = format!(
        r#"{{"status":{{"booted":{{"image":{{"image":"ghcr.io/{machine_id}/aurora:latest"}}}}}}}}"#
    );
    assert_eq!(image_ref_from_status_for(&synthetic, machine_id), None);
    assert!(image_ref_from_status_for(&synthetic, "other-host").is_some());

    let real = r#"{"status":{"booted":{"image":{"image":"ghcr.io/whitecostume/aurora:latest"}}}}"#;
    assert_eq!(
        image_ref_from_status_for(real, machine_id).as_deref(),
        Some("ghcr.io/whitecostume/aurora:latest")
    );
}

#[test]
fn an_empty_machine_id_does_not_hide_every_reference() {
    assert!(!is_synthetic_reference_for("ghcr.io/x/aurora:latest", ""));
    assert!(!is_synthetic_reference_for(
        "ghcr.io/x/aurora:latest",
        "   "
    ));
}

#[test]
fn the_applying_phase_serializes_lowercase() {
    let status = UpdateStatus {
        phase: Phase::Applying,
        message: "Updating applications".to_string(),
        ..UpdateStatus::default()
    };
    assert!(status.json().contains("\"phase\":\"applying\""));
}

#[test]
fn installs_are_updated_with_the_matching_installation_flag() {
    if effective_uid() == 0 {
        // As root the user path is wrapped in runuser; that shape is
        // covered by the integration test.
        return;
    }
    let service = UpdateService::new(BusKind::Session);
    let user = SessionUser {
        name: "aurora".to_string(),
        uid: 1000,
        home: PathBuf::from("/home/aurora"),
    };
    let (program, args) = service
        .inner
        .flatpak_invocation(&["update", "-y", "--noninteractive"], true, Some(&user))
        .unwrap();
    assert_eq!(program, flatpak_command());
    let args: Vec<String> = args
        .into_iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args.first().map(String::as_str), Some("--user"));
    assert!(args.iter().any(|argument| argument == "update"));

    let (_, system_args) = service
        .inner
        .flatpak_invocation(&["update", "-y"], false, None)
        .unwrap();
    assert_eq!(
        system_args
            .first()
            .map(|argument| argument.to_string_lossy().into_owned())
            .as_deref(),
        Some("--system")
    );
}

#[test]
fn flatpak_user_installation_is_resolved_from_the_supplied_uid() {
    assert!(flatpak_user(u32::MAX).is_err());
    match flatpak_user(effective_uid()).unwrap() {
        Some(user) => {
            assert_eq!(user.uid, effective_uid());
            assert!(!user.name.is_empty());
            assert!(user.home.is_absolute());
        }
        None => assert_ne!(effective_uid(), 0),
    }
}

/// The fake `cosign` programs the signature tests execute.
///
/// Writing a script and then running it is racy in a process whose other
/// test threads spawn: `fork` copies the script's open write descriptor
/// into another test's child, and our `exec` then fails with `ETXTBSY`
/// ("Text file busy"). CI hit exactly that. Every script is therefore
/// written once, before any of these tests spawn anything, and never
/// rewritten; `OnceLock` blocks the other test threads until the files
/// are closed.
struct CosignFixture {
    key: PathBuf,
    accept: PathBuf,
    reject: PathBuf,
    record_args: PathBuf,
    args: PathBuf,
    bootc: PathBuf,
}

fn cosign_fixture() -> &'static CosignFixture {
    static FIXTURE: OnceLock<CosignFixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let directory =
            std::env::temp_dir().join(format!("aurora-cosign-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let key = directory.join("cosign.pub");
        fs::write(&key, "not a real key").unwrap();
        let accept = directory.join("cosign-accept");
        fs::write(&accept, "#!/bin/sh\necho 'Verified OK'\nexit 0\n").unwrap();
        let reject = directory.join("cosign-reject");
        fs::write(
            &reject,
            "#!/bin/sh\necho 'no matching signatures' >&2\nexit 1\n",
        )
        .unwrap();
        let args = directory.join("args");
        let record_args = directory.join("cosign-record-args");
        fs::write(
            &record_args,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 0\n",
                args.display()
            ),
        )
        .unwrap();
        let bootc = directory.join("bootc");
        fs::write(
            &bootc,
            r#"#!/bin/sh
set -eu
dir=${0%/*}
if [ "$1" = upgrade ]; then
    case "$2" in
        --download-only) printf '%s\n' "upgrade --download-only" >> "$dir/calls";;
        *) printf '%s\n' "upgrade" >> "$dir/calls";;
    esac
    for fd do :; done
    printf '%s\n' '{"type":"ProgressBytes","task":"pulling","bytes":80,"bytesTotal":100}' > "/proc/self/fd/$fd"
else
    printf '%s\n' "$*" >> "$dir/calls"
fi
case "$1 ${2:-} ${3:-}" in
    'image cmd list')
        case "$(cat "$dir/mode")" in
            present) printf '%s\n' "$6";;
            other-tag) printf '%s\n' "ghcr.io/whitecostume/aurora:latest";;
            list-fails) echo 'cannot open storage' >&2; exit 1;;
        esac
        ;;
    'image cmd pull')
        case "$(cat "$dir/mode")" in
            pull-fails)
                # Invalid bytes in an earlier diagnostic must not close stderr.
                printf '\377\nregistry unavailable\n' >&2
                exit 1
                ;;
            block)
                sleep 10 &
                touch "$dir/blocked"
                wait
                ;;
            closed-pipes)
                exec 1>&- 2>&-
                touch "$dir/blocked"
                exec sleep 10
                ;;
        esac
        ;;
    upgrade\ *)
        printf '%s\n' 'Downloading 80%' 'Downloading 20%'
        ;;
    *) exit 2;;
esac
"#,
        )
        .unwrap();
        for script in [&accept, &reject, &record_args, &bootc] {
            fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        CosignFixture {
            key,
            accept,
            reject,
            record_args,
            args,
            bootc,
        }
    })
}

fn download_fixture(name: &str) -> (Arc<Inner>, PathBuf) {
    let fixture = cosign_fixture();
    let directory = fixture
        .bootc
        .parent()
        .unwrap()
        .join(format!("{name}-{}", now_seconds()));
    fs::create_dir(&directory).unwrap();
    let bootc = directory.join("bootc");
    fs::hard_link(&fixture.bootc, &bootc).unwrap();
    let state_path = directory.join("status.json");
    fs::write(directory.join("mode"), name).unwrap();
    let mut service = UpdateService::new(BusKind::Session);
    let inner = Arc::get_mut(&mut service.inner).unwrap();
    inner.bootc = bootc;
    inner.state_path = state_path;
    *inner.status.get_mut().unwrap() = UpdateStatus {
        phase: Phase::Downloading,
        ..UpdateStatus::default()
    };
    inner.busy.store(true, Ordering::SeqCst);
    (service.inner, directory)
}

const PARALLEL_TEST_REF: &str = "ghcr.io/whitecostume/aurora:beta-nvidia-580";
const LIST_PARALLEL_TEST_REF: &str =
    "image cmd list --format {{.Repository}}:{{.Tag}} ghcr.io/whitecostume/aurora:beta-nvidia-580";
const PULL_PARALLEL_TEST_REF: &str = "image cmd pull ghcr.io/whitecostume/aurora:beta-nvidia-580";

#[test]
fn release_download_seeds_only_the_selected_tag_and_reuses_it_on_the_next_run() {
    let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
    for (mode, expected) in [
        (
            "other-tag",
            vec![
                LIST_PARALLEL_TEST_REF,
                PULL_PARALLEL_TEST_REF,
                "upgrade --download-only",
            ],
        ),
        (
            "present",
            vec![LIST_PARALLEL_TEST_REF, "upgrade --download-only"],
        ),
    ] {
        let (inner, directory) = download_fixture(mode);
        inner.download_image(Some(&update), true).unwrap();
        let calls = fs::read_to_string(directory.join("calls")).unwrap();
        assert_eq!(calls.lines().collect::<Vec<_>>(), expected);
        assert_eq!(inner.status.lock().unwrap().progress, 0.8);
    }
}

#[test]
fn concurrent_layer_download_requires_both_an_opt_in_and_a_release_update() {
    let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
    for (mode, update, parallel, expected) in [
        (
            "disabled",
            Some(&update),
            false,
            "upgrade --download-only\n",
        ),
        ("unmanaged", None, true, "upgrade\n"),
    ] {
        let (inner, directory) = download_fixture(mode);
        inner.download_image(update, parallel).unwrap();
        assert_eq!(
            fs::read_to_string(directory.join("calls")).unwrap(),
            expected
        );
    }
}

#[test]
fn failed_storage_query_or_parallel_pull_does_not_upgrade() {
    let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
    for (mode, message, expected) in [
        (
            "list-fails",
            "cannot open storage",
            vec![LIST_PARALLEL_TEST_REF],
        ),
        (
            "pull-fails",
            "registry unavailable",
            vec![LIST_PARALLEL_TEST_REF, PULL_PARALLEL_TEST_REF],
        ),
    ] {
        let (inner, directory) = download_fixture(mode);
        let error = inner.download_image(Some(&update), true).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        let calls = fs::read_to_string(directory.join("calls")).unwrap();
        assert_eq!(calls.lines().collect::<Vec<_>>(), expected);
    }
}

#[test]
fn cancellation_stops_the_parallel_pull_and_prevents_staging() {
    for mode in ["block", "closed-pipes"] {
        let (inner, directory) = download_fixture(mode);
        let worker = Arc::clone(&inner);
        let thread = std::thread::spawn(move || {
            let update = ReleaseUpdate::from_reference(PARALLEL_TEST_REF).unwrap();
            worker.download_worker(Some(update), true);
        });
        let blocked = directory.join("blocked");
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !blocked.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(blocked.exists(), "{mode}: pull did not start");
        inner.cancel().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !thread.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(thread.is_finished(), "{mode}: cancelled pull did not exit");
        thread.join().unwrap();
        assert_eq!(inner.status.lock().unwrap().phase, Phase::Idle);
        assert!(!inner.busy.load(Ordering::SeqCst));
        let calls = fs::read_to_string(directory.join("calls")).unwrap();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            [LIST_PARALLEL_TEST_REF, PULL_PARALLEL_TEST_REF]
        );
    }
}

/// A verification without the pinned key must fail rather than trust
/// the image, and the error must name the missing file.
#[test]
fn a_missing_key_is_a_configuration_error() {
    // Initialize the shared scripts before this test forks: a child forked
    // while they are being written would hold the descriptor open and make
    // a concurrent exec fail with ETXTBSY.
    cosign_fixture();
    let check = SignatureCheck {
        image: "example.invalid/aurora:test".to_string(),
        key: PathBuf::from("/nonexistent/aurora-cosign.pub"),
        cosign: PathBuf::from("/bin/true"),
        insecure: false,
    };
    let error = check.run().unwrap_err().to_string();
    assert!(error.contains("no signature key"), "{error}");
}

/// A failing cosign must surface its own message, not a generic status.
#[test]
fn a_rejected_signature_reports_cosign_output() {
    let fixture = cosign_fixture();
    let check = SignatureCheck {
        image: "example.invalid/aurora:test".to_string(),
        key: fixture.key.clone(),
        cosign: fixture.reject.clone(),
        insecure: false,
    };
    let error = check.run().unwrap_err().to_string();
    assert!(error.contains("no matching signatures"), "{error}");
}

/// The success path is exactly "cosign exit 0".
#[test]
fn an_accepted_signature_is_ok() {
    let fixture = cosign_fixture();
    let check = SignatureCheck {
        image: "example.invalid/aurora:test".to_string(),
        key: fixture.key.clone(),
        cosign: fixture.accept.clone(),
        insecure: false,
    };
    check.run().unwrap();
}

/// A local test registry is reached over HTTP, so cosign needs its
/// explicit insecure flags; a normal release must not send them.
#[test]
fn insecure_registries_pass_the_cosign_flags() {
    let fixture = cosign_fixture();
    let mut check = SignatureCheck {
        image: "example.invalid/aurora:test".to_string(),
        key: fixture.key.clone(),
        cosign: fixture.record_args.clone(),
        insecure: true,
    };
    check.run_with_channel(Some("latest-nvidia-580")).unwrap();
    let args = fs::read_to_string(&fixture.args).unwrap();
    assert!(args.contains("--allow-http-registry"), "{args}");
    assert!(args.contains("--allow-insecure-registry"), "{args}");
    assert!(args.contains("org.aurora.update-channel=latest-nvidia-580"));
    assert!(args.contains("example.invalid/aurora:test"), "{args}");

    check.insecure = false;
    check.run().unwrap();
    let args = fs::read_to_string(&fixture.args).unwrap();
    assert!(!args.contains("--allow-http-registry"), "{args}");
    assert!(!args.contains("--allow-insecure-registry"), "{args}");
    assert!(!args.contains("org.aurora.update-channel="));
}

#[test]
fn missing_fields_load_with_defaults() {
    let parsed: UpdateStatus = serde_json::from_str("{\"phase\":\"failed\"}").unwrap();
    assert_eq!(parsed.phase, Phase::Failed);
    assert_eq!(parsed.progress, 0.0);
    assert!(parsed.current.is_none());
}

#[test]
fn the_bootc_check_contract_is_pinned_to_the_image_version() {
    use std::os::unix::process::ExitStatusExt;

    let output = |code: i32, stdout: &str, stderr: &str| std::process::Output {
        status: std::process::ExitStatus::from_raw(code << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    };
    // bootc 1.17.6 (the pinned image version) exits 0 for both outcomes.
    assert_eq!(
        check_verdict(&output(0, "Update available for: ghcr.io/x\n", "")),
        Some(true)
    );
    assert_eq!(
        check_verdict(&output(0, "No changes in: ghcr.io/x\n", "")),
        Some(false)
    );
    // Older bootc: the exit code alone carries the verdict.
    assert_eq!(check_verdict(&output(0, "", "")), Some(true));
    assert_eq!(check_verdict(&output(1, "", "")), Some(false));
    // 77 is EXIT_UNAVAILABLE (feature-gated subcommand), and a usage
    // error is a failure — neither may be read as "up to date".
    assert_eq!(check_verdict(&output(77, "", "")), None);
    assert_eq!(check_verdict(&output(2, "", "usage error")), None);

    assert_eq!(
        check_version(&output(
            0,
            "Update available for: ghcr.io/x\n  Version: v0.0.5-beta.12\n  Digest: sha256:abc\n",
            ""
        )),
        Some("v0.0.5-beta.12".to_string())
    );
    assert_eq!(
        check_version(&output(
            0,
            "Update available for: ghcr.io/x\n  Version: v0.0.5-beta.12 (2026-12-29T00:00:00Z)\n",
            ""
        )),
        Some("v0.0.5-beta.12".to_string())
    );
    assert_eq!(
        check_version(&output(
            0,
            "Update available for: ghcr.io/x\n  Version:   \n",
            ""
        )),
        None
    );
    assert_eq!(
        check_version(&output(0, "Update available for: ghcr.io/x\n", "")),
        None
    );
}
