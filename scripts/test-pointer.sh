#!/usr/bin/env bash
# End-to-end pointer test: the compositor injects a synthetic click, the test
# client must receive BTN_LEFT and repaint with its pressed colour.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-pointer.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-pointer-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""

cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$CLIENT_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-click 400,300 \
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
    echo "Pointer test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "pointer press button=272" "$CLIENT_LOG"; then
    echo "Pointer test failed: client did not receive BTN_LEFT" >&2
    echo "--- client ---" >&2
    cat "$CLIENT_LOG" >&2
    echo "--- compositor ---" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "injecting test pointer move" "$COMP_LOG"; then
    echo "Pointer test failed: compositor did not inject the move" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

echo "Pointer test passed: $OUT"