#!/usr/bin/env bash
# Run with "flatpak <id>" (runtime with GTK3 and Python, optional Xvfb) or
# "appimage <Type-2 runtime>" (host Xwayland + xwayland-satellite).
# The offline fixture uses an unrelated Wayland app_id in both formats.
set -euo pipefail
cd "$(dirname "$0")/.."
export FLATPAK_USER_DIR="${FLATPAK_USER_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/flatpak}"
export format=${1:?expected flatpak or appimage}
case "$format" in
    flatpak)
        export fixture_id=${2:?user Flatpak ID required}
        [[ $fixture_id =~ ^[A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)+$ ]]
        flatpak info --user "$fixture_id" >/dev/null ;;
    appimage)
        runtime=$(realpath "${2:?Type 2 AppImage runtime required}")
        [[ -x /usr/bin/xwayland-satellite && -x /usr/bin/Xwayland ]] ||
            { echo "Missing private X11 bridge" >&2; exit 1; } ;;
    *) exit 2 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME=$tmp/home XDG_DATA_HOME=$tmp/data XDG_CONFIG_HOME=$tmp/config
export XDG_CACHE_HOME=$tmp/cache XDG_STATE_HOME=$tmp/state
export AURORA_APPD_NO_CGROUP=1 AURORA_DEV_UNSIGNED=1 XDG_CURRENT_DESKTOP=Aurora
export AURORA_ASSET_DIR=$PWD/resources/assets WAYLAND_DISPLAY=aurora-capture-test
export XDG_DESKTOP_PORTAL_DIR="$PWD/resources/portals"
export AURORA_FLATPAK=$tmp/flatpak
export bin=${CARGO_TARGET_DIR:-$PWD/target}/debug tmp
unset DISPLAY WAYLAND_SOCKET AURORA_NETWORK_PROMPTS AURORA_PORTAL_AUTO_APPROVE
if [[ $format == flatpak ]]; then
    dir=$HOME/.var/app/$fixture_id/config
else
    dir=$XDG_DATA_HOME/aurora/apps/photoeditor/config
fi
mkdir -p "$dir" "$XDG_CONFIG_HOME"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '%s\n' '{"reduce_motion":true}' >"$XDG_CONFIG_HOME/aurora/settings.json"
cat >"$AURORA_FLATPAK" <<'SH'
#!/bin/bash
set -eu
if [[ $1 != run ]]; then exec /usr/bin/flatpak "$@"; fi
shift
args=()
while [[ $1 != "$fixture_id" ]]; do args+=("$1"); shift; done
exec /usr/bin/flatpak run --command=sh --env=TEST_DOCUMENT_MOUNT="$XDG_RUNTIME_DIR/doc/" "${args[@]}" --unshare=network "$fixture_id" -c '
    export TMPDIR="$XDG_RUNTIME_DIR/app/$FLATPAK_ID"
    if ! command -v xvfb-run >/dev/null; then
        exec python3 "$XDG_CONFIG_HOME/proof.py" portal
    fi
    exec xvfb-run -a env LD_PRELOAD="${ZYPAK_LD_PRELOAD:-$LD_PRELOAD}:libX11.so.6" python3 "$XDG_CONFIG_HOME/proof.py"'
SH
chmod 700 "$AURORA_FLATPAK"
cc -O2 -Wall -Werror scripts/capture-portal-client.c $(pkg-config --cflags --libs gio-2.0) -o "$dir/portal-client"
cat >"$dir/proof.py" <<'PY'
import ctypes as c
import os
import subprocess
import sys
import time

P = c.c_void_p
gtk = c.CDLL("libgtk-3.so.0")
gtk.g_set_prgname(b"org.example.CropTool")
gtk.gtk_init(None, None)
gtk.gtk_window_new.restype = P

def frame(title):
    window = P(gtk.gtk_window_new(0))
    gtk.gtk_window_set_title(window, title)
    gtk.gtk_window_set_default_size(window, 240, 160)
    gtk.gtk_window_set_decorated(window, 0)
    gtk.gtk_widget_show_all(window)
    return window

def step(count):
    for _ in range(count):
        while gtk.gtk_events_pending():
            gtk.gtk_main_iteration()
        time.sleep(.01)

