#!/usr/bin/env bash
# X11 override-redirect popups: prove that a menu-shaped X11 window (an
# override-redirect child of the root) is composited at its X11 position, with
# no Aurora titlebar, above the toplevel it belongs to, and that pointer input
# reaches it.
#
# The fixture creates a normal X11 toplevel and an override-redirect popup that
# overlaps it. The popup starts magenta, unmaps and reappears at a new root
# position, which exercises UnmapNotify/MapNotify and ConfigureNotify. The
# compositor is asked for one screenshot and one synthetic click at the popup's
# final centre; the fixture reports the click it receives.
set -euo pipefail
export AURORA_DEV_UNSIGNED=1
export AURORA_TEST_SCREENSHOT_CLIENT="$(command -v python3)"

dialog_scene=false
if [[ "${1:-}" == --dialog ]]; then
    dialog_scene=true
    shift
fi
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# Match the WSL helpers: the native target directory is home-side, so running
# the script directly does not build into /mnt/c.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks

for tool in Xwayland cc convert; do
    if ! command -v "$tool" >/dev/null; then
        echo "X11 popup test skipped: no $tool" >&2
        exit 0
    fi
done

# A private runtime and config tree: a parallel session must not leak its
# compositor socket, X11 locks or saved window geometry into this run.
TMP="$(mktemp -d /tmp/aurora-x11-popups.XXXXXX)"
RUNTIME_DIR="$TMP/runtime"
mkdir -m 700 "$RUNTIME_DIR"
mkdir -p "$TMP/home" "$TMP/config"
export XDG_RUNTIME_DIR="$RUNTIME_DIR"
export XDG_CONFIG_HOME="$TMP/config"
export HOME="$TMP/home"
export AURORA_SESSION_FILE="$TMP/session.json"
unset WAYLAND_DISPLAY DISPLAY

default_output=out/x11-popups.png
if $dialog_scene; then default_output=out/x11-dialog.png; fi
OUT="${1:-$default_output}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

# WSLg mounts /tmp/.X11-unix read-only. Probe it without deleting the sockets
# of other X servers: the lock file a compositor writes is enough to identify
# the display this run owns.
if ! touch /tmp/.X11-unix/.aurora-popup-probe 2>/dev/null; then
    sudo -n mount -o remount,rw /tmp/.X11-unix 2>/dev/null || true
fi
rm -f /tmp/.X11-unix/.aurora-popup-probe 2>/dev/null || true

FIXTURE_SRC="$TMP/x11-popup-fixture.c"
FIXTURE="$TMP/x11-popup-fixture"
cat >"$FIXTURE_SRC" <<'C'
#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <X11/Xutil.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static long long now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static unsigned long color(Display *dpy, Colormap cmap, const char *spec) {
    XColor exact;
    if (!XParseColor(dpy, cmap, spec, &exact) || !XAllocColor(dpy, cmap, &exact)) {
        fprintf(stderr, "cannot allocate %s\n", spec);
        exit(1);
    }
    return exact.pixel;
}

