#!/usr/bin/env bash
# Standalone Calendar at the Studio desktop and compact reference sizes.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-calendar -p aurora-portal

tmp=$(mktemp -d /tmp/aurora-calendar-app.XXXXXX)
out="$PWD/out/calendar-app"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_PORTAL_AUTO_APPROVE=1 AURORA_LAYOUT_DUMP=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
export AURORA_SESSION_FILE="$tmp/session.json" WAYLAND_DISPLAY=aurora-calendar-app
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/aurora/calendar"
bash scripts/install-assets.sh --destdir "$tmp/assets" --only icons >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share:/usr/local/share:/usr/share"
mkdir -p "$tmp/assets/usr/share/applications"
cp resources/applications/org.aurora.Calendar.desktop "$tmp/assets/usr/share/applications/"
settings="$XDG_CONFIG_HOME/aurora/settings.json"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 30 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

cat >"$settings" <<'JSON'
{
    "language": "zh-CN", "dark": true, "accent": 2, "text_size": 100,
    "calendar": [{"title":"整理发布说明","date":"2026-12-08"}],
    "calendar_series": [
        {"id":1,"title":"Aurora 桌面验收","date":"2026-12-08","start":"10:00","end":"10:45",
         "zone":"Asia/Shanghai","repeat":"weekly"}
    ]
}
JSON
cp "$settings" "$tmp/fixture.json"
cat >"$XDG_DATA_HOME/aurora/calendar/work.ics" <<'ICS'
BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
DTSTART:20261215T140000
DTEND:20261215T150000
SUMMARY:与设计团队核对新版独立日历、键盘焦点和辅助显示状态
END:VEVENT
END:VCALENDAR
ICS

desktop() {
    local size="$1" name="$2"
    shift 2
    export WAYLAND_DISPLAY="aurora-cal-$name" AURORA_SESSION_FILE="$tmp/session-$name.json"
    RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --no-xwayland \
        --size "$size" --socket "$WAYLAND_DISPLAY" "$@" >"$tmp/comp-$name.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
}
calendar() {
    local name="$1"
    "$bin/aurora-calendar" 2026-12-08 >"$tmp/calendar-$name.log" 2>&1 &
    pids+=("$!")
    wait_for_log "$tmp/calendar-$name.log" 'layout name=calendar.last_day'
}
capture() {
    sleep .20
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(8)
    connection.connect(sys.argv[1])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    request = {"kind":"screenshot", "path":sys.argv[2]}
    connection.sendall(json.dumps(request).encode() + b"\n")
    reply = json.loads(connection.makefile().readline())
    assert reply["ok"], reply
PY
}

