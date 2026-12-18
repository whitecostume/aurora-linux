#!/usr/bin/env bash
# One private desktop and bus per check. A missing prerequisite is a failure.
set -euo pipefail
cd "$(dirname "$0")/.."
scene=${1:?security scene}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export AURORA_DEV_UNSIGNED=1 XDG_CONFIG_HOME="$tmp/config" AURORA_SESSION_FILE="$tmp/session"
export XDG_RUNTIME_DIR="$tmp/run" PATH="$HOME/.cargo/bin:/usr/bin:$PATH"
mkdir -m700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
# These fixtures write policies relative to their own temporary HOME.
case "$scene" in sandbox|policy-signature) unset XDG_CONFIG_HOME ;; esac
case "$scene" in
    sandbox|shell-restart|ime-restart)
        unset AURORA_APPD_NO_CGROUP
        export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$UID/bus"
        ln -s "/run/user/$UID/systemd" "$XDG_RUNTIME_DIR/systemd"
        systemctl --user show-environment >/dev/null
        export AURORA_TEST_USER_MANAGER=1
        runner=()
        ;;
    *)
        export AURORA_APPD_NO_CGROUP=1
        runner=(dbus-run-session --)
        ;;
esac
"${runner[@]}" bash "scripts/test-$scene.sh" 2>&1 | tee "$tmp/results"
if grep -Ei 'test skipped|assertions skipped|skipping the .*phase' "$tmp/results"; then
    echo "Incomplete security scene: $scene" >&2
    exit 1
fi
