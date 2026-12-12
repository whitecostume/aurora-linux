#!/usr/bin/env bash
# The Dock's per-window close must let Editor keep unsaved work.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-editor -p aurora-portal
tmp=$(mktemp -d /tmp/aurora-dock-unsaved.XXXXXX)
pids=()
cleanup() {
    if (($? != 0)); then tail -n 30 "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
# Keep the trusted portal executable stable if another test rebuilds it
# while this scene is verifying its pointer and keyboard events.
bin="$tmp/bin"
mkdir "$bin"
for program in aurora-comp aurora-shell aurora-editor aurora-portal; do
    cp --reflink=auto "$CARGO_TARGET_DIR/debug/$program" "$bin/$program"
done
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export XDG_DATA_DIRS="$tmp/share" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY=aurora-dock-unsaved AURORA_SESSION_FILE="$tmp/session.json"
export AURORA_PORTAL_AUTO_APPROVE=1 AURORA_ASSET_DIR="$PWD/resources/assets"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '%s\n' '{"dock_pins":["org.aurora.Editor"],"reduce_motion":true}' > "$XDG_CONFIG_HOME/aurora/settings.json"

"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --socket "$WAYLAND_DISPLAY" \
    --test-place 130,150 > "$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" > "$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-portal" > "$tmp/portal.log" 2>&1 & pids+=("$!")
notes="$tmp/notes.txt"
printf 'original\n' > "$notes"
"$bin/aurora-editor" "$notes" > "$tmp/editor.log" 2>&1 & editor=$!; pids+=("$editor")
wait_for_log "$tmp/comp.log" 'mapped window' 200
wait_for_log "$tmp/shell.log" 'snapshot windows=1' 200

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/dock_unsaved"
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
click() {
    move "$1" "$2"
    call NotifyPointerButton "$session" '{}' "$3" 1 >/dev/null
    call NotifyPointerButton "$session" '{}' "$3" 0 >/dev/null
}
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
press() { key "$1" 1; key "$1" 0; }

open_close_menu() {
    # The first Dock cell opens the list at x=71. Right-click its first row.
    move 45 164
    sleep .12
    click 120 164 273
    sleep .12
}

press 30 # A inserts "a" at the start of the file.
open_close_menu
press 28
wait_for_log "$tmp/comp.log" 'Close { id: 1 }'
sleep .25
kill -0 "$editor"
[[ $(cat "$notes") == original ]]

# The same window must still appear as a selectable row and accept a save.
move 45 164
sleep .12
click 120 164 272
wait_for_log "$tmp/comp.log" 'Activate { id: 1 }'
key 29 1; press 31; key 29 0 # Ctrl+S
for _ in {1..50}; do
    [[ $(cat "$notes") == aoriginal ]] && break
    sleep .1
done
[[ $(cat "$notes") == aoriginal ]]
open_close_menu
# The menu overlaps the Editor title bar at this point. The click must
# reach the menu instead of starting a title bar drag.
click 270 166 272
timeout 6 tail --pid="$editor" -f /dev/null
wait "$editor"
[[ $(grep -c 'Close { id: 1 }' "$tmp/comp.log") == 2 ]]
echo 'Editor rejected Dock close with unsaved work, then saved and closed via the mouse.'
