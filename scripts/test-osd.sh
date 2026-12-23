#!/usr/bin/env bash
# OSD and quick-settings test.
#
# Scene 1: an `aurora-notify --kind volume --value 65` message must render a
#          centred level bar (not a notification toast, and not in the toast
#          corner where notifications live).
# Scene 2: `--test-control-centre` (Super+A) opens the smart centre on its
#          quick-settings pane.
# Scene 3: every power action maps to the exact logind call.
#
# The toast stack itself is covered by `scripts/test-toast-stack.sh`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-notify -p aurora-power

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OSD_OUT="${1:-out/frame-osd.png}"
CONTROL_OUT="${2:-out/frame-control-centre.png}"
mkdir -p "$(dirname "$OSD_OUT")" "$(dirname "$CONTROL_OUT")"
rm -f "$OSD_OUT" "$CONTROL_OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-osd-home.XXXXXX)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
}
trap cleanup EXIT

start_compositor() {
    local out="$1" extra="$2" frame="$3"
    COMP_LOG="$HOME_DIR/comp.log"
    SHELL_LOG="$HOME_DIR/shell.log"
    SOCKET="wayland-osd-$$-$RANDOM"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$SOCKET" \
        --screenshot "$out" \
        --screenshot-frame "$frame" \
        --exit-after-frames "$((frame + 90))" \
        $extra \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!
    sleep 0.4
    WAYLAND_DISPLAY="$SOCKET" env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" \
        >"$SHELL_LOG" 2>&1 &
    SHELL_PID=$!
    sleep 0.5
}

stop() {
    wait "$COMP_PID" 2>/dev/null || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
}

fail() {
    echo "OSD test failed: $1" >&2
    echo "--- compositor ---" >&2
    cat "$COMP_LOG" >&2 || true
    echo "--- shell ---" >&2
    cat "$SHELL_LOG" >&2 || true
    exit 1
}

# --- Scene 1: volume OSD -------------------------------------------------
# start_compositor sleeps 0.9s (~54 frames at 60fps). The OSD lives 4s, so
# frame 110 (~1.8s in, about 0.9s after the message) is safely inside it and
# leaves time for the layer configure round-trip.
for size in 1280x800 1440x900; do
    shot="$OSD_OUT"
    if [[ "$size" == 1440x900 ]]; then shot="${OSD_OUT%.png}-wide.png"; fi
    rm -f "$shot"
    width=${size%x*}
    height=${size#*x}
    start_compositor "$shot" "--size $size" 110
    "$CARGO_TARGET_DIR/debug/aurora-notify" --kind volume --value 65
    stop
    [[ "$(identify -format '%wx%h' "$shot")" == "$size" ]] || fail "wrong OSD size for $shot"
    grep -q "osd shown" "$SHELL_LOG" || fail "the shell never showed an OSD"
    grep -q "notification shown" "$SHELL_LOG" && fail "an OSD was rendered as a toast"

    # The level bar: 244 px wide at surface-x 56, 8 px tall at surface-y 44. The
    # OSD surface is 320x76 anchored bottom with a 96 px margin on a 1280x800
    # output, so it sits at (480, 628) and the bar row is y = 675.
    #
    # The assertion is deliberately colour-agnostic. It used to count "accent-blue"
    # pixels, which silently stopped matching when P0 moved the accent to mint; the
    # discriminator that actually holds is saturation — the accent is a saturated
    # colour, the unfilled track is grey — so any of the four accents passes.
    BAR_ROW="$(convert "$shot" -crop "244x1+$(((width - 320) / 2 + 56))+$((height - 96 - 76 + 47))" +repage txt:- |
        awk -F'[(,)]' 'NR > 1 {
            r = $2 + 0; g = $3 + 0; b = $4 + 0;
            hi = r; if (g > hi) hi = g; if (b > hi) hi = b;
            lo = r; if (g < lo) lo = g; if (b < lo) lo = b;
            if (hi - lo > 60 && hi > 120) { count += 1; last = NR - 2 }
        } END { print count + 0, last + 0 }')"

    read -r filled_px filled_end <<<"$BAR_ROW"
    (( filled_px > 100 )) ||
        fail "no saturated level bar in the OSD (only $filled_px coloured pixels)"

    # 65% of 244 px is 159. A bar stuck at 0 or 100 is as wrong as a missing one,
    # so the fill has to land near the value the message carried.
    if (( filled_end < 145 || filled_end > 175 )); then
        fail "the level bar fills to x=$filled_end, expected ~159 for 65%"
    fi
    toast_pixels="$(convert "$shot" -crop "336x90+$((width - 356))+$((height - 100))" +repage -format %c histogram:info:- \
        | awk -F'[(,)]' '{ if ($2+0 > 200 && $3+0 > 200 && $4+0 > 200) total += $1+0 }
            END { print total + 0 }')"
    (( toast_pixels < 30 )) || fail "an OSD leaked into the toast corner"
done

# --- Scene 2: quick settings --------------------------------------------
# Super+A should open the quick-settings pane in the smart centre.
start_compositor "$CONTROL_OUT" "--test-control-centre" 110
stop
[[ -s "$CONTROL_OUT" ]] || fail "missing quick-settings screenshot"
grep -q "smart centre open tab=Quick" "$SHELL_LOG" ||
    fail "Super+A did not open the quick-settings pane"

# The drawer occupies the right 402 px of a 1280 px output: x = 878..1280.
# The crop covers the six tiles, which are painted on every host — the sliders
# below them read "—" when there is no sink or backlight, so asserting on the
# whole pane would fail on a host that is behaving correctly.
quick_sd="$(convert "$CONTROL_OUT" -crop 370x120+894+96 +repage -colorspace gray \
    -format '%[fx:standard_deviation]' info:)"
awk -v value="$quick_sd" 'BEGIN { exit !(value > 0.04) }' ||
    fail "the quick-settings tiles look empty (sd $quick_sd)"

# The pane's right edge is the drawer body; 60 px further left is the veil over
# the wallpaper. They must differ, or the drawer did not open where it claims.
drawer_mean="$(convert "$CONTROL_OUT" -crop 40x200+1000+300 +repage -format '%[fx:mean]' info:)"
veil_mean="$(convert "$CONTROL_OUT" -crop 40x200+780+300 +repage -format '%[fx:mean]' info:)"
[[ "$drawer_mean" != "$veil_mean" ]] ||
    fail "the quick-settings pane and the veil are the same surface ($drawer_mean)"

# --- Scene 3: the exact logind call behind each power action ---------------
power_dry="$(env AURORA_POWER_DRY_RUN=1 "$CARGO_TARGET_DIR/debug/aurora-power" restart)"
[[ "$power_dry" == \
    "org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager.Reboot(true)" ]] || {
    echo "OSD test failed: unexpected restart call: $power_dry" >&2
    exit 1
}
for pair in "sleep:Suspend" "poweroff:PowerOff"; do
    action="${pair%%:*}"
    method="${pair##*:}"
    call="$("$CARGO_TARGET_DIR/debug/aurora-power" --dry-run "$action")"
    [[ "$call" == *".$method(true)" ]] || {
        echo "OSD test failed: $action did not call $method: $call" >&2
        exit 1
    }
done
if "$CARGO_TARGET_DIR/debug/aurora-power" --dry-run hibernate >/dev/null 2>&1; then
    echo "OSD test failed: hibernate is not part of the 1.0 power menu" >&2
    exit 1
fi

echo "OSD test passed: $OSD_OUT and $shot (level bar $filled_px px to $filled_end), $CONTROL_OUT (quick pane sd=$quick_sd) and the logind calls"
