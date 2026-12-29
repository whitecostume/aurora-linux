#!/usr/bin/env bash
# UF44: Bidirectional Wayland <-> XWayland (XDND v5) drag-and-drop bridge.
#
# Verifies:
#   1. Wayland -> X11: dragging a file with spaces and CJK characters from a
#      native Wayland source onto an X11 XdndAware=5 window delivers XdndEnter,
#      XdndPosition, XdndDrop, SelectionNotify (`text/uri-list`), and completes
#      with XdndFinished.
#   2. Escape over an X11 target sends XdndLeave, cancels the Wayland source,
#      and leaves no grab deadlock.
#   3. X11 -> Wayland: an X11 client owning XdndSelection drags onto the
#      compositor's XdndAware drop proxy over `aurora-editor`, serves
#      `text/uri-list`, opens the file in `aurora-editor`, and receives
#      XdndFinished(accepted=1).
set -euo pipefail
trap 'echo "dnd-xwayland failed on line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh

if ! command -v Xwayland >/dev/null 2>&1; then
    echo "dnd-xwayland skipped: no Xwayland binary" >&2
    exit 0
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks \
    -p aurora-portal -p aurora-test-client -p aurora-editor

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
    exec dbus-run-session -- bash "$0" "$@"
fi

if ! touch /tmp/.X11-unix/.probe 2>/dev/null; then
    sudo -n mount -o remount,rw /tmp/.X11-unix 2>/dev/null || true
fi
rm -f /tmp/.X11-unix/.probe /tmp/.X11-unix/X* 2>/dev/null || true

tmp=$(mktemp -d /tmp/aurora-dnd-xw.XXXXXX)
bin="$tmp/bin"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 30 -- "$tmp/"*.log >&2 || true; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-test-client aurora-editor
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY="aurora-dnd-xw-$$"
export AURORA_SESSION_FILE="$tmp/session.json"
export AURORA_PORTAL_AUTO_APPROVE=1
export NO_COLOR=1
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME" "$XDG_STATE_HOME"
printf '{"language":"zh-CN","text_size":100,"dark":true,"accent":2,"reduce_motion":true}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"

WL_SRC_FILE="$HOME/wayland 拖入.txt"
X11_SRC_FILE="$HOME/from x11 拖出.txt"
printf 'from wayland to x11\n' >"$WL_SRC_FILE"
printf 'from x11 to wayland\n' >"$X11_SRC_FILE"

"$bin/aurora-comp" --backend headless --size 1440x900 \
    --exit-after-frames 3600 --test-place 640,120 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
pids+=("$!")

DISPLAY_FILE=""
for _ in $(seq 1 200); do
    DISPLAY_FILE="$(ls -t /tmp/.X11-unix/X* 2>/dev/null | head -1 || true)"
    [[ -n "$DISPLAY_FILE" ]] && break
    sleep 0.05
done
[[ -n "$DISPLAY_FILE" ]] || { echo "no XWayland display appeared" >&2; exit 1; }
DISPLAY_NUM="${DISPLAY_FILE##*/X}"
wait_for_log "$tmp/comp.log" "XWayland XDND v5 bridge ready"

# Write a minimal libX11 XDND v5 target + source helper in Python.
cat >"$tmp/x11_xdnd.py" <<'PY'
import ctypes, os, sys, time
from urllib.parse import quote

x11 = ctypes.CDLL("libX11.so.6")

class XClientMessageEvent(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("window", ctypes.c_ulong),
        ("message_type", ctypes.c_ulong),
        ("format", ctypes.c_int),
        ("l", ctypes.c_long * 5),
    ]

class XSelectionEvent(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("requestor", ctypes.c_ulong),
        ("selection", ctypes.c_ulong),
        ("target", ctypes.c_ulong),
        ("property", ctypes.c_ulong),
        ("time", ctypes.c_ulong),
    ]

class XSelectionRequestEvent(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("owner", ctypes.c_ulong),
        ("requestor", ctypes.c_ulong),
        ("selection", ctypes.c_ulong),
        ("target", ctypes.c_ulong),
        ("property", ctypes.c_ulong),
        ("time", ctypes.c_ulong),
    ]