static int dialog_first(Display *dpy, Window root, unsigned long blue, unsigned long magenta) {
    Atom cardinal = XInternAtom(dpy, "_NET_WM_PID", False);
    Atom type = XInternAtom(dpy, "_NET_WM_WINDOW_TYPE", False);
    Atom role = XInternAtom(dpy, "_NET_WM_WINDOW_TYPE_DIALOG", False);
    Atom delete = XInternAtom(dpy, "WM_DELETE_WINDOW", False);
    Atom state = XInternAtom(dpy, "_NET_WM_STATE", False);
    Atom hidden = XInternAtom(dpy, "_NET_WM_STATE_HIDDEN", False);
    unsigned long pid = (unsigned long)getpid();
    Window top = XCreateSimpleWindow(dpy, root, 120, 120, 360, 260, 0, blue, blue);
    Window dialog = XCreateSimpleWindow(dpy, root, 240, 200, 180, 110, 0, magenta, magenta);
    XStoreName(dpy, top, "first-run-main");
    XStoreName(dpy, dialog, "first-run-dialog");
    XSetWMProtocols(dpy, top, &delete, 1);
    XChangeProperty(dpy, top, cardinal, XA_CARDINAL, 32, PropModeReplace,
                    (unsigned char *)&pid, 1);
    XChangeProperty(dpy, dialog, cardinal, XA_CARDINAL, 32, PropModeReplace,
                    (unsigned char *)&pid, 1);
    XChangeProperty(dpy, dialog, type, XA_ATOM, 32, PropModeReplace, (unsigned char *)&role, 1);
    XSetTransientForHint(dpy, dialog, root);
    XSelectInput(dpy, top, ButtonPressMask | StructureNotifyMask | PropertyChangeMask);
    XSelectInput(dpy, dialog, ButtonPressMask);
    XMapWindow(dpy, dialog);
    XFlush(dpy);
    usleep(650000);
    XMapWindow(dpy, top);
    XFlush(dpy);
    int minimized = 0;
    for (;;) {
        XEvent ev;
        XNextEvent(dpy, &ev);
        if (ev.type == ButtonPress) {
            printf("%s-CLICK %d %d\n", ev.xbutton.window == dialog ? "DIALOG" : "MAIN",
                   ev.xbutton.x, ev.xbutton.y);
        } else if (ev.type == ConfigureNotify && ev.xconfigure.width > 1000) {
            puts("MAIN-MAXIMIZED");
        } else if (ev.type == PropertyNotify && ev.xproperty.atom == state) {
            Atom actual;
            int format, now_minimized = 0;
            unsigned long count, remaining;
            unsigned char *data = NULL;
            if (XGetWindowProperty(dpy, top, state, 0, 32, False, XA_ATOM, &actual,
                                   &format, &count, &remaining, &data) == Success) {
                for (unsigned long i = 0; i < count; i++) {
                    if (((Atom *)data)[i] == hidden) now_minimized = 1;
                }
            }
            if (data) XFree(data);
            if (minimized != now_minimized) {
                puts(now_minimized ? "MAIN-MINIMIZED" : "MAIN-RESTORED");
                minimized = now_minimized;
            }
        } else if (ev.type == ClientMessage && (Atom)ev.xclient.data.l[0] == delete) {
            puts("MAIN-CLOSE");
            fflush(stdout);
            return 0;
        }
        fflush(stdout);
    }
}

