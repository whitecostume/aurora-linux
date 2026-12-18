#!/usr/bin/env bash
# Frame skipping: an idle desktop must not draw, and a client that maps must.
#
# Two live samples after the initial frame:
#   1. no clients, 2 s     -> no further frames are drawn, CPU stays low
#   2. shell maps, 3 s     -> the panel is drawn during the sample
#
# Screenshot-based recipes deliberately disable skipping, so this is the only
# test that exercises the idle path.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-test-client

if ! command -v jq >/dev/null 2>&1; then
    echo "frame-skip test needs jq (install it with scripts/setup-dev.sh)" >&2
    exit 1
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"
IDLE="$OUT_DIR/live-idle.json"
LOADED="$OUT_DIR/live-loaded.json"
COMP_LOG="$OUT_DIR/frame-skip-compositor.log"
SHELL_LOG="$OUT_DIR/frame-skip-shell.log"
SCENE_DIR="$(mktemp -d /tmp/aurora-skip-test.XXXXXX)"
export XDG_RUNTIME_DIR="$SCENE_DIR/run"
export XDG_CONFIG_HOME="$SCENE_DIR/config"
export AURORA_SESSION_FILE="$SCENE_DIR/session.json"

COMP_PID=""
SHELL_PID=""
SAMPLE_PID=""
cleanup() {
    local pid
    for pid in "$SAMPLE_PID" "$SHELL_PID" "$COMP_PID"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true
    done
    for pid in "$SAMPLE_PID" "$SHELL_PID" "$COMP_PID"; do
        [[ -z "$pid" ]] || wait "$pid" 2>/dev/null || true
    done
    rm -rf -- "$SCENE_DIR"
}
trap cleanup EXIT
fail() {
    echo "Frame-skip test failed: $1" >&2
    for file in "$COMP_LOG" "$SHELL_LOG" "$IDLE" "$LOADED"; do
        if [[ -s "$file" ]]; then
            tail -20 "$file" >&2
        fi
    done
    exit 1
}
mkdir -m 0700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora"
stage_scene_binaries "$SCENE_DIR/bin" aurora-comp aurora-shell

COMP="$SCENE_DIR/bin/aurora-comp"
SHELL="$SCENE_DIR/bin/aurora-shell"
export HOME="$SCENE_DIR"
unset WAYLAND_SOCKET
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe MESA_LOADER_DRIVER_OVERRIDE=llvmpipe

SOCKET="wayland-skip-$$"
rm -f "$IDLE" "$LOADED" "$SHELL_LOG"
RUST_LOG="${RUST_LOG:-smithay=error},aurora_comp=info,aurora_comp::live_perf=debug" \
    "$COMP" --backend headless --socket "$SOCKET" --no-xwayland >"$COMP_LOG" 2>&1 &
COMP_PID=$!

# The sockets are bound before EGL and the initial wallpaper draw. On a cold
# runner their presence does not mean the compositor can answer requests yet.
wait_for_log "$COMP_LOG" "headless first frame rendered" 200 ||
    fail "the compositor did not render its first frame"

# A live sample must finish even when frame skipping suppresses every draw.
"$COMP" --perf-sample-ms 2000 >"$IDLE" || fail "the idle sample request failed"
jq -e '.backend == "headless" and (.renderer | contains("llvmpipe"))
    and .frames == 0 and .wall_seconds >= 2 and (.layout_changed | not)
    and .outputs[0].width > 0 and .render_ms.p99 == 0
    and (.cpu_percent | numbers <= 10)' "$IDLE" >/dev/null ||
    fail "the idle sample must report zero frames and at most 10% CPU"

# Wait until the compositor has started the second sample before mapping the
# shell, so its first frame cannot escape the observation window.
"$COMP" --perf-sample-ms 3000 >"$LOADED" &
SAMPLE_PID=$!
wait_for_log "$COMP_LOG" "live performance sample started for 3000 ms" ||
    fail "the compositor did not start the loaded sample"
WAYLAND_DISPLAY="$SOCKET" \
    "$SHELL" >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!
wait "$SAMPLE_PID" || fail "the loaded sample request failed"
SAMPLE_PID=""
grep -q "new layer surface" "$COMP_LOG" || fail "the shell panel did not map"
jq -e '.frames >= 1 and .wall_seconds >= 3 and .render_ms.p99 > 0 and .render_ms.p99 >= .render_ms.p95' \
    "$LOADED" >/dev/null || fail "mapping the shell must draw at least one frame"

# Exercise real requests and the ordering of the two feedback events.
WAYLAND_DISPLAY="$SOCKET" timeout 6 "$CARGO_TARGET_DIR/debug/aurora-test-client" --probe-timing \
    >"$OUT_DIR/frame-timing.log" 2>&1 || fail "timed surface did not present twice"
grep -q 'timing probe passed' "$OUT_DIR/frame-timing.log" || fail "missing timing feedback"

drawn="$(jq -er '.frames | numbers' "$LOADED")"
echo "Frame-skip test passed: the idle desktop drew no frames after startup; the shell produced $drawn frame(s)."
