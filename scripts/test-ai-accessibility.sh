#!/usr/bin/env bash
# Exercise the AI drawer and permission focus with real Wayland keyboard input.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
if [[ "${1:-}" != --private-bus ]]; then
    exec dbus-run-session -- bash "$0" --private-bus
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal -p aurora-ai -p aurora-calendar
bin="$CARGO_TARGET_DIR/debug"
out="$ROOT/out/ai-accessibility"
tmp="$(mktemp -d /tmp/aurora-ai-access.XXXXXX)"
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
mkdir -p "$out" "$HOME/Downloads" "$HOME/Documents" "$XDG_CONFIG_HOME/aurora" "$XDG_STATE_HOME/aurora"
mkdir -m 700 "$XDG_RUNTIME_DIR"
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share"

comp_pid= shell_pid= portal_pid= calendar_pid= ai_pid=
stop_desktop() {
    for pid in "$calendar_pid" "$portal_pid" "$shell_pid" "$comp_pid" "$ai_pid"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    comp_pid= shell_pid= portal_pid= calendar_pid= ai_pid=
    rm -f "$XDG_RUNTIME_DIR/aurora-ai.sock"
}
trap 'stop_desktop; rm -rf "$tmp"' EXIT
trap 'tail -n 40 "$tmp/shell.log" "$tmp/comp.log" "$tmp/portal.log" "$tmp/ai.log" >&2 || true' ERR

object=/org/freedesktop/portal/desktop
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora \
        --object-path "$object" --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key_state() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key() { key_state "$1" 1; key_state "$1" 0; sleep .10; }
