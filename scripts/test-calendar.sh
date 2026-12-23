#!/usr/bin/env bash
# The ribbon's calendar flyout.
#
#   just calendar
#
# The design (`prototype.html`'s `.cal`) is a 324 px popover under the ribbon's
# clock: a month grid with the current day filled in the accent, a dot on days
# with events, the selected day's events, and a footer. Nothing about that is a
# drawer page, so this is its own scene rather than part of the quick-settings
# one.
#
# What this proves on a headless host:
#   1. open    — the flyout appears when the shell is told to open it, and the
#                month heading and the week row are painted in the accent panel.
#   2. dots    — a day with an event carries its dot, which is a fact about the
#                settings file rather than a decoration.
#   3. events  — the selected day's two events are listed with their times.
#   4. closed  — with no calendar in the settings file, the grid still paints
#                (an empty calendar is a month, not a broken panel).
#
# The month arithmetic itself (leap years, which weekday a month starts on) is
# unit tested in `crates/aurora-shell/src/calendar.rs`; this script only proves
# the surface reaches the compositor.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-calendar -p aurora-portal
bin="$CARGO_TARGET_DIR/debug"

OPEN="${1:-out/frame-calendar.png}"
EMPTY="${2:-out/frame-calendar-empty.png}"
ICS="${3:-out/frame-calendar-ics.png}"
mkdir -p "$(dirname "$OPEN")" "$(dirname "$EMPTY")" "$(dirname "$ICS")"
rm -f "$OPEN" "$EMPTY" "$ICS"

TMP="$(mktemp -d /tmp/aurora-calendar.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
COMP_PID=""
SHELL_PID=""
PORTAL_PID=""
APP_PID=""

cleanup() {
    for pid in "$APP_PID" "$PORTAL_PID" "$SHELL_PID" "$COMP_PID"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Calendar test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    echo "--- shell ---" >&2
    tail -20 "$TMP/shell.log" 2>/dev/null || true
    exit 1
}

# Two events today: one with an end time, one without. Today is used because
# the flyout opens on the current month and selects today — a fixed date would
# put the events on a day the panel is not showing.
TODAY="$(date +%Y-%m-%d)"

run_scene() {
    local out="$1" calendar="$2" name="$3"
    local frame=100
    if [[ "$name" == click ]]; then frame=175; fi
    local home="$TMP/home-$name"
    mkdir -p "$home/.config/aurora"
    # The reference grid and scripted date click use 100% text size.
    printf '{"calendar":%s,"text_size":100}' "$calendar" >"$home/.config/aurora/settings.json"
    # The third scene supplies its events as `.ics` files instead, which is how
    # a real calendar application writes them. `XDG_DATA_HOME` is per scene so
    # one scene's calendar cannot leak into another.
    if [[ "$name" == "ics" ]]; then
        local cal="$home/.local/share/aurora/calendar"
        mkdir -p "$cal"
        printf 'BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
DTSTART:%sT160000
DTEND:%sT170000
SUMMARY:设计评审
END:VEVENT
BEGIN:VEVENT
DTSTART:%sT190000
SUMMARY:版本冻结
END:VEVENT
END:VCALENDAR
'             "$(date +%Y%m%d)" "$(date +%Y%m%d)" "$(date +%Y%m%d)" >"$cal/work.ics"
        export XDG_DATA_HOME="$home/.local/share"
    else
        unset XDG_DATA_HOME || true
    fi
    local socket="wayland-calendar-$$-$name"
    : >"$TMP/comp.log"
    : >"$TMP/shell.log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$frame" \
        --exit-after-frames 180 \
        --no-xwayland \
        --size 1440x900 \
        "${@:4}" \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket"
    env -u XDG_CONFIG_HOME HOME="$home" WAYLAND_DISPLAY="$socket" \
        AURORA_CALENDAR_OPEN=1 \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >>"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    [[ -s "$out" ]] || fail "no screenshot for $name"
    grep -q "calendar open" "$TMP/shell.log" || fail "the flyout never opened ($name)"
}

run_scene \
    "$OPEN" \
    "[{\"title\":\"设计评审\",\"date\":\"$TODAY\",\"start\":\"16:00\",\"end\":\"17:00\"},{\"title\":\"版本冻结\",\"date\":\"$TODAY\",\"start\":\"18:00\"}]" \
    with-events
run_scene "$EMPTY" "[]" empty
run_scene "$ICS" "[]" ics

