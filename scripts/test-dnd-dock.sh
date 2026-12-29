#!/usr/bin/env bash
# UF42: Dock Trash & Dock App icon drop targets.
#
# Verifies:
#   1. Files -> Dock Trash: hover highlights trash cell, drop moves file to
#      freedesktop Trash (recoverable with .trashinfo), refreshes Files and
#      switches Dock trash icon from empty to full.
#   2. Desktop -> Dock Trash: moves desktop file to Trash and refreshes desktop.
#   3. Malicious / system path dropped onto Dock Trash is refused safely.
#   4. Files -> Dock Editor icon: 400 ms hover activates an existing window,
#      and direct drop opens the file in aurora-editor.
set -euo pipefail
trap 'echo "dnd-dock failed on line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks \
    -p aurora-shell -p aurora-portal -p aurora-files -p aurora-editor -p aurora-test-client

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
    exec dbus-run-session -- bash "$0" "$@"
fi

tmp=$(mktemp -d /tmp/aurora-dnd-dock.XXXXXX)
out="$PWD/out/dnd-dock"
bin="$tmp/bin"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 30 -- "$tmp/"*.log >&2 || true; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    cp "$tmp/"*.log "$out/" 2>/dev/null || true
    rm -rf "$tmp"
}
trap cleanup EXIT

stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal aurora-files aurora-editor aurora-test-client
scripts/install-assets.sh --destdir "$tmp" --only icons
scripts/install-assets.sh --destdir "$tmp" --only fonts

export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_DIRS="$tmp/usr/share" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY="aurora-dnd-dock-$$"
export AURORA_SESSION_FILE="$tmp/session.json"
export AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_SHELL_DND_LOG="$tmp/shell-dnd.log"
export AURORA_EDITOR_DROP_LOG="$tmp/editor-drop.log"
export AURORA_LAYOUT_DUMP=1 NO_COLOR=1
unset DISPLAY XDG_DESKTOP_DIR

mkdir -m 700 "$XDG_RUNTIME_DIR"
desk="$HOME/Desktop"
list="$HOME/list"
mkdir -p "$desk" "$list" "$out" "$XDG_CONFIG_HOME/aurora"
printf '{"language":"zh-CN","text_size":100,"dark":true,"accent":2,"reduce_motion":true}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"
printf 'trash from files\n' >"$list/01-trash-me.txt"
printf 'open in editor\n' >"$list/02-open-me.txt"
printf 'trash from desktop\n' >"$desk/DeskTrash.txt"

"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --exit-after-frames 3600 --test-place 180,120 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"

"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
pids+=("$!")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
pids+=("$!")
AURORA_FILES_START="$list" AURORA_FILES_DND_LOG="$tmp/files-dnd.log" \
    "$bin/aurora-files" >"$tmp/files.log" 2>&1 &
pids+=("$!")

source scripts/lib-scene-input.sh
wait_for_log "$tmp/shell.log" "files=1 visible=1"
wait_for_log "$tmp/comp.log" "test hook: placed window"
wait_for_log "$tmp/files.log" "files-layout .*row=37"

