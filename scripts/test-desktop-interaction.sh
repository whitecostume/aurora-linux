#!/usr/bin/env bash
# Real Files pointer gestures and the running Dock menu at the Studio size.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-files -p aurora-portal -p aurora-open -p aurora-app-installer
tmp=$(mktemp -d /tmp/aurora-desktop-interaction.XXXXXX)
out="$PWD/out/desktop-interaction"
export XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data" XDG_DATA_DIRS="$tmp/share"
export XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state" WAYLAND_DISPLAY=aurora-interaction
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications" "$tmp/list"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 20 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
cp resources/applications/aurora-files.desktop "$XDG_DATA_DIRS/applications/"
python3 scripts/make-test-appimage.py "$tmp/list/A.AppImage"
touch "$tmp/list/B.aurora-unknown" "$tmp/list/C.aurora-unknown"
settings() {
    # The selection fixture uses Studio's 37 px rows. The maximize
    # assertion below targets the visible-Dock work area at (88,32).
    printf '{"text_size":100,"hide_dock_on_maximize":false,"dock_pins":["org.aurora.Files"],"language":"zh-CN","dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$@" > "$XDG_CONFIG_HOME/aurora/settings.json"
}
settings true 2 true false
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --socket "$WAYLAND_DISPLAY" \
    --test-place 130,150 > "$tmp/comp.log" 2>&1 & pids+=("$!")
for _ in {1..100}; do [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || break; sleep .03; done
"$bin/aurora-shell" > "$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-portal" > "$tmp/portal.log" 2>&1 & pids+=("$!")
AURORA_LAYOUT_DUMP=1 AURORA_FILES_START="$tmp/list" "$bin/aurora-files" >> "$tmp/files.log" 2>&1 &
files=$!; pids+=("$files")

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/selection"
app=org.aurora.TestClient
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .03
done
[[ $(call CreateSession "$object/request/scene/one" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/scene/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/scene/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]

px=0 py=0
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
button() { call NotifyPointerButton "$session" '{}' "$1" "$2" >/dev/null; }
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
click() { move "$1" "$2"; button "${3:-272}" 1; button "${3:-272}" 0; }
capture() {
    sleep .16
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json
import socket
import sys
with socket.socket(socket.AF_UNIX) as control:
    control.settimeout(5)
    control.connect(sys.argv[1])
    control.sendall(json.dumps(dict(kind='screenshot', path=sys.argv[2])).encode() + b'\n')
    reply = json.loads(control.makefile().readline())
    assert reply['ok'], reply
PY
    [[ $(identify -format '%wx%h' "$out/$1.png") == 1440x900 ]]
}
source scripts/lib-wait.sh
wait_for_log "$tmp/comp.log" "test hook: placed window"
wait_for_log "$tmp/files.log" "files-layout .*row=37"
rows() {
    for row in "$@"; do grep -q "name=files.selected .*y=$row " "$tmp/files.log"; done
}
# `.files-head` ends at surface y=69. The first three .frow baselines
# are 37 px apart, and the window's content starts at (131,185).
click 460 268
wait_for_log "$tmp/files.log" "name=files.selected .*y=69 "
sleep .55
rows 69
! grep -q 'state=confirm' "$tmp/files.log"
key 29 1; click 460 342; key 29 0  # Ctrl adds a non-adjacent row.
capture ctrl-selection
rows 69 143
! grep -q 'name=files.selected .*y=106 ' "$tmp/files.log"
: > "$tmp/files.log"
click 460 268
key 42 1; click 460 342; key 42 0 # Shift extends through the middle row.
capture shift-selection
rows 69 106 143
: > "$tmp/files.log"
move 312 400; button 272 1; move 526 258
capture marquee-dark
rows 69 106 143
button 272 0

# No registered MIME handler opens the existing Files dialog. Escape returns
# to the listing. Only the following genuine double-click opens the installer.
move 460 342; button 272 1; button 272 0; button 272 1; button 272 0
wait_for_log "$tmp/files.log" "name=files.no-handler"
capture no-handler
grep -q 'name=files.no-handler .*w=420 h=130' "$tmp/files.log"
click 671 481
move 460 268; button 272 1; button 272 0; button 272 1; button 272 0
for _ in {1..100}; do grep -q 'state=confirm' "$tmp/files.log" && break; sleep .04; done
grep -q 'state=confirm' "$tmp/files.log"
key 1 1; key 1 0

# Dock menu reuses the delivery's (5px, 28px) insets and rows, with an
# extra 28px row when the window is running. Settings are reloaded live.
for variant in dark light mint blue violet amber reduce-motion reduce-transparency; do
    case "$variant" in
        light) settings false 2 false false ;;
        blue) settings true 0 false false ;;
        violet) settings true 1 false false ;;
        amber) settings true 3 false false ;;
        reduce-motion) settings true 2 true false ;;
        reduce-transparency) settings true 2 false true ;;
        *) settings true 2 false false ;;
    esac
    sleep .28
    move 312 400; button 272 1; move 526 258
    capture "marquee-$variant"
    button 272 0
    click 45 164 273
    move 120 237
    capture "dock-$variant"
    if [[ "$variant" != reduce-transparency ]]; then key 1 1; key 1 0; fi