main = frame(b"Test")
if sys.argv[1:] == ["portal"]:
    step(270)
    subprocess.run([os.environ["XDG_CONFIG_HOME"] + "/portal-client"], check=True, timeout=9)
    png = subprocess.check_output(["grim", "-"])
    assert png.startswith(b"\x89PNG\r\n\x1a\n")
    print("authorized grim and portal without Xvfb", flush=True)
    raise SystemExit
x = c.CDLL(None)
x.XOpenDisplay.restype = P
display = P(x.XOpenDisplay(None))
assert display.value
w, h = x.XDisplayWidth(display, 0), x.XDisplayHeight(display, 0)
assert (w, h) == (1120, 760), (w, h)
# Off-screen pixmaps are local even if they have desktop dimensions.
x.XCreatePixmap.restype = c.c_ulong
root = x.XDefaultRootWindow(display)
pixmap = x.XCreatePixmap(display, root, w, h, x.XDefaultDepth(display, 0))
x.XGetImage.restype = P
local = P(x.XGetImage(display, pixmap, 0, 0, w, h, c.c_ulong(-1), 2))
assert local.value
x.XDestroyImage(local)
x.XFreePixmap(display, pixmap)
step(310)
if os.path.exists(os.environ["XDG_CONFIG_HOME"] + "/authorize"):
    # The first of three isolated sessions exercises the shared grim path.
    png = subprocess.check_output(["grim", "-t", "png", "-"])
    assert png.startswith(b"\x89PNG\r\n\x1a\n")
    subprocess.run([os.environ["XDG_CONFIG_HOME"] + "/portal-client"], check=True, timeout=4)
    print("authorized grim and portal", flush=True)
    raise SystemExit
image = P(x.XGetImage(display, root, 0, 0, w, h, c.c_ulong(-1), 2))
assert image.value
# Exercise a root subregion and shared-memory destination against the same
# static scene. A real XShm segment is unnecessary for a local root copy.
tile = P(x.XGetImage(display, root, 40, 60, 20, 16, c.c_ulong(-1), 2))
assert tile.value
for i, j in [(0, 0), (19, 15)]:
    assert x.XGetPixel(tile, i, j) == x.XGetPixel(image, i + 40, j + 60)
assert x.XShmGetImage(display, root, tile, 130, 150, c.c_ulong(-1))
assert x.XGetPixel(tile, 2, 2) == x.XGetPixel(image, 132, 152)
x.XDestroyImage(tile)
buf = bytearray()
for j in range(h):
    for i in range(w):
        buf.extend((x.XGetPixel(image, i, j) & 0xffffff).to_bytes(3, "big"))
overlay = frame(b"")
step(150)
assert gtk.gtk_widget_get_allocated_width(overlay) == w
assert gtk.gtk_widget_get_allocated_height(overlay) == h
with open(os.environ["XDG_CONFIG_HOME"] + "/proof.rgb", "wb") as output:
    output.write(buf)
PY

if [[ $format == appimage ]]; then
    mkdir -p "$tmp/payload"
    cat >"$tmp/payload/AppRun" <<'APP'
#!/bin/sh
export LD_PRELOAD="$LD_PRELOAD:libX11.so.6"
exec python3 "$XDG_CONFIG_HOME/proof.py"
APP
    chmod 700 "$tmp/payload/AppRun"
    mksquashfs "$tmp/payload" "$tmp/fs" -noappend -processors 1 -no-progress -all-root >/dev/null
    cat "$runtime" "$tmp/fs" >"$tmp/PhotoEditor.AppImage"
    "$bin/aurora-appimage" install "$tmp/PhotoEditor.AppImage"
