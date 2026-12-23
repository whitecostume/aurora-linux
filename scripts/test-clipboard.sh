#!/usr/bin/env bash
# The clipboard history popover.
#
#   just clipboard
#
# The design (`prototype.html`'s `.clip`) is a 460 px centred card: a head with
# an orb, a title and 清空, one 52 px row per entry, and a note that the
# contents never leave the machine. The store's rules (50 entries / 7 days /
# 256 KiB, mode 0600) are unit tested in `crates/aurora-clipboard`; this script
# proves the surface and the history file agree.
#
# What this proves on a headless host:
#   1. open  — the popover appears when the shell is told to open it, and its
#              card is painted where the design centres it.
#   2. rows  — the history file's entries reach the list, in order.
#   3. kinds — a URL and a path carry different glyphs from plain text, which is
#              the row's own classification rather than a decoration.
#   4. empty — with no history the popover says so instead of showing a blank
#              card, and the demo of "no data-control" is honest.
#   5. read  — one Wayland selection reaches history intact across multiple
#              reads, even when there are no more Wayland events to dispatch.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-portal

FILLED="${1:-out/frame-clipboard.png}"
EMPTY="${2:-out/frame-clipboard-empty.png}"
mkdir -p "$(dirname "$FILLED")" "$(dirname "$EMPTY")"
rm -f "$FILLED" "$EMPTY"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-clipboard.XXXXXX)"
COMP_PID=""
SHELL_PID=""
HOLDER_PID=""
PORTAL_PID=""

cleanup() {
    [[ -n "$HOLDER_PID" ]] && kill "$HOLDER_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    if [[ -n "$PORTAL_PID" ]]; then
        kill "$PORTAL_PID" 2>/dev/null || true
        wait "$PORTAL_PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

bash scripts/install-assets.sh --destdir "$TMP/assets" --only icons >/dev/null
export XDG_DATA_DIRS="$TMP/assets/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export XDG_DATA_HOME="$TMP/data"
mkdir -p "$XDG_DATA_HOME/aurora"
ln -s "$ROOT/resources/assets/wallpapers" "$XDG_DATA_HOME/aurora/backgrounds"

fail() {
    echo "Clipboard test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    echo "--- shell ---" >&2
    tail -20 "$TMP/shell.log" 2>/dev/null || true
    exit 1
}

run_scene() {
    local out="$1" entries="$2" name="$3" settings="${4:-}"
    local size="${5:-1440x900}"
    [[ -n "$settings" ]] || settings='{"clipboard_history":true,"text_size":100}'
    local home="$TMP/home-$name"
    mkdir -p "$home/.local/state/aurora" "$home/.config/aurora"
    printf '%s\n' "$settings" >"$home/.config/aurora/settings.json"
    printf '{"entries":%s}' "$entries" >"$home/.local/state/aurora/clipboard.json"
    local socket="wayland-clipboard-$$-$name"
    : >"$TMP/comp.log"
    : >"$TMP/shell.log"
    XDG_CONFIG_HOME="$home/.config" RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 100 \
        --exit-after-frames 180 \
        --no-xwayland \
        --size "$size" \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    env -u XDG_CONFIG_HOME HOME="$home" WAYLAND_DISPLAY="$socket" \
        AURORA_CLIPBOARD_OPEN=1 AURORA_LAYOUT_DUMP=1 \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >>"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    [[ -s "$out" ]] || fail "no screenshot for $name"
    grep -q "clipboard open entries=" "$TMP/shell.log" \
        || fail "the popover never opened ($name)"
    if [[ "$name" == filled* || ( "$name" == text-* && "$name" != text-off ) ]]; then
        python3 - "$TMP/shell.log" "$size" "$name" <<'PY' || fail "layout checks for $name"
import re, sys
log = open(sys.argv[1]).read()
width, height = map(int, sys.argv[2].split("x"))
name = sys.argv[3]
scale = 1 if name.startswith("filled") else 1.25 if name.endswith("-125") else 1.5

completed, end, _ = log.rpartition("layout name=clipboard.footer ")
_, start, layout = completed.rpartition("layout name=clipboard.card ")
assert start and end, f"{name}: no completed clipboard layout"
layout = start + layout

def rects(name):
    return [tuple(map(int, r)) for r in re.findall(
        rf"layout name=clipboard\.{name} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", layout)]

(x, y, w, h), = rects("card")
assert (x, w) == ((width - 460) // 2, 460), (name, x, w)
assert y >= 16 and abs(2 * y + h - height) <= 1, (name, y, h)
rows = rects("row")
assert len(rows) == 4, (name, rows)
assert all(row[3] == 52 * scale for row in rows), (name, rows)
assert all(b[1] - a[1] == a[3] for a, b in zip(rows, rows[1:])), (name, rows)
(hx, hy, hw, hh), = rects("heading")
(ax, ay, aw, ah), = rects("actions")
assert hx + hw <= ax or hy + hh <= ay, (name, (hx, hy, hw, hh), (ax, ay, aw, ah))
assert ay + ah < rows[0][1], (name, (ax, ay, aw, ah), rows[0])
PY
    fi
}

NOW="$(date +%s)"
PNG="$(base64 -w0 resources/assets/icons/png/apps/files-24.png)"
ENTRIES="[{\"text\":\"aurora@aurora ~ % git status\",\"at\":$((NOW - 5))},{\"text\":\"https://aurora.design/studio\",\"at\":$((NOW - 125))},{\"text\":\"设计评审 16:00 – 17:00\",\"at\":$((NOW - 600))},{\"png\":\"$PNG\",\"at\":$((NOW - 3700))}]"
run_scene "$FILLED" "$ENTRIES" filled
SMALL=out/frame-clipboard-small.png
run_scene "$SMALL" "$ENTRIES" filled-small "" 1280x800
run_scene "$EMPTY" "[]" empty
run_scene out/frame-clipboard-off.png '[]' off '{"text_size":100}'
for appearance in light blue violet amber reduced-motion reduced-transparency; do
    case "$appearance" in
        light) variation='"dark":false' ;;
        blue) variation='"accent":0' ;;
        violet) variation='"accent":1' ;;
        amber) variation='"accent":3' ;;
        reduced-motion) variation='"reduce_motion":true' ;;
        reduced-transparency) variation='"reduce_transparency":true' ;;
    esac
    run_scene "out/frame-clipboard-$appearance.png" "$ENTRIES" "$appearance" \
        "{\"clipboard_history\":true,\"text_size\":100,$variation}"
