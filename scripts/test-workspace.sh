#!/usr/bin/env bash
# Workspace test: click the second workspace chip in the top ribbon, verify the
# compositor switch and the empty desktop on workspace 1.
#
# The click point was `470,760` — the old 600×64 bottom panel's second dot,
# which the P1 ribbon split deleted. The chips now live at the top left:
# `chrome::ribbon_layout` puts them at x = 12, 41, 70, 99, each 26 px wide and
# 20 px tall at y = 6, so (54, 16) is inside the second one.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-workspace.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-workspace-$$"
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

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-click 54,16 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

sleep 0.2
WAYLAND_DISPLAY="$SOCKET" timeout 10s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >/dev/null 2>&1 &
CLIENT_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true

if [[ ! -s "$OUT" ]]; then
    echo "Workspace test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "switching workspace" "$COMP_LOG"; then
    echo "Workspace test failed: compositor did not switch" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi

# The design's motion table gives the wallpaper a 30 px parallax against the
# full-width content slide. The compositor logs the offset it would apply at
# the end of the switch, which is the number `workspace_parallax` produces and
# the same one both render paths use; `gesture_tests` pins the ramp.
STRIPPED="$(sed -E 's/\x1b\[[0-9;]*m//g' "$COMP_LOG")"
grep -q "parallax=-30" <<<"$STRIPPED" || {
    echo "Workspace test failed: the switch did not log a 30 px wallpaper parallax" >&2
    grep "switching workspace" <<<"$STRIPPED" >&2 || true
    exit 1
}

if ! grep -q "workspace=1" "$SHELL_LOG"; then
    echo "Workspace test failed: shell did not receive workspace=1" >&2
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

echo "Workspace test passed: $OUT (switch, shell snapshot, 30 px parallax)"