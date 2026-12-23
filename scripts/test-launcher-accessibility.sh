#!/usr/bin/env bash
# Exercise the real keyboard path and compare launcher geometry with the Studio handoff.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
    exec dbus-run-session -- bash "$0" "$@"
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal -p aurora-open -p aurora-calendar
bin="$CARGO_TARGET_DIR/debug"
out="$ROOT/out/launcher-accessibility"
tmp="$(mktemp -d /tmp/aurora-launcher-access.XXXXXX)"
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_DATA_DIRS="$tmp/share" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_ASSET_DIR="$ROOT/resources/assets"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/applications" "$HOME/Documents"
mkdir -m 700 "$XDG_RUNTIME_DIR"

comp_pid= shell_pid= portal_pid= app_pid=
stop_desktop() {
    for pid in "$app_pid" "$portal_pid" "$shell_pid" "$comp_pid"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    comp_pid= shell_pid= portal_pid= app_pid=
}
cleanup() {
    stop_desktop
    rm -rf "$tmp"
}
trap cleanup EXIT
fail() {
    echo "Launcher accessibility: $*" >&2
    tail -n 35 "$tmp/shell.log" "$tmp/comp.log" "$tmp/portal.log" "$tmp/client.log" >&2 || true
    exit 1
}

python3 - <<'PY'
import os
import shutil
from pathlib import Path

data = Path(os.environ["XDG_DATA_HOME"])
docs = Path.home() / "Documents"
entries = [
    ("Files", "文件管理器", "files"), ("Terminal", "终端", "terminal"),
    ("Editor", "文本编辑器", "editor"), ("Store", "应用商店", "store"),
    ("Browser", "网页浏览器", "browser"), ("设置", "wifi 系统设置", "settings"),
    ("照片", "图片管理", "photos"), ("音乐", "本地播放", "music"),
    ("邮件", "收发邮件", "mail"), ("日历", "日程安排", "calendar"),
    ("计算器", "快速计算", "calc"), ("Aurora AI", "智能助手", "ai"),
]
for i, (name, desc, icon) in enumerate(entries):
    # Only the Settings fixture matches wifi on a reference-width output.
    (data/"applications"/f"org.example.Launcher{i:02}.desktop").write_text(
        f"[Desktop Entry]\nType=Application\nName={i+1:02} {name}\nComment={desc}\n"
        f"Exec=/usr/bin/false\nIcon={icon}\nCategories=Utility;\n")
bookmarks = []
for i, name in enumerate(["设计笔记.md", "项目.txt", "设计系统参考.txt", "terminal.txt"]):
    file = docs/name
    file.touch()
    bookmarks.append(f'<bookmark href="{file.as_uri()}" visited="2026-12-01T12:00:0{4-i}Z"><title>{name}</title></bookmark>')
(data/"recently-used.xbel").write_text("<xbel>" + "".join(bookmarks) + "</xbel>")
for i in range(5):
    (docs/f"wifi-{i+1:02}-notes.txt").touch()
assets = Path(os.environ["AURORA_ASSET_DIR"]) / "icons/png"
wallpapers = data / "aurora/backgrounds"
wallpapers.mkdir(parents=True)
for theme in ("dark", "light"):
    name = f"studio-{theme}-3840x2160.png"
    shutil.copyfile(assets.parent.parent/"wallpapers"/name, wallpapers/name)
for size in (16, 32, 64):
    icons = data / f"icons/Aurora/{size}x{size}/apps"
    icons.mkdir(parents=True)
    for _, _, icon in entries:
        shutil.copyfile(assets/f"apps/{icon}-{size}.png", icons/f"{icon}.png")
    if size == 16:
        for icon in ("aurora", "search", "sparkle"):
            shutil.copyfile(assets/f"system/dark/{icon}-16.png", icons/f"{icon}.png")
    if size == 32:
        shutil.copyfile(assets/"system/dark/folder-32.png", icons/"folder.png")
PY