class XEvent(ctypes.Union):
    _fields_ = [
        ("type", ctypes.c_int),
        ("xclient", XClientMessageEvent),
        ("xselection", XSelectionEvent),
        ("xselectionrequest", XSelectionRequestEvent),
        ("pad", ctypes.c_long * 24),
    ]

x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XDefaultScreen.argtypes = [ctypes.c_void_p]
x11.XRootWindow.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XRootWindow.restype = ctypes.c_ulong
x11.XCreateSimpleWindow.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_ulong,
]
x11.XCreateSimpleWindow.restype = ctypes.c_ulong
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XChangeProperty.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong,
    ctypes.c_int, ctypes.c_int, ctypes.c_void_p, ctypes.c_int,
]
x11.XGetWindowProperty.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long,
    ctypes.c_int, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_void_p),
]
x11.XQueryTree.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)),
    ctypes.POINTER(ctypes.c_uint),
]
x11.XSendEvent.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.POINTER(XEvent)
]
x11.XConvertSelection.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong
]
x11.XSetSelectionOwner.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong]
x11.XMapWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XMoveResizeWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint]
x11.XFlush.argtypes = [ctypes.c_void_p]
x11.XPending.argtypes = [ctypes.c_void_p]
x11.XNextEvent.argtypes = [ctypes.c_void_p, ctypes.POINTER(XEvent)]
x11.XFree.argtypes = [ctypes.c_void_p]

ClientMessage = 33
SelectionNotify = 31
SelectionRequest = 30
PropModeReplace = 0
XA_ATOM = 4

mode = sys.argv[1]
log_path = sys.argv[2]

def log(msg):
    with open(log_path, "a", encoding="utf-8") as f:
        f.write(msg + "\n")
        f.flush()

dpy = x11.XOpenDisplay(os.environ["DISPLAY"].encode())
assert dpy, "XOpenDisplay failed"
scr = x11.XDefaultScreen(dpy)
root = x11.XRootWindow(dpy, scr)

atom = lambda name: x11.XInternAtom(dpy, name.encode(), 0)
XdndAware = atom("XdndAware")
XdndEnter = atom("XdndEnter")
XdndPosition = atom("XdndPosition")
XdndStatus = atom("XdndStatus")
XdndLeave = atom("XdndLeave")
XdndDrop = atom("XdndDrop")
XdndFinished = atom("XdndFinished")
XdndSelection = atom("XdndSelection")
XdndActionCopy = atom("XdndActionCopy")
URI_LIST = atom("text/uri-list")
PROP = atom("TEST_XDND_PROP")

win = x11.XCreateSimpleWindow(dpy, root, 120, 140, 360, 320, 0, 0, 0x223344)
ver = ctypes.c_ulong(5)
x11.XChangeProperty(dpy, win, XdndAware, XA_ATOM, 32, PropModeReplace, ctypes.byref(ver), 1)
x11.XMapWindow(dpy, win)
x11.XMoveResizeWindow(dpy, win, 120, 140, 360, 320)
x11.XFlush(dpy)
log(f"ready win={win}")

def send_cm(target, msg_type, l0, l1, l2, l3, l4):
    ev = XEvent()
    ev.xclient.type = ClientMessage
    ev.xclient.display = dpy
    ev.xclient.window = target
    ev.xclient.message_type = msg_type
    ev.xclient.format = 32
    ev.xclient.l[0] = l0
    ev.xclient.l[1] = l1
    ev.xclient.l[2] = l2
    ev.xclient.l[3] = l3
    ev.xclient.l[4] = l4
    x11.XSendEvent(dpy, target, 0, 0, ctypes.byref(ev))
    x11.XFlush(dpy)

