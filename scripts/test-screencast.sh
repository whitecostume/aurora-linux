#!/usr/bin/env bash
# ScreenCast portal: the backend starts the trusted producer, advertises a
# PipeWire node, and the real xdg-desktop-portal frontend hands the app a
# PipeWire remote fd.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v pipewire >/dev/null 2>&1 || ! command -v pw-cli >/dev/null 2>&1; then
    echo "ScreenCast test skipped: the pipewire daemon or pw-cli is missing"
    exit 0
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-picker \
    -p aurora-test-client -p aurora-screencast

# A private runtime dir keeps the test PipeWire away from a real session.
RUNTIME_DIR="$(mktemp -d /tmp/aurora-screencast-test.XXXXXX)"
chmod 700 "$RUNTIME_DIR"
export XDG_RUNTIME_DIR="$RUNTIME_DIR"

HOME_DIR="$(mktemp -d /tmp/aurora-screencast-home.XXXXXX)"
PORTAL_DIR="$(mktemp -d /tmp/aurora-screencast-portals.XXXXXX)"
cp "$ROOT/resources/portals/aurora.portal" "$PORTAL_DIR/"
SOCKET="wayland-screencast-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
PORTAL_LOG="$(mktemp)"
PW_LOG="$(mktemp)"
XDP_LOG="$(mktemp)"
FRONT_LOG="$(mktemp)"
NODE_LOG="$(mktemp)"
COMP_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    fusermount -u "$RUNTIME_DIR/aurora/doc" 2>/dev/null || true
    rm -rf "$HOME_DIR" "$PORTAL_DIR" "$RUNTIME_DIR" 2>/dev/null || true
    rm -f "$COMP_LOG" "$CLIENT_LOG" "$PORTAL_LOG" "$PW_LOG" "$XDP_LOG" \
        "$FRONT_LOG" "$NODE_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --exit-after-frames 2400 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" timeout 50s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1 &
CLIENT_PID=$!
sleep 0.8

cat >"$HOME_DIR/session.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_PORTAL_AUTO_APPROVE=1
export XDG_DESKTOP_PORTAL_DIR="$PORTAL_DIR"
export XDG_CURRENT_DESKTOP=Aurora

pipewire >"$PW_LOG" 2>&1 &
pw_pid=$!
trap 'kill "$pw_pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 200); do
    [[ -S "$XDG_RUNTIME_DIR/pipewire-0" ]] && break
    sleep 0.02
done
test -S "$XDG_RUNTIME_DIR/pipewire-0"
"$PORTAL" >"$PORTAL_LOG" 2>&1 &
portal_pid=$!
trap 'kill "$portal_pid" "$pw_pid" 2>/dev/null || true' EXIT
gdbus wait --session --timeout 10 org.freedesktop.impl.portal.desktop.aurora
/usr/libexec/xdg-desktop-portal >"$XDP_LOG" 2>&1 &
xdp_pid=$!
trap 'kill "$portal_pid" "$xdp_pid" "$pw_pid" 2>/dev/null || true' EXIT

# Wait without activating a second frontend on this private bus.
gdbus wait --session --timeout 10 org.freedesktop.portal.Desktop
python3 "$HELPER" >"$FRONT_LOG" 2>&1
python3 "$HELPER" --network-displays >>"$FRONT_LOG" 2>&1
pw-cli ls Node >"$NODE_LOG" 2>&1 || true
SCRIPT

if ! env PORTAL="$CARGO_TARGET_DIR/debug/aurora-portal" \
    HELPER="$ROOT/scripts/portal-screencast.py" \
    PORTAL_DIR="$PORTAL_DIR" PORTAL_LOG="$PORTAL_LOG" \
    PW_LOG="$PW_LOG" XDP_LOG="$XDP_LOG" FRONT_LOG="$FRONT_LOG" \
    NODE_LOG="$NODE_LOG" WAYLAND_DISPLAY="$SOCKET" \
    dbus-run-session -- bash "$HOME_DIR/session.sh"; then
    echo "ScreenCast test failed: frontend session failed" >&2
    cat "$FRONT_LOG" "$PORTAL_LOG" "$XDP_LOG" "$PW_LOG" >&2
    tail -20 "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "^node-id [0-9]\+ size [0-9]\+x[0-9]\+$" "$FRONT_LOG"; then
    echo "ScreenCast test failed: Start returned no stream" >&2
    cat "$FRONT_LOG" >&2
    exit 1
fi
if ! grep -q "^pipewire-remote ok$" "$FRONT_LOG"; then
    echo "ScreenCast test failed: OpenPipeWireRemote failed" >&2
    cat "$FRONT_LOG" >&2
    exit 1
fi
if ! grep -q "^pipewire node ok$" "$FRONT_LOG"; then
    echo "ScreenCast test failed: the PipeWire node is missing" >&2
    cat "$FRONT_LOG" "$NODE_LOG" >&2
    exit 1
fi
grep -q '^network-displays source options ok$' "$FRONT_LOG"

# The same consent card is shown for screen sharing; click Allow, then Deny.
run_consent() {
    local click="$1"
    local expected="$2"
    local log="$3"
    local socket="wayland-screencast-consent-$$-$RANDOM"
    local comp_pid picker_status
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}"         env -u XDG_CONFIG_HOME HOME="$HOME_DIR"         "$CARGO_TARGET_DIR/debug/aurora-comp"         --backend headless         --socket "$socket"         --exit-after-frames 150         --test-click "$click"         >"$log" 2>&1 &
    comp_pid=$!
    sleep 0.4
    set +e
    WAYLAND_DISPLAY="$socket" timeout 6s         "$CARGO_TARGET_DIR/debug/aurora-picker"         --confirm-screencast --app org.example.Screen >/dev/null 2>&1
    picker_status=$?
    set -e
    wait "$comp_pid" 2>/dev/null || true
    if [[ "$picker_status" -ne "$expected" ]]; then
        echo "ScreenCast test failed: consent $click gave $picker_status,"             "expected $expected" >&2
        cat "$log" >&2
        return 1
    fi
}
run_consent "199,607" 0 "$COMP_LOG"
run_consent "368,607" 1 "$COMP_LOG"

echo "ScreenCast test passed: stream node, PipeWire remote fd, frontend and consent"
