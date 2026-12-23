#!/usr/bin/env bash
# UF4 cursor regression test: native Wayland and XWayland third-party cursor
# transitions (blank arrow -> link hand -> text I-beam -> blank arrow -> link
# hand -> straight out of window with no lingering hand -> custom wl_surface
# with hotspot -> hidden cursor -> resize edge -> titlebar drag).
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --inside ]]; then
    exec env -u XDG_RUNTIME_DIR dbus-run-session -- bash "$0" --inside
fi
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-test-client

tmp=$(mktemp -d /tmp/aurora-uf4-cursor.XXXXXX)
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-test-client
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_PORTAL_AUTO_APPROVE=1 AURORA_CURSOR_LOG=1
export AURORA_SESSION_FILE="$tmp/session.json"
export RUST_LOG=aurora_comp=info,smithay=error
export WAYLAND_DISPLAY=wayland-uf4-cursor
mkdir -m 700 "$XDG_RUNTIME_DIR" "$tmp/shots"
mkdir -p "$XDG_CONFIG_HOME/aurora"

comp_log="$tmp/comp.log"
portal_log="$tmp/portal.log"
client_log="$tmp/client.log"
pids=()
cleanup() {
    local status=$?
    if ((status != 0)); then
        tail -n 50 -- "$comp_log" "$portal_log" "$client_log" >&2 || true
    fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

# Place the 400x300 Wayland client at (120, 100): SSD border=1, titlebar=34 ->
# content origin = (121, 135), content spans x=[121..521], y=[135..435].
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" --test-place 120,100 >"$comp_log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-portal" >"$portal_log" 2>&1 &
pids+=("$!")
wait_for_log "$portal_log" 'aurora-portal ready'

"$bin/aurora-test-client" --uf4-cursor-zones --width 400 --height 300 --color 182028 >"$client_log" 2>&1 &
pids+=("$!")
wait_for_log "$comp_log" 'mapped window'

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/uf4/cursor"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/uf4/1" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/uf4/2" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/uf4/3" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]

move_to() {
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' "$1.0" "$2.0" >/dev/null
    sleep .2
}
shot() {
    local path="$tmp/shots/$1.png"
    rm -f "$path"
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$path" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(10)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    conn.sendall(json.dumps({"kind": "screenshot", "path": sys.argv[2]}).encode() + b"\n")
    reply = json.loads(conn.makefile().readline())
    assert reply["ok"], reply
PY
    wait_for_log "$comp_log" "portal screenshot written .*$1.png"
}

OX=121
OY=135
# 1) Native Wayland Chrome-like sequence:
#    blank (Arrow) -> link (Pointer) -> text input (Text) -> blank (Arrow)
move_to $((OX + 40)) $((OY + 120))
shot wl-arrow
move_to $((OX + 120)) $((OY + 120))
shot wl-pointer
move_to $((OX + 200)) $((OY + 120))
shot wl-text
move_to $((OX + 40)) $((OY + 120))
shot wl-arrow-back

# 2) Move onto link (Pointer), then straight OUT of the window onto background:
#    must immediately revert to Arrow with zero lingering hand!
move_to $((OX + 120)) $((OY + 120))
move_to 700 500
shot wl-outside-arrow

# 3) Custom magenta wl_surface cursor with hotspot (6, 6) -> verify magenta pixels
#    around pointer (OX+280, OY+120) offset by hotspot!
move_to $((OX + 280)) $((OY + 120))
shot wl-custom

# 4) Hidden cursor zone -> verify cursor disappears (no white cursor pixels).
move_to $((OX + 360)) $((OY + 120))
shot wl-hidden

# 5) Move straight from custom/hidden out of window -> Arrow must be restored!
move_to 700 500
shot wl-outside-after-hidden

# 6) Resize edge (right border x=120+1+400=521) -> Horizontal resize cursor.
move_to 521 250
shot wl-resize

# 7) Titlebar drag (Grab::Move) -> Grabbing cursor.
move_to 250 115
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
move_to 300 130
shot wl-grab
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null

# Verify logs AND real rendered pixels across every transition!
python3 - "$tmp/shots" "$comp_log" <<'PY'
import subprocess, sys
from pathlib import Path

shots = Path(sys.argv[1])
log = Path(sys.argv[2]).read_text()