int main(int argc, char **argv) {
    Display *dpy = XOpenDisplay(NULL);
    if (!dpy) {
        fprintf(stderr, "x11-popup-fixture: cannot open display\n");
        return 1;
    }
    int screen = DefaultScreen(dpy);
    Window root = RootWindow(dpy, screen);
    Colormap cmap = DefaultColormap(dpy, screen);
    unsigned long blue = color(dpy, cmap, "#182848");
    unsigned long magenta = color(dpy, cmap, "#FF00FF");
    unsigned long yellow = color(dpy, cmap, "#FFC800");
    if (argc > 1 && strcmp(argv[1], "--dialog") == 0) {
        return dialog_first(dpy, root, blue, magenta);
    }

    Window top = XCreateSimpleWindow(dpy, root, 120, 120, 360, 260, 0, blue, blue);
    XStoreName(dpy, top, "popup-parent");
    XSelectInput(dpy, top, ExposureMask | ButtonPressMask);
    XMapWindow(dpy, top);

    XSetWindowAttributes attrs;
    memset(&attrs, 0, sizeof(attrs));
    attrs.override_redirect = True;
    attrs.background_pixel = magenta;
    attrs.event_mask = ExposureMask | ButtonPressMask;
    Window popup = XCreateWindow(dpy, root, 240, 200, 180, 110, 0,
                                 CopyFromParent, InputOutput, CopyFromParent,
                                 CWOverrideRedirect | CWBackPixel | CWEventMask, &attrs);
    XStoreName(dpy, popup, "popup-menu");
    XSetTransientForHint(dpy, popup, top);
    XMapRaised(dpy, popup);

    // A submenu mapped after its parent must stack above it. It overlaps the
    // right edge of the parent but not the point the compositor clicks.
    attrs.background_pixel = yellow;
    Window submenu = XCreateWindow(dpy, root, 390, 250, 140, 90, 0,
                                   CopyFromParent, InputOutput, CopyFromParent,
                                   CWOverrideRedirect | CWBackPixel | CWEventMask, &attrs);
    XStoreName(dpy, submenu, "popup-submenu");
    XSetTransientForHint(dpy, submenu, top);
    XFlush(dpy);
    printf("POPUP-MAPPED\n");
    fflush(stdout);

    long long start = now_ms();
    int phase = 0;
    for (;;) {
        while (XPending(dpy) > 0) {
            XEvent ev;
            XNextEvent(dpy, &ev);
            if (ev.type == Expose && ev.xexpose.count == 0) {
                XClearWindow(dpy, ev.xexpose.window);
            } else if (ev.type == ButtonPress) {
                if (ev.xbutton.window == popup) {
                    printf("POPUP-CLICK %d %d\n", ev.xbutton.x, ev.xbutton.y);
                } else if (ev.xbutton.window == submenu) {
                    printf("SUBMENU-CLICK %d %d\n", ev.xbutton.x, ev.xbutton.y);
                } else {
                    printf("TOPLEVEL-CLICK %d %d\n", ev.xbutton.x, ev.xbutton.y);
                }
                fflush(stdout);
            }
        }

        long long elapsed = now_ms() - start;
        // Menus are reused: unmap, move and remap the same X11 window. The
        // compositor must forget the old position but keep the record.
        if (phase == 0 && elapsed >= 500) {
            XUnmapWindow(dpy, popup);
            XFlush(dpy);
            printf("POPUP-UNMAPPED\n");
            fflush(stdout);
            phase = 1;
        } else if (phase == 1 && elapsed >= 800) {
            XMoveWindow(dpy, popup, 270, 230);
            XMapRaised(dpy, popup);
            XFlush(dpy);
            printf("POPUP-REMAPPPED\n");
            fflush(stdout);
            phase = 2;
        } else if (phase == 2 && elapsed >= 1200) {
            // Map the submenu above the remapped parent, as a real submenu
            // does after its parent has settled.
            XMapRaised(dpy, submenu);
            XFlush(dpy);
            printf("SUBMENU-MAPPED\n");
            fflush(stdout);
            phase = 3;
        }

        struct pollfd pfd = { ConnectionNumber(dpy), POLLIN, 0 };
        poll(&pfd, 1, 10);
    }
}
C
cc -O2 -Wall -Wextra -o "$FIXTURE" "$FIXTURE_SRC" -lX11

SOCKET="wayland-x11-popups-$$"
COMP_LOG="$TMP/compositor.log"
FIXTURE_LOG="$TMP/fixture.log"
COMP_PID=""
FIXTURE_PID=""

cleanup() {
    if [[ -n "$FIXTURE_PID" ]]; then kill "$FIXTURE_PID" 2>/dev/null || true; fi
    if [[ -n "$COMP_PID" ]]; then kill "$COMP_PID" 2>/dev/null || true; fi
    rm -rf "$TMP"
}
on_exit() {
    local status=$?
    if [[ $status -ne 0 ]]; then
        echo "X11 popup test failed; logs follow" >&2
        tail -80 "$COMP_LOG" >&2 2>/dev/null || true
        echo "--- fixture ---" >&2
        cat "$FIXTURE_LOG" >&2 2>/dev/null || true
    fi
    cleanup
    exit $status
}
trap on_exit EXIT

