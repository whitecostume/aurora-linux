#!/usr/bin/env bash
# Frame skipping: an idle desktop must not draw, and a client that maps must.
#
# Two scenes:
#   1. no clients, 2 s     -> only the initial frame is drawn, CPU stays low
#   2. shell maps, 2 s     -> the panel is drawn (and stays mapped)
#
# Screenshot-based recipes deliberately disable skipping, so this is the only
# test that exercises the idle path.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell

if ! command -v jq >/dev/null 2>&1; then
    echo "frame-skip test needs jq (install it with scripts/setup-dev.sh)" >&2
    exit 1
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-skip-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"
IDLE="$OUT_DIR/frame-skip-idle.json"
LOADED="$OUT_DIR/frame-skip-loaded.json"
HOME_DIR="$(mktemp -d /tmp/aurora-skip-home.XXXXXX)"

COMP_PID=""
SHELL_PID=""
cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
    return 0
}
trap cleanup EXIT

COMP="$CARGO_TARGET_DIR/debug/aurora-comp"
SHELL="$CARGO_TARGET_DIR/debug/aurora-shell"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe MESA_LOADER_DRIVER_OVERRIDE=llvmpipe

# ---- idle: no clients, only the initial wallpaper frame -------------------
SOCKET="wayland-skip-idle-$$"
rm -f "$IDLE"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$COMP" --backend headless \
    --socket "$SOCKET" \
    --no-xwayland \
    --exit-after-ms 2000 \
    --perf-report "$IDLE" \
    --perf-warmup-frames 10 \
    >"$OUT_DIR/frame-skip-idle.log" 2>&1 &
COMP_PID=$!
if ! wait "$COMP_PID"; then
    echo "Frame-skip test failed: the idle compositor exited with an error" >&2
    tail -20 "$OUT_DIR/frame-skip-idle.log" >&2
    exit 1
fi
COMP_PID=""

drawn="$(jq -r '.total_frames' "$IDLE")"
idle_drawn="$drawn"
cpu="$(jq -r '.cpu_percent' "$IDLE")"
(( drawn <= 2 )) || {
    echo "Frame-skip test failed: the idle desktop drew $drawn frames (expected 1)" >&2
    exit 1
}
awk -v value="$cpu" -v limit=10 'BEGIN { exit !(value <= limit) }' || {
    echo "Frame-skip test failed: idle CPU ${cpu}% > 10%" >&2
    exit 1
}

# ---- loaded: the shell maps, so the panel must be drawn -------------------
SOCKET="wayland-skip-loaded-$$"
rm -f "$LOADED"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$COMP" --backend headless \
    --socket "$SOCKET" \
    --no-xwayland \
    --exit-after-ms 2000 \
    --perf-report "$LOADED" \
    --perf-warmup-frames 10 \
    >"$OUT_DIR/frame-skip-loaded.log" 2>&1 &
COMP_PID=$!
sleep 0.4
env -u XDG_CONFIG_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY="$SOCKET" \
    "$SHELL" >"$OUT_DIR/frame-skip-shell.log" 2>&1 &
SHELL_PID=$!
if ! wait "$COMP_PID"; then
    echo "Frame-skip test failed: the loaded compositor exited with an error" >&2
    tail -20 "$OUT_DIR/frame-skip-loaded.log" >&2
    exit 1
fi
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

grep -q "new layer surface" "$OUT_DIR/frame-skip-loaded.log" || {
    echo "Frame-skip test failed: the shell panel did not map" >&2
    exit 1
}
drawn="$(jq -r '.total_frames' "$LOADED")"
(( drawn >= 2 )) || {
    echo "Frame-skip test failed: a mapped panel drew only $drawn frames" >&2
    exit 1
}

echo "Frame-skip test passed: the idle desktop drew $idle_drawn frame(s); the mapped panel drew $drawn frames."