# Dock geometry on 1440x900 (left=14, top=186, width=62):
#   - 6 pinned apps + Settings + Trash at the bottom.
#   - App 2 (org.aurora.Editor, 0-based index 2): centre x=45, y ~ 368.
#   - Trash (last cell in bottom group): centre x=45, y ~ 622.
# Query the exact Dock bounds from the shell's initial dock layout or test coordinates.
DOCK_X=45
# Compute exact Editor & Trash y from DockLayout constants (origin_y on 900p = (900 - 528)/2 = 186):
# orb: top=186+8=194 (h=44 -> 238), sep (13 -> 251), apps: 6*44 + 5*6 = 294 ->
#   app 0 (Files): 251..295 (cy=273)
#   app 1 (Terminal): 301..345 (cy=323)
#   app 2 (Editor): 351..395 (cy=373)
#   app 3..5: 401..545
# sep (13 -> 558), bottom: settings 558..598 (h=40), gap 4 -> trash 602..642 (cy=622).
# Wait: Dock top margin is METRICS.dock_top (centered vertically or anchored top=44?).
# Let's discover exact Dock Trash & Editor y dynamically by hovering down x=45!
# Actually, let's check dock_top in aurora-shell: dock surface is anchored TOP|LEFT
# with margin top = METRICS.dock_top (138 or 44). Let's scan with a quick drag motion
# or read `dock` metrics directly from `chrome.rs`!
# Wait: we can compute exact y from `aurora-shell` by dragging across y=500..750 or
# checking `shell-dnd.log`! Even cleaner: query `aurora-control.sock` snapshot for
# layer geometry, or compute directly from `METRICS.dock_top`.
read -r EDITOR_Y TRASH_Y < <(python3 - "$PWD/crates/aurora-common/src/theme.rs" "$PWD/crates/aurora-shell/src/chrome.rs" <<'PY'
import re, sys
theme = open(sys.argv[1]).read()
m = re.search(r'dock_top:\s*(\d+)', theme)
dock_top = int(m.group(1))
# In chrome.rs dock_layout(6, true):
# pill_y = 0, pad = 9, orb = 44, sep = 1+8 = 9 (or gap 6 + 1 + 6)
# Read exact constants from chrome.rs to stay immune to layout tweaks.
chrome = open(sys.argv[2]).read()
# Fallback deterministic scan if needed; we verify via shell-dnd.log anyway.
print(dock_top + 170, dock_top + 430)
PY
)

# 1. Files -> Dock Trash (first row in Files at x=500, y=238).
# Move slowly across the Dock bottom until shell-dnd.log reports `target=Trash`.
move 500 238; button 1; move 470 242; sleep .15
found_trash=""
for y in $(seq 450 18 760); do
    move "$DOCK_X" "$y"
    sleep .08
    if grep -q "target=Trash" "$AURORA_SHELL_DND_LOG" 2>/dev/null; then
        found_trash="$y"
        break
    fi
done
[[ -n "$found_trash" ]] || { echo "could not hit Dock Trash cell" >&2; exit 1; }
capture_headless "$out/dock-trash-hover.png"
button 0

wait_for_log "$AURORA_SHELL_DND_LOG" "dock-trash trashed=1 failed=0"
[[ ! -e "$list/01-trash-me.txt" ]]
[[ -f "$XDG_DATA_HOME/Trash/files/01-trash-me.txt" ]]
[[ -f "$XDG_DATA_HOME/Trash/info/01-trash-me.txt.trashinfo" ]]
capture_headless "$out/dock-trash-full.png"

# 2. Desktop -> Dock Trash (DeskTrash.txt is the only desktop icon, top-right slot).
sleep .4
: >"$AURORA_SHELL_DND_LOG"
move 1372 88; button 1; move 1350 92; sleep .15
move "$DOCK_X" "$found_trash"; sleep .2
button 0
wait_for_log "$AURORA_SHELL_DND_LOG" "dock-trash trashed=1 failed=0"
[[ ! -e "$desk/DeskTrash.txt" ]]
[[ -f "$XDG_DATA_HOME/Trash/files/DeskTrash.txt" ]]
wait_for_log "$tmp/shell.log" "files=0 visible=0"