if mode == "target":
    source_win = 0
    deadline = time.time() + 20
    while time.time() < deadline:
        if x11.XPending(dpy) == 0:
            time.sleep(0.01)
            continue
        ev = XEvent()
        x11.XNextEvent(dpy, ctypes.byref(ev))
        if ev.type == ClientMessage:
            mt = ev.xclient.message_type
            if mt == XdndEnter:
                source_win = ev.xclient.l[0] & 0xFFFFFFFF
                log(f"xdnd-enter src={source_win}")
            elif mt == XdndPosition:
                source_win = ev.xclient.l[0] & 0xFFFFFFFF
                send_cm(source_win, XdndStatus, win, 0b11, 0, 0, XdndActionCopy)
                log("xdnd-position")
            elif mt == XdndLeave:
                log("xdnd-leave")
            elif mt == XdndDrop:
                source_win = ev.xclient.l[0] & 0xFFFFFFFF
                ts = ev.xclient.l[2] & 0xFFFFFFFF
                log("xdnd-drop")
                x11.XConvertSelection(dpy, XdndSelection, URI_LIST, PROP, win, ts)
                x11.XFlush(dpy)
        elif ev.type == SelectionNotify:
            if ev.xselection.property != 0:
                actual_type = ctypes.c_ulong()
                actual_fmt = ctypes.c_int()
                nitems = ctypes.c_ulong()
                after = ctypes.c_ulong()
                data = ctypes.c_void_p()
                x11.XGetWindowProperty(
                    dpy, win, ev.xselection.property, 0, 65536, 1, 0,
                    ctypes.byref(actual_type), ctypes.byref(actual_fmt),
                    ctypes.byref(nitems), ctypes.byref(after), ctypes.byref(data),
                )
                raw = ctypes.string_at(data.value, nitems.value) if data.value else b""
                if data.value:
                    x11.XFree(data)
                text = raw.decode("utf-8", errors="replace").replace("\r", "").replace("\n", "|")
                log(f"xdnd-data {text}")
                send_cm(source_win, XdndFinished, win, 1, XdndActionCopy, 0, 0)
                log("xdnd-finished-sent")
elif mode == "source":
    src_path = sys.argv[3]
    drop_x = int(sys.argv[4])
    drop_y = int(sys.argv[5])
    payload = ("file://" + quote(src_path, safe="/-._~") + "\r\n").encode("utf-8")

    # Claim XdndSelection so the compositor maps its XdndAware drop proxy.
    x11.XSetSelectionOwner(dpy, XdndSelection, win, 0)
    x11.XFlush(dpy)
    time.sleep(0.25)

    # Locate the compositor's XdndAware proxy window among root's children.
    proxy = 0
    for _ in range(40):
        r_ret = ctypes.c_ulong()
        p_ret = ctypes.c_ulong()
        children = ctypes.POINTER(ctypes.c_ulong)()
        nchildren = ctypes.c_uint()
        x11.XQueryTree(dpy, root, ctypes.byref(r_ret), ctypes.byref(p_ret), ctypes.byref(children), ctypes.byref(nchildren))
        for i in range(nchildren.value):
            w = children[i]
            if w == win:
                continue
            actual_type = ctypes.c_ulong()
            actual_fmt = ctypes.c_int()
            nitems = ctypes.c_ulong()
            after = ctypes.c_ulong()
            data = ctypes.c_void_p()
            x11.XGetWindowProperty(
                dpy, w, XdndAware, 0, 1, 0, XA_ATOM,
                ctypes.byref(actual_type), ctypes.byref(actual_fmt),
                ctypes.byref(nitems), ctypes.byref(after), ctypes.byref(data),
            )
            if nitems.value > 0 and data.value:
                proxy = w
                x11.XFree(data)
                break
        if children:
            x11.XFree(children)
        if proxy:
            break
        time.sleep(0.05)
    assert proxy, "compositor XdndAware drop proxy window not found"
    log(f"found-proxy {proxy}")

    # Send XdndEnter -> XdndPosition -> wait XdndStatus -> XdndDrop.
    send_cm(proxy, XdndEnter, win, (5 << 24), URI_LIST, 0, 0)
    pos = ((drop_x & 0xFFFF) << 16) | (drop_y & 0xFFFF)
    send_cm(proxy, XdndPosition, win, 0, pos, 1, XdndActionCopy)

    dropped = False
    deadline = time.time() + 15
    while time.time() < deadline:
        if x11.XPending(dpy) == 0:
            if not dropped:
                send_cm(proxy, XdndPosition, win, 0, pos, 2, XdndActionCopy)
            time.sleep(0.05)
            continue
        ev = XEvent()
        x11.XNextEvent(dpy, ctypes.byref(ev))
        if ev.type == ClientMessage:
            mt = ev.xclient.message_type
            if mt == XdndStatus:
                accepted = (ev.xclient.l[1] & 1) != 0
                log(f"xdnd-status accepted={int(accepted)}")
                if accepted and not dropped:
                    dropped = True
                    send_cm(proxy, XdndDrop, win, 0, 3, 0, 0)
                    log("xdnd-drop-sent")
            elif mt == XdndFinished:
                accepted = (ev.xclient.l[1] & 1) != 0
                log(f"xdnd-finished accepted={int(accepted)}")
                break
        elif ev.type == SelectionRequest:
            req = ev.xselectionrequest
            prop = req.property if req.property != 0 else req.target
            x11.XChangeProperty(
                dpy, req.requestor, prop, req.target, 8, PropModeReplace,
                ctypes.c_char_p(payload), len(payload),
            )
            reply = XEvent()
            reply.xselection.type = SelectionNotify
            reply.xselection.display = dpy
            reply.xselection.requestor = req.requestor
            reply.xselection.selection = req.selection
            reply.xselection.target = req.target
            reply.xselection.property = prop
            reply.xselection.time = req.time
            x11.XSendEvent(dpy, req.requestor, 0, 0, ctypes.byref(reply))
            x11.XFlush(dpy)
            log("selection-served")
