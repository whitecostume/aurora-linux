#!/usr/bin/env bash
# Deterministic server-side-decoration integration test.
#
# Boots the headless compositor, connects aurora-test-client (which requests
# xdg-decoration server-side), captures a frame, and asserts that the client
# actually negotiated DecorationMode::Server.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-ssd.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-ssd-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""
TEST_CONFIG="$(mktemp -d /tmp/aurora-ssd-config.XXXXXX)"
mkdir -p "$TEST_CONFIG/aurora"
# The SSD golden predates text scaling. Pin its typography independently
# of the user's saved settings and the current default.
printf '%s\n' '{"text_size":100}' >"$TEST_CONFIG/aurora/settings.json"

cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$CLIENT_LOG"
    rm -rf "$TEST_CONFIG"
}
trap cleanup EXIT

XDG_CONFIG_HOME="$TEST_CONFIG" RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4

set +e
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1
set -e

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "SSD test failed: no screenshot" >&2
    echo "--- compositor ---" >&2
    cat "$COMP_LOG" >&2
    echo "--- client ---" >&2
    cat "$CLIENT_LOG" >&2
    exit 1
fi

if ! grep -q "decoration=Server" "$CLIENT_LOG"; then
    echo "SSD test failed: server-side decoration was not negotiated" >&2
    echo "--- client ---" >&2
    cat "$CLIENT_LOG" >&2
    echo "--- compositor ---" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- client ---"
    cat "$CLIENT_LOG"
fi

echo "SSD test passed: $OUT"