# Choose the first day in the visible month, then press bare wallpaper.
first_weekday="$(date -d "$(date +%Y-%m-01)" +%u)"
cell_x=$((926 + 14 + (first_weekday - 1) * 42 + 20))
run_scene "$TMP/click.png" "[]" click --test-click-frame 115 \
    --test-click "$cell_x,112" --test-click 300,500
grep -q "calendar selected day" "$TMP/shell.log" || fail "a date click was lost"
grep -q "calendar closed" "$TMP/shell.log" || fail "click-away did not dismiss"

# ---- the panel is where the design puts it ---------------------------------
# The design's `.cal` is 324 px wide under the clock at `right:190px`; in a
# 1440x900 frame the clock ends at x=1252, so the card is x=926..1250. The tray
# on the right stays uncovered, as in the delivered capture.
panel_ink() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            hi = r; if (g > hi) hi = g; if (b > hi) hi = b;
            lo = r; if (g < lo) lo = g; if (b < lo) lo = b;
            if (hi - lo > 50 && hi > 110) n += $1+0 } END { print n+0 }'
}
accent="$(panel_ink "$OPEN" 340x360+926+30)"
(( accent > 400 )) || fail "the flyout panel is not drawn in the accent ($accent px)"

# ---- the month heading, the week row and twenty-eight day cells -----------
# Ink inside the panel proves the grid painted; the empty-calendar scene has the
# same grid, so this is not an events artefact.
ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}
grid_ink="$(ink "$OPEN" 300x220+946+60 320)"
(( grid_ink > 900 )) || fail "the month grid drew no text ($grid_ink px)"

# ---- the two events, which only the with-events scene has ------------------
# The events sit under the grid, and the panel is taller with them, so the
# comparison is over the whole panel rather than one band: a band would have to
# guess where a panel of a different height put its rows.
convert "$OPEN" -crop 340x400+926+30 +repage "$TMP/with.png"
convert "$EMPTY" -crop 340x400+926+30 +repage "$TMP/without.png"
different="$(compare -metric AE "$TMP/with.png" "$TMP/without.png" null: 2>&1 || true)"
(( different > 2000 )) \
    || fail "the events did not change the panel ($different px differ)"
events_ink="$(ink "$OPEN" 300x90+946+250 300)"
(( events_ink > 100 )) || fail "the event rows drew no text ($events_ink px)"

# ---- an empty calendar still draws the month -------------------------------
empty_ink="$(ink "$EMPTY" 300x220+946+60 320)"
(( empty_ink > 900 )) || fail "an empty calendar lost its grid ($empty_ink px)"

# ---- `.ics` files are a second source, merged with the settings list --------
# This scene's settings file has an empty calendar, so anything on its panel
# came from `work.ics` — the path a real calendar application writes.
ics_ink="$(ink "$ICS" 300x90+946+250 300)"
(( ics_ink > 100 )) || fail "an .ics file did not reach the flyout ($ics_ink px)"

echo "Calendar test passed: $OPEN (grid + events), $EMPTY (empty calendar," \
    "grid=$empty_ink px), $ICS (events from .ics, $ics_ink px)"

out="$ROOT/out/ribbon-calendar"
export XDG_CONFIG_HOME="$TMP/config" XDG_DATA_HOME="$TMP/data" XDG_STATE_HOME="$TMP/state"
export AURORA_LAYOUT_DUMP=1 AURORA_ASSET_DIR="$ROOT/resources/assets"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME"
settings="$XDG_CONFIG_HOME/aurora/settings.json"
write_settings() {
    python3 - "$settings" "$TODAY" "$1" <<'PY'
import json, os, sys
path, today, patch = sys.argv[1:]
titles = ["设计评审", "版本冻结", "与设计团队核对 150% 字号、当前日期和键盘焦点的显示", "阅读", "记录待办"]
events = [{"title":title,"date":today,"start":f"{16 + index}:00"} for index, title in enumerate(titles)]
config = {"language":"zh-CN", "calendar":events, **json.loads(patch)}
if not config.pop("many", False):
    config["calendar"] = events[:2]
with open(path + ".next","w") as stream:
    json.dump(config, stream)
os.replace(path + ".next", path)
PY
}
desktop() {
    local size="$1" name="$2"
    export WAYLAND_DISPLAY="wayland-ribbon-calendar-$name"
    export AURORA_SESSION_FILE="$TMP/session-$name.json"
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$size" \
        --socket "$WAYLAND_DISPLAY" >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-shell" >"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    wait_for_log "$TMP/shell.log" 'ribbon created'
}
capture() {
    sleep .25
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(8)
    connection.connect(sys.argv[1])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    connection.sendall(json.dumps({"kind":"screenshot", "path":sys.argv[2]}).encode() + b"\n")
    assert json.loads(connection.makefile().readline())["ok"]
PY
}

