#!/usr/bin/env bash
# Multi-output: the compositor must build a desktop from more than one
# advertised output, place a ribbon and Dock on every output, and honour a
# fractional output scale for both the framebuffer and the protocol.
#
# Scene 1: 1280x800 + 640x480 to the right -> a 1920x800 desktop with the
#          panel and a window inside the primary output.
# Scene 2: 640x400 at scale 1.5 -> a 960x600 framebuffer and
#          wp_fractional_scale_v1 reports 1.5.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

DUAL_OUT="${1:-out/frame-multi-output.png}"
SCALED_OUT="${2:-out/frame-output-scale.png}"
mkdir -p "$(dirname "$DUAL_OUT")" "$(dirname "$SCALED_OUT")"
rm -f "$DUAL_OUT" "$SCALED_OUT"

COMP_PID=""
SHELL_PID=""
CLIENT_PID=""
COMP_LOG=""
SHELL_LOG=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    [[ -n "$COMP_LOG" ]] && rm -f "$COMP_LOG"
    [[ -n "$SHELL_LOG" ]] && rm -f "$SHELL_LOG"
    return 0
}
trap cleanup EXIT

# Scene 1: two outputs, panel and a test window.
SOCKET="wayland-multi-$$-$RANDOM"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error},aurora_comp::planes=trace" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$DUAL_OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 200 \
    --size 1280x800 \
    --output "640x480+1280+0" \
    --no-xwayland \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

# Wait for the socket rather than sleeping a fixed time: the shell now creates
# one ribbon per output before the window can map, so a 0.4 s sleep was racy
# and the client failed to connect at all. This is the same class of bug the
# status file records for test-perf.sh.
wait_for_socket "$SOCKET" || {
    echo "Multi-output test failed: the compositor never created its socket" >&2
    cat "$COMP_LOG" >&2
    exit 1
}
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!
# The window needs the shell's work area to be published before it maps at a
# sane position; both ribbons are created in the same output batch.
wait_for_log "$SHELL_LOG" "ribbon created for output 1" || true
WAYLAND_DISPLAY="$SOCKET" timeout 10s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 >/dev/null 2>&1 &
CLIENT_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true
CLIENT_PID=""

if [[ ! -s "$DUAL_OUT" ]]; then
    echo "Multi-output test failed: no screenshot at $DUAL_OUT" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
# Each connector must also build its own stack before capture.
for output in 0 1; do
    grep -q "output elements ready output=$output " "$COMP_LOG" || {
        echo "Missing element stack for output $output" >&2
        exit 1
    }
done
# Smithay's own wl_output log is at info level and filtered.
if ! grep -q "registered output" "$COMP_LOG"; then
    echo "Multi-output test failed: the second output was not registered" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if ! grep -q "mapped window" "$COMP_LOG"; then
    echo "Multi-output test failed: the test window never mapped" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if ! grep -q "linux-dmabuf advertised" "$COMP_LOG"; then
    echo "Multi-output test failed: linux-dmabuf was not advertised" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

dims="$(identify -format '%wx%h' "$DUAL_OUT")"
[[ "$dims" == "1920x800" ]] || {
    echo "Multi-output test failed: expected a 1920x800 desktop, got $dims" >&2
    exit 1
}

# The .c-topbar is 32 px tall and the first .ws-chip starts at x=12.
# The active chip's 4 px dot sits at (20,16) on each output. An empty
# secondary ribbon has no app title, so its text contrast need not match
# the primary's or exceed the wallpaper's variance.
pixel() {
    convert "$DUAL_OUT" -crop "1x1+$1+$2" +repage -depth 8 \
        -format "%[pixel:p{0,0}]" info:
}
accent="$(pixel 20 16)"
for origin in 0 1280; do
    [[ "$(pixel "$((origin + 20))" 16)" == "$accent" \
        && "$(pixel "$((origin + 49))" 16)" != "$accent" \
        && "$(pixel "$((origin + 60))" 31)" != "$(pixel "$((origin + 60))" 32)" ]] || {
        echo "Multi-output test failed: ribbon or active workspace chip is missing at x=$origin" >&2
        exit 1
    }
done