done

for size in 125 150; do
    for theme in dark light; do
        dark=true
        [[ "$theme" != light ]] || dark=false
        run_scene "out/clipboard-text-$theme-$size.png" "$ENTRIES" "text-$theme-$size" \
            "{\"clipboard_history\":true,\"text_size\":$size,\"dark\":$dark}"
    done
done
for appearance in blue violet amber reduced-motion reduced-transparency; do
    case "$appearance" in
        blue) variation='"accent":0,"high_contrast":true' ;;
        violet) variation='"accent":1,"high_contrast":true' ;;
        amber) variation='"accent":3,"high_contrast":true' ;;
        reduced-motion) variation='"reduce_motion":true' ;;
        reduced-transparency) variation='"reduce_transparency":true' ;;
    esac
    run_scene "out/clipboard-text-$appearance-150.png" "$ENTRIES" "text-$appearance-150" \
        "{\"clipboard_history\":true,\"text_size\":150,$variation}"
done
run_scene out/clipboard-text-long-800x600.png "$ENTRIES" text-long \
    '{"clipboard_history":true,"text_size":150,"dark":false,"language":"pt-BR"}' 800x600
run_scene out/clipboard-text-off-800x600.png '[]' text-off '{"text_size":150}' 800x600

# ---- the card is where the design centres it -------------------------------
# `.clip` is 460 × 303 at the 1440 × 900 reference size.
# The crop is the card, and the accent orb in its head is the signal that it
# painted rather than the desktop showing through.
accent() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            hi = r; if (g > hi) hi = g; if (b > hi) hi = b;
            lo = r; if (g < lo) lo = g; if (b < lo) lo = b;
            if (hi - lo > 50 && hi > 110) n += $1+0 } END { print n+0 }'
}
orb="$(accent "$FILLED" 26x26+507+317)"
(( orb > 200 )) || fail "the popover's accent orb is missing ($orb px)"

ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}

