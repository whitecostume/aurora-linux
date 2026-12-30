#!/usr/bin/env bash
# Real Files pointer gestures and the running Dock menu at the Studio size.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
source scripts/lib-wait.sh
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-files -p aurora-portal -p aurora-open -p aurora-app-installer
tmp=$(mktemp -d /tmp/aurora-desktop-interaction.XXXXXX)
size="${AURORA_TEST_SIZE:-1440x900}"
out="$PWD/out/desktop-interaction"
if [[ "$size" != 1440x900 ]]; then out="$out/$size"; fi
export XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data"
export XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state" WAYLAND_DISPLAY=aurora-interaction
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
scripts/install-assets.sh --destdir "$tmp" --only icons
export XDG_DATA_DIRS="$tmp/usr/share"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications" "$tmp/list"
pids=()
cleanup() {
    if (($? != 0)); then grep 'name=dock\.' "$tmp/shell.log" | tail -n 18 >&2 || true; tail -n 20 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-files aurora-portal aurora-open aurora-app-installer
cp resources/applications/aurora-files.desktop "$XDG_DATA_DIRS/applications/"
python3 scripts/make-test-appimage.py "$tmp/list/A.AppImage"
touch "$tmp/list/B.aurora-unknown" "$tmp/list/C.aurora-unknown"
settings() {
    # The selection fixture uses Studio's 37 px rows. The maximize
    # assertion below targets the visible-Dock work area at (88,32).
    printf '{"text_size":100,"hide_dock_on_maximize":false,"hide_topbar_on_maximize":false,"dock_pins":["org.aurora.Files"],"language":"zh-CN","dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$@" > "$XDG_CONFIG_HOME/aurora/settings.json"
}
settings true 2 true false
"$bin/aurora-comp" --backend headless --no-xwayland --size "$size" --socket "$WAYLAND_DISPLAY" \
    --test-place 130,150 > "$tmp/comp.log" 2>&1 & pids+=("$!")
for _ in {1..100}; do [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || break; sleep .03; done
AURORA_LAYOUT_DUMP=1 "$bin/aurora-shell" > "$tmp/shell.log" 2>&1 & pids+=("$!")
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
    control.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(control.makefile().readline())["ok"]
    control.sendall(json.dumps(dict(kind='screenshot', path=sys.argv[2])).encode() + b'\n')
    reply = json.loads(control.makefile().readline())
    assert reply['ok'], reply
PY
    [[ $(identify -format '%wx%h' "$out/$1.png") == "$size" ]]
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
# Super+T focuses the app. Escape returns from each panel to the icon,
# then to Files so subsequent shortcuts reach the focused client.
move 560 210
key 125 1; key 20 1; key 20 0; key 125 0
wait_for_log "$tmp/shell.log" 'name=dock.focus '
key 108 1; key 108 0
wait_for_log "$tmp/shell.log" 'name=dock.windows '
sleep .3
capture dock-keyboard-preview
key 1 1; key 1 0
sleep .2
key 42 1; key 68 1; key 68 0; key 42 0
wait_for_log "$tmp/shell.log" 'name=dock.menu '
sleep .3
capture dock-keyboard-menu
key 1 1; key 1 0
sleep .2
key 1 1; key 1 0
sleep .2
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
grep -q 'name=files.marquee x=181 y=73 w=214 h=142' "$tmp/files.log"

# Still holding the button, reverse direction and check the latest rectangle.
move 500 280; move 480 300
wait_for_log "$tmp/files.log" 'name=files.marquee x=181 y=115 w=168 h=100'

# Release immediately after one more move. The final frame must keep only
# the last row selected and remove the rectangle, even if a frame is pending.
move 526 335
button 272 0
capture marquee-released
awk '
    /name=files.row\.0 / { selected = 0; last = 0; marquee = 0 }
    /name=files.selected / { selected++; last += ($0 ~ / y=143 /) }
    /name=files.marquee / { marquee++ }
    END { exit !(selected == 1 && last == 1 && marquee == 0) }
' "$tmp/files.log"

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

# dock-v2.css .dock-actions with one live window and four actions.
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
    move 120 237
    capture "dock-baseline-$variant"
    click 45 164 273
    move 120 237
    sleep .25
    capture "dock-$variant"
    key 1 1; key 1 0
done
python3 - "$out" <<'PY'
from pathlib import Path
import sys

from PIL import Image, ImageChops

out = Path(sys.argv[1])
for variant in ('dark', 'light', 'mint', 'blue', 'violet', 'amber',
                'reduce-motion', 'reduce-transparency'):
    menu = Image.open(out / f'dock-{variant}.png').convert('RGB')
    baseline = Image.open(out / f'dock-baseline-{variant}.png').convert('RGB')
    if variant == 'dark':
        # The full 3 x 18 px active indicator sits outside the icon tile.
        accent = baseline.getpixel((19, 169))
        assert all(baseline.getpixel((19, y)) == accent for y in (161, 176))
        for x in (17, 21):
            assert sum(abs(a-b) for a,b in zip(accent, baseline.getpixel((x, 169)))) > 50
    diff = ImageChops.difference(menu, baseline)
    for y in (100, 145, 180, 230):
        assert diff.crop((90, y, 115, y + 1)).getbbox(), (variant, y)
    assert not diff.crop((400, 100, 410, 110)).getbbox(), variant
PY
kill "$files"
wait "$files" || true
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
read -r left_max top_max width_max height_max _ <<<"$maximized"
# Preserve the same window and account for the SSD in session geometry.
for dock in 'right 120 100' 'bottom 80 76' 'left 100 88'; do
    read -r edge percent reserved <<<"$dock"
    python3 - "$XDG_CONFIG_HOME/aurora/settings.json" "$edge" "$percent" <<'PY'
import json, sys
path, position, size = sys.argv[1:]
prefs = json.load(open(path))
prefs["dock"] = dict(position=position, size=int(size), hide_on_maximize=False)
with open(path, "w") as stream:
    json.dump(prefs, stream)
PY
    sleep .75
    capture "dock-maximized-$edge-$percent"
    case "$edge" in
        right) expected="0 32 $((width_max + 88 - reserved)) $height_max True" ;;
        bottom) expected="0 32 $((width_max + 88)) $((height_max - reserved)) True" ;;
        left) expected="$maximized" ;;
    esac
    actual=$(geometry)
    [[ "$actual" == "$expected" ]] || { echo "$edge expected $expected, got $actual" >&2; exit 1; }
