#!/usr/bin/env bash
# Clipboard portal: a RemoteDesktop session requests clipboard access, owns
# the selection (the transfer is fed to a data-control reader), and reads a
# selection installed by another trusted data-control client.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-portal -p aurora-shell \
    -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-clip-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

HOME_DIR="$(mktemp -d /tmp/aurora-clip-home.XXXXXX)"
SOCKET="wayland-clip-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
PORTAL_LOG="$(mktemp)"
TEST_LOG="$(mktemp)"
COMP_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$CLIENT_LOG" "$PORTAL_LOG" "$TEST_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --exit-after-frames 1800 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" timeout 40s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1 &
CLIENT_PID=$!
sleep 0.8

cat >"$HOME_DIR/session.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_PORTAL_AUTO_APPROVE=1
"$PORTAL" >"$PORTAL_LOG" 2>&1 &
portal_pid=$!
# Wait for the portal to unmount its private document filesystem.
trap 'kill "$portal_pid" 2>/dev/null || true; wait "$portal_pid" || true' EXIT
for _ in $(seq 1 200); do
    gdbus introspect --session \
        --dest org.freedesktop.impl.portal.desktop.aurora \
        --object-path /org/freedesktop/portal/desktop >/dev/null 2>&1 && break
    sleep 0.02
done
python3 "$HELPER" >"$TEST_LOG" 2>&1
SCRIPT

if ! env PORTAL="$CARGO_TARGET_DIR/debug/aurora-portal" \
    HELPER="$ROOT/scripts/portal-clipboard.py" \
    AURORA_SHELL="$CARGO_TARGET_DIR/debug/aurora-shell" \
    WAYLAND_DISPLAY="$SOCKET" \
    PORTAL_LOG="$PORTAL_LOG" TEST_LOG="$TEST_LOG" \
    dbus-run-session -- bash "$HOME_DIR/session.sh"; then
    echo "Clipboard portal test failed: session failed" >&2
    cat "$TEST_LOG" "$PORTAL_LOG" >&2
    tail -20 "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "clipboard transfer ok" "$TEST_LOG"; then
    echo "Clipboard portal test failed: no transfer" >&2
    cat "$TEST_LOG" >&2
    exit 1
fi
if ! grep -q "clipboard read ok" "$TEST_LOG"; then
    echo "Clipboard portal test failed: no SelectionRead" >&2
    cat "$TEST_LOG" >&2
    exit 1
fi
if ! grep -q "data-control read bytes=hello from the aurora clipboard" \
    "$TEST_LOG"; then
    echo "Clipboard portal test failed: the reader did not get the payload" >&2
    cat "$TEST_LOG" >&2
    exit 1
fi

echo "Clipboard portal test passed: transfer and SelectionRead via data-control"