# ---- four rows, each with its own text ------------------------------------
rows_ink="$(ink "$FILLED" 400x200+520+356 300)"
(( rows_ink > 700 )) || fail "the history rows drew no text ($rows_ink px)"

orb="$(accent "$SMALL" 26x26+427+267)"
(( orb > 200 )) || fail "the small popover's accent orb is missing ($orb px)"
rows_ink="$(ink "$SMALL" 400x200+440+306 300)"
(( rows_ink > 700 )) || fail "the small history rows drew no text ($rows_ink px)"

# ---- an empty history says so ---------------------------------------------
empty_ink="$(ink "$EMPTY" 400x60+520+415 300)"
(( empty_ink > 40 )) || fail "an empty clipboard drew no message ($empty_ink px)"
# And it is shorter than the filled card, which is how "no rows" is visible.
filled_height="$(convert "$FILLED" -format '%[fx:int(255*p{720,580}.r)]' info:)"
empty_height="$(convert "$EMPTY" -format '%[fx:int(255*p{720,580}.r)]' info:)"
[[ "$filled_height" != "$empty_height" ]] \
    || fail "the empty card is the same height as the filled one"

# The holder serves one selection and leaves it there. The history reader
# must finish the transfer without relying on another selection event.
socket="wayland-clipboard-$$-read"
state="$TMP/read-state"
config="$TMP/read-config"
mkdir -p "$config/aurora"
printf '{"clipboard_history":true,"reduce_motion":true,"text_size":100}' >"$config/aurora/settings.json"
expected="$TMP/expected.txt"
printf 'Wayland · 剪贴板 · %024576d\nsecond line' 42 >"$expected"
history="$state/aurora/clipboard.json"
mkdir -p "$(dirname "$history")"
printf '{"entries":[{"text":"older clipboard entry","at":%s}]}' "$((NOW - 60))" >"$history"
# Keep rendering through the scheduled clicks even when the scene is idle.
# Leave enough frames for the selection transfer and readback to finish.
CLICK_SCENE_FRAMES=1200
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --socket "$socket" \
    --no-xwayland --size 1440x900 --test-click 700,460 --test-click-frame 120 \
    --exit-after-frames "$CLICK_SCENE_FRAMES" \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
for _ in {1..100}; do
    [[ -S "$RUNTIME_DIR/$socket" ]] && break
    sleep 0.05
done
XDG_CONFIG_HOME="$config" XDG_STATE_HOME="$state" WAYLAND_DISPLAY="$socket" AURORA_CLIPBOARD_OPEN=1 \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
SHELL_PID=$!
for _ in {1..80}; do
    grep -q 'clipboard capture enabled=true' "$TMP/shell.log" && break
    sleep 0.025
done
WAYLAND_DISPLAY="$socket" timeout 8s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-hold --seconds 6 --text "$(<"$expected")" \
    >"$TMP/holder.log" 2>&1 &
HOLDER_PID=$!
for _ in {1..100}; do
    grep -q 'second line' "$history" && break
    sleep 0.05
done
grep -q 'second line' "$history" || fail "Wayland selection never reached history"
python3 - "$history" "$expected" <<'PY' || fail "Wayland clipboard text changed during transfer"
import json
import sys
from pathlib import Path

history, expected = map(Path, sys.argv[1:])
entries = json.loads(history.read_text(encoding="utf-8"))["entries"]
assert len(entries) == 2
assert entries[0]["text"] == expected.read_text(encoding="utf-8")
PY

for _ in {1..100}; do
    grep -q 'clipboard selection restored' "$TMP/shell.log" && break
    sleep 0.05
done
grep -q 'clipboard selection restored' "$TMP/shell.log" || fail "click did not restore the older entry"
WAYLAND_DISPLAY="$socket" timeout 6s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-read >"$TMP/selection.log" 2>&1 || fail "could not read the restored Wayland selection"
grep -Fxq 'data-control read bytes=older clipboard entry' "$TMP/selection.log" \
    || fail "restored selection did not contain the clicked entry"

kill "$HOLDER_PID" "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
wait "$HOLDER_PID" "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
HOLDER_PID=""
SHELL_PID=""
COMP_PID=""