done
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

files_snapshot() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" <<'PY'
import json
import socket
import sys

with socket.socket(socket.AF_UNIX) as control:
    control.settimeout(5)
    control.connect(sys.argv[1])
    control.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(control.makefile().readline())["ok"]
    control.sendall(b'{"kind":"snapshot"}\n')
    reply = json.loads(control.makefile().readline())
    assert reply['ok'], reply
    snapshot = json.loads(reply['data'])
    windows = sorted((w for w in snapshot['windows'] if w['app_id'] == 'org.aurora.Files'),
                     key=lambda w: w['id'])
    print(' '.join(f"{w['id']}:{int(w['active'])}:{int(w['minimized'])}:{w['workspace']}"
                   for w in windows))
PY
}
expect_files() {
    local expected=$1 observed
    for _ in {1..60}; do
        observed=$(files_snapshot)
        [[ "$observed" =~ $expected ]] && return 0
        sleep .08
    done
    echo "Files windows expected '$expected', got '$observed'" >&2
    return 1
}

# Open another Files instance while workspace 2 is active. The test later
# verifies that choosing the first instance switches back to workspace 1.
[[ $(files_snapshot) =~ ^([0-9]+):1:0:0$ ]]
first=${BASH_REMATCH[1]}
read -r first_left first_top first_width _ <<<"$(geometry)"
click 54 16
expect_files "^$first:0:0:0$"
click 45 164 273
capture dock-running-before-new-instance
click 120 173
expect_files "^$first:0:0:0 ([0-9]+):1:0:1$"
[[ $(files_snapshot) =~ ^$first:0:0:0\ ([0-9]+):1:0:1$ ]]
second=${BASH_REMATCH[1]}

# Two real windows on different workspaces, most recent first.
settings true 2 true false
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
    move 560 210
    sleep .28
    capture "dock-windows-baseline-$variant"
    move 45 164
    sleep .65
    move 120 190
    capture "dock-windows-list-$variant"
    move 307 113
    capture "dock-windows-close-$variant"
    move 560 210
    sleep .25