# Verify compositor logged the exact Wayland transitions.
for expected in (
    "cursor=named:Default",
    "cursor=named:Pointer",
    "cursor=named:Text",
    "cursor=surface",
    "cursor=hidden",
):
    assert expected in log, f"missing {expected} in compositor log"

def crop_bytes(name, x, y, w=36, h=36):
    return subprocess.check_output([
        "convert", str(shots / f"{name}.png"),
        "-crop", f"{w}x{h}+{x}+{y}", "+repage", "rgb:-"
    ])

def white_count(rgb):
    return sum(1 for i in range(0, len(rgb), 3) if rgb[i] > 235 and rgb[i+1] > 235 and rgb[i+2] > 235)

def magenta_count(rgb):
    return sum(1 for i in range(0, len(rgb), 3) if rgb[i] > 230 and rgb[i+1] < 40 and rgb[i+2] > 230)

arrow = crop_bytes("wl-arrow", 121 + 40 - 16, 135 + 120 - 16)
pointer = crop_bytes("wl-pointer", 121 + 120 - 16, 135 + 120 - 16)
text = crop_bytes("wl-text", 121 + 200 - 16, 135 + 120 - 16)
arrow_back = crop_bytes("wl-arrow-back", 121 + 40 - 16, 135 + 120 - 16)
outside1 = crop_bytes("wl-outside-arrow", 700 - 16, 500 - 16)
outside2 = crop_bytes("wl-outside-after-hidden", 700 - 16, 500 - 16)
custom = crop_bytes("wl-custom", 121 + 280 - 10, 135 + 120 - 10, 24, 24)
hidden = crop_bytes("wl-hidden", 121 + 360 - 16, 135 + 120 - 16)
resize = crop_bytes("wl-resize", 521 - 16, 250 - 16)
grab = crop_bytes("wl-grab", 300 - 16, 130 - 16)

assert white_count(arrow) >= 20, "arrow cursor missing"
assert white_count(pointer) >= 20, "pointer hand cursor missing"
assert white_count(text) >= 12, "text I-beam cursor missing"
assert arrow != pointer, "pointer hand cursor rendered identically to arrow"
assert arrow != text, "text I-beam cursor rendered identically to arrow"
assert pointer != text, "pointer hand cursor rendered identically to text I-beam"
assert arrow == arrow_back, "returning to blank did not restore exact arrow cursor"
assert white_count(outside1) >= 20 and outside1 == outside2, "arrow not restored cleanly outside window"
assert magenta_count(custom) >= 200, f"custom wl_surface cursor not drawn (magenta={magenta_count(custom)})"
assert white_count(hidden) == 0, f"hidden cursor still drew {white_count(hidden)} white pixels"
assert white_count(resize) >= 20 and resize != arrow, "resize cursor missing or fell back to arrow"
assert white_count(grab) >= 20 and grab != arrow, "drag grabbing cursor missing or fell back to arrow"
PY

echo "UF4 Wayland cursor regression passed: arrow, pointer hand, I-beam, leave-reset, custom surface+hotspot, hidden, resize, drag"

# Phase 2: XWayland cursor regression (XC_left_ptr -> XC_hand2 -> XC_xterm ->
# XC_left_ptr -> leave window) when Xwayland and libX11 are present.
if command -v Xwayland >/dev/null && python3 -c 'import ctypes; ctypes.CDLL("libX11.so.6")' 2>/dev/null; then
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
    comp_log="$tmp/comp-x11.log"
    portal_log="$tmp/portal-x11.log"
    x11_log="$tmp/x11-client.log"
    xdisp_file="$tmp/xwayland-display"
    rm -f "$xdisp_file"
    export WAYLAND_DISPLAY=wayland-uf4-x11
    export AURORA_XWAYLAND_DISPLAY_FILE="$xdisp_file"
    "$bin/aurora-comp" --backend headless --size 1440x900 \
        --socket "$WAYLAND_DISPLAY" --test-place 120,100 >"$comp_log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    for _ in {1..100}; do [[ -s "$xdisp_file" ]] && break; sleep .05; done
    if [[ -s "$xdisp_file" ]]; then
        XDISP="$(<"$xdisp_file")"
        "$bin/aurora-portal" >"$portal_log" 2>&1 &
        pids+=("$!")
        wait_for_log "$portal_log" 'aurora-portal ready'
        DISPLAY="$XDISP" python3 -u - <<'PY' >"$x11_log" 2>&1 &
import ctypes, time
libx11 = ctypes.CDLL("libX11.so.6")
libx11.XOpenDisplay.restype = ctypes.c_void_p
dpy = libx11.XOpenDisplay(None)
assert dpy, "XOpenDisplay failed"
scr = libx11.XDefaultScreen(dpy)
root = libx11.XRootWindow(dpy, scr)
win = libx11.XCreateSimpleWindow(dpy, root, 0, 0, 360, 260, 0, 0, 0x182028)
libx11.XSelectInput(dpy, win, 1 << 6)  # PointerMotionMask
# Standard X11 cursorfont shapes: XC_left_ptr=68, XC_hand2=60, XC_xterm=152
c_arrow = libx11.XCreateFontCursor(dpy, 68)
c_hand = libx11.XCreateFontCursor(dpy, 60)
c_text = libx11.XCreateFontCursor(dpy, 152)
libx11.XDefineCursor(dpy, win, c_arrow)
libx11.XMapWindow(dpy, win)
libx11.XFlush(dpy)
print("x11-mapped", flush=True)
class XMotionEvent(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int), ("serial", ctypes.c_ulong), ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p), ("window", ctypes.c_ulong), ("root", ctypes.c_ulong),
        ("subwindow", ctypes.c_ulong), ("time", ctypes.c_ulong),
        ("x", ctypes.c_int), ("y", ctypes.c_int), ("x_root", ctypes.c_int), ("y_root", ctypes.c_int),
        ("state", ctypes.c_uint), ("is_hint", ctypes.c_char), ("same_screen", ctypes.c_int),
    ]
class XEvent(ctypes.Union):
    _fields_ = [("type", ctypes.c_int), ("xmotion", XMotionEvent), ("pad", ctypes.c_long * 24)]
ev = XEvent()
last = None
while True:
    libx11.XNextEvent(dpy, ctypes.byref(ev))
    if ev.type == 6:  # MotionNotify
        x = ev.xmotion.x
        cur = c_arrow if x < 120 else (c_hand if x < 240 else c_text)
        if cur != last:
            last = cur
            libx11.XDefineCursor(dpy, win, cur)
            libx11.XFlush(dpy)
PY
        pids+=("$!")
        wait_for_log "$x11_log" '^x11-mapped$' 100
        wait_for_log "$comp_log" 'X11.*mapped|mapped window' 100
        session="$object/session/uf4/x11"
        [[ $(call CreateSession "$object/request/x11/1" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
        [[ $(call SelectDevices "$object/request/x11/2" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
        [[ $(call Start "$object/request/x11/3" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
        move_to $((OX + 60)) $((OY + 100))
        shot x11-arrow
        move_to $((OX + 180)) $((OY + 100))
        shot x11-hand
        move_to $((OX + 300)) $((OY + 100))
        shot x11-text
        move_to $((OX + 60)) $((OY + 100))
        shot x11-arrow-back
        move_to $((OX + 180)) $((OY + 100))
        move_to 700 500
        shot x11-outside
        python3 - "$tmp/shots" "$comp_log" <<'PY'
import subprocess, sys
from pathlib import Path
shots = Path(sys.argv[1])
log = Path(sys.argv[2]).read_text()
assert "cursor=surface" in log, "XWayland did not set wl_surface cursor"
def crop_bytes(name, x, y):
    return subprocess.check_output([
        "convert", str(shots / f"{name}.png"), "-crop", f"36x36+{x}+{y}", "+repage", "rgb:-"
    ])
def white_count(rgb):
    return sum(1 for i in range(0, len(rgb), 3) if rgb[i] > 235 and rgb[i+1] > 235 and rgb[i+2] > 235)
a = crop_bytes("x11-arrow", 121 + 60 - 16, 135 + 100 - 16)
h = crop_bytes("x11-hand", 121 + 180 - 16, 135 + 100 - 16)
t = crop_bytes("x11-text", 121 + 300 - 16, 135 + 100 - 16)
a2 = crop_bytes("x11-arrow-back", 121 + 60 - 16, 135 + 100 - 16)
out = crop_bytes("x11-outside", 700 - 16, 500 - 16)
assert a != h and h != t and a != t, "XWayland cursor shapes did not change between arrow/hand/text"
assert a == a2, "XWayland arrow not restored on blank area"
assert white_count(out) >= 20, "compositor arrow missing after leaving XWayland link"
PY
        echo "UF4 XWayland cursor regression passed: XC_left_ptr, XC_hand2, XC_xterm, leave-reset"
    fi
fi
