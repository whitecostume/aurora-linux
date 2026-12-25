#!/usr/bin/env bash
# UF2 end-to-end test: visible Open/New menu buttons, Open launching native
# picker (cancel preserves active tab, caret, and unsaved edits), pinned
# right-end `+` clickable even when tabs overflow, New and `+` both creating
# focused blank tabs without disturbing original content, and existing shortcuts.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --inside ]]; then
    exec env -u XDG_RUNTIME_DIR dbus-run-session -- bash "$0" --inside
fi
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-editor -p aurora-picker

tmp=$(mktemp -d /tmp/aurora-editor-uf2.XXXXXX)
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-editor aurora-picker
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_SESSION_FILE="$tmp/session.json"
export RUST_LOG=aurora_comp=info,smithay=error NO_COLOR=1
export WAYLAND_DISPLAY=wayland-editor-uf2
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora"

NOTES="$tmp/notes.txt"
printf 'hello world\nsecond line\n' >"$NOTES"

comp_log="$tmp/comp.log"
portal_log="$tmp/portal.log"
ed_log="$tmp/editor.log"
pids=()
cleanup() {
    local status=$?
    if ((status != 0)); then
        tail -n 40 -- "$ed_log" "$comp_log" "$portal_log" >&2 || true
    fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

# Place editor at (80, 60); SSD border=1, titlebar=34 -> content origin (81, 95).
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" --test-place 80,60 >"$comp_log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-portal" >"$portal_log" 2>&1 &
pids+=("$!")
wait_for_log "$portal_log" 'aurora-portal ready'

"$bin/aurora-editor" "$NOTES" >"$ed_log" 2>&1 &
pids+=("$!")
wait_for_log "$comp_log" 'mapped window'
wait_for_log "$ed_log" 'editor-state tabs=1 active=0 '

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/editor/uf2"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/ed/1" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/ed/2" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/ed/3" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]

key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}
ctrl_key() {
    call NotifyKeyboardKeycode "$session" '{}' 29 1 >/dev/null
    key "$1"
    call NotifyKeyboardKeycode "$session" '{}' 29 0 >/dev/null
}
click_layout() {
    local name="$1"
    local line x y w h
    line=$(grep "^layout name=$name " "$ed_log" | tail -1)
    [[ -n "$line" ]] || { echo "Missing layout $name" >&2; return 1; }
    read -r x y w h < <(awk '{
        for (i=1; i<=NF; i++) {
            if ($i ~ /^x=/) { split($i,a,"="); x=a[2] }
            if ($i ~ /^y=/) { split($i,a,"="); y=a[2] }
            if ($i ~ /^w=/) { split($i,a,"="); w=a[2] }
            if ($i ~ /^h=/) { split($i,a,"="); h=a[2] }
        }
        print x, y, w, h
    }' <<<"$line")
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' "$((81 + x + w / 2)).0" "$((95 + y + h / 2)).0" >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    sleep .3
}
last_state() {
    grep '^editor-state ' "$ed_log" | tail -1
}

# 1) Make an unsaved edit and advance caret (type "abc" -> caret 0:3, modified=true).
key 30; key 48; key 46 # a b c
sleep .25
before_open=$(last_state)
grep -q 'tabs=1 active=0 caret=0:3 modified=true' <<<"$before_open" || {
    echo "Unexpected state before Open: $before_open" >&2; exit 1
}

# 2) Click visible menu "Open" -> aurora-picker maps -> press Escape to cancel
#    -> active tab, caret (0:3), and unsaved edits are preserved untouched!
click_layout editor.menu.open
wait_for_log "$comp_log" 'mapped window id=2' 100
sleep .2
key 1 # Escape cancels picker
sleep .45
after_cancel=$(last_state)
grep -q 'tabs=1 active=0 caret=0:3 modified=true' <<<"$after_cancel" || {
    echo "Cancel Open did not preserve tab/caret/edits: $after_cancel" >&2; exit 1
}

# 3) Click visible menu "New" -> creates and focuses blank tab (tabs=2 active=1 chars=0).
click_layout editor.menu.new
s_new=$(last_state)
grep -q 'tabs=2 active=1 caret=0:0 modified=false lines=1' <<<"$s_new" || {
    echo "Menu New did not focus blank tab: $s_new" >&2; exit 1
}

# A round trip must bring back both the edited document and its own caret.
click_layout editor.tab.0
grep -q 'tabs=2 active=0 caret=0:3 modified=true lines=2' <<<"$(last_state)"
click_layout editor.tab.1
grep -q 'tabs=2 active=1 caret=0:0 modified=false lines=1' <<<"$(last_state)"

# 4) Verify existing shortcuts: Ctrl+N, Ctrl+T create tabs, Ctrl+W closes tab.
ctrl_key 49 # Ctrl+N -> tabs=3
sleep .25
grep -q 'tabs=3 active=2' <<<"$(last_state)" || { echo "Ctrl+N failed: $(last_state)" >&2; exit 1; }
ctrl_key 20 # Ctrl+T -> tabs=4
sleep .25
grep -q 'tabs=4 active=3' <<<"$(last_state)" || { echo "Ctrl+T failed: $(last_state)" >&2; exit 1; }
ctrl_key 17 # Ctrl+W -> tabs=3
sleep .25
grep -q 'tabs=3 ' <<<"$(last_state)" || { echo "Ctrl+W failed: $(last_state)" >&2; exit 1; }

# 5) Create overflowing tabs (10 more via Ctrl+N -> 13 tabs), then click pinned `+`
#    button at the right end of the tab strip -> creates & focuses tab 14 cleanly.
for _ in {1..10}; do
    ctrl_key 49
    sleep .08
done
sleep .25
grep -q 'tabs=13 active=12' <<<"$(last_state)" || { echo "Overflow tabs setup failed: $(last_state)" >&2; exit 1; }
click_layout editor.tab.add
s_plus=$(last_state)
grep -q 'tabs=14 active=13 caret=0:0 modified=false lines=1' <<<"$s_plus" || {
    echo "Pinned + button failed during tab overflow: $s_plus" >&2; exit 1
}

# Verify Open, New, and pinned + buttons stay non-overlapping even with 14 overflowing tabs.
python3 - "$ed_log" <<'PY'
import re, sys
from pathlib import Path
log = Path(sys.argv[1]).read_text()
def last_rect(name):
    matches = re.findall(rf"layout name={re.escape(name)} x=(\d+) y=(\d+) w=(\d+) h=(\d+)", log)
    assert matches, f"missing {name}"
    return tuple(map(int, matches[-1]))
o = last_rect("editor.menu.open")
n = last_rect("editor.menu.new")
a = last_rect("editor.tab.add")
assert o[0] + o[2] < n[0], (o, n)
assert n[0] + n[2] < a[0], (n, a)
assert a[2] >= 24 and a[3] >= 24, a
PY

echo "UF2 editor passed: visible Open/New, cancel preserves caret & edits, pinned + clickable on 14-tab overflow, shortcuts OK"
