#!/usr/bin/env bash
# Standalone Calendar at the Studio desktop and compact reference sizes.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-calendar -p aurora-portal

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
    "language": "zh-CN", "dark": true, "accent": 2,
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
python3 - "$settings" <<'PY'
import json, sys
settings = json.load(open(sys.argv[1]))
event = next(entry for entry in settings["calendar_series"] if entry["title"] == "foo")
assert event["date"] == "2026-12-08" and event["start"] == event["end"] == "", event
edited = next(entry for entry in settings["calendar_series"] if entry["id"] == 1)
assert edited["title"] == "f" and edited["repeat"] == "weekly" and edited["zone"] == "Asia/Shanghai", edited
assert settings["calendar"][0]["title"] == "整理发布说明"
PY
click 342 350

variant() {
    local name="$1" patch="$2"
    python3 - "$settings" "$tmp/fixture.json" "$patch" <<'PY'
import json, os, sys
settings = dict(json.load(open(sys.argv[2])), **json.loads(sys.argv[3]))
path = sys.argv[1]
with open(path + ".new", "w") as stream:
    json.dump(settings, stream)
os.replace(path + ".new", path)
PY
    sleep 1.15
    capture "$name"
}
variant default-light '{"dark":false}'
variant blue '{"accent":0}'
variant violet '{"accent":1}'
variant amber '{"accent":3}'
variant reduced-motion '{"reduce_motion":true}'
variant reduced-transparency '{"reduce_transparency":true}'
mv "$XDG_DATA_HOME/aurora/calendar/work.ics" "$tmp/work.ics"
variant empty '{"calendar":[],"calendar_series":[]}'

kill "$app"
wait "$app" 2>/dev/null || true
# The footer is part of the existing ribbon calendar, so opening it here
# exercises the real Shell launch path, including sibling binary discovery.
click 1234 16
wait_for_log "$tmp/shell.log" 'calendar open'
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
cp "$tmp/fixture.json" "$settings"
desktop 800x600 narrow --exit-after-frames 360 --test-click-frame 145 --test-click 734,111
calendar narrow
capture narrow
wait_for_log "$tmp/calendar-narrow.log" 'layout name=calendar.form '
capture narrow-form

python3 - "$out" "$tmp" <<'PY'
import json, pathlib, re, subprocess, sys
out, tmp = map(pathlib.Path, sys.argv[1:])
def rect(log, name):
    pattern = rf"layout name=calendar\.{name}\s+x=([\d.]+) y=([\d.]+) w=([\d.]+) h=([\d.]+)"
    return tuple(map(float, re.findall(pattern, log)[0]))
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
for state in ("default-dark", "default-light", "blue", "violet", "amber", "new", "edit",
              "error", "empty", "focus", "imported", "reduced-motion", "reduced-transparency",
              "from-ribbon", "narrow", "narrow-form"):
    size = subprocess.check_output(["identify", "-format", "%wx%h", str(out / f"{state}.png")], text=True)
    assert size == ("800x600" if state.startswith("narrow") else "1440x900"), (state, size)
PY
echo "Standalone calendar scenes passed: $out"
