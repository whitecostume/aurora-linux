#!/usr/bin/env bash
# Drive the notification drawer through a real Wayland seat on an isolated bus.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
if [[ "${1:-}" != --private-bus ]]; then
    exec dbus-run-session -- bash "$0" --private-bus
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal -p aurora-calendar -p aurora-notify
bin="$CARGO_TARGET_DIR/debug"
out="$ROOT/out/notification-accessibility"
tmp="$(mktemp -d /tmp/aurora-notification-access.XXXXXX)"
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
mkdir -p "$out" "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_STATE_HOME/aurora"
mkdir -m 700 "$XDG_RUNTIME_DIR"
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share"

comp_pid= shell_pid= portal_pid= calendar_pid=
stop_desktop() {
    for pid in "$calendar_pid" "$portal_pid" "$shell_pid" "$comp_pid"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    comp_pid= shell_pid= portal_pid= calendar_pid=
}
trap 'stop_desktop; rm -rf "$tmp"' EXIT
trap 'tail -n 35 "$tmp/shell.log" "$tmp/comp.log" "$tmp/portal.log" >&2 || true' ERR

object=/org/freedesktop/portal/desktop
session="$object/session/notifications/access"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora \
        --object-path "$object" --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key_state() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key() { key_state "$1" 1; key_state "$1" 0; sleep .12; }
