#!/usr/bin/env bash
# XWayland: start the headless compositor, let XWayland come up, run an X11
# client (xeyes) against it and prove the window is composited.
#
# xeyes draws a distinctive dark pupil on a light eye; the test samples the
# centre of the window rather than matching an exact golden image.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks

if ! command -v Xwayland >/dev/null; then
    echo "XWayland test skipped: no Xwayland binary" >&2
    exit 0
fi
if ! command -v xeyes >/dev/null; then
    echo "XWayland test skipped: no xeyes (install x11-apps)" >&2
    exit 0
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-xwayland.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

# A stale socket from an earlier Xwayland (a sandbox test running as another
# user, for example) makes Xwayland refuse to start. WSLg also mounts
# /tmp/.X11-unix read-only; remount it writable when the test user may.
if ! touch /tmp/.X11-unix/.probe 2>/dev/null; then
    sudo -n mount -o remount,rw /tmp/.X11-unix 2>/dev/null || true
fi
rm -f /tmp/.X11-unix/.probe /tmp/.X11-unix/X* 2>/dev/null || true

SOCKET="wayland-xw-$$"
COMP_LOG="$(mktemp)"
X11_LOG="$(mktemp)"
COMP_PID=""
X11_PID=""

cleanup() {
    if [[ -n "$X11_PID" ]]; then kill "$X11_PID" 2>/dev/null || true; fi
    if [[ -n "$COMP_PID" ]]; then kill "$COMP_PID" 2>/dev/null || true; fi
    rm -f "$COMP_LOG" "$X11_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 280 \
    --test-click 210,210 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

# Wait for the compositor socket, then for XWayland's DISPLAY to appear.
for _ in $(seq 1 100); do
    [[ -S "$RUNTIME_DIR/$SOCKET" ]] && break
    sleep 0.05
done
DISPLAY_FILE=""
for _ in $(seq 1 200); do
    DISPLAY_FILE="$(ls -t /tmp/.X11-unix/X* 2>/dev/null | head -1)"
    [[ -n "$DISPLAY_FILE" ]] && break
    sleep 0.05
done

if [[ -z "$DISPLAY_FILE" ]]; then
    echo "XWayland test failed: no X socket appeared" >&2
    tail -40 "$COMP_LOG" >&2
    exit 1
fi
DISPLAY_NUM="${DISPLAY_FILE##*/X}"

WAYLAND_DISPLAY="$SOCKET" DISPLAY=":$DISPLAY_NUM" \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" >/dev/null 2>&1 &
WAYLAND_CLIENT_PID=$!

sleep 0.3
DISPLAY=":$DISPLAY_NUM" xeyes -geometry 300x220+120+120 >"$X11_LOG" 2>&1 &
X11_PID=$!

# The X11 window must appear in the shell snapshot (taskbar) and be the
# active window once it maps. Wait for the compositor to log the association:
# the XWayland handshake can take a moment under llvmpipe.
for _ in $(seq 1 100); do
    grep -q "X11 window mapped" "$COMP_LOG" && break
    sleep 0.05
done
sleep 0.2
if command -v jq >/dev/null 2>&1 && command -v python3 >/dev/null 2>&1; then
    SNAP_RESPONSE="$(python3 - "$RUNTIME_DIR/aurora-control.sock" <<'PY'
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
print(data.decode().strip())
PY
)"
    if ! echo "$SNAP_RESPONSE" | jq -e '.ok == true' >/dev/null; then
        echo "XWayland test failed: the snapshot request failed" >&2
        echo "$SNAP_RESPONSE" >&2
        exit 1
    fi
    SNAPSHOT="$(echo "$SNAP_RESPONSE" | jq -r '.data')"
    X11_ID="$(echo "$SNAPSHOT" | jq -r \
        '[.windows[] | select((.title | ascii_downcase) | contains("eyes"))][0].id // empty')"
    if [[ -z "$X11_ID" ]]; then
        echo "XWayland test failed: the X11 window is missing from the shell snapshot" >&2
        echo "$SNAPSHOT" >&2
        exit 1
    fi
    ACTIVE="$(echo "$SNAPSHOT" | jq -r '.active // empty')"
    if [[ "$ACTIVE" != "$X11_ID" ]]; then
        echo "XWayland test failed: the X11 window is not the active window ($ACTIVE != $X11_ID)" >&2
        exit 1
    fi
fi

wait "$COMP_PID" || true
COMP_PID=""
kill "$X11_PID" 2>/dev/null || true
wait "$X11_PID" 2>/dev/null || true
X11_PID=""
kill "$WAYLAND_CLIENT_PID" 2>/dev/null || true

if [[ ! -s "$OUT" ]]; then
    echo "XWayland test failed: no screenshot" >&2
    tail -40 "$COMP_LOG" >&2
    cat "$X11_LOG" >&2
    exit 1
fi
if ! grep -q "X11 window mapped" "$COMP_LOG"; then
    echo "XWayland test failed: no X11 window was mapped" >&2
    tail -40 "$COMP_LOG" >&2
    cat "$X11_LOG" >&2
    exit 1
fi

# xeyes draws a light grey eye with a black pupil. Sample a band across the
# window and require both light and dark pixels inside the X11 window area.
light="$(convert "$OUT" -crop 300x220+130+130 +repage -format %c histogram:info:- \
    | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r > 180 && g > 180 && b > 180) total += $1+0 }
        END { print total + 0 }')"
dark="$(convert "$OUT" -crop 300x220+130+130 +repage -format %c histogram:info:- \
    | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r < 60 && g < 60 && b < 60) total += $1+0 }
        END { print total + 0 }')"
(( light > 500 )) || {
    echo "XWayland test failed: no light X11 content ($light px)" >&2
    exit 1
}
(( dark > 200 )) || {
    echo "XWayland test failed: no dark X11 content ($dark px)" >&2
    exit 1
}

# The window is decorated: with BORDER=1/TITLEBAR_HEIGHT=36 the frame starts
# 36 px above the client content, so a strip there is the flat titlebar colour
# while a strip above the frame is wallpaper and shadow.
TITLE_BAND="$(mktemp)"
WALL_BAND="$(mktemp)"
convert "$OUT" -crop 120x16+150+92 +repage "$TITLE_BAND"
convert "$OUT" -crop 120x16+150+56 +repage "$WALL_BAND"
TITLE_RMSE="$(compare -metric RMSE "$TITLE_BAND" "$WALL_BAND" null: 2>&1 \
    | sed -n 's/.*(\([0-9.]*\)).*/\1/p' || true)"
rm -f "$TITLE_BAND" "$WALL_BAND"
if [[ -n "$TITLE_RMSE" ]]; then
    awk -v value="$TITLE_RMSE" 'BEGIN { exit !(value > 0.01) }' || {
        echo "XWayland test failed: no titlebar above the X11 window (rmse $TITLE_RMSE)" >&2
        exit 1
    }
fi

grep -q "X11 window focused" "$COMP_LOG" || {
    echo "XWayland test failed: the X11 window was never focused" >&2
    tail -40 "$COMP_LOG" >&2
    exit 1
}

echo "XWayland test passed: $OUT (light=$light dark=$dark titlebar-rmse=$TITLE_RMSE)"