# Both clicks land in areas covered by the toplevel and its child. The later
# clicks in the dialog scene exercise the main window's actual titlebar cells.
clicks=(--test-click 360,285)
end_frame=340
size=1280x800
fixture_args=()
capture_args=(--screenshot "$OUT" --screenshot-frame 300)
if $dialog_scene; then
    size=1440x900
    end_frame=430
    fixture_args=(--dialog)
    capture_args=()
    clicks+=(--test-click 40,700 --test-click 40,700 --test-click 421,103 \
             --test-click 1346,49 --test-click 40,700 --test-click 1414,49)
fi
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error},aurora_comp::planes=trace" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --size "$size" \
    "${capture_args[@]}" \
    --exit-after-frames "$end_frame" \
    "${clicks[@]}" \
    --test-click-frame 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 200); do
    [[ -S "$RUNTIME_DIR/$SOCKET" ]] && break
    sleep 0.05
done

# Smithay writes the compositor's own PID into /tmp/.X<n>-lock. Matching it
# finds this run's display without touching (or choosing) another server's.
DISPLAY_NUM=""
for _ in $(seq 1 200); do
    for lock in /tmp/.X*-lock; do
        [[ -e "$lock" ]] || continue
        owner="$(tr -d ' \n' <"$lock" 2>/dev/null || true)"
        if [[ "$owner" == "$COMP_PID" ]]; then
            number="${lock#/tmp/.X}"
            number="${number%-lock}"
            if [[ -S "/tmp/.X11-unix/X$number" ]]; then
                DISPLAY_NUM="$number"
                break 2
            fi
        fi
    done
    sleep 0.05
done

if [[ -z "$DISPLAY_NUM" ]]; then
    echo "X11 popup test failed: XWayland did not start for compositor $COMP_PID" >&2
    exit 1
fi
echo "using X display :$DISPLAY_NUM"

# The socket exists before the X11 WM has finished installing itself; a
# client that connects too early cannot create windows.
for _ in $(seq 1 200); do
    grep -q "X11 window manager started" "$COMP_LOG" && break
    sleep 0.05
done
grep -q "X11 window manager started" "$COMP_LOG" || {
    echo "X11 popup test failed: the X11 window manager never started" >&2
    exit 1
}

DISPLAY=":$DISPLAY_NUM" "$FIXTURE" "${fixture_args[@]}" >"$FIXTURE_LOG" 2>&1 &
FIXTURE_PID=$!

if $dialog_scene; then
    for _ in {1..110}; do grep -q 'DIALOG-CLICK' "$FIXTURE_LOG" && break; sleep .05; done
    python3 - "$RUNTIME_DIR/aurora-control.sock" "$PWD/$OUT" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
    client.settimeout(5)
    client.connect(sys.argv[1])
    client.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(client.makefile().readline())["ok"]
    client.sendall((json.dumps(dict(kind="screenshot", path=sys.argv[2])) + "\n").encode())
    reply = json.loads(client.makefile().readline())
    assert reply["ok"], reply
PY
    for _ in {1..150}; do grep -q 'MAIN-MINIMIZED' "$FIXTURE_LOG" && break; sleep .05; done
    python3 - "$RUNTIME_DIR" <<'PY'
import json, socket, sys
from pathlib import Path

runtime = Path(sys.argv[1])
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
    client.settimeout(5)
    client.connect(str(runtime / "aurora-control.sock"))
    client.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(client.makefile().readline())["ok"]
    client.sendall(b'{"kind":"snapshot"}\n')
    snapshot = json.loads(json.loads(client.makefile().readline())["data"])
main = next(window for window in snapshot["windows"] if window["title"] == "first-run-main")
assert main["minimized"], main
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
    client.connect(str(runtime / "aurora-shell.sock"))
    client.sendall((json.dumps(dict(type="activate", id=main["id"])) + "\n").encode())