settings="$XDG_CONFIG_HOME/aurora/settings.json"
write_settings() {
    printf '{"language":"zh-CN","text_size":%s,%s}\n' "$1" "$2" >"$settings.next"
    mv "$settings.next" "$settings"
}
object=/org/freedesktop/portal/desktop
session="$object/session/launcher/access"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora \
        --object-path "$object" --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key_state() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key() { key_state "$1" 1; key_state "$1" 0; sleep .1; }
modified() { key_state "$1" 1; key "$2"; key_state "$1" 0; }
# A previous Escape also logged a close. Wait for the current animation to
# finish before toggling again, and exclude "launcher opened <path>".
wait_closed() {
    local opens
    opens="$(grep -cx 'launcher open' "$tmp/shell.log")"
    for _ in $(seq 1 100); do
        if [[ $(grep -cx 'launcher closed' "$tmp/shell.log" || true) -eq "$opens" ]]; then
            return
        fi
        sleep .1
    done
    fail "launcher did not close after opening $opens"
}
open_launcher() {
    local count
    count="$(grep -cx 'launcher open' "$tmp/shell.log" || true)"
    modified 125 57
    for _ in $(seq 1 100); do
        if [[ $(grep -cx 'launcher open' "$tmp/shell.log" || true) -gt "$count" ]] &&
            [[ $(grep 'launcher layout focus=' "$tmp/shell.log" | tail -1) == *'focus=Search selected=0 '* ]]; then
            return
        fi
        sleep .1
    done
    fail "Super+Space did not reopen the launcher"
}
desktop() {
    stop_desktop
    export WAYLAND_DISPLAY="wayland-launcher-access-$2"
    export AURORA_SESSION_FILE="$tmp/session-$2.json"
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$1" \
        --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    comp_pid=$!
    wait_for_socket "$WAYLAND_DISPLAY" || fail "the compositor socket is absent"
    "$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
    shell_pid=$!
    wait_for_log "$tmp/shell.log" 'ribbon created' || fail "the shell did not start"
    AURORA_PORTAL_AUTO_APPROVE=1 "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
    portal_pid=$!
    wait_for_log "$tmp/portal.log" 'aurora-portal ready' || fail "RemoteDesktop did not start"
    [[ $(call CreateSession "$object/request/launcher/create" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/launcher/select" "$session" org.aurora.TestClient "{'types': <uint32 1>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/launcher/start" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}
expect() {
    wait_for_log "$tmp/shell.log" "$1" || fail "missing $1"
}
focus() {
    for _ in $(seq 1 50); do
        if [[ $(grep 'launcher layout focus=' "$tmp/shell.log" | tail -1) == *"focus=$1 selected=$2 "* ]]; then
            return
        fi
        sleep .1
    done
    fail "focus should be $1 at $2"
}
capture() {
    sleep .2
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as sock:
    sock.settimeout(8)
    sock.connect(sys.argv[1])
    sock.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(sock.makefile().readline())["ok"]
    sock.sendall(json.dumps({"kind":"screenshot","path":sys.argv[2]}).encode() + b"\n")
    assert json.loads(sock.makefile().readline())["ok"]
PY
}
geometry() {
    python3 - "$tmp/shell.log" "$1" "$2" <<'PY'
import re, sys
from pathlib import Path
log = Path(sys.argv[1]).read_text()
size, compact = int(sys.argv[2]), sys.argv[3] == 'compact'
def matches(name):
    pattern = rf'layout name={name} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)'
    return [tuple(map(int, item)) for item in re.findall(pattern, log)]
def rect(name):
    return matches(re.escape('launcher.' + name))[-1]
def rounded(n):
    return (n * size + 50) // 100
left, top = (40, 24) if compact else (200, 86)
assert rect('search') == (left, top + max(34, rounded(24)) + 20, 580, rounded(54))
assert rect('chip.0')[3] == rounded(28)
assert rect('recent.0')[3] == rounded(56)
columns = 4 if compact else 6
for index in range(columns):
    assert rect(f'tile.{index}')[1] == rect('tile.0')[1]
    assert rect(f'tile.{index}')[3] == 89 + rounded(27)
if not compact:
    assert rect('tile.6')[1] - rect('tile.0')[1] == 95 + rounded(27)
    assert rect('tile.11')[1] == rect('tile.6')[1]
PY
}
write_settings 125 '"dark":true'
desktop 1440x900 reference
open_launcher
focus Search 0
key 15
focus 'Category(0)' 0
geometry 125 wide
capture grid-dark-125
modified 42 15
focus Search 0
key 15
focus 'Category(0)' 0
write_settings 150 '"dark":true'
expect 'layout name=launcher.search x=200 y=142 w=580 h=81'
focus 'Category(0)' 0
geometry 150 wide
capture grid-dark-150
for theme in dark light blue violet amber reduced-motion reduced-transparency; do
    case "$theme" in
        dark) prefs='"dark":true' ;;
        light) prefs='"dark":false' ;;
        blue) prefs='"dark":true,"accent":0' ;;
        violet) prefs='"dark":true,"accent":1' ;;
        amber) prefs='"dark":true,"accent":3' ;;
        reduced-motion) prefs='"dark":true,"reduce_motion":true' ;;
        reduced-transparency) prefs='"dark":true,"reduce_transparency":true' ;;
    esac
    if [[ "$theme" == light ]]; then
        write_settings 125 "$prefs"
        capture grid-light-125
    fi
    write_settings 150 "$prefs"
    capture "grid-$theme-150"
