#!/usr/bin/env bash
# Trusted-capability gate: the shell may bind screencopy and data-control and
# exercise them end to end, while an ordinary client sees the data-control
# global hidden and has its screencopy and acrylic binds rejected with a
# protocol error. A second phase runs a compositor that treats every peer as
# sandboxed (--test-app-scope): even the signed shell then loses every trusted
# capability and the session IPC sockets.
set -euo pipefail
export AURORA_DEV_UNSIGNED=1
unset AURORA_TEST_SCREENSHOT_CLIENT

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client \
    -p aurora-settings -p aurora-notify

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-cap-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-capability-gate.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-cap-home.XXXXXX)"
SOCKET="wayland-capability-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
SCREEN_LOG="$(mktemp)"
CLIP_LOG="$(mktemp)"
DENY_LOG="$(mktemp)"
SCOPE_LOG="$(mktemp)"
SCOPE_SCREEN="$(mktemp)"
SCOPE_CLIP="$(mktemp)"
SCOPE_CONTROL="$(mktemp)"
SCOPE_NOTIFY="$(mktemp)"
SCOPE_SHELL="$(mktemp)"
COMP_PID=""
CLIENT_PID=""
SCOPE_PID=""

cleanup() {
    [[ -n "$SCOPE_PID" ]] && kill "$SCOPE_PID" 2>/dev/null || true
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$CLIENT_LOG" "$SCREEN_LOG" "$CLIP_LOG" "$DENY_LOG"
    rm -f "$SCOPE_LOG" "$SCOPE_SCREEN" "$SCOPE_CLIP" "$SCOPE_CONTROL" \
        "$SCOPE_NOTIFY" "$SCOPE_SHELL"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 200 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
# A same-UID client outside appd still needs a trusted executable.
python3 - "$RUNTIME_DIR/aurora-control.sock" "$HOME_DIR/denied.png" <<'PY'
import json, os, socket, sys
with socket.socket(socket.AF_UNIX) as s:
    s.settimeout(5)
    s.connect(sys.argv[1])
    s.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(s.makefile().readline())["ok"]
    s.sendall(json.dumps(dict(kind="screenshot", path=sys.argv[2])).encode() + b"\n")
    reply = json.loads(s.makefile().readline())
    assert not reply["ok"] and reply["error"] == "permission denied", reply
    assert not os.path.exists(sys.argv[2])
PY
WAYLAND_DISPLAY="$SOCKET" timeout 8s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1 &
CLIENT_PID=$!
sleep 0.8

set +e
WAYLAND_DISPLAY="$SOCKET" timeout 8s \
    "$CARGO_TARGET_DIR/debug/aurora-shell" --probe-screencopy --pixel 500,300 \
    >"$SCREEN_LOG" 2>&1
SCREEN_STATUS=$?
WAYLAND_DISPLAY="$SOCKET" timeout 8s \
    "$CARGO_TARGET_DIR/debug/aurora-shell" --probe-data-control \
    >"$CLIP_LOG" 2>&1
CLIP_STATUS=$?
WAYLAND_DISPLAY="$SOCKET" timeout 8s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --try-trusted \
    >"$DENY_LOG" 2>&1
DENY_STATUS=$?
set -e

wait "$COMP_PID" || true
COMP_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true
CLIENT_PID=""

if [[ "$SCREEN_STATUS" -ne 0 ]]; then
    echo "Capability gate test failed: screencopy probe exited $SCREEN_STATUS" >&2
    cat "$SCREEN_LOG" >&2
    tail -20 "$COMP_LOG" >&2
    exit 1
fi
if ! grep -q "screencopy ok" "$SCREEN_LOG"; then
    echo "Capability gate test failed: screencopy probe produced no capture" >&2
    cat "$SCREEN_LOG" >&2
    exit 1
fi
read -r sr sg sb <<<"$(sed -n 's/.*pixel=\([0-9]*\),\([0-9]*\),\([0-9]*\).*/\1 \2 \3/p' "$SCREEN_LOG" | head -1)"
if (( sb < 150 || sr > 140 || sg < 80 || sg > 200 )); then
    echo "Capability gate test failed: captured pixel is not the blue client ($sr,$sg,$sb)" >&2
    cat "$SCREEN_LOG" >&2
    exit 1
fi

if [[ "$CLIP_STATUS" -ne 0 ]] || ! grep -q "data-control ok bytes=aurora-clipboard" "$CLIP_LOG"; then
    echo "Capability gate test failed: clipboard did not round-trip" >&2
    cat "$CLIP_LOG" >&2
    tail -20 "$COMP_LOG" >&2
    exit 1
fi

if [[ "$DENY_STATUS" -ne 0 ]] \
    || ! grep -q "screencopy=rejected" "$DENY_LOG" \
    || ! grep -q "acrylic=rejected" "$DENY_LOG" \
    || ! grep -q "anim=rejected" "$DENY_LOG" \
    || ! grep -q "data-control=hidden" "$DENY_LOG" \
    || ! grep -q "session-lock=hidden" "$DENY_LOG"; then
    echo "Capability gate test failed: untrusted client was not denied" >&2
    cat "$DENY_LOG" >&2
    exit 1
fi
CLEAN_LOG=$(sed "s/\x1b\[[0-9;]*m//g" "$COMP_LOG")
if ! grep -q "rejecting screencopy manager bind from an untrusted client" <<<"$CLEAN_LOG"; then
    echo "Capability gate test failed: compositor logged no screencopy rejection" >&2
    grep -i "screencopy" <<<"$CLEAN_LOG" >&2 || true
    exit 1
fi
if ! grep -q "rejecting acrylic manager bind from an untrusted client" <<<"$CLEAN_LOG"; then
    echo "Capability gate test failed: compositor logged no acrylic rejection" >&2
    grep -i "acrylic" <<<"$CLEAN_LOG" >&2 || true
    exit 1
fi
if ! grep -q "rejecting surface animation manager bind from an untrusted client" <<<"$CLEAN_LOG"; then
    echo "Capability gate test failed: compositor logged no animation manager rejection" >&2
    grep -i "animation" <<<"$CLEAN_LOG" >&2 || true
    exit 1
fi

# --- cgroup-keyed identity -------------------------------------------------
# A signed trusted binary loses every trusted capability once it runs inside
# an appd/Flatpak scope. --test-app-scope forces that identity for every peer,
# which is how this is exercised on a host without a systemd user manager.
SCOPE_SOCKET="wayland-capability-scope-$$"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SCOPE_SOCKET" \
    --exit-after-frames 420 \
    --test-app-scope \
    >"$SCOPE_LOG" 2>&1 &
SCOPE_PID=$!
sleep 0.4

set +e
WAYLAND_DISPLAY="$SCOPE_SOCKET" timeout 8s \
    "$CARGO_TARGET_DIR/debug/aurora-shell" --probe-screencopy --pixel 500,300 \
    >"$SCOPE_SCREEN" 2>&1
SCOPE_SCREEN_STATUS=$?
WAYLAND_DISPLAY="$SCOPE_SOCKET" timeout 8s \
    "$CARGO_TARGET_DIR/debug/aurora-shell" --probe-data-control \
    >"$SCOPE_CLIP" 2>&1
SCOPE_CLIP_STATUS=$?
timeout 8s "$CARGO_TARGET_DIR/debug/aurora-settings" --apply-scale 1.5 \
    >"$SCOPE_CONTROL" 2>&1
SCOPE_CONTROL_STATUS=$?
timeout 8s "$CARGO_TARGET_DIR/debug/aurora-notify" --title sandboxed \
    >"$SCOPE_NOTIFY" 2>&1 || true
# A full shell UI is refused at the layer-shell gate before it can even reach
# the shell socket.
WAYLAND_DISPLAY="$SCOPE_SOCKET" timeout 3s \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$SCOPE_SHELL" 2>&1
set -e
wait "$SCOPE_PID" || true
SCOPE_PID=""
SCOPE_CLEAN=$(sed "s/\x1b\[[0-9;]*m//g" "$SCOPE_LOG")

if [[ "$SCOPE_SCREEN_STATUS" -eq 0 ]]; then
    echo "Capability gate test failed: screencopy allowed in an app scope" >&2
    cat "$SCOPE_SCREEN" >&2
    exit 1
fi
if [[ "$SCOPE_CLIP_STATUS" -eq 0 ]]; then
    echo "Capability gate test failed: data-control allowed in an app scope" >&2
    cat "$SCOPE_CLIP" >&2
    exit 1
fi
if [[ "$SCOPE_CONTROL_STATUS" -eq 0 ]]; then
    echo "Capability gate test failed: control socket accepted an app scope" >&2
    cat "$SCOPE_CONTROL" >&2
    exit 1
fi
if ! grep -q "wlr-layer-shell" "$SCOPE_SHELL"; then
    echo "Capability gate test failed: layer-shell was not hidden from the sandboxed shell" >&2
    cat "$SCOPE_SHELL" >&2
    exit 1
fi
for expected in \
    "refusing trusted capability to a sandboxed client" \
    "refusing a sandboxed client on the notify socket" \
    "refusing a sandboxed client on the control socket"; do
    if ! grep -q "$expected" <<<"$SCOPE_CLEAN"; then
        echo "Capability gate test failed: missing '$expected'" >&2
        grep -i "sandboxed\|refusing" <<<"$SCOPE_CLEAN" >&2 || true
        cat "$SCOPE_SCREEN" "$SCOPE_CLIP" "$SCOPE_CONTROL" >&2
        exit 1
    fi
done

echo "Capability gate test passed: $OUT (captured $sr,$sg,$sb; clipboard round-trip; untrusted denied; sandboxed trusted binary denied)"