PY
    wait "$COMP_PID"
    COMP_PID=""
    grep -Fxq 'DIALOG-CLICK 120 85' "$FIXTURE_LOG"
    ! grep -q 'MAIN-CLICK' "$FIXTURE_LOG"
    grep -Fxq 'MAIN-MAXIMIZED' "$FIXTURE_LOG"
    grep -Fxq 'MAIN-MINIMIZED' "$FIXTURE_LOG"
    grep -Fxq 'MAIN-RESTORED' "$FIXTURE_LOG"
    grep -Fxq 'MAIN-CLOSE' "$FIXTURE_LOG"
    [[ $(identify -format '%wx%h' "$OUT") == 1440x900 ]]
    [[ $(convert "$OUT" -format '%[hex:p{380,290}]' info: | cut -c1-6) == FF00FF ]]
    for x in 348 382 416 450; do
        ink="$(convert "$OUT" -crop "10x10+${x}+96" +repage -colorspace Gray \
            -threshold 22% -format '%[fx:mean]' info:)"
        awk -v ink="$ink" 'BEGIN {exit !(ink > 0.02)}'
    done
    echo "X11 dialog and titlebar test passed: $OUT"
    exit 0
fi

# Wait for the menu remap and the submenu map before the click frame: the
# first proves the initial geometry, the second the unmap/remap path, and the
# third the parent/submenu stacking order.
for _ in $(seq 1 300); do
    maps="$(grep -c "X11 popup mapped" "$COMP_LOG" 2>/dev/null || true)"
    if [[ "${maps:-0}" -ge 3 ]] \
        && grep -q "POPUP-REMAPPPED" "$FIXTURE_LOG" 2>/dev/null \
        && grep -q "SUBMENU-MAPPED" "$FIXTURE_LOG" 2>/dev/null; then
        break
    fi
    sleep 0.05
done
grep -q "POPUP-REMAPPPED" "$FIXTURE_LOG" || {
    echo "X11 popup test failed: the fixture never remapped its popup" >&2
    exit 1
}
grep -q "SUBMENU-MAPPED" "$FIXTURE_LOG" || {
    echo "X11 popup test failed: the fixture never mapped its submenu" >&2
    exit 1
}

# A popup is not a toplevel: it must not appear in the shell snapshot that
# feeds the Dock/taskbar, while its parent window still does.
if command -v python3 >/dev/null; then
    SNAPSHOT_RESULT="$(python3 - "$RUNTIME_DIR/aurora-control.sock" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.settimeout(5)
    sock.connect(sys.argv[1])
    sock.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(sock.makefile().readline())["ok"]
    sock.sendall(b'{"kind":"snapshot"}\n')
    data = b""
    while not data.endswith(b"\n"):
        chunk = sock.recv(65536)
        if not chunk:
            break
        data += chunk
response = json.loads(data.decode())
snapshot = json.loads(response.get("data") or "{}")
titles = [window.get("title", "") for window in snapshot.get("windows", [])]
parent = "popup-parent" in titles
popups = [title for title in titles if title in ("popup-menu", "popup-submenu")]
if response.get("ok") and parent and not popups:
    print("ok")
else:
    print(f"bad ok={response.get('ok')} parent={parent} popups={popups}")
PY
)"
    if [[ "$SNAPSHOT_RESULT" != "ok" ]]; then
        echo "X11 popup test failed: shell snapshot check: $SNAPSHOT_RESULT" >&2
        exit 1
    fi
fi

wait "$COMP_PID" || true
COMP_PID=""
kill "$FIXTURE_PID" 2>/dev/null || true
wait "$FIXTURE_PID" 2>/dev/null || true
FIXTURE_PID=""

maps="$(grep -c "X11 popup mapped" "$COMP_LOG" 2>/dev/null || true)"
(( maps >= 3 )) || {
    echo "X11 popup test failed: expected the popup maps and the submenu map ($maps)" >&2
    exit 1
}

