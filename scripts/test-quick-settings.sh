#!/usr/bin/env bash
# Quick-settings sliders on real (fixture) device state.
#
#   bash scripts/test-quick-settings.sh
#
# The test host has no PipeWire and no panel, so the test supplies both: a fake
# `wpctl` that keeps a level in a file, and a sysfs-shaped backlight tree. That
# is enough to prove the wiring a headless host can prove:
#
#   1. levels   — the pane paints the device's actual level, not a nominal 50 %.
#   2. drag     — dragging a slider ends with the device at the dragged level,
#                 and the shell called the tool with that fraction.
#   3. media    — a volume media key reaches the shell, changes the level and
#                 raises the OSD.
#
# What it cannot prove: that a real laptop panel dims, or that WirePlumber
# accepts the fraction. Those need hardware and stay on the acceptance list.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-audio

LEVELS="${1:-out/frame-quick-levels.png}"
DRAG="${2:-out/frame-quick-drag.png}"
MEDIA="${3:-out/frame-quick-media.png}"
mkdir -p "$(dirname "$LEVELS")" "$(dirname "$DRAG")" "$(dirname "$MEDIA")"
rm -f "$LEVELS" "$DRAG" "$MEDIA"

TMP="$(mktemp -d /tmp/aurora-quick.XXXXXX)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_STATE_HOME="$TMP/home/.local/state"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_DATA_DIRS="$TMP/share"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications"
# The compositor's scripted drag targets the 100% slider geometry.
printf '{"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"

# The Dock's icons, so the capture is representative of the image.
DATA_ROOT="$TMP/assets"
if bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1; then
    export XDG_DATA_DIRS="$DATA_ROOT/usr/share:$XDG_DATA_DIRS"
fi

# A fake default sink at 40 %, and a 1200-step panel at 25 % (300/1200).
#
# `aurora-audio` executes this path directly, so the x bit matters. A checkout
# that lost file modes (Windows, a source archive) leaves the committed fixture
# as 644, and the shell would then silently paint "—" instead of querying —
# the test copies it and restores the bit rather than trusting the work tree.
cp "$ROOT/scripts/fixtures/fake-wpctl.sh" "$TMP/fake-wpctl.sh"
chmod +x "$TMP/fake-wpctl.sh"
export AURORA_WPCTL="$TMP/fake-wpctl.sh"
export AURORA_FAKE_WPCTL_LOG="$TMP/wpctl.log"
export AURORA_FAKE_WPCTL_STATE="$TMP/wpctl.state"
: >"$AURORA_FAKE_WPCTL_LOG"
printf '0.40 0\n' >"$AURORA_FAKE_WPCTL_STATE"
export AURORA_BACKLIGHT_ROOT="$TMP/backlight"
mkdir -p "$AURORA_BACKLIGHT_ROOT/intel_backlight"
printf '300\n' >"$AURORA_BACKLIGHT_ROOT/intel_backlight/brightness"
printf '1200\n' >"$AURORA_BACKLIGHT_ROOT/intel_backlight/max_brightness"

# The shell runs `aurora-power brightness`; point it at the built binary and
# let it print the call instead of touching logind. The dry run still exits
# non-zero-free, so the shell treats the write as done and records the level —
# which is what the drag assertion reads back.
export AURORA_POWER="$CARGO_TARGET_DIR/debug/aurora-power"
export AURORA_POWER_DRY_RUN=1

run_scene() {
    local out="$1" comp_flags="$2" shot="$3" exit_after="$4" log="$5"
    local socket="wayland-quick-$$-$RANDOM"
    : >"$log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$shot" \
        --exit-after-frames "$exit_after" \
        --no-xwayland \
        $comp_flags \
        >"$log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || { echo "no compositor socket" >&2; return 1; }

    AURORA_LAYOUT_DUMP=1 WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell-$(basename "$log")" 2>&1 &
    SHELL_PID=$!
    wait_for_log "$log" "new layer surface" || true

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
}

LEVELS_LOG="$TMP/levels.log"
DRAG_LOG="$TMP/drag.log"
MEDIA_LOG="$TMP/media.log"

run_scene "$LEVELS" "--test-smart-centre quick" 120 160 "$LEVELS_LOG"
run_scene "$DRAG" "--test-smart-centre quick --test-layout-log $TMP/shell-drag.log --test-layout-action 70:drag:quick.slider.volume:0.52->0.93" 140 180 "$DRAG_LOG"
# The drag scene's result is read *now*: the media scene below raises the same
# fake sink again, so reading the state file at the end would report the media
# key's level as the drag's.
DRAG_STATE="$(awk '{print $1}' "$AURORA_FAKE_WPCTL_STATE")"
DRAG_CALLS="$(grep -c "set-volume" "$AURORA_FAKE_WPCTL_LOG" || true)"
run_scene "$MEDIA" "--test-volume-key" 90 130 "$MEDIA_LOG"