desktop 1440x900 wide
comp=${pids[-1]}
calendar wide
app=${pids[-1]}
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
pids+=("$!")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
pids+=("$!")
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/calendar/scene"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .03
done
[[ $(call CreateSession "$object/request/calendar/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/calendar/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/calendar/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
px=0 py=0
click() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    sleep .10
}
key_state() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key() { key_state "$1" 1; key_state "$1" 0; sleep .07; }
reverse_tab() { key_state 42 1; key 15; key_state 42 0; }
expect_focus() {
    python3 - "$tmp/calendar-$1.log" "$2" <<'PY'
import re, sys
frames = re.findall(r"layout name=calendar\.focus\.(\S+) x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)\n"
                    r"(?:layout name=calendar\.focus_clip x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)\n)?",
                    open(sys.argv[1]).read())
assert frames, sys.argv[1]
control, *rects = frames[-1]
assert control == sys.argv[2], (control, sys.argv[2])
if rects[4]:
    x, y, w, h, cx, cy, cw, ch = map(int, rects)
    assert cx + 4 <= x and x + w + 4 <= cx + cw, (control, rects)
    assert cy + 4 <= y and y + h + 4 <= cy + ch, (control, rects)
PY
}

capture default-dark
click 342 350
key 105
key 106
capture focus
click 342 448
capture imported
click 342 350
click 1080 430
capture edit
key_state 29 1
key 30
key_state 29 0
key 33
key 28
click 1220 155
capture new
key 28
capture error
key 15
key 15
key 28
key 108
key 28
key_state 42 1
key 15
key 15
key_state 42 0
key 33
key 24
key 24
key 28
python3 - "$settings" "$XDG_DATA_HOME/aurora/calendar.json" <<'PY'
import json, sys
assert not {"calendar", "calendar_series"}.intersection(json.load(open(sys.argv[1])))
settings = json.load(open(sys.argv[2]))
event = next(entry for entry in settings["calendar_series"] if entry["title"] == "foo")
assert event["date"] == "2026-12-08" and event["start"] == event["end"] == "", event
edited = next(entry for entry in settings["calendar_series"] if entry["id"] == 1)
assert edited["title"] == "f" and edited["repeat"] == "weekly" and edited["zone"] == "Asia/Shanghai", edited
assert settings["calendar"][0]["title"] == "整理发布说明"
PY
click 342 350

set_variant() {
    python3 - "$settings" "$tmp/fixture.json" "$1" <<'PY'
import json, os, sys
settings = dict(json.load(open(sys.argv[2])), **json.loads(sys.argv[3]))
data = os.path.join(os.environ["XDG_DATA_HOME"], "aurora", "calendar.json")
with open(data + ".new", "w") as stream:
    json.dump({k: settings.pop(k) for k in ("calendar", "calendar_series")}, stream)
os.replace(data + ".new", data)
path = sys.argv[1]
with open(path + ".new", "w") as stream:
    json.dump(settings, stream)
os.replace(path + ".new", path)
PY
}
variant() {
    set_variant "$2"
    sleep 1.15
    capture "$1"
}
variant default-light '{"dark":false}'
variant blue '{"accent":0}'
variant violet '{"accent":1}'
variant amber '{"accent":3}'
variant reduced-motion '{"reduce_motion":true}'
variant reduced-transparency '{"reduce_transparency":true}'
key 105
key 106
for size in 125 150; do
    variant "dark-$size" "{\"text_size\":$size}"
    expect_focus wide 'Day(2026-12-08)'
    cp "$tmp/calendar-wide.log" "$tmp/dark-$size.log"
    variant "light-$size" "{\"dark\":false,\"text_size\":$size}"
done
variant blue-150 '{"text_size":150,"accent":0,"high_contrast":true}'
variant violet-150 '{"text_size":150,"accent":1,"high_contrast":true}'
variant amber-150 '{"text_size":150,"accent":3,"high_contrast":true}'
variant reduced-motion-150 '{"text_size":150,"reduce_motion":true}'
variant reduced-transparency-150 '{"text_size":150,"reduce_transparency":true}'
mv "$XDG_DATA_HOME/aurora/calendar/work.ics" "$tmp/work.ics"
variant empty '{"calendar":[],"calendar_series":[]}'

kill "$app"
wait "$app" 2>/dev/null || true
# The footer is part of the existing ribbon calendar, so opening it here
# exercises the real Shell launch path, including sibling binary discovery.
wait_for_log "$tmp/shell.log" 'layout name=ribbon.clock'
clock_x=$(awk '/layout name=ribbon.clock / {split($3,x,"="); split($5,w,"="); center=int(x[2]+w[2]/2)} END {print center}' "$tmp/shell.log")
click "$clock_x" 16
wait_for_log "$tmp/shell.log" 'calendar open'
wait_for_log "$tmp/shell.log" 'layout name=calendar.footer_open'
read -r footer_x footer_y < <(python3 - "$tmp/shell.log" <<'PY'
import re, sys
rows = re.findall(r"layout name=calendar\.footer_open\s+x=([\d.]+) y=([\d.]+) w=([\d.]+) h=([\d.]+)", open(sys.argv[1]).read())
x, y, w, h = map(float, rows[-1])
print(round(x + w / 2), round(y + h / 2))
PY
)
click "$footer_x" "$footer_y"
wait_for_log "$tmp/shell.log" 'calendar closed'
wait_for_log "$tmp/shell.log" 'layout name=calendar.last_day'
capture from-ribbon

kill "$comp"
wait "$comp" 2>/dev/null || true
set_variant '{}'
desktop 800x600 narrow --exit-after-frames 360 --test-click-frame 145 --test-click 734,111
calendar narrow
capture narrow
wait_for_log "$tmp/calendar-narrow.log" 'layout name=calendar.form '
capture narrow-form
kill "${pids[-1]}" "${pids[-2]}"
wait "${pids[-1]}" "${pids[-2]}" 2>/dev/null || true

set_variant '{"text_size":150,"high_contrast":true,"dark":false}'
desktop 800x600 narrow-large
calendar narrow-large
for control in Previous Next Today New 'Day(2026-12-08)'; do
    key 15
    expect_focus narrow-large "$control"
done
key 103
key 103
expect_focus narrow-large 'Day(2026-11-24)'
key 108
key 108
expect_focus narrow-large 'Day(2026-12-08)'
key 15
expect_focus narrow-large 'Edit(0)'
capture agenda-800x600
key 28
expect_focus narrow-large 'Field(Title)'
key 1
expect_focus narrow-large 'Edit(0)'
reverse_tab
expect_focus narrow-large 'Day(2026-12-08)'
key 15
key 15
expect_focus narrow-large 'Edit(1)'
for control in Previous Next Today New; do
    key 15
    expect_focus narrow-large "$control"
done
key 28
expect_focus narrow-large 'Field(Title)'
reverse_tab
expect_focus narrow-large Save
capture form-800x600
key 15
expect_focus narrow-large 'Field(Title)'
key 1
expect_focus narrow-large New
kill "${pids[-1]}" "${pids[-2]}"
wait "${pids[-1]}" "${pids[-2]}" 2>/dev/null || true

set_variant '{"text_size":150}'
desktop 560x650 one-column
calendar one-column
key 15
expect_focus one-column Previous
reverse_tab
expect_focus one-column 'Edit(1)'
key 28
expect_focus one-column 'Field(Title)'
reverse_tab
expect_focus one-column Save
capture form-one-column-560x650
key 15
expect_focus one-column 'Field(Title)'
key 1
expect_focus one-column 'Edit(1)'

python3 - "$out" "$tmp" <<'PY'
import json, pathlib, re, subprocess, sys
out, tmp = map(pathlib.Path, sys.argv[1:])
def rect(log, name, index=0):
    pattern = rf"layout name=calendar\.{re.escape(name)}\s+x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)"
    return tuple(map(int, re.findall(pattern, log)[index]))
def window(name):
    session = json.loads((tmp / f"session-{name}.json").read_text())
    item = next(w for w in session["windows"] if w["app_id"] == "org.aurora.Calendar")
    return tuple(item[field] for field in ("x", "y", "width", "height"))
wide = (tmp / "calendar-wide.log").read_text()
narrow = (tmp / "calendar-narrow.log").read_text()
assert window("wide") == (160, 90, 1118, 684), window("wide")
assert window("narrow") == (12, 44, 774, 508), window("narrow")
assert rect(wide, "agenda") == (826, 67, 292, 617)
first, last = rect(wide, "first_day"), rect(wide, "last_day")
assert first[:2] == (16, 107) and last[0] + last[2] == 810 and last[1] + last[3] == 668
assert 89 <= first[3] <= 91 and 89 <= last[3] <= 91
assert rect(narrow, "agenda")[:3] == (0, 455, 774)
assert rect(narrow, "first_day")[3] == 52
assert rect(wide, "form")[2] == 480
assert rect(wide, "form.date")[1] == rect(wide, "form.mode")[1]
assert rect(narrow, "form")[2] == 480
assert rect(narrow, "form.date")[1] == rect(narrow, "form.mode")[1]
for size, button, row, pad in ((125, 43, 65, 20), (150, 51, 78, 24)):
    log = (tmp / f"dark-{size}.log").read_text()
    assert rect(log, "tools.new", -1)[1::2] == (pad, button)
    assert rect(log, "agenda", -1)[:3] == (826, 2 * pad + button + 1, 292)
    first, last = rect(log, "first_day", -1), rect(log, "last_day", -1)
    assert first[0] == pad and last[0] + last[2] == 826 - pad
    assert first[3] >= row and last[3] >= row
large = (tmp / "calendar-narrow-large.log").read_text()
assert rect(large, "agenda")[:3] == (0, 668, 774)
assert rect(large, "first_day")[3] == rect(large, "last_day")[3] == 78
assert rect(large, "form")[2] == 480
assert rect(large, "form.date")[1::2] == rect(large, "form.mode")[1::2]
assert rect(large, "form.date")[3] == 51
column = (tmp / "calendar-one-column.log").read_text()
date, mode = rect(column, "form.date"), rect(column, "form.mode")
assert date[0::2] == mode[0::2] and mode[1] > date[1] + date[3]
for state in ("default-dark", "default-light", "blue", "violet", "amber", "new", "edit",
              "error", "empty", "focus", "imported", "reduced-motion", "reduced-transparency",
              "from-ribbon", "narrow", "narrow-form", "dark-125", "dark-150", "light-125",
              "light-150", "blue-150", "violet-150", "amber-150", "reduced-motion-150",
              "reduced-transparency-150", "agenda-800x600", "form-800x600",
              "form-one-column-560x650"):
    size = subprocess.check_output(["identify", "-format", "%wx%h", str(out / f"{state}.png")], text=True)
    expected = "1440x900"
    if state.startswith("narrow") or state.endswith("800x600"):
        expected = "800x600"
    if state.endswith("560x650"):
        expected = "560x650"
    assert size == expected, (state, size)
PY
echo "Standalone calendar scenes passed: $out"