[[ -s "$OUT" ]] || {
    echo "X11 popup test failed: no screenshot" >&2
    exit 1
}
grep -q "X11 popup surface associated" "$COMP_LOG" || {
    echo "X11 popup test failed: the popup wl_surface was never associated" >&2
    exit 1
}
grep -Eq 'output elements ready .*x11_menus=[2-9]' "$COMP_LOG" || {
    echo "Menu and submenu did not reach the output element stack" >&2
    exit 1
}
grep -q "POPUP-CLICK 90 55" "$FIXTURE_LOG" || {
    echo "X11 popup test failed: the popup did not receive the click at its final position" >&2
    exit 1
}
if grep -Eq "TOPLEVEL-CLICK|SUBMENU-CLICK" "$FIXTURE_LOG"; then
    echo "X11 popup test failed: the click fell through to another X11 window" >&2
    exit 1
fi

# The popup is an undecorated 180x110 rectangle at its X11 root position. The
# magenta bounding box is the strongest geometry assertion: a decoration
# offset or a stale pre-remap position moves or sizes it.
crop_count() {
    local geometry="$1" rr="$2" gg="$3" bb="$4"
    convert "$OUT" -crop "$geometry" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v rr="$rr" -v gg="$gg" -v bb="$bb" '
            { r=$2+0; g=$3+0; b=$4+0;
              if (r > rr && g < gg && b > bb) total += $1+0 }
            END { print total + 0 }'
}

# The submenu uses #FFC800, whose green channel is high: the magenta helper's
# "g < limit" test cannot express it.
crop_count_yellow() {
    local geometry="$1"
    convert "$OUT" -crop "$geometry" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '
            { r=$2+0; g=$3+0; b=$4+0;
              if (r > 200 && g > 150 && b < 30) total += $1+0 }
            END { print total + 0 }'
}

magenta="$(crop_count 180x110+270+230 200 60 200)"
# The submenu covers a 60x90 corner and the cursor sits in the middle; the
# remainder still has to be the menu's own fill.
(( magenta > 13000 )) || {
    echo "X11 popup test failed: only $magenta magenta pixels at the popup position" >&2
    exit 1
}
# Nothing magenta immediately outside the rectangle: the compositor neither
# keeps the pre-remap position nor adds a frame around the content.
for strip in 6x110+260+230 6x110+450+230 180x6+270+220 180x6+270+340; do
    outside="$(crop_count "$strip" 200 60 200)"
    (( outside == 0 )) || {
        echo "X11 popup test failed: magenta outside the popup rect in $strip ($outside px)" >&2
        exit 1
    }
done

# The submenu is a second override-redirect window mapped after the parent.
# It must be drawn at its own rectangle and above the menu in the overlap.
yellow="$(crop_count_yellow 140x90+390+250)"
(( yellow > 11000 )) || {
    echo "X11 popup test failed: only $yellow submenu pixels at its position" >&2
    exit 1
}
overlap_magenta="$(crop_count 40x40+400+260 200 60 200)"
(( overlap_magenta == 0 )) || {
    echo "X11 popup test failed: the parent menu shows through the submenu ($overlap_magenta px)" >&2
    exit 1
}

# The toplevel is still visible around the popups.
blue="$(crop_count 80x60+140+140 10 80 40)"
(( blue > 4000 )) || {
    echo "X11 popup test failed: the X11 toplevel is not drawn ($blue px)" >&2
    exit 1
}
# No Aurora titlebar above the popup: that strip is still the toplevel's blue
# content, not a 36 px frame.
undecorated="$(crop_count 120x16+280+206 10 80 40)"
(( undecorated > 1500 )) || {
    echo "X11 popup test failed: a decoration was drawn above the popup ($undecorated px)" >&2
    exit 1
}

echo "X11 popup test passed: $OUT (maps=$maps magenta=$magenta yellow=$yellow blue=$blue)"
