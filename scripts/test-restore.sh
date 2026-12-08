#!/usr/bin/env bash
# Restore test: minimize via the SSD button, then click the taskbar button.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-restore.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-restore-$$"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
COMP_PID=""
SHELL_PID=""
CLIENT_PID=""

cleanup() {
    if [[ -n "$CLIENT_PID" ]]; then
        kill "$CLIENT_PID" 2>/dev/null || true
    fi
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$SHELL_LOG"
}
trap cleanup EXIT

NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --size 1440x900 \
    --screenshot "$OUT" \
    --screenshot-frame 165 \
    --exit-after-frames 240 \
    --test-maximize --test-click-frame 72 --test-click 1346,48 --test-click 300,720 \
    --test-click 1380,48 \
    --test-restore \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

sleep 0.2
WAYLAND_DISPLAY="$SOCKET" timeout 10s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    --app-id org.aurora.Files >/dev/null 2>&1 &
CLIENT_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true

if [[ ! -s "$OUT" ]]; then
    echo "Restore test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "minimizing window" "$COMP_LOG" || ! grep -q "restoring window" "$COMP_LOG" ||
    ! grep -q 'toggling maximize.*maximize=false' "$COMP_LOG"; then
    echo "Restore test failed: minimize/restore not both observed" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- shell ---"
    cat "$SHELL_LOG"
fi

echo "Restore test passed: $OUT"
