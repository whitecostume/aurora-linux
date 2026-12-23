#!/usr/bin/env bash
# Acrylic test: with a 32 px checkerboard wallpaper, the shell panel must blur
# the cells behind it while the wallpaper outside the panel keeps its contrast.
#
# The compositor draws the blur behind the layer surface; the shell only paints
# a translucent tint on top. This exercises the custom protocol, the per-layer
# backdrop sampling and the layered rounded-rect composite in one frame.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-acrylic-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-acrylic.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-acrylic-home.XXXXXX)"
SOCKET="wayland-acrylic-$$"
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
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$SHELL_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 180 \
    --exit-after-frames 360 \
    --test-mica-checker \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Acrylic test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi
if grep -qi "acrylic backdrop failed\|could not compile acrylic shader" "$COMP_LOG"; then
    echo "Acrylic test failed: the backdrop pipeline fell back" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

pixel() {
    local x="$1" y="$2"
    convert "$OUT" -format "%[fx:int(255*p{$x,$y}.r)] %[fx:int(255*p{$x,$y}.g)] %[fx:int(255*p{$x,$y}.b)]" info:
}

# The default output is 1280x800. The redesigned Dock pill spans x=14..76,
# from y=76. Sample two adjacent 32 px checker cells vertically at x=20.
# The centre column at x=52 contains app icons, which are not blurred.
read -r ar ag ab <<<"$(pixel 20 300)"
read -r br bg bb <<<"$(pixel 20 332)"
ACRYLIC_DIFF=$(( (ar - br) * (ar - br) + (ag - bg) * (ag - bg) + (ab - bb) * (ab - bb) ))

# The same two cells outside the pill are raw wallpaper.
read -r wr wg wb <<<"$(pixel 100 300)"
read -r xr xg xb <<<"$(pixel 100 332)"
WALLPAPER_DIFF=$(( (wr - xr) * (wr - xr) + (wg - xg) * (wg - xg) + (wb - xb) * (wb - xb) ))

if (( WALLPAPER_DIFF < 20000 )); then
    echo "Acrylic test failed: wallpaper is not the checkerboard ($wr,$wg,$wb vs $xr,$xg,$xb)" >&2
    exit 1
fi
# Blurring a cell boundary pulls the two samples together; the tint keeps the
# panel dark. A translucent panel without a backdrop blur stays at raw
# wallpaper contrast, so this fails when the protocol or the chain is broken.
if (( ACRYLIC_DIFF > 400 )); then
    echo "Acrylic test failed: panel backdrop is not blurred ($ar,$ag,$ab vs $br,$bg,$bb, diff=$ACRYLIC_DIFF)" >&2
    exit 1
fi
if (( ar < 12 )); then
    echo "Acrylic test failed: panel is transparent instead of tinted ($ar,$ag,$ab)" >&2
    exit 1
fi
if (( ar > 140 )); then
    echo "Acrylic test failed: panel backdrop is too bright for the dark tint ($ar,$ag,$ab)" >&2
    exit 1
fi

echo "Acrylic test passed: $OUT (wallpaper_diff=$WALLPAPER_DIFF panel_diff=$ACRYLIC_DIFF rgb=$ar,$ag,$ab)"