# prototype.html .c-time: the localized date and time share one line in a
# 22 px button. Check the ink at both ends as well as the clickable bounds.
check_clock() {
    python3 - "$TMP/shell.log" "$out/$1.png" "$2" <<'PY'
import math, re, sys
from PIL import Image
log = open(sys.argv[1]).read()
frame = Image.open(sys.argv[2]).convert("L")
size = int(sys.argv[3])
def rect(name):
    return tuple(map(int, re.findall(rf"layout name=ribbon\.{name} x=(\d+) y=(\d+) w=(\d+) h=(\d+)", log)[-1]))
x, y, w, h = rect("clock")
ai_x, _, ai_w, _ = rect("ai")
left, top, width, height = rect(r"clock\.line")
assert (x + w + 2, y, h) == (ai_x, 5, 22), (x, y, w, h, ai_x)
assert ai_x + ai_w == frame.width - 169 and ai_w >= 42, (ai_x, ai_w)
if size == 100:
    assert x + w == frame.width - 213, (x, y, w, h)
assert (left, width, height) == (x + 7, w - 14, math.ceil(13 * size / 100))
assert abs(2 * top + height - 32) <= 1
ox, _, ow, _ = rect("overview")
assert ox + ow + 9 <= x
# The high-contrast theme adds a full-width hairline on the last row.
stripe = frame.crop((x, 0, x + w, 31))
background = stripe.getpixel((0, 16))
box = stripe.point(lambda p: 255 if abs(p - background) > 50 else 0).getbbox()
assert box and abs(box[0] - 7) <= 3 and abs(box[2] - (w - 7)) <= 3, (box, w)
assert top - 1 <= box[1] < box[3] <= top + height + 1, (box, top, height)
print(f"Ribbon {size}%: clock {w}x{h}, ink {box}")
PY
}

write_settings '{"text_size":100}'
desktop 1440x900 wide
AURORA_PORTAL_AUTO_APPROVE=1 "$bin/aurora-portal" >"$TMP/portal.log" 2>&1 &
PORTAL_PID=$!
wait_for_log "$TMP/portal.log" 'aurora-portal ready' || fail "RemoteDesktop did not start"
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/ribbon/calendar"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/ribbon/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/ribbon/two" "$session" org.aurora.TestClient "{'types': <uint32 1>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/ribbon/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
key_state() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key() { key_state "$1" 1; key_state "$1" 0; sleep .08; }
toggle() {
    key_state 125 1
    key_state 56 1
    key 32
    key_state 56 0
    key_state 125 0
}
reverse_tab() { key_state 42 1; key 15; key_state 42 0; }
today=$((10#${TODAY##*-}))
expect_focus() {
    local focus="$1"
    wait_for_log "$TMP/shell.log" "layout name=calendar.flyout.focus.$focus" \
        || fail "the flyout never focused $focus"
    grep 'layout name=calendar.flyout.focus' "$TMP/shell.log" | tail -1 | grep -Fq "focus.$focus " \
        || fail "the flyout did not retain $focus"
}
geometry() {
    python3 - "$TMP/shell.log" "$1" "$2" "$3" <<'PY'
import re, sys
log = open(sys.argv[1]).read()
screen_w, screen_h = map(int, sys.argv[2].split("x"))
day, nav = map(int, sys.argv[3:])
def rect(name):
    return tuple(map(int, re.findall(rf"layout name={re.escape(name)} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", log)[-1]))
x, y, w, h = rect("calendar.flyout.panel")
assert (x, y, w) == (screen_w - 190 - 324, 38, 324), (x,y,w,h)
assert y + h <= screen_h - 8
gx, gy, gw, gh = rect("calendar.flyout.grid")
assert (gh + 1) % (day + 1) == 0
assert 4 <= (gh + 1) // (day + 1) <= 6
assert rect("calendar.flyout.previous")[2:] == (nav, nav)
events = rect("calendar.flyout.events")
footer = rect("calendar.footer_open")
assert gy + gh < events[1] < events[1] + events[3] < footer[1] < y + h
assert x < gx < gx + gw < x + w
PY
}

capture dark-100
check_clock dark-100 100
write_settings '{"text_size":150,"language":"pt-BR"}'
capture pt-BR-150
check_clock pt-BR-150 150
write_settings '{"text_size":125}'
key_state 125 1
key 47
key_state 125 0
wait_for_log "$TMP/shell.log" 'clipboard open' || fail "clipboard did not open for the focus handoff"
toggle
wait_for_log "$TMP/shell.log" 'layout name=calendar.flyout.panel' || fail "Super+Alt+D did not open the calendar"
for control in Previous Next "Day($today)"; do
    key 15
    expect_focus "$control"
done
capture dark-125
check_clock dark-125 125
geometry 1440x900 35 28
write_settings '{"text_size":150}'
capture dark-150
check_clock dark-150 150
geometry 1440x900 42 33
expect_focus "Day($today)"
for size in 125 150; do
    write_settings "{\"text_size\":$size,\"dark\":false}"
    capture "light-$size"
    check_clock "light-$size" "$size"
done
for appearance in blue violet amber reduced-motion reduced-transparency; do
    case "$appearance" in
        blue) variation='"accent":0,"high_contrast":true' ;;
        violet) variation='"accent":1,"high_contrast":true' ;;
        amber) variation='"accent":3,"high_contrast":true' ;;
        reduced-motion) variation='"reduce_motion":true' ;;
        reduced-transparency) variation='"reduce_transparency":true' ;;
    esac
    write_settings "{\"text_size\":150,$variation}"
    capture "$appearance-150"