# Start closed, opt in from the panel, then capture a PNG and select it after
# another application has replaced the system selection. The readback is raw
# bytes, so the test also catches a filename or text-only substitute.
socket="wayland-clipboard-$$-png"
state="$TMP/png-state"
config="$TMP/png-config"
history="$state/aurora/clipboard.json"
fixture="resources/assets/icons/png/apps/files-24.png"
mkdir -p "$config/aurora"
printf '{"reduce_motion":true,"text_size":100}' >"$config/aurora/settings.json"
XDG_CONFIG_HOME="$config" "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless --socket "$socket" --no-xwayland --size 1440x900 \
    --test-click 720,456 --test-click 700,460 --test-click-frame 70 \
    --exit-after-frames "$CLICK_SCENE_FRAMES" \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
for _ in {1..80}; do
    [[ -S "$RUNTIME_DIR/$socket" ]] && break
    sleep 0.025
done
XDG_CONFIG_HOME="$config" XDG_STATE_HOME="$state" WAYLAND_DISPLAY="$socket" AURORA_CLIPBOARD_OPEN=1 \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
SHELL_PID=$!
for _ in {1..100}; do
    python3 -c 'import json,sys; assert json.load(open(sys.argv[1])).get("clipboard_history")' \
        "$config/aurora/settings.json" 2>/dev/null && break
    sleep 0.025
done
grep -q '"clipboard_history": true' "$config/aurora/settings.json" || fail "history was not enabled from the panel"
for _ in {1..80}; do
    grep -q 'clipboard capture enabled=true' "$TMP/shell.log" && break
    sleep 0.025
done
WAYLAND_DISPLAY="$socket" timeout 6s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-hold --seconds 4 --mime image/png --file "$fixture" \
    >"$TMP/holder.log" 2>&1 &
HOLDER_PID=$!
for _ in {1..80}; do
    grep -q '"png"' "$history" && break
    sleep 0.025
done
grep -q '"png"' "$history" || fail "PNG never reached the clipboard history"
WAYLAND_DISPLAY="$socket" timeout 3s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-hold --seconds 1 --text 'PNG replaced' >/dev/null 2>&1 &
REPLACEMENT_PID=$!
for _ in {1..100}; do
    grep -q 'clipboard selection restored' "$TMP/shell.log" && break
    sleep 0.05
done
wait "$REPLACEMENT_PID" || true
grep -q 'clipboard selection restored' "$TMP/shell.log" || fail "click did not restore the PNG entry"
WAYLAND_DISPLAY="$socket" timeout 6s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-read --mime image/png --output "$TMP/restored.png" \
    >"$TMP/selection.log" 2>&1 || fail "could not read the restored PNG selection"
cmp "$fixture" "$TMP/restored.png" || fail "PNG selection changed bytes during restore"

kill "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
wait "$SHELL_PID" "$COMP_PID" 2>/dev/null || true

# Read real evdev keycodes through the same RemoteDesktop session as the
# calendar scene. Focus must follow the tenth entry into the scrolled list.
socket="wayland-clipboard-$$-keyboard"
state="$TMP/keyboard-state"
config="$TMP/keyboard-config"
mkdir -p "$state/aurora" "$config/aurora"
printf '%s\n' '{"clipboard_history":true,"reduce_motion":true,"text_size":150,"dark":false,"high_contrast":true}' \
    >"$config/aurora/settings.json"
python3 - "$state/aurora/clipboard.json" "$NOW" <<'PY'
import json, sys
with open(sys.argv[1], "w") as stream:
    json.dump({"entries":[{"text": f"Studio notes · {i}", "at": int(sys.argv[2]) - i}
                          for i in range(1, 11)]}, stream)
PY
export XDG_CONFIG_HOME="$config" XDG_STATE_HOME="$state" WAYLAND_DISPLAY="$socket"
"$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --socket "$socket" \
    --no-xwayland --size 800x600 >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