modified() { key_state "$1" 1; key "$2"; key_state "$1" 0; }
tab() { for ((i=0; i<$1; i++)); do key 15; done; }
settings="$XDG_CONFIG_HOME/aurora/settings.json"
history="$XDG_STATE_HOME/aurora/notifications.json"
write_settings() {
    printf '{"language":"zh-CN","text_size":%s,%s}\n' "$1" "$2" >"$settings.next"
    mv "$settings.next" "$settings"
}
seed() {
    python3 - "$history" "$1" <<'PY'
import json
import sys
import time
from pathlib import Path

now = int(time.time())
def notice(app, title, body, age, read=False):
    return dict(app=app, title=title, body=body, at=now-age, read=read)

rows = [
    notice("Photos", "截图已保存", "图片/截图 · 屏幕截图 15:08", 86460, True),
    notice("Calendar", "设计评审", "16:00 – 17:00 · 线上会议", 7200, True),
    notice("Store", "Aurora 41.2 可用", "包含 12 项修复，建议今晚重启", 3600),
    notice("Files", "传输完成", "3 个文件已复制到「文稿」", 1800),
]
if sys.argv[2] == "long":
    rows.insert(0, notice("Other", "[Şýšţém ñöţïfïçåţïöñ — åççéššïbïļïţý ţéšţ]", "应用没有可用图标。", 172800, True))
    rows += [
        notice("Files", "Vorbereitungen für die automatische Datensicherung auf dem externen Laufwerk abgeschlossen",
               "Arquivos sincronizados com sucesso. Você pode conferir os detalhes na pasta de documentos compartilhados.", 120),
        notice("Store", "Aurora 41.2 已下载完成，包含内核 6.14.4 与 12 项安全修复，建议今晚重启以完成部署",
               "更新包 1.8 GB 已验证签名；重启后自动回滚窗口为 30 天。详细变更可在更新历史中查看。", 60),
    ]
Path(sys.argv[1]).write_text(json.dumps({"notices": rows}, ensure_ascii=False))
PY
}
expect() { wait_for_log "$tmp/shell.log" "$1"; }
focus() {
    for _ in $(seq 1 50); do
        if [[ $(grep '^notifications focus ' "$tmp/shell.log" | tail -1) == "notifications focus $1 scroll="* ]]; then
            return
        fi
        sleep .1
    done
    echo "Expected focus on $1" >&2
    return 1
}
desktop() {
    stop_desktop
    export WAYLAND_DISPLAY="wayland-notification-access-$2"
    export AURORA_SESSION_FILE="$tmp/session-$2.json"
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$1" \
        --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    comp_pid=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
    shell_pid=$!
    expect 'ribbon created'
    AURORA_PORTAL_AUTO_APPROVE=1 "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
    portal_pid=$!
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    [[ $(call CreateSession "$object/request/notifications/create" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/notifications/select" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/notifications/start" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}
capture() {
    sleep .3
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json
import socket
import sys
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
    python3 - "$tmp/shell.log" "$@" <<'PY'
import re
import sys
from pathlib import Path

log = Path(sys.argv[1]).read_text()
size, screen_h, index = map(int, sys.argv[2:])
def rect(name):
    pattern = rf"layout name=notifications\.{re.escape(name)} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)"
    return tuple(map(int, re.findall(pattern, log)[-1]))
def scaled(px):
    return (px * size + 50) // 100
top = {100:101, 125:116, 150:130}[size]
row_h = scaled(52 if size == 100 else 60)
viewport, footer = rect("viewport"), rect("footer")
assert viewport == (17, top, 369, screen_h - 14 - scaled(30) - 10 - top), viewport
assert footer == (17, screen_h - 14 - scaled(30), 369, scaled(30)), footer
assert rect("badge")[3] == scaled(12)
assert rect("dnd") == (17, top, 369, scaled(42))
heading = rect("section.today")
assert heading == (19, top + scaled(42) + 15, 365, scaled(13))
assert rect(f"row.{index}") == (17, heading[1] + heading[3] + 5, 369, row_h)
assert rect(f"dismiss.{index}")[2:] == (scaled(26), scaled(26))
if screen_h == 900:
    assert rect("section.earlier")[1] == rect(f"row.{index}")[1] + 3 * row_h + 15
    assert rect("row.0")[1] == rect("section.earlier")[1] + scaled(13) + 5
PY
}

seed normal
write_settings 125 '"dark":true'
desktop 1440x900 reference
modified 125 49 # Super+N through the compositor's normal keyboard shortcut.
expect 'smart centre open tab=Notifications'
tab 6
focus 'Notice(3)'
geometry 125 900 3
capture dark-125
write_settings 150 '"dark":true'
expect 'notifications.dnd x=17 y=130 w=369 h=63'
focus 'Notice(3)'
geometry 150 900 3
capture dark-150
for variant in light blue violet amber reduced-motion reduced-transparency dark-high-contrast; do
    case "$variant" in
        light) prefs='"dark":false' ;;
        blue) prefs='"dark":true,"accent":0' ;;
        violet) prefs='"dark":true,"accent":1' ;;
        amber) prefs='"dark":true,"accent":3' ;;
        reduced-motion) prefs='"dark":true,"reduce_motion":true' ;;
        reduced-transparency) prefs='"dark":true,"reduce_transparency":true' ;;
        dark-high-contrast) prefs='"dark":true,"high_contrast":true' ;;
    esac
    if [[ "$variant" == light ]]; then
        write_settings 125 "$prefs"
        sleep .45
        capture light-125
    fi
    write_settings 150 "$prefs"
    sleep .45
    capture "$variant-150"
done
write_settings 100 '"dark":true'
expect 'notifications.dnd x=17 y=101 w=369 h=42'
geometry 100 900 3
capture dark-100
write_settings 150 '"dark":true'
sleep .45
key 102
focus Close
modified 42 15
focus OpenSettings
key 15
focus Close
tab 4
focus Dnd
key 57
grep -q '"dnd": true' "$settings"
capture dnd-150
key 28
grep -q '"dnd": false' "$settings"
key 108
focus 'Notice(3)'
key 57
python3 - "$history" <<'PY'
import json
import sys
notices = json.load(open(sys.argv[1]))["notices"]
assert notices[-1]["read"] and not notices[-2]["read"]
PY
tab 2
focus 'Notice(2)'
key 28
modified 42 15
modified 42 15
focus 'Notice(3)'
capture all-read-150
key 15
focus 'DismissNotice(3)'
key 28
focus 'DismissNotice(2)'
modified 42 15
focus 'Notice(2)'
python3 - "$history" <<'PY'
import json
import sys
notices = json.load(open(sys.argv[1]))["notices"]
assert len(notices) == 3 and all(notice["read"] for notice in notices)
PY
key 102
tab 4
focus Dnd
key 57
"$bin/aurora-notify" --title "Quiet arrival" --body "Keep in history"
expect 'do not disturb: toast suppressed'
focus Dnd
key 15
focus 'Notice(3)'
key 15
focus 'DismissNotice(3)'
key 28
focus 'DismissNotice(2)'

