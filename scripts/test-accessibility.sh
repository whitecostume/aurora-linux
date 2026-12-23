#!/usr/bin/env bash
# Reference layouts and real keyboard input for Settings → Accessibility.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-settings -p aurora-portal

tmp=$(mktemp -d /tmp/aurora-accessibility.XXXXXX)
out="$PWD/out/accessibility"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_LAYOUT_DUMP=1 AURORA_ASSET_DIR="$PWD/resources/assets"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$out"
settings="$XDG_CONFIG_HOME/aurora/settings.json"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 20 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

desktop() {
    export WAYLAND_DISPLAY="aurora-a11y-$1"
    comp_log="$tmp/comp-$1.log"
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$2" \
        --socket "$WAYLAND_DISPLAY" >"$comp_log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
}

capture() {
    sleep .20
    rm -f -- "$out/$1.png"
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(20)
    connection.connect(sys.argv[1])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    request = {"kind": "screenshot", "path": sys.argv[2]}
    connection.sendall(json.dumps(request).encode() + b"\n")
    reply = json.loads(connection.makefile().readline())
    assert reply["ok"], reply
PY
    wait_for_log "$comp_log" "portal screenshot written .*$1.png"
}

# Preference edits only persist changed keys. Seed the value whose
# preservation the size picker checks before toggling contrast.
printf '%s\n' '{"dark":true,"accent":2,"language":"zh-CN","text_size":100,"high_contrast":false}' >"$settings"
desktop wide 1120x720
comp=${pids[-1]}
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
pids+=("$!")
"$bin/aurora-settings" --accessibility >"$tmp/wide.log" 2>&1 &
app=$!
pids+=("$app")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/wide.log" 'name=accessibility.transparency'
wait_for_log "$tmp/portal.log" 'aurora-portal ready'
wait_for_log "$comp_log" 'mapped window'

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/a11y/scene"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/a11y/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/a11y/two" "$session" org.aurora.TestClient "{'types': <uint32 1>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/a11y/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
    sleep .07
}
expect() {
    python3 - "$settings" "$1" <<'PY'
import json, sys
actual = json.load(open(sys.argv[1]))
for key, value in json.loads(sys.argv[2]).items():
    assert actual.get(key) == value, (key, actual.get(key), value)
PY
}

# Tab enters the content. Enter opens the size picker, whose Esc restores
# focus without persisting the highlighted option.
key 15
capture dark-100
key 28
key 108
key 1
key 28
key 108
key 28
expect '{"text_size":125,"high_contrast":false}'
capture dark-125
key 28
key 108
key 28
expect '{"text_size":150,"high_contrast":false}'
capture dark-150
key 15
key 57
expect '{"text_size":150,"high_contrast":true}'
capture dark-contrast
key 15
key 57
key 15
key 57
expect '{"reduce_motion":true,"reduce_transparency":true}'
capture reduced

variant() {
    local name="$1" patch="$2"
    python3 - "$settings" "$patch" <<'PY'
import json, os, sys
path = sys.argv[1]
settings = dict(json.load(open(path)), **json.loads(sys.argv[2]))
with open(path + ".new", "w") as stream:
    json.dump(settings, stream)
os.replace(path + ".new", path)
PY
    sleep .35
    capture "$name"
}
variant light-100 '{"dark":false,"text_size":100,"high_contrast":false,"reduce_motion":false,"reduce_transparency":false}'
variant light-125 '{"text_size":125}'
variant light-150 '{"text_size":150}'
variant light-contrast '{"high_contrast":true}'
variant blue '{"dark":true,"accent":0,"text_size":100}'
variant violet '{"accent":1}'
variant amber '{"accent":3}'

kill "$app" "$comp"
wait "$app" "$comp" 2>/dev/null || true
printf '%s\n' '{"dark":false,"accent":2,"text_size":150,"high_contrast":true,"language":"zh-CN"}' >"$settings"
export AURORA_SESSION_FILE="$tmp/narrow.json"
desktop narrow 800x600
"$bin/aurora-settings" --accessibility >"$tmp/narrow.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/narrow.log" 'name=accessibility.transparency'
wait_for_log "$comp_log" 'mapped window'
capture narrow-contrast

python3 - "$out" "$tmp" <<'PY'
from pathlib import Path
import re
import subprocess
import sys
out, tmp = map(Path, sys.argv[1:])
def rects(file, name):
    pattern = rf"layout name=accessibility\.{name} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)"
    return [tuple(map(int, match)) for match in re.findall(pattern, file.read_text())]
wide, narrow = tmp / "wide.log", tmp / "narrow.log"
assert {34, 43, 51} <= {item[3] for item in rects(wide, "size")}
assert {item[2] for item in rects(wide, "sidebar")} == {224, 240}
assert {item[2] for item in rects(narrow, "sidebar")} == {176}
assert rects(narrow, "size")[0][3] == 51
assert rects(wide, "size")[0][1] < rects(wide, "contrast")[0][1] < rects(wide, "motion")[0][1] < rects(wide, "transparency")[0][1]
assert max(r[3] for r in rects(wide, "card")) > min(r[3] for r in rects(wide, "card"))

def rgb(name, size):
    data = subprocess.check_output(["convert", str(out / f"{name}.png"), "-depth", "8", "rgb:-"])
    assert len(data) == size[0] * size[1] * 3, name
    return data
def contains(data, color):
    return sum(pixel == color for pixel in zip(*[iter(data)] * 3))
def pixel(data, width, x, y):
    offset = (y * width + x) * 3
    return tuple(data[offset:offset+3])
for theme, edge in (("dark", (134, 155, 145)), ("light", (98, 119, 108))):
    image = rgb(f"{theme}-contrast", (1120, 720))
    assert contains(image, edge) > 100, theme
    assert pixel(image, 1120, 600, 8) == ((17, 24, 27) if theme == "dark" else (244, 247, 245))
for name, color in (("blue", (111, 168, 255)), ("violet", (167, 139, 250)), ("amber", (245, 185, 76))):
    assert contains(rgb(name, (1120, 720)), color) > 10, name
assert contains(rgb("narrow-contrast", (800, 600)), (98, 119, 108)) > 100
assert contains(rgb("dark-150", (1120, 720)), (61, 219, 160)) > 100
PY
echo "Accessibility scenes passed: $out"
