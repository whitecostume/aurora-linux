#!/usr/bin/env bash
# Only the test executable is mounted into the throwaway Fedora filesystem.
set -euo pipefail
image=${AURORA_ACCOUNT_TEST_IMAGE:-localhost/aurora:latest}
podman image exists "$image"
test_binary=$(cargo test -p aurora-accountsd --test account_bus --no-run --message-format=json |
    python3 -c 'import json,sys
for line in sys.stdin:
    obj=json.loads(line)
    if obj.get("target",{}).get("name")=="account_bus" and obj.get("executable"):
        print(obj["executable"])')
test -x "$test_binary"
if [[ ${1:-} == --systemd ]]; then
    cargo build -p aurora-accountsd --bin aurora-accountsd
    guest=$(podman run --network=none --rm --systemd=always --detach --pull=never \
        --volume "$test_binary:/account-test:ro" \
        --volume "${CARGO_TARGET_DIR:-$PWD/target}/debug/aurora-accountsd:/usr/bin/aurora-accountsd:ro" \
        --volume "$PWD/resources/systemd/aurora-accountsd.service:/usr/lib/systemd/system/aurora-accountsd.service:ro" \
        --volume "$PWD/resources/dbus/org.aurora.Accounts1.conf:/usr/share/dbus-1/system.d/org.aurora.Accounts1.conf:ro" \
        --volume "$PWD/resources/polkit/org.aurora.accounts.policy:/usr/share/polkit-1/actions/org.aurora.accounts.policy:ro" \
        --entrypoint /usr/lib/systemd/systemd "$image" --unit=basic.target)
    trap 'podman stop -t 5 "$guest" >/dev/null' EXIT
    run_guest() { podman exec "$guest" "$@"; }
    for _ in {1..60}; do
        run_guest systemctl is-active --quiet basic.target && break
        sleep .25
    done
    run_guest mkdir -p /var/home
    run_guest systemctl start systemd-user-sessions.service systemd-logind.service dbus.service
    # The packaged polkit unit requires namespace capabilities not available
    # in a rootful Podman container. Keep its own service user and policy.
    run_guest systemd-run --unit=qa-polkit --uid=polkitd /usr/lib/polkit-1/polkitd
    run_guest systemctl start aurora-accountsd.service
    run_guest pkaction --action-id org.aurora.accounts.create --verbose
    if ! run_guest /account-test --ignored --exact system_account_sessions --nocapture; then
        run_guest loginctl list-sessions
        run_guest journalctl -u account-test-session -u systemd-logind -u aurora-accountsd --no-pager -n 22
        exit 1
    fi
    exit
fi
podman run --pull=never --network=none --rm --volume "$test_binary:/account-test:ro" \
    --entrypoint /usr/bin/dbus-run-session "$image" -- /usr/bin/bash -ec '
    test -e /run/.containerenv
    mkdir -p /var/home
    export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
    exec /account-test --ignored --exact fedora_account_service --nocapture'