# The .dock starts at (14,76); the orb's painted gradient distinguishes it
# from the wallpaper immediately to the right of the 62 px pill.
blue_channel() {
    convert "$DUAL_OUT" -crop "1x1+$1+92" +repage -format "%[fx:p{0,0}.b]" info:
}
for origin in 0 1280; do
    orb="$(blue_channel "$((origin + 29))")"
    outside="$(blue_channel "$((origin + 78))")"
    awk -v a="$orb" -v b="$outside" 'BEGIN { exit !(a > 0.9 && a > b + 0.2) }' || {
        echo "Multi-output test failed: no Dock on the output at x=$origin" \
            "(orb blue $orb, outside blue $outside)" >&2
        exit 1
    }
done

# The window must sit inside the primary output and never touch the second.
#
# A histogram over "bluish" pixels is not a valid test: the Studio wallpaper is
# a blue aurora, so a big crop of it counts tens of thousands of blue pixels
# and the assertion fires even when no window is on the second output. The
# window is a checkerboard, so the discriminator is *variance*, not hue: a
# window-sized crop of wallpaper is a smooth gradient, a crop of the client is
# a hard two-tone checker.
texture() {
    # Standard deviation of a 200x150 crop; the checker's is far above the
    # wallpaper gradient's.
    convert "$DUAL_OUT" -crop "200x150+$1+$2" +repage -colorspace gray \
        -format "%[fx:standard_deviation]" info:
}
# The window lands at a cascading default near the top left of the primary.
primary_texture="$(texture 200 200)"
secondary_texture="$(texture 1480 200)"
awk -v a="$primary_texture" -v b="$secondary_texture" 'BEGIN { exit !(a > b * 2) }' || {
    echo "Multi-output test failed: the window is not on the primary output" \
        "(primary texture $primary_texture, secondary $secondary_texture)" >&2
    exit 1
}
# Nothing textured may appear on the second output.
awk -v b="$secondary_texture" 'BEGIN { exit !(b < 0.10) }' || {
    echo "Multi-output test failed: the window spilled onto the second output" \
        "(texture $secondary_texture)" >&2
    exit 1
}

rm -f "$COMP_LOG" "$SHELL_LOG"
COMP_LOG=""
SHELL_LOG=""

# Scene 2: a single 640x400 logical output at scale 1.5 must produce a
# 960x600 framebuffer, and a client binding wp_fractional_scale_v1 must see
# exactly 1.5.
SCALED_LOG="$(mktemp)"
SCALED_SOCKET="wayland-scale-$$-$RANDOM"
"$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SCALED_SOCKET" \
    --screenshot "$SCALED_OUT" \
    --screenshot-frame 90 \
    --exit-after-frames 130 \
    --size 640x400 \
    --output-scale 1.5 \
    --no-xwayland \
    >"$SCALED_LOG" 2>&1 &
COMP_PID=$!
sleep 0.4
if ! PROBE_OUT="$(env "WAYLAND_DISPLAY=$SCALED_SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --probe-protocols 2>&1)"; then
    echo "Multi-output test failed: scaling protocol probe failed" >&2
    echo "$PROBE_OUT" >&2
    cat "$SCALED_LOG" >&2
    exit 1
fi
wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$SCALED_OUT" ]]; then
    echo "Multi-output test failed: no screenshot at $SCALED_OUT" >&2
    cat "$SCALED_LOG" >&2
    exit 1
fi
dims="$(identify -format '%wx%h' "$SCALED_OUT")"
[[ "$dims" == "960x600" ]] || {
    echo "Multi-output test failed: expected a 960x600 framebuffer at scale 1.5, got $dims" >&2
    cat "$SCALED_LOG" >&2
    exit 1
}
grep -q "fractional-scale=1.5" <<<"$PROBE_OUT" || {
    echo "Multi-output test failed: the compositor sent the wrong fractional scale" >&2
    echo "$PROBE_OUT" >&2
    exit 1
}
grep -q "viewporter=present" <<<"$PROBE_OUT" || {
    echo "Multi-output test failed: wp_viewporter is missing" >&2
    echo "$PROBE_OUT" >&2
    exit 1
}
rm -f "$SCALED_LOG"

echo "Multi-output test passed: $DUAL_OUT (1920x800 desktop, a ribbon on both" \
    "outputs, the Dock on the primary only, a window on the primary)" \
    "and $SCALED_OUT (960x600 at scale 1.5, fractional-scale=1.5)"