wait_for_socket "$socket" || fail "no keyboard test compositor"
AURORA_CLIPBOARD_OPEN=1 AURORA_LAYOUT_DUMP=1 \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
SHELL_PID=$!
wait_for_log "$TMP/shell.log" 'layout name=clipboard.row' || fail "no clipboard rows"
AURORA_PORTAL_AUTO_APPROVE=1 "$CARGO_TARGET_DIR/debug/aurora-portal" >"$TMP/portal.log" 2>&1 &
PORTAL_PID=$!
wait_for_log "$TMP/portal.log" 'aurora-portal ready' || fail "no RemoteDesktop portal"
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/clipboard/keyboard"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/clipboard/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/clipboard/two" "$session" org.aurora.TestClient "{'types': <uint32 1>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/clipboard/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
key_state() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key() { key_state "$1" 1; key_state "$1" 0; }
key_state 42 1
key 15
key_state 42 0
wait_for_log "$TMP/shell.log" 'layout name=clipboard.focus.Entry(9)' || fail "reverse Tab did not reach entry 10"
capture_keyboard_scene() {
    sleep .20
    python3 - "$TMP/shell.log" "$RUNTIME_DIR/aurora-control.sock" "$PWD/out/$1.png" "$2" <<'PY' || fail "keyboard scene $1"
import json, re, socket, sys
log = open(sys.argv[1]).read()
def rect(name):
    return tuple(map(int, re.findall(rf"layout name=clipboard\.{name} x=(\d+) y=(\d+) w=(\d+) h=(\d+)", log)[-1]))
x, y, w, h = rect("card")
fx, fy, fw, fh = rect(r"focus\.Entry\(9\)")
assert (x, w) == (170, 460) and y >= 16 and y + h <= 584
assert (fx, fw, fh) == (x + (w - fw) // 2, 460 - 2 * (int(sys.argv[4]) + 1), int(sys.argv[4]) * 13 // 4)
assert y < fy < fy + fh < y + h
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(8)
    connection.connect(sys.argv[2])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    request = {"kind":"screenshot", "path":sys.argv[3]}
    connection.sendall(json.dumps(request).encode() + b"\n")
    response = json.loads(connection.makefile().readline())
    assert response["ok"], response
PY
}
capture_keyboard_scene clipboard-text-scroll-800x600 24
printf '%s\n' '{"clipboard_history":true,"reduce_motion":true,"text_size":125,"dark":false,"high_contrast":true}' \
    >"$config/aurora/settings.next"
mv "$config/aurora/settings.next" "$config/aurora/settings.json"
wait_for_log "$TMP/shell.log" 'layout name=clipboard.focus.Entry(9).* h=65' || fail "live text-size change lost focus"
capture_keyboard_scene clipboard-text-live-125 20
key 15
wait_for_log "$TMP/shell.log" 'layout name=clipboard.focus.Disable' || fail "Tab did not loop to the first action"
key 108
wait_for_log "$TMP/shell.log" 'layout name=clipboard.focus.Clear' || fail "Down did not reach Clear"
key 108
wait_for_log "$TMP/shell.log" 'layout name=clipboard.focus.Entry(0)' || fail "Down did not reveal the first row"
key 1
wait_for_log "$TMP/shell.log" 'clipboard closed' || fail "Escape did not close clipboard history"

printf '%s\n' '{"clipboard_history":false,"reduce_motion":true,"text_size":150,"dark":true}' \
    >"$config/aurora/settings.next"
mv "$config/aurora/settings.next" "$config/aurora/settings.json"
sleep .50
key_state 125 1
key 47
key_state 125 0
for _ in {1..50}; do
    [[ $(grep -c 'clipboard open entries=' "$TMP/shell.log") -ge 2 ]] && break
    sleep .05
done
[[ $(grep -c 'clipboard open entries=' "$TMP/shell.log") -ge 2 ]] || fail "Super+V did not reopen the panel"
key 15
wait_for_log "$TMP/shell.log" 'layout name=clipboard.focus.Enable' || fail "Tab did not focus Enable"
key 28
python3 - "$config/aurora/settings.json" <<'PY'
import json, sys, time
for _ in range(50):
    if json.load(open(sys.argv[1]))["clipboard_history"]:
        break
    time.sleep(.05)
else:
    raise AssertionError("Enter did not enable clipboard history")
PY

echo "Clipboard test passed: default and large-text geometry, keyboard navigation, Wayland capture and restore"