stop_desktop
seed long
write_settings 125 '"dark":false,"high_contrast":true'
desktop 800x600 compact
"$bin/aurora-calendar" >"$tmp/calendar.log" 2>&1 &
calendar_pid=$!
wait_for_log "$tmp/calendar.log" 'layout name=calendar.last_day'
modified 125 49
tab 6
focus 'Notice(6)'
geometry 125 600 6
expect 'notifications lines index=6 title=2 body=2'
capture compact-long-125
write_settings 150 '"dark":false,"high_contrast":true'
expect 'notifications.dnd x=17 y=130 w=369 h=63'
geometry 150 600 6
capture compact-long-150
python3 - "$out" <<'PY'
import subprocess
import sys
from pathlib import Path
out = Path(sys.argv[1])
def luminance(rgb):
    channels = [channel / 255 for channel in rgb]
    linear = [value / 12.92 if value <= .04045 else ((value + .055) / 1.055) ** 2.4 for value in channels]
    return sum(value * weight for value, weight in zip(linear, (.2126,.7152,.0722)))
for name, anchor in (("compact-long-150", 398), ("dark-high-contrast-150", 1038)):
    pattern = f"8x2+{anchor + 361}+153"
    pixels = subprocess.check_output(["convert", str(out / f"{name}.png"), "-crop", pattern, "-depth", "8", "rgb:-"])
    samples = [luminance(pixels[i:i+3]) for i in range(0, len(pixels), 3)]
    ratios = [(max(a,b)+.05)/(min(a,b)+.05) for a,b in zip(samples[:8],samples[8:])]
    assert sum(ratio >= 3 for ratio in ratios) >= 6, (name, ratios)
PY
key 107
focus OpenSettings
modified 42 15
focus ClearAll
modified 42 15
focus 'DismissNotice(0)'
capture compact-end-150
python3 - "$tmp/shell.log" "$out/compact-end-150.png" <<'PY'
import re
import subprocess
import sys
from pathlib import Path
log = Path(sys.argv[1]).read_text()
assert int(re.findall(r"notifications focus DismissNotice\(0\) scroll=(\d+)", log)[-1]) > 0
_, row_y, _, row_h = map(int, re.findall(r"layout name=notifications.row.0 x=(\d+) y=(\d+) w=(\d+) h=(\d+)", log)[-1])
assert row_y >= 130 and row_y + row_h <= 531 and row_h == 90
x, y, w = map(int, re.findall(r"layout name=notifications.focus x=(\d+) y=(\d+) w=(\d+) h=\d+", log)[-1])
data = subprocess.check_output(["convert", sys.argv[2], "-crop", f"{w-12}x2+{398+x+6}+{y}", "-depth", "8", "rgb:-"])
assert sum(max(data[i:i+3]) < 100 for i in range(0, len(data), 3)) >= w-12
PY
call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
call NotifyPointerMotion "$session" '{}' 600.0 300.0 >/dev/null
call NotifyPointerAxis "$session" '{}' 0.0 -1000.0 >/dev/null
sleep .4
geometry 150 600 6
call NotifyPointerMotion "$session" '{}' -500.0 0.0 >/dev/null
key 107
focus OpenSettings
modified 42 15
focus ClearAll
key 57
focus OpenSettings
expect 'notifications.empty'
capture compact-empty-150
modified 42 15
focus Dnd
key 1
expect 'smart centre closed'
key 15
wait_for_log "$tmp/calendar.log" 'layout name=calendar.focus.Previous'

stop_desktop
desktop 800x600 persisted
modified 125 49
expect 'notifications.empty'
python3 - "$history" <<'PY'
import json
import sys
assert json.load(open(sys.argv[1]))["notices"] == []
PY
echo "Notification accessibility passed: $out"
