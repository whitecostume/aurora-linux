#!/usr/bin/env bash
# UF24: exercise both directions through real Wayland data offers.
set -euo pipefail
trap 'echo "desktop scene failed on line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-portal -p aurora-files -p aurora-test-client
tmp=$(mktemp -d /tmp/aurora-drop.XXXXXX)
out="$PWD/out/desktop-drop"
bin="$tmp/bin"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 24 -- "$tmp/"*.log >&2 || true; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    cp "$tmp/"*.log "$out/" || true
    rm -rf "$tmp"
}
trap cleanup EXIT
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal aurora-files aurora-test-client
scripts/install-assets.sh --destdir "$tmp" --only icons
scripts/install-assets.sh --destdir "$tmp" --only fonts
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_DIRS="$tmp/usr/share" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY=aurora-drop AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_LAYOUT_DUMP=1 NO_COLOR=1
unset DISPLAY XDG_DESKTOP_DIR
mkdir -m 700 "$XDG_RUNTIME_DIR"
desk="$HOME/Desktop"
list="$HOME/list"
layout="$XDG_DATA_HOME/aurora/desktop-layout.json"
mkdir -p "$desk" "$out" "$list" "$XDG_CONFIG_HOME/aurora"
printf '{"language":"zh-CN","text_size":100,"dark":true,"accent":2,"reduce_motion":true}\n' > "$XDG_CONFIG_HOME/aurora/settings.json"
printf 'original\n' > "$desk/From Files.txt"
printf 'incoming\n' > "$list/From Files.txt"
chmod 444 "$list/From Files.txt"
printf 'outgoing\n' > "$desk/To Files.txt"
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --test-desktop-touch --exit-after-frames 2400 --test-place 130,150 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
AURORA_FILES_START="$list" AURORA_FILES_DND_LOG="$tmp/dnd.log" "$bin/aurora-files" >"$tmp/files.log" 2>&1 & pids+=("$!")
source scripts/lib-scene-input.sh
wait_for_log "$tmp/shell.log" "files=2 visible=2"
wait_for_log "$tmp/comp.log" "test hook: placed window"
wait_for_log "$tmp/files.log" "files-layout .*row=37"
wait_for_log "$tmp/shell.log" 'desktop-touch cancelled moved=true' 120
sleep .3
grep 'desktop-layout' "$tmp/shell.log" | tail -1 | grep -q 'selected=0'
[[ ! -f "$layout" ]]
incoming() {
    move 460 268; button 1; move 490 272; move 1220 205
    sleep .2
    move 1256 204
    sleep .2
}
incoming
capture_headless "$out/hover.png"
key 1 1; key 1 0; button 0
wait_for_log "$tmp/dnd.log" 'cancelled'
[[ ! -e "$layout" && ! -e "$desk/From Files (2).txt" && -f "$list/From Files.txt" ]]
sleep .5
incoming
button 0
wait_for_log "$tmp/dnd.log" 'finished'
wait_for_log "$tmp/shell.log" 'files=3 visible=3 selected=1'
wait_for_log "$tmp/shell.log" 'i=0 x=1204 y=168'
grep -q 'i=2 x=1320 y=168' "$tmp/shell.log"
cmp "$list/From Files.txt" "$desk/From Files (2).txt"
grep -qx original "$desk/From Files.txt"
capture_headless "$out/placed.png"
# Desktop -> Files on the same volume defaults to Move (UF45).
inode_desk=$(stat -c '%d:%i' "$desk/To Files.txt")
move 1372 204; button 1; move 1350 208
sleep .2
move 620 500; sleep .2; move 610 490; sleep .2
capture_headless "$out/outgoing.png"
button 0
wait_for_log "$list/To Files.txt" 'outgoing'
[[ ! -e "$desk/To Files.txt" ]]
[[ $(stat -c '%d:%i' "$list/To Files.txt") == "$inode_desk" ]]
wait_for_log "$tmp/shell.log" 'files=2 visible=2'
# Holding Ctrl while dragging Files -> Desktop forces Copy (UF45).
sleep .3
inode=$(stat -c '%d:%i' "$list/To Files.txt")
move 460 305; button 1; move 490 310
key 29 1
move 1350 205
sleep .2; move 1372 204; sleep .2; button 0
key 29 0
wait_for_log "$desk/To Files.txt" 'outgoing'
[[ -f "$list/To Files.txt" ]]
[[ $(stat -c '%d:%i' "$desk/To Files.txt") != "$inode" ]]
wait_for_log "$tmp/shell.log" 'files=3 visible=3'
# Without Ctrl, dragging Files -> Desktop on the same volume moves without
# clobbering the existing desktop file.
sleep .3
move 460 305; button 1; move 490 310; move 1220 340
sleep .2; move 1256 324; sleep .2; button 0
wait_for_log "$desk/To Files (2).txt" 'outgoing'
[[ ! -e "$list/To Files.txt" && -f "$desk/To Files.txt" ]]
[[ $(stat -c '%d:%i' "$desk/To Files (2).txt") == "$inode" ]]
wait_for_log "$tmp/shell.log" 'files=4 visible=4 selected=1'
wait_for_log "$tmp/shell.log" 'x=1204 y=288'
# Desktop Ctrl+C publishes a URI list. Files must request it on paste.
click 460 268
key 29 1; key 45 1; key 45 0; key 29 0
click 1372 204
key 29 1; key 46 1; key 46 0; key 29 0
sleep .2
click 610 490
wait_for_log "$tmp/dnd.log" 'clipboard-uri-list'
key 29 1; key 47 1; key 47 0; key 29 0
wait_for_log "$list/To Files.txt" 'outgoing'
cmp "$desk/To Files.txt" "$list/To Files.txt"
[[ -f "$list/From Files.txt" ]]
# A third-party source can only offer Copy. Even writable local files stay
# in place. Drop on an occupied cell and reserve two distinct free slots.
kill "${pids[-1]}"; wait "${pids[-1]}" || true
printf 'one\n' > "$list/first #1.txt"
printf 'two\n' > "$list/second.txt"
AURORA_TEST_DRAG_LOG="$tmp/client-drag.log" "$bin/aurora-test-client" --drag-uri "$list/first #1.txt" \
    --drag-uri "$list/second.txt" > "$tmp/client.log" 2>&1 & pids+=("$!")
sleep .8
move 240 260; button 1; move 270 260
wait_for_log "$tmp/client-drag.log" 'source-start'
move 1230 220; sleep .2; move 1256 204; sleep .2; button 0
wait_for_log "$tmp/client-drag.log" 'finished'
wait_for_log "$tmp/shell.log" 'files=6 visible=6 selected=2'
cmp "$list/first #1.txt" "$desk/first #1.txt"
cmp "$list/second.txt" "$desk/second.txt"
python3 - "$layout" <<'PY'
import json, sys
cells = json.load(open(sys.argv[1]))['cells']
assert len(cells) == len(set(map(tuple, cells.values()))) == 6, cells
assert cells['From Files (2).txt'.encode().hex()] == [1, 1], cells
assert cells['To Files.txt'.encode().hex()] == [0, 1], cells
PY
echo 'Desktop drop passed'
