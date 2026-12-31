use super::*;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

fn host() -> Value {
    json!({"spec":{"bootOrder":"default"},"status":{"rollbackQueued":false,"staged":null,
        "booted":{"image":{"version":"v3"},"ostree":{"checksum":"new"}},
        "rollback":{"ostree":{"checksum":"previous"}},
        "otherDeployments":[{"pinned":true}]}})
}

#[test]
fn retention_exempts_only_pins_and_other_systems() {
    let mut h = host();
    h["status"]["booted"]["ostree"]["stateroot"] = json!("aurora");
    h["status"]["otherDeployments"] = json!([
        {"pinned":true,"ostree":{"stateroot":"aurora"}},
        {"pinned":false,"ostree":{"stateroot":"other"}}
    ]);
    check_retention(&h).unwrap();
    h["status"]["otherDeployments"][0]["pinned"] = json!(false);
    assert!(check_retention(&h).is_err());
}

#[test]
fn only_a_confirmed_upgrade_records_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("status");
    let marker = dir.path().join("update-cleanup.pending");
    let mut status = UpdateStatus {
        phase: Phase::Rebooting,
        staged: Some("v4".into()),
        ..Default::default()
    };
    record_target(&path, &status, &host());
    assert!(!marker.exists());
    status.staged = Some("v3".into());
    for (field, value) in [
        ("staged", json!({})),
        ("rollbackQueued", json!(true)),
        ("rollback", Value::Null),
        ("readOnly", json!(true)),
    ] {
        let mut h = host();
        h["status"][field] = value;
        record_target(&path, &status, &h);
        assert!(!marker.exists());
    }
    record_target(&path, &status, &host());
    assert_eq!(fs::read_to_string(marker).unwrap(), "new previous");
}

#[test]
fn collector_checks_pair_and_version_and_propagates_failure() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("bootc");
    let log = dir.path().join("bootc.calls");
    let mock = |version: &str, code: u8| {
        fs::write(
            &exe,
            format!(
                r#"#!/bin/sh
case "$*" in
"status --json") echo '{}' ;;
--version) echo 'bootc {version}' ;;
"internals cleanup") echo cleanup >> "$0.calls"; exit {code} ;;
*) exit 99 ;;
esac
"#,
                host()
            ),
        )
        .unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    };

    mock("1.17.6", 0);
    assert!(collect(&exe, "old previous").is_err());
    mock("unknown", 0);
    assert!(collect(&exe, "new previous").is_err());
    assert!(!log.exists());
    mock("1.17.6", 1);
    assert!(collect(&exe, "new previous").is_err());
    mock("1.17.6", 0);
    collect(&exe, "new previous").unwrap();
    assert_eq!(fs::read_to_string(log).unwrap(), "cleanup\ncleanup\n");
}