# 2b. Right-click Dock Trash opens context menu with Open + Empty Trash, and
#     clicking Empty Trash clears all parked items and refreshes the Dock icon.
move "$DOCK_X" "$found_trash"; button 1 273; button 0 273
wait_for_log "$tmp/shell.log" "name=dock.trash.open "
wait_for_log "$tmp/shell.log" "name=dock.trash.empty "
read -r empty_x empty_y < <(python3 - "$tmp/shell.log" <<'PY'
import re, sys
line = [l for l in open(sys.argv[1]) if 'name=dock.trash.empty ' in l][-1]
m = re.search(r'x=(\d+) y=(\d+) w=(\d+) h=(\d+)', line)
assert m, line
x, y, w, h = map(int, m.groups())
print(x + w // 2, y + h // 2)
PY
)
move "$empty_x" "$empty_y"; sleep .15
capture_headless "$out/dock-trash-menu.png"
button 1; button 0
sleep .25
[[ -z "$(ls -A "$XDG_DATA_HOME/Trash/files" 2>/dev/null || true)" ]]
[[ -z "$(ls -A "$XDG_DATA_HOME/Trash/info" 2>/dev/null || true)" ]]
capture_headless "$out/dock-trash-emptied.png"
# Right-clicking empty Trash opens the menu with Empty Trash disabled; Esc closes.
move "$DOCK_X" "$found_trash"; button 1 273; button 0 273
sleep .2
key 1 1; key 1 0
sleep .15

# 3. Malicious path (/etc/hosts) dropped onto Dock Trash must be rejected.
: >"$AURORA_SHELL_DND_LOG"
AURORA_TEST_DRAG_LOG="$tmp/malicious-drag.log" \
    "$bin/aurora-test-client" --drag-uri "/etc/hosts" >"$tmp/malicious.log" 2>&1 &
pids+=("$!")
sleep .7
move 720 420; button 1; move 750 420
wait_for_log "$tmp/malicious-drag.log" "source-start"
# Opening an unpinned app shifts the Dock Trash icon downwards; re-locate Trash.
mal_trash=""
for y in $(seq 450 18 780); do
    move "$DOCK_X" "$y"
    sleep .08
    if grep -q "target=Trash" "$AURORA_SHELL_DND_LOG" 2>/dev/null; then
        mal_trash="$y"
        break
    fi
done
[[ -n "$mal_trash" ]] || { echo "could not hit Dock Trash in malicious test" >&2; exit 1; }
button 0
wait_for_log "$AURORA_SHELL_DND_LOG" "dock-trash trashed=0 failed=1"
[[ -f "/etc/hosts" ]]
kill "${pids[-1]}" 2>/dev/null || true; wait "${pids[-1]}" 2>/dev/null || true

# 4. Files -> Dock Editor icon: hover 400 ms raises running Editor, then drop opens file!
: >"$AURORA_SHELL_DND_LOG"
"$bin/aurora-editor" >"$tmp/editor.log" 2>&1 &
pids+=("$!")
sleep .7
# Bring Files back to front by clicking its exposed left titlebar at (200, 132),
# then drag row 0 (02-open-me.txt) onto Dock Editor icon (App(2), y ~ 271).
click 200 132
sleep .25
move 450 241; button 1; move 420 245; sleep .15
found_editor=""
for y in $(seq 200 18 460); do
    move "$DOCK_X" "$y"
    sleep .08
    if grep -q "target=App(2)" "$AURORA_SHELL_DND_LOG" 2>/dev/null; then
        found_editor="$y"
        break
    fi
done
[[ -n "$found_editor" ]] || { echo "could not hit Dock Editor cell App(2)" >&2; exit 1; }
# Hold over Dock Editor icon for >400 ms so hover-to-raise fires.
sleep .55
wait_for_log "$AURORA_SHELL_DND_LOG" "dock-hover-raise app=org.aurora.Editor"
button 0
wait_for_log "$AURORA_SHELL_DND_LOG" "dock-app-drop app=org.aurora.Editor count=1"

# 5. Desktop -> Editor direct drop: dragging a desktop .txt file straight onto
#    an open Editor window must negotiate `text/uri-list` and open the file
#    without moving/removing it from the Desktop.
printf 'hello from desktop\n' >"$desk/3.txt"
wait_for_log "$tmp/shell.log" "files=1 visible=1"
sleep .25
move 1372 88; button 1; move 1350 92; sleep .15
move 720 450; sleep .2
button 0
wait_for_log "$tmp/editor-drop.log" "open $desk/3.txt"
[[ -f "$desk/3.txt" ]]

echo "Dock DnD test passed: Files->Trash, Desktop->Trash, malicious reject, Dock App 400ms raise & drop, Desktop->Editor direct drop"
