#!/usr/bin/env bash
# Compare both feature sets and the beta benchmark opt-out.
set -euo pipefail
unset AURORA_PERF_OSD
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
tmp="$(mktemp -d /tmp/aurora-perf-osd.XXXXXX)"
out="$PWD/out/perf-osd"
comp= client=
cleanup() {
    for pid in "$client" "$comp"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    rm -rf -- "$tmp"
}
trap cleanup EXIT
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks
stage_scene_binaries "$tmp/stable" aurora-comp
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-lock -p aurora-shell -p aurora-test-client \
    --features aurora-common/development-image
stage_scene_binaries "$tmp/beta" aurora-comp aurora-lock aurora-shell aurora-test-client
export XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_LOCK_DEV_PASSWORD=demo
export RUST_LOG=aurora_comp=info,aurora_comp::perf_osd=debug
mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/aurora" "$out"
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
ln -s "$tmp/assets/usr/share/backgrounds/aurora" "$XDG_DATA_HOME/aurora/backgrounds"
export XDG_DATA_DIRS="$tmp/assets/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

scene() {
    local name="$1" build="$2" settings="$3"
    shift 3
    export XDG_RUNTIME_DIR="$tmp/$name-run" WAYLAND_DISPLAY="wayland-$name"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
    echo "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    local args=(--backend headless --socket "$WAYLAND_DISPLAY" --size 1440x900 --no-xwayland --exit-after-ms 20000)
    if [[ "$name" != idle* ]]; then
        args+=(--screenshot "$out/$name.png" --screenshot-frame 95)
    fi
    "$tmp/$build/aurora-comp" "${args[@]}" "$@" >"$out/$name.log" 2>&1 &
    comp=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    wait_for_log "$out/$name.log" 'headless first frame rendered' 150
    case "$name" in
        fullscreen)
            "$tmp/beta/aurora-test-client" --fullscreen --color 1FC97A >"$out/client.log" 2>&1 &
            client=$! ;;
        desktop*)
            "$tmp/beta/aurora-shell" >"$out/$name-shell.log" 2>&1 &
            client=$!
            wait_for_log "$out/$name.log" 'new layer surface.*"aurora-dock".*trusted.*true' 70 ;;
        idle*)
            "$tmp/beta/aurora-comp" --perf-sample-ms 3200 >"$out/$name.json"
            jq -e '.frames == 0 and .beta' "$out/$name.json" >/dev/null
            if [[ "$name" == idle ]]; then
                jq -e '.perf_osd == true' "$out/$name.json" >/dev/null
                grep -q 'FPS 0"' "$out/$name.log"
            else
                jq -e '.perf_osd == false' "$out/$name.json" >/dev/null
                ! grep -q 'beta performance OSD' "$out/$name.log" || exit 1
            fi
            kill "$comp"
            wait "$comp" || true
            comp=
            return ;;
    esac
    wait "$comp"
    comp=
    if [[ -n "$client" ]]; then
        kill "$client" 2>/dev/null || true
        wait "$client" || true
        client=
    fi
    grep -q 'screenshot written' "$out/$name.log"
}

scene stable stable '{"dark":true}'
AURORA_PERF_OSD=0 scene disabled beta '{"dark":true}'
AURORA_PERF_OSD=0 scene idle-disabled beta '{"dark":true}'
compare -metric AE "$out/stable.png" "$out/disabled.png" null: 2>"$out/disabled-diff.txt"
scene dark beta '{"dark":true}'
scene desktop-dark beta '{"dark":true,"accent":0}'
scene desktop-light beta '{"dark":false,"accent":1}'
scene desktop-motion beta '{"dark":true,"accent":2,"reduce_motion":true}'
scene desktop-solid beta '{"dark":false,"accent":3,"reduce_transparency":true}'
scene fullscreen beta '{"dark":true,"reduce_motion":true}' --test-click 100,850 --test-click 700,420
grep -q 'toggling fullscreen' "$out/fullscreen.log"
[[ $(grep -c 'pointer press button=272' "$out/client.log") == 2 ]]
scene lock beta '{"dark":true}' --test-lock --screenshot-on-lock --output 1440x900+1440+128
grep -q 'session lock confirmed' "$out/lock.log"
scene blank beta '{"dark":true}' --test-lock --test-idle 660
grep -q 'session lock confirmed' "$out/blank.log"
scene idle beta '{"dark":true}'

cd "$out"
# The only difference to a stable build must be a single .osd on the
# primary output, 14 px from the left and 26 px from the bottom.
[[ $(identify -format '%wx%h' stable.png) == 1440x900 ]]
box="$(convert stable.png dark.png -compose difference -composite -format '%@' info:)"
[[ "$box" =~ ^([0-9]+)x44\+14\+830$ ]]
(( BASH_REMATCH[1] > 190 && BASH_REMATCH[1] < 310 ))
if grep -q 'beta performance OSD' stable.log || grep -q 'GPU ' dark.log; then
    exit 1
fi
[[ $(identify -format '%wx%h' lock.png) == 2880x1028 ]]
[[ $(convert blank.png -format '%[fx:maxima]' info:) == 0 ]]
python3 - "$box" <<'PY'
import subprocess
import sys
box = sys.argv[1]
width = int(box.split("x")[0])
for name in ["dark", "desktop-dark", "desktop-light", "desktop-motion", "desktop-solid", "fullscreen", "lock"]:
    pixels = subprocess.check_output(["convert", name + ".png", "-crop", box, "+repage",
                                      "-colorspace", "Gray", "-depth", "8", "gray:-"])
    # Three separate text runs on a single centred line, with no clipping.
    bg = pixels[10 * width + 13]
    light = name in ("desktop-light", "desktop-solid")
    assert (bg > 160 if light else bg < 80), (name, bg)
    ink = [(x,y) for x in range(12, width-12) for y in range(4,40)
           if abs(pixels[y * width + x] - bg) > 42]
    assert ink and min(y for x,y in ink) >= 13 and max(y for x,y in ink) <= 31, name
    for lo, hi in [(14, 49), (76, 103), (126, 195)]:
        assert sum(lo <= x < hi for x,y in ink) > 20, (name, lo)
print("Beta performance OSD passed", box)
PY