fi
# Drive the existing per-app Settings controls in an isolated account with
# exactly one app. Exercise both transitions without writing a network policy.
check_settings() {
    local action
    for action in revoke enable; do
        export XDG_RUNTIME_DIR=$tmp/$action AURORA_SESSION_FILE=$tmp/$action.json
        mkdir -m700 "$XDG_RUNTIME_DIR"
        dbus-run-session -- bash -eu <<'SETTINGS'
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" --test-place 95,43 --test-click-frame 140 \
    --test-click 530,205 --test-click 1129,376 --exit-after-frames 310 >"$tmp/settings-comp.log" 2>&1 &
comp=$!
trap 'kill "$comp" 2>/dev/null || true' EXIT
sleep .4
timeout 10 "$bin/aurora-settings" --permissions >"$tmp/settings.log" 2>&1 || true
wait "$comp"
SETTINGS
        python3 - "$XDG_CONFIG_HOME/aurora/settings.json" "$fixture_id" "$action" <<'CHECK'
import json, pathlib, sys
path, app, action = sys.argv[1:]
settings = json.loads(pathlib.Path(path).read_text())
assert (app in settings.get("screenshot_grants", {})) == (action == "enable"), action
assert not (pathlib.Path(path).parent / "policies" / (app + ".json")).exists()
CHECK
    done
}

touch "$dir/authorize"
for scene in authorize reference capture; do
    rm -f "$dir/proof.rgb"
    export XDG_RUNTIME_DIR=$tmp/$scene AURORA_SESSION_FILE=$tmp/$scene.json
    mkdir -m700 "$XDG_RUNTIME_DIR"
    dbus-run-session -- bash -eu <<'SH' || { tail -n 30 "$tmp/client.log" "$tmp/portal.log" "$tmp/comp.log"; exit 1; }
pids=()
trap 'kill "${pids[@]}" 2>/dev/null || true; wait || true' EXIT
# Obtain a regular persistent grant through the picker before rendering.
# Neither comparison run moves the pointer or shows a permission dialog.
options=()
case $XDG_RUNTIME_DIR in
    "$tmp/authorize") options=(--test-click-frame 420 --test-click 513,329) ;;
    "$tmp/reference") options=(--screenshot-frame 205 --screenshot "$tmp/ground.png") ;;
esac
"$bin/aurora-comp" --backend headless --no-xwayland --size 1120x760 --test-place 96,96 \
    "${options[@]}" --socket "$WAYLAND_DISPLAY" --exit-after-frames 870 \
    >"$tmp/comp.log" 2>&1 & pids+=($!)
sleep .45
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=($!)
sleep .35
if [[ $format == flatpak ]]; then
    launch=(flatpak --user --id "$fixture_id")
else
    launch=(app-image --id photoeditor)
fi
"$bin/aurora-appd" "${launch[@]}" >"$tmp/client.log" 2>&1 & pids+=($!)
wait "${pids[0]}"
SH
    if [[ $scene == authorize ]]; then
        grep -q 'authorized grim and portal' "$tmp/client.log" || { tail -n 25 "$tmp/client.log" "$tmp/portal.log"; exit 1; }
        grep -q 'screenshot_grants' "$XDG_CONFIG_HOME/aurora/settings.json"
        if [[ $format == flatpak ]]; then
            grep -Fq "$fixture_id" "$XDG_CONFIG_HOME/aurora/settings.json"
            check_settings
            if grep -q 'without Xvfb' "$tmp/client.log"; then
                echo "Flatpak Screenshot and grim share one grant without Xvfb"
                exit 0
            fi
        fi
        rm -f "$dir/authorize"
    fi
done
convert "$tmp/ground.png" -alpha off -depth 8 rgb:"$tmp/ground.rgb"
test -s "$dir/proof.rgb" || { tail -n 30 "$tmp/client.log" "$tmp/portal.log" "$tmp/comp.log"; exit 1; }
# Independently rendered GLES frames can differ by one 8-bit rounding step.
# Compare every channel at its exact coordinate, including all four edges.
python3 - "$tmp/ground.rgb" "$dir/proof.rgb" <<'PYTEST'
import sys
from pathlib import Path

reference, actual = (Path(path).read_bytes() for path in sys.argv[1:])
assert len(actual) == len(reference) == 1120 * 760 * 3
delta = [abs(a - b) for a, b in zip(reference, actual)]
print(f"RGB channels differing: {sum(d != 0 for d in delta)}, max delta: {max(delta)}")
if max(delta)>1:
    bad = [n//3 for n, d in enumerate(delta) if d>1]
    print("differing bounds",min(i%1120 for i in bad), min(i//1120 for i in bad),max(i%1120 for i in bad),max(i//1120 for i in bad))
assert max(delta) <= 1
PYTEST
echo 'Sandbox capture and selection window match the 1120x760 desktop'
