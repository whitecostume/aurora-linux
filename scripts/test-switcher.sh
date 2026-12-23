#!/usr/bin/env bash
# Drive the compositor's actual Alt+Tab path at the Studio and smaller desktop sizes.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

TMP="$(mktemp -d /tmp/aurora-switcher.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime"
export XDG_CONFIG_HOME="$TMP/config"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" out
PIDS=()
cleanup() {
    if ((${#PIDS[@]})); then kill "${PIDS[@]}" 2>/dev/null || true; fi
    rm -rf "$TMP"
}
trap cleanup EXIT
bash scripts/install-assets.sh --destdir "$TMP/assets" --only icons >/dev/null
export XDG_DATA_DIRS="$TMP/assets/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export XDG_DATA_HOME="$TMP/data"
export XDG_STATE_HOME="$TMP/state"
mkdir -p "$XDG_DATA_HOME/aurora"
ln -s "$PWD/resources/assets/wallpapers" "$XDG_DATA_HOME/aurora/backgrounds"

run_scene() {
    local name="$1" settings="$2" size="${3:-1440x900}" output screen
    output="out/frame-switcher-$name.png"
    screen="wayland-switcher-$name"
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    rm -f "$output" "$AURORA_SESSION_FILE"
    local -a fixture_env=()
    [[ "$name" == minimized ]] && fixture_env+=(AURORA_TEST_SWITCHER_MINIMIZED=1)
    env "${fixture_env[@]}" RUST_LOG=aurora_comp=info,smithay=error "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless --no-xwayland --size "$size" --socket "$screen" \
        --screenshot "$output" --screenshot-frame 136 --exit-after-frames 145 --test-switcher \
        >"$TMP/comp.log" 2>&1 &
    local comp=$!
    PIDS+=("$comp")
    for _ in {1..80}; do
        [[ -S "$XDG_RUNTIME_DIR/$screen" ]] && break
        sleep 0.025
    done
    WAYLAND_DISPLAY="$screen" timeout 20s "$CARGO_TARGET_DIR/debug/aurora-shell" \
        >"$TMP/shell.log" 2>&1 &
    local shell=$!
    PIDS+=("$shell")
    local color app
    local -a client_pids=() client_args=()
    for color in E04040 285DEC; do
        if [[ "$color" == E04040 ]]; then app=org.aurora.Files; else app=org.aurora.Terminal; fi
        client_args=()
        [[ "$name" == fullscreen && "$color" == 285DEC ]] && client_args+=(--fullscreen)
        WAYLAND_DISPLAY="$screen" timeout 35s "$CARGO_TARGET_DIR/debug/aurora-test-client" \
            --app-id "$app" --color "$color" "${client_args[@]}" >"$TMP/client-$color.log" 2>&1 &
        PIDS+=("$!")
        client_pids+=("$!")
        sleep 0.15
    done
    if ! wait "$comp"; then cat "$TMP/comp.log" >&2; return 1; fi
    kill "$shell" "${client_pids[@]}" 2>/dev/null || true
    wait "$shell" "${client_pids[@]}" 2>/dev/null || true
    [[ -s "$output" ]] || { cat "$TMP/comp.log" >&2; return 1; }
    python3 - "$TMP/comp.log" "$output" "$name" "$size" <<'PY'
from pathlib import Path
import re
import subprocess
import sys

log = Path(sys.argv[1]).read_text()
log = re.sub(r"\x1b\[[0-9;]*m", "", log)
selected = re.findall(r"Alt\+Tab selection.*?selected=(\d+)", log)
activated = re.findall(r"Alt\+Tab activated window.*?id=(\d+)", log)
assert len(selected) == 5, log
assert selected[0] != selected[1] and selected[0] == selected[2], selected
assert selected[1] == selected[3] == selected[4], selected
assert activated == [selected[2]], activated
if sys.argv[3] == "minimized":
    assert re.search(rf"restoring window.*?id={activated[0]}\b", log), log
if sys.argv[3] == "fullscreen":
    assert re.search(r"toggling fullscreen.*?fullscreen=false", log), log

raw = subprocess.check_output(["convert", sys.argv[2], "-depth", "8", "rgb:-"])
width, height = map(int, sys.argv[4].split("x"))
assert len(raw) == width * height * 3
# .switcher is 438×239, centered. Two live client buffers must appear in its
# 180×102 previews, in different slots, rather than as label-only tiles.
def dominant(left):
    pixels = [raw[(y * width + x) * 3 : (y * width + x) * 3 + 3]
              for y in range(height // 2 - 42, height // 2 + 23) for x in range(left + 20, left + 160)]
    red = sum(r > 160 and r > 2 * g and r > 2 * b for r, g, b in pixels)
    blue = sum(b > 160 and b > 2 * r and b > 1.5 * g for r, g, b in pixels)
    return "red" if red > 1800 else "blue" if blue > 1800 else (red, blue)

previews = (dominant(width // 2 - 192), dominant(width // 2 + 12))
assert set(previews) == {"red", "blue"}, previews
PY
    echo "Alt+Tab scene passed: $output"
}

run_scene dark '{"dark":true,"accent":2}'
run_scene light '{"dark":false,"accent":2}'
run_scene blue '{"accent":0}'
run_scene violet '{"accent":1}'
run_scene amber '{"accent":3}'
run_scene reduced-motion '{"reduce_motion":true}'
run_scene reduced-transparency '{"reduce_transparency":true}'
run_scene minimized '{"reduce_motion":true}'
run_scene fullscreen '{"reduce_motion":true}'
run_scene small '{"dark":true,"accent":2}' 1280x800