done
click 120 237
timeout 6 tail --pid="$files" -f /dev/null
code=0; wait "$files" || code=$?
[[ "$code" == 137 ]]
grep -q 'ForceClose { ids: \[1\] }' "$tmp/comp.log"
# The prototype's fullscreen exit restores the previous rectangle. The
# desktop reference puts the ribbon in rows 0–31 and the work area at (88,32).
AURORA_FILES_START="$tmp/list" "$bin/aurora-files" > "$tmp/fullscreen-files.log" 2>&1 &
pids+=("$!")
geometry() {
    python3 - "$AURORA_SESSION_FILE" <<'PY'
import json
import sys

windows = json.load(open(sys.argv[1]))["windows"]
window = next(window for window in windows if window["app_id"] == "org.aurora.Files")
print(*(window[key] for key in ("x", "y", "width", "height", "maximized")))
PY
}
leave_fullscreen() { key 87 1; key 87 0; }
sleep 1
click 400 255
sleep .6
before=$(geometry)
read -r left top width _ _ <<<"$before"
(( top > 32 ))
for variant in dark light mint blue violet amber reduce-motion reduce-transparency; do
    case "$variant" in
        light) settings false 2 false false ;;
        blue) settings true 0 false false ;;
        violet) settings true 1 false false ;;
        amber) settings true 3 false false ;;
        reduce-motion) settings true 2 true false ;;
        reduce-transparency) settings true 2 false true ;;
        *) settings true 2 false false ;;
    esac
    sleep .55
    click "$((left + width - 125))" "$((top + 17))"
    sleep .65
    capture "files-fullscreen-$variant"
    leave_fullscreen
    sleep .65
    capture "files-restored-$variant"
    [[ $(geometry) == "$before" ]]
done
# Returning to the same width must also restore the cached title glyphs.
title_pixels=$(convert "$out/files-restored-dark.png" \
    -crop "140x23+$((left + 30))+$((top + 6))" +repage \
    -colorspace Gray -threshold 65% -format '%[fx:mean]' info:)
awk -v pixels="$title_pixels" 'BEGIN { exit !(pixels > 0.005) }'
# An oversized outgoing buffer must not reset an already-maximized window
# or lose its normal restore rectangle.
click "$((left + width - 50))" "$((top + 17))"
sleep .7
maximized=$(geometry)
[[ "$maximized" == '88 32 '*True ]]
read -r left_max top_max width_max _ _ <<<"$maximized"
click "$((left_max + width_max - 125))" "$((top_max + 17))"
sleep .65
leave_fullscreen
sleep .7
capture files-restored-maximized
[[ $(geometry) == "$maximized" ]]
click "$((left_max + width_max - 50))" "$((top_max + 17))"
sleep .7
[[ $(geometry) == "$before" ]]

# Try to drag the frame through the ribbon while the button is held. Release
# below the snap gesture so this exercises free movement, then resize from
# the top edge toward the ribbon.
move "$((left + 240))" "$((top + 17))"
button 272 1
move "$((left + 240))" 5
capture files-drag-against-ribbon
move "$((left + 240))" 48
button 272 0
sleep .7
read -r left top _ _ _ <<<"$(geometry)"
[[ "$top" == 32 ]]
move "$((left + 240))" 32
button 272 1
move "$((left + 240))" 8
capture files-resize-against-ribbon
button 272 0
sleep .7
read -r _ top _ _ _ <<<"$(geometry)"
[[ "$top" == 32 ]]
[[ $(grep -c 'fullscreen output=0 active=true app=org.aurora.Files' "$tmp/shell.log") == 9 ]]
[[ $(grep -c 'fullscreen output=0 active=false app=org.aurora.Files' "$tmp/shell.log") == 9 ]]
grep -q 'chrome input disabled' "$tmp/shell.log"
grep -q 'chrome input enabled' "$tmp/shell.log"
echo "Files, Dock and fullscreen interaction scenes passed at 1440×900 ($out)."
