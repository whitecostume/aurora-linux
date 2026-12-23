#!/usr/bin/env bash
# Live appearance-settings test: start with defaults, write settings.json while
# the compositor is running, then assert the theme, accent and reduce-motion
# flags actually took effect (without restarting anything).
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

# Isolate the settings file from the developer's real ~/.config.
HOME_DIR="$(mktemp -d /tmp/aurora-home.XXXXXX)"

OUT="${1:-out/frame-settings-live.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-settings-live-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""
CLIENT_PID=""

cleanup() {
    if [[ -n "$CLIENT_PID" ]]; then
        kill "$CLIENT_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$CLIENT_LOG"
    rm -rf "$HOME_DIR"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --test-place 130,150 \
    --screenshot "$OUT" \
    --screenshot-frame 180 \
    --exit-after-frames 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4

# Write the new appearance while the compositor is already running.
mkdir -p "$HOME_DIR/.config/aurora"
cat >"$HOME_DIR/.config/aurora/settings.json" <<'JSON'
{
  "dark": false,
  "accent": 2,
  "reduce_motion": true,
  "reduce_transparency": false
}
JSON

sleep 0.15
WAYLAND_DISPLAY="$SOCKET" timeout 10s \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1 &
CLIENT_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true
CLIENT_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Live settings test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$CLIENT_LOG" >&2
    exit 1
fi

if ! grep -q "appearance settings changed" "$COMP_LOG"; then
    echo "Live settings test failed: compositor did not reload settings" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if ! grep -q "reduce_motion.*true" "$COMP_LOG"; then
    echo "Live settings test failed: reduce_motion did not reach the compositor" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if ! grep -q "mapped window.*reduce_motion.*true" "$COMP_LOG"; then
    echo "Live settings test failed: window was not mapped with reduce_motion" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# Light theme wallpaper: a near-white background with a subtle tint.
read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{5,5}.r)] %[fx:int(255*p{5,5}.g)] %[fx:int(255*p{5,5}.b)]' info:)"
if (( r < 180 || g < 180 || b < 180 )); then
    echo "Live settings test failed: background $r,$g,$b is not the light theme" >&2
    exit 1
fi

# The light focus ring is a 1 px strip of 35% mint over the desktop shadow.
# Sample its middle away from the corners, using the same colour separation
# as the titlebar scene for the composited pixel.
read -r ring_r ring_g ring_b <<<"$(convert "$OUT" -format '%[fx:int(255*p{400,149}.r)] %[fx:int(255*p{400,149}.g)] %[fx:int(255*p{400,149}.b)]' info:)"
if (( ring_g <= ring_r + 20 || ring_g <= ring_b + 10 )); then
    echo "Live settings test failed: focus ring $ring_r,$ring_g,$ring_b is not mint" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- client ---"
    cat "$CLIENT_LOG"
fi

echo "Live settings test passed: $OUT (bg=$r,$g,$b focus=$ring_r,$ring_g,$ring_b)"