done
python3 - "$out" <<'PY'
from pathlib import Path
import sys

from PIL import Image, ImageChops

out = Path(sys.argv[1])
for variant in ('dark', 'light', 'mint', 'blue', 'violet', 'amber',
                'reduce-motion', 'reduce-transparency'):
    def frame(state):
        return Image.open(out / f'dock-windows-{state}-{variant}.png').convert('RGB')

    listing = frame('list')
    baseline = frame('baseline')
    close = frame('close')
    list_delta = ImageChops.difference(listing, baseline)
    # Check the panel and both thumbnail interiors away from fallback text.
    for y in (60, 250, 430):
        assert list_delta.crop((99, y, 295, y + 1)).getbbox(), (variant, y)
    for y in (96, 273):
        colors = listing.crop((105, y + 5, 290, y + 48)).getcolors(100000)
        assert len(colors) > 60, (variant, y, len(colors))
    red = close.crop((300, 104, 318, 122))
    assert any(r > 180 and g < 130 and b < 130 for r,g,b in red.getdata()), variant
PY
# Activate the older window on workspace 1 from a pinned preview.
move 45 164
click 45 164
sleep .45
click 120 320
expect_files "^$first:1:0:0 $second:0:0:1$"
# The snapshot reports focus immediately, while the titlebar is still sliding.
sleep .7
# Minimize the recent instance. With the other Files on workspace 2, focus
# cannot fall back to it and replace the window's recent-use position.
click "$((first_left + first_width - 90))" "$((first_top + 17))"
expect_files "^$first:0:1:0 $second:0:0:1$"
click 45 164
sleep .35
click 120 150
expect_files "^$first:1:0:0 $second:0:0:1$"

# The launcher still opens the existing application when Files is selected.
click 45 98
wait_for_log "$tmp/shell.log" 'launcher open'
capture launcher-before-select
activations=$(grep -c 'Activate { id:' "$tmp/comp.log")
# Evdev F, I, L, E, S, Enter. Searching avoids dependence on recent cards.
for code in 33 23 38 18 31 28; do key "$code" 1; key "$code" 0; done
wait_for_log "$tmp/shell.log" 'launcher closed'
capture launcher-after-select
[[ $(grep -c 'Activate { id:' "$tmp/comp.log") == "$((activations + 1))" ]]
expect_files "^$first:1:0:0 $second:0:0:1$"

# Enter App Exposé from the application menu. Middle-click the other workspace.
click 45 164 273
sleep .30
capture dock-menu-two
click 125 155
wait_for_log "$tmp/shell.log" 'name=dock.expose x=0 y=32 w='
sleep .45
capture dock-expose
click $(( ${size%x*}/2 + 220 )) 450 274
expect_files "^$first:1:0:0$"
grep -q "Close { id: $second }" "$tmp/comp.log"
key 1 1; key 1 0
sleep .35
click 45 164 273
sleep .3
click 338 97
expect_files '^$'
grep -q "Close { id: $first }" "$tmp/comp.log"
move 560 210
capture dock-windows-empty-base
move 45 164
capture dock-windows-empty
python3 - "$out" <<'PY'
from pathlib import Path
import sys

from PIL import Image, ImageChops

out = Path(sys.argv[1])
baseline = Image.open(out / 'dock-windows-empty-base.png').convert('RGB')
hover = Image.open(out / 'dock-windows-empty.png').convert('RGB')
# A name tooltip at the icon is expected, a window list below it is not.
assert not ImageChops.difference(baseline, hover).crop((96, 215, 295, 285)).getbbox()
PY
# A left click on this empty app now launches one window, and a repeat
# selects it. Close the sole row from its menu for session cleanup.
click 45 164
expect_files '^[0-9]+:1:0:0$'
launched=$(files_snapshot)
click 45 164
capture dock-after-first-launch
[[ $(files_snapshot) == "$launched" ]]
click 45 164 273
sleep .3
click 338 97
expect_files '^$'
echo "Files, Dock and fullscreen interaction scenes passed at $size ($out)."
