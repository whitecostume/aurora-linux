#!/usr/bin/env bash
# Launcher keyboard test: open with a click, close with Escape.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-launcher-keyboard.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-launcher-kbd-$$"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$SHELL_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-click 45,98 \
    --test-escape \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4

WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Launcher keyboard test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "launcher open" "$SHELL_LOG"; then
    echo "Launcher keyboard test failed: launcher did not open" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "launcher closed" "$SHELL_LOG"; then
    echo "Launcher keyboard test failed: Escape did not close the launcher" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- shell ---"
    cat "$SHELL_LOG"
fi

echo "Launcher keyboard test passed: $OUT"