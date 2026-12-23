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
export AURORA_PORTAL_AUTO_APPROVE=1 AURORA_CURSOR_LOG=1 NO_COLOR=1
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
move_to 1100 750
shot wl-outside-arrow

# 3) Custom magenta wl_surface cursor with hotspot (6, 6) -> verify magenta pixels
#    around pointer (OX+280, OY+120) offset by hotspot!
move_to $((OX + 280)) $((OY + 120))
shot wl-custom

# 4) Hidden cursor zone -> verify cursor disappears (no white cursor pixels).
move_to $((OX + 360)) $((OY + 120))
shot wl-hidden

# 5) Move straight from custom/hidden out of window -> Arrow must be restored!
move_to 1100 750
shot wl-outside-after-hidden

# 6) Resize edge (right border x=120+1+800=921) -> Horizontal resize cursor.
move_to 921 250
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
outside1 = crop_bytes("wl-outside-arrow", 1100 - 16, 750 - 16)
outside2 = crop_bytes("wl-outside-after-hidden", 1100 - 16, 750 - 16)
custom = crop_bytes("wl-custom", 121 + 280 - 10, 135 + 120 - 10, 24, 24)
hidden = crop_bytes("wl-hidden", 121 + 360 - 16, 135 + 120 - 16)
resize = crop_bytes("wl-resize", 921 - 16, 250 - 16)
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
libx11.XOpenDisplay.argtypes = [ctypes.c_char_p]
libx11.XOpenDisplay.restype = ctypes.c_void_p
libx11.XDefaultScreen.argtypes = [ctypes.c_void_p]
libx11.XRootWindow.argtypes = [ctypes.c_void_p, ctypes.c_int]
libx11.XRootWindow.restype = ctypes.c_ulong
libx11.XCreateSimpleWindow.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_ulong,
]
libx11.XCreateSimpleWindow.restype = ctypes.c_ulong
libx11.XSelectInput.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_long]
libx11.XCreateFontCursor.argtypes = [ctypes.c_void_p, ctypes.c_uint]
libx11.XCreateFontCursor.restype = ctypes.c_ulong
libx11.XDefineCursor.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong]
libx11.XMapWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
libx11.XFlush.argtypes = [ctypes.c_void_p]
libx11.XNextEvent.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
libx11.XTranslateCoordinates.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
]
dpy = libx11.XOpenDisplay(None)
assert dpy, "XOpenDisplay failed"
scr = libx11.XDefaultScreen(dpy)
root = libx11.XRootWindow(dpy, scr)
win = libx11.XCreateSimpleWindow(dpy, root, 0, 0, 360, 260, 0, 0, 0x182028)
# Standard X11 cursorfont shapes: XC_left_ptr=68, XC_hand2=60, XC_xterm=152
c_arrow = libx11.XCreateFontCursor(dpy, 68)
c_hand = libx11.XCreateFontCursor(dpy, 60)
c_text = libx11.XCreateFontCursor(dpy, 152)
libx11.XDefineCursor(dpy, win, c_arrow)
for idx, cur in enumerate((c_arrow, c_hand, c_text)):
    sub = libx11.XCreateSimpleWindow(dpy, win, idx * 120, 0, 120, 260, 0, 0, 0x182028)
    libx11.XDefineCursor(dpy, sub, cur)
    libx11.XMapWindow(dpy, sub)
libx11.XMapWindow(dpy, win)
libx11.XFlush(dpy)
time.sleep(0.35)
rx, ry, child = ctypes.c_int(), ctypes.c_int(), ctypes.c_ulong()
libx11.XTranslateCoordinates(dpy, win, root, 0, 0, ctypes.byref(rx), ctypes.byref(ry), ctypes.byref(child))
print(f"x11-mapped {rx.value} {ry.value}", flush=True)
time.sleep(60)
PY
        pids+=("$!")
        wait_for_log "$x11_log" '^x11-mapped ' 100
        wait_for_log "$comp_log" 'X11 window mapped' 100
        read -r _ XOX XOY < <(grep '^x11-mapped ' "$x11_log" | head -1)
        session="$object/session/uf4/x11"
        [[ $(call CreateSession "$object/request/x11/1" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
        [[ $(call SelectDevices "$object/request/x11/2" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
        [[ $(call Start "$object/request/x11/3" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
        # Move smoothly inside the X11 window (blank -> hand -> text -> blank -> hand -> outside).
        move_to $((XOX + 60)) $((XOY + 100))
        shot x11-arrow
        call NotifyPointerMotion "$session" '{}' 120.0 0.0 >/dev/null; sleep .25
        shot x11-hand
        call NotifyPointerMotion "$session" '{}' 120.0 0.0 >/dev/null; sleep .25
        shot x11-text
        call NotifyPointerMotion "$session" '{}' -240.0 0.0 >/dev/null; sleep .25
        shot x11-arrow-back
        call NotifyPointerMotion "$session" '{}' 120.0 0.0 >/dev/null; sleep .15
        move_to 1100 750
        shot x11-outside
        python3 - "$tmp/shots" "$comp_log" "$XOX" "$XOY" <<'PY'
import subprocess, sys
from pathlib import Path
shots = Path(sys.argv[1])
log = Path(sys.argv[2]).read_text()
xox, xoy = int(sys.argv[3]), int(sys.argv[4])
assert "cursor=surface" in log, "XWayland did not set wl_surface cursor"
def crop_bytes(name, x, y):
    return subprocess.check_output([
        "convert", str(shots / f"{name}.png"), "-crop", f"36x36+{x}+{y}", "+repage", "rgb:-"
    ])
def white_count(rgb):
    return sum(1 for i in range(0, len(rgb), 3) if rgb[i] > 235 and rgb[i+1] > 235 and rgb[i+2] > 235)
a = crop_bytes("x11-arrow", xox + 60 - 16, xoy + 100 - 16)
h = crop_bytes("x11-hand", xox + 180 - 16, xoy + 100 - 16)
t = crop_bytes("x11-text", xox + 300 - 16, xoy + 100 - 16)
a2 = crop_bytes("x11-arrow-back", xox + 60 - 16, xoy + 100 - 16)
out = crop_bytes("x11-outside", 1100 - 16, 750 - 16)
assert a != h and h != t and a != t, (
    f"XWayland cursor shapes did not change (origin={xox},{xoy} "
    f"a==h:{a==h} h==t:{h==t} a==t:{a==t} w=({white_count(a)},{white_count(h)},{white_count(t)}))"
)
assert a == a2, "XWayland arrow not restored on blank area"
assert white_count(out) >= 20, "compositor arrow missing after leaving XWayland link"
PY
        echo "UF4 XWayland cursor regression passed: XC_left_ptr, XC_hand2, XC_xterm, leave-reset"
    fi
fi