shift_tab() { key_state 42 1; key 15; key_state 42 0; }
tab() { for ((i=0; i<$1; i++)); do key 15; done; }
expect() { wait_for_log "$tmp/shell.log" "$1" 100; }
focus() {
    for _ in $(seq 1 50); do
        if [[ $(grep '^ai focus ' "$tmp/shell.log" | tail -1) == "ai focus $1 scroll="* ]]; then
            return
        fi
        sleep .1
    done
    echo "Expected AI focus on $1" >&2
    return 1
}
settings="$XDG_CONFIG_HOME/aurora/settings.json"
write_settings() {
    printf '{"language":"zh-CN","text_size":%s,%s}\n' "$1" "$2" >"$settings.next"
    mv "$settings.next" "$settings"
}
history="$XDG_STATE_HOME/aurora/ai-history.json"
seed() {
    python3 - "$history" "$1" <<'PY'
import json
import sys
import time
from pathlib import Path

examples = [
    ("Vorbereitungen für die automatische Datensicherung auf dem externen Laufwerk abgeschlossen",
     "Arquivos sincronizados com sucesso. Você pode conferir os detalhes na pasta de documentos compartilhados."),
    ("连接第二块屏幕", "DisplayPort · 2560×1440"),
    ("截屏并标注", "图片/截图 · 已保存"),
]
now = int(time.time())
rows = [
    dict(plan_id=f"fixture-{i}", summary=examples[i % 3][0], detail=examples[i % 3][1],
         status="done", time=now - i * 3600)
    for i in range(int(sys.argv[2]))
]
Path(sys.argv[1]).write_text(json.dumps({"entries": rows}, ensure_ascii=False))
PY
}
desktop() {
    stop_desktop
    export WAYLAND_DISPLAY="wayland-ai-access-$2"
    export AURORA_SESSION_FILE="$tmp/session-$2.json"
    if [[ "$2" != error ]]; then
        AURORA_AI_TEST_RESUME_FILE="$tmp/resume" "$bin/aurora-ai" >"$tmp/ai.log" 2>&1 &
        ai_pid=$!
        wait_for_socket aurora-ai.sock
    fi
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$1" \
        --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    comp_pid=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    if [[ "$2" == compact ]]; then
        "$bin/aurora-calendar" >"$tmp/calendar.log" 2>&1 &
        calendar_pid=$!
        wait_for_log "$tmp/calendar.log" 'layout name=calendar.last_day'
    fi
    AURORA_AI_TAB=1 "$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
    shell_pid=$!
    expect 'smart centre open tab=Ai'
    AURORA_PORTAL_AUTO_APPROVE=1 "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
    portal_pid=$!
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    session="$object/session/ai_access/$2"
    [[ $(call CreateSession "$object/request/ai_access/create" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/ai_access/select" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/ai_access/start" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}
capture() {
    sleep .45
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json
import socket
import sys
with socket.socket(socket.AF_UNIX) as sock:
    sock.settimeout(8)
    sock.connect(sys.argv[1])
    sock.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(sock.makefile().readline())["ok"]
    sock.sendall(json.dumps({"kind": "screenshot", "path": sys.argv[2]}).encode() + b"\n")
    assert json.loads(sock.makefile().readline())["ok"]
PY
}
geometry() {
    python3 - "$tmp/shell.log" "$@" <<'PY'
import re
import sys
from pathlib import Path

log = Path(sys.argv[1]).read_text()
size, screen_h = map(int, sys.argv[2:4])
def rect(name):
    pattern = rf"layout name=ai\.{re.escape(name)} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)"
    return tuple(map(int, re.findall(pattern, log)[-1]))
def px(value):
    return (value * size + 50) // 100
top = {125: 116, 150: 130}[size]
viewport, footer = rect("viewport"), rect("footer")
assert viewport == (17, top, 369, screen_h - 14 - px(30) - px(10) - top), viewport
assert footer == (17, screen_h - 14 - px(30), 369, px(30)), footer
assert rect("input")[3] == px(44)
assert rect("card")[3] == 2 * px(11) + sum(map(px, (28, 9, 44, 8, 22, 8, 10)))
if sys.argv[4] == "context":
    assert rect("history.row.2")[3] == px(42)
    assert not re.search(r"layout name=ai\.history\.row\.3 ", log)
    assert rect("context")[3] == 2 * px(9) + sum(map(px, (28, 1, 20)))
    if screen_h == 600:
        assert max(int(n) for n in re.findall(r"ai focus AiPrompt\(5\) scroll=(\d+)", log)) > 0
        focus = rect("focus")
        assert top <= focus[1] and focus[1] + focus[3] <= top + viewport[3], focus
        context = rect("context")
        assert context[1] + context[3] <= top + viewport[3], context
elif sys.argv[4] == "history":
    first, last = rect("history.row.0"), rect("history.row.7")
    assert last[1] - first[1] == 7 * px(42)
    assert top <= last[1] and last[1] + last[3] <= top + viewport[3], last
elif sys.argv[4] == "progress":
    progress = rect("progress")
    assert progress[3] == px(134)
    assert progress[1] + progress[3] <= top + viewport[3], progress
PY
}

seed 8
write_settings 125 '"dark":true'
desktop 1440x900 wide
expect 'layout name=ai.history.row.2 '
focus AiFocus
capture dark-125
geometry 125 900 context
write_settings 150 '"dark":true'
expect 'ai.input x=34 .* h=66'
capture dark-150
geometry 150 900 context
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
        capture light-125
    fi
    write_settings 150 "$prefs"
    capture "$variant-150"
done

write_settings 150 '"dark":false,"high_contrast":true'
desktop 800x600 compact
expect 'layout name=ai.history.row.2 '
focus AiFocus
key 108 # Down leaves the prompt and selects Send.
focus AiSend
shift_tab
focus AiFocus
tab 7
focus 'AiPrompt(5)'
capture compact-context-150
geometry 150 600 context
write_settings 125 '"dark":false'
expect 'ai.input x=31 .* h=55'
capture compact-context-125
geometry 125 600 context
write_settings 150 '"dark":false'
key 107 # End on a button moves to the fixed footer.
focus AiShowHistory
key 57
expect 'layout name=ai.history.row.7 '
focus AiShowHistory
call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
call NotifyPointerMotion "$session" '{}' 600.0 300.0 >/dev/null
call NotifyPointerAxis "$session" '{}' 0.0 1000.0 >/dev/null
capture compact-history-150
geometry 150 600 history
tab 1
focus Close
key 107
focus AiShowHistory
key 57
focus AiShowHistory
key 102
focus Close
tab 6
focus 'AiPrompt(0)'

write_settings 150 '"dark":true'
for file in notes.md plan.txt quote.pdf screenshot.png; do
    printf 'AI accessibility fixture\n' >"$HOME/Downloads/$file"
done
key 28
expect 'ai modal focus Cancel'
key 28
expect 'ai modal closed'
focus 'AiPrompt(0)'
[[ $(find "$HOME/Downloads" -maxdepth 1 -type f | wc -l) == 4 ]]
key 28
shift_tab
expect 'ai modal focus Close'
shift_tab
expect 'ai modal focus Allow'
key 57
expect 'ai progress drawn: done=1$'
focus 'AiPrompt(0)'
tab 4
focus AiBackgroundRun
capture compact-progress-150
geometry 150 600 progress
key 57
expect 'ai run backgrounded:'
focus AiFocus
touch "$tmp/resume"
expect 'ai done:'
key 1
expect 'smart centre closing'
sleep .35
key 15
wait_for_log "$tmp/calendar.log" 'layout name=calendar.focus.Previous'

stop_desktop
seed 0
write_settings 150 '"dark":true'
desktop 1440x900 empty
expect 'layout name=ai.history.empty '
capture empty-150
desktop 1440x900 error
key 16 # A plain prompt is sufficient to report that the service is absent.
key 28
expect 'layout name=ai.error '
capture error-150
echo "AI drawer accessibility passed: $out"