PY

source scripts/lib-scene-input.sh

# ---- Part 1: Wayland -> X11 (XDND v5) + Escape cancel ----
DISPLAY=":$DISPLAY_NUM" python3 "$tmp/x11_xdnd.py" target "$tmp/x11-target.log" >"$tmp/x11-target.err" 2>&1 &
X11_TARGET_PID=$!
pids+=("$X11_TARGET_PID")
wait_for_log "$tmp/x11-target.log" "ready win="
wait_for_log "$tmp/comp.log" "X11 window mapped"

AURORA_TEST_DRAG_LOG="$tmp/wl-src.log" \
    "$bin/aurora-test-client" --drag-uri "$WL_SRC_FILE" >"$tmp/wl-src.out" 2>&1 &
WL_SRC_PID=$!
pids+=("$WL_SRC_PID")
sleep 0.6

# 1a. Escape over the X11 target cancels cleanly with XdndLeave and no drop.
move 760 220; button 1; move 790 220
wait_for_log "$tmp/wl-src.log" "source-start"
move 260 260; sleep .2
wait_for_log "$tmp/x11-target.log" "xdnd-enter"
key 1 1; key 1 0; button 0
wait_for_log "$tmp/x11-target.log" "xdnd-leave"
wait_for_log "$tmp/wl-src.log" "cancelled"

# 1b. Complete Wayland -> X11 drop delivers UTF-8/space URI list and XdndFinished.
sleep 0.3
move 760 220; button 1; move 790 220
sleep 0.2
move 260 260; sleep .25; button 0
wait_for_log "$tmp/x11-target.log" "xdnd-finished-sent"
grep -q "xdnd-data file://" "$tmp/x11-target.log"
grep -q "%E6%8B%96%E5%85%A5" "$tmp/x11-target.log"
wait_for_log "$tmp/wl-src.log" "finished"

kill "$X11_TARGET_PID" "$WL_SRC_PID" 2>/dev/null || true
wait "$X11_TARGET_PID" "$WL_SRC_PID" 2>/dev/null || true

# ---- Part 2: X11 -> Wayland (XDND v5 into aurora-editor) ----
AURORA_EDITOR_DROP_LOG="$tmp/editor-drop.log" \
    "$bin/aurora-editor" >"$tmp/editor.log" 2>&1 &
EDITOR_PID=$!
pids+=("$EDITOR_PID")
sleep 0.8

# Editor is placed at 640,120 (--test-place 640,120); target its content at 840,320.
DISPLAY=":$DISPLAY_NUM" python3 "$tmp/x11_xdnd.py" source "$tmp/x11-src.log" "$X11_SRC_FILE" 840 320 \
    >"$tmp/x11-src.err" 2>&1 &
X11_SRC_PID=$!
pids+=("$X11_SRC_PID")

wait_for_log "$tmp/x11-src.log" "xdnd-finished accepted=1"
wait_for_log "$tmp/editor-drop.log" "open $X11_SRC_FILE"

echo "XWayland XDND test passed: Wayland->X11, Escape cancel, X11->Wayland (Editor)"