fail() {
    echo "Quick-settings test failed: $1" >&2
    for log in "$LEVELS_LOG" "$DRAG_LOG" "$MEDIA_LOG"; do
        echo "--- $(basename "$log") ---" >&2
        grep -iE "slider|volume|brightness|smart centre" "$log" 2>/dev/null | tail -15 >&2 || true
    done
    echo "--- shell logs ---" >&2
    tail -25 "$TMP"/shell-* 2>/dev/null >&2 || true
    echo "--- fake wpctl log ---" >&2
    cat "$AURORA_FAKE_WPCTL_LOG" >&2 || true
    exit 1
}

for file in "$LEVELS" "$DRAG" "$MEDIA"; do
    [[ -s "$file" ]] || fail "missing screenshot: $file"
done

# --- scene 1: the pane shows the device's real levels ---------------------
grep -q "smart centre open tab=Quick" "$TMP/shell-levels.log" ||
    fail "the quick-settings pane did not open"
# The shell must have asked wpctl at least once; a pane painted from a hardcoded
# 50 % would never spawn it.
[[ -s "$AURORA_FAKE_WPCTL_LOG" ]] ||
    fail "the shell never queried the default sink"
grep -q "get-volume" "$AURORA_FAKE_WPCTL_LOG" ||
    fail "the shell never read the volume"

# The two readouts live at the right edge of the slider rows: the pane's right
# column, under the tiles. 40 % volume and 25 % brightness must both appear, so
# the crop has to contain two different two-digit numbers. Comparing it to a
# rendering of a fixed "50%" is not possible from pixels, so assert instead
# that the crop has ink (an unavailable slider writes "—" and less ink).
readout="$(convert "$LEVELS" -crop 40x70+1216+430 +repage -colorspace gray \
    -format '%[fx:mean]' info:)"
awk -v value="$readout" 'BEGIN { exit !(value > 0.02) }' ||
    fail "the slider readouts are blank (mean $readout)"

# --- scene 2: a drag moves the device ------------------------------------
grep -q "slider Volume grabbed" "$TMP/shell-drag.log" ||
    fail "the drag never started on the volume slider"
grep -q "volume set to" "$TMP/shell-drag.log" ||
    fail "the drag never committed a level"
grep -q "set-volume" "$AURORA_FAKE_WPCTL_LOG" ||
    fail "the drag never reached wpctl"
# The 402 px drawer is anchored to the right of the 1280 px output, so the
# shell sees surface-local x. Its track runs from local 41 to 349 (screen 919
# to 1227), and the drag to surface-local 328 (screen 1206) is 93 %. The shell
# rounds to the whole percent and wpctl gets a two-decimal fraction, so the
# stored value must be 0.93 — anything else means the pointer position never
# reached the device. `$DRAG_STATE` was captured right after the drag scene,
# before the media scene raised the same sink again.
case "$DRAG_STATE" in
    0.93) ;;
    *) fail "the drag stored $DRAG_STATE, expected 0.93 for a drag to x=1206" ;;
esac
# And it must not be the value the press alone produced (52 %): the motion
# events are the part the pointer filter used to swallow.
(( DRAG_CALLS >= 2 )) ||
    fail "the press committed but the drag did not update the level ($DRAG_CALLS set-volume calls)"
grep -q "set-volume @DEFAULT_AUDIO_SINK@ 0.52" "$AURORA_FAKE_WPCTL_LOG" ||
    fail "the press did not commit at 52 %"
grep -q "set-volume @DEFAULT_AUDIO_SINK@ 0.9" "$AURORA_FAKE_WPCTL_LOG" ||
    fail "no set-volume call near 93 %"

# --- scene 3: a media key reaches the shell and raises the OSD -----------
grep -q "media key VolumeUp" "$TMP/shell-media.log" ||
    fail "the volume key never reached the shell"
grep -q "osd shown" "$TMP/shell-media.log" ||
    fail "the volume key did not raise an OSD"
# The drag left the fake sink at 93 %, so one 5 % step writes 0.98. The state
# file persists across the scenes, which is the point: the media scene has to
# read the level the drag committed rather than a hardcoded 40 %.
grep -q "set-volume @DEFAULT_AUDIO_SINK@ 0.98" "$AURORA_FAKE_WPCTL_LOG" ||
    fail "the volume key did not write a level through wpctl"
# The OSD is bottom-centre: its accent bar must be lit there.
osd_sd="$(convert "$MEDIA" -crop 320x76+480+628 +repage -colorspace gray \
    -format '%[fx:standard_deviation]' info:)"
awk -v value="$osd_sd" 'BEGIN { exit !(value > 0.02) }' ||
    fail "the OSD area is blank (sd $osd_sd)"

echo "Quick-settings test passed: $LEVELS (real levels), $DRAG (drag wrote $DRAG_STATE)," \
    "$MEDIA (media key -> OSD)"