done
key 1
wait_closed
open_launcher
focus Search 0
for code in 17 23 33 23; do key "$code"; done # wifi
expect 'launcher search "wifi": 1 apps, 1 settings, 5 files'
key 108
focus Result 0
expect 'layout name=launcher.group.App'
expect 'layout name=launcher.group.Setting'
expect 'layout name=launcher.group.File'
write_settings 125 '"dark":true'
expect 'layout name=launcher.result.0 x=200 y=309 w=1040 h=55'
capture search-dark-125
write_settings 150 '"dark":true'
expect 'layout name=launcher.result.0 x=200 y=337 w=1040 h=66'
capture search-dark-150
write_settings 125 '"dark":false'
capture search-light-125
write_settings 150 '"dark":false'
capture search-light-150

write_settings 150 '"dark":false,"high_contrast":true'
desktop 800x600 compact
"$bin/aurora-calendar" >"$tmp/client.log" 2>&1 &
app_pid=$!
wait_for_log "$tmp/client.log" 'layout name=calendar.last_day' || fail "the originating app did not map"
open_launcher
focus Search 0
geometry 150 compact
key 108
focus Result 0
key 108
focus Result 4
key 107
focus Result 11
capture compact-grid-150
modified 42 15
focus Result 10
key 102
focus Result 0
modified 42 68 # Shift+F10
expect 'layout name=launcher.menu.focus .* h=42'
key 108
capture compact-menu-150
key 1
focus Result 0
key 1
wait_closed
key 15
wait_for_log "$tmp/client.log" 'layout name=calendar.focus.Previous' || fail "Escape did not restore the originating app"
open_launcher
focus Search 0
for code in 17 23 33 23; do key "$code"; done
key 108
focus Result 0
key 107
focus Result 6
expect 'layout name=launcher.result.6 .* h=66'
capture compact-search-150
# Sample the outline above the final row, outside its selected background.
row_y="$(sed -n 's/^layout name=launcher.result.6 x=40 y=\([0-9]*\) w=720 h=66$/\1/p' "$tmp/shell.log" | tail -1)"
ring="$(convert "$out/compact-search-150.png" -crop "80x4+400+$((row_y - 4))" +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '$3 > $2 + 30 && $2 < 100 { n += $1+0 } END { print n+0 }')"
(( ring >= 80 )) || fail "the focused row has no visible outline"
modified 42 15
focus Result 5
key 107
focus Result 6
key 28
expect 'launcher opened .*wifi-05-notes.txt'
wait_closed

open_launcher
focus Search 0
for _ in 1 2 3 4; do key 44; done # zzzz
key 108
focus Result 0
expect 'layout name=launcher.ai .* h=108'
capture no-matches-150
key 28
expect 'smart centre open tab=Ai'
echo "Launcher accessibility passed: $out"