done
for ((i=0; i<=(today-1)/7; i++)); do key 103; done
previous_month="$(date -d "$(date +%Y-%m-01) -1 day" +%Y-%m)"
wait_for_log "$TMP/shell.log" "calendar month $previous_month" || fail "Up did not cross the month"
capture cross-month-150
reverse_tab
expect_focus Next
key 28
wait_for_log "$TMP/shell.log" "calendar month ${TODAY%-*}" || fail "Enter did not advance the month"
key 1
wait_for_log "$TMP/shell.log" 'calendar closed' || fail "Escape did not dismiss the calendar"
kill "$SHELL_PID" "$COMP_PID"
wait "$SHELL_PID" "$COMP_PID" 2>/dev/null || true

write_settings '{"text_size":100,"dark":true,"reduce_motion":true}'
desktop 1280x800 small
toggle
wait_for_log "$TMP/shell.log" 'layout name=calendar.flyout.panel' || fail "no 1280x800 flyout"
capture small-100
check_clock small-100 100
geometry 1280x800 28 22
kill "$SHELL_PID" "$COMP_PID"
wait "$SHELL_PID" "$COMP_PID" 2>/dev/null || true

write_settings '{"text_size":150,"dark":false,"high_contrast":true,"reduce_motion":true,"many":true}'
desktop 800x600 narrow
"$bin/aurora-calendar" "$TODAY" >"$TMP/app.log" 2>&1 &
APP_PID=$!
wait_for_log "$TMP/app.log" 'layout name=calendar.last_day' || fail "no previously focused application"
toggle
wait_for_log "$TMP/shell.log" 'layout name=calendar.flyout.panel' || fail "no narrow flyout"
for control in Previous Next "Day($today)" Events; do
    key 15
    expect_focus "$control"
done
capture scroll-start-800x600
check_clock scroll-start-800x600 150
key 107
capture scroll-800x600
geometry 800x600 42 33
different="$(compare -metric AE "$out/scroll-start-800x600.png" "$out/scroll-800x600.png" null: 2>&1 || true)"
(( different > 100 )) || fail "End did not scroll to the final event"
key 1
wait_for_log "$TMP/shell.log" 'calendar closed' || fail "Escape did not close the narrow flyout"
key 15
wait_for_log "$TMP/app.log" 'layout name=calendar.focus.Previous' || fail "Escape did not restore application focus"
toggle
reverse_tab
expect_focus Open
key 28
key 15
wait_for_log "$TMP/app.log" 'layout name=calendar.focus.Next' || fail "Enter did not activate the calendar app"

echo "Ribbon calendar scenes passed: $out (live text size, scrolling and keyboard focus)"
