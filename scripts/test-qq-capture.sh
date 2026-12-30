#!/usr/bin/env bash
# Requires a user installation of com.qq.QQ and a debug, test-hooks build.
# Use the installed runtime and launcher tools with a disposable offline test
# payload. Never start QQ or attach to the user's existing desktop session.
set -euo pipefail
cd "$(dirname "$0")/.."
export FLATPAK_USER_DIR="${FLATPAK_USER_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/flatpak}"
flatpak info --user com.qq.QQ >/dev/null
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME=$tmp/home XDG_DATA_HOME=$tmp/data XDG_CONFIG_HOME=$tmp/config
export XDG_CACHE_HOME=$tmp/cache XDG_STATE_HOME=$tmp/state
export AURORA_APPD_NO_CGROUP=1 AURORA_DEV_UNSIGNED=1 XDG_CURRENT_DESKTOP=Aurora
export AURORA_ASSET_DIR=$PWD/resources/assets WAYLAND_DISPLAY=aurora-qq
export AURORA_FLATPAK=$tmp/flatpak
export bin=${CARGO_TARGET_DIR:-$PWD/target}/debug tmp
unset DISPLAY WAYLAND_SOCKET AURORA_NETWORK_PROMPTS AURORA_PORTAL_AUTO_APPROVE
dir=$HOME/.var/app/com.qq.QQ/config
mkdir -p "$dir" "$XDG_CONFIG_HOME"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '%s\n' '{"reduce_motion":true}' >"$XDG_CONFIG_HOME/aurora/settings.json"
cat >"$AURORA_FLATPAK" <<'SH'
#!/bin/bash
set -eu
if [[ $1 != run ]]; then exec /usr/bin/flatpak "$@"; fi
shift
args=()
while [[ $1 != com.qq.QQ ]]; do args+=("$1"); shift; done
exec /usr/bin/flatpak run --command=sh "${args[@]}" --unshare=network com.qq.QQ -c '
    export TMPDIR="$XDG_RUNTIME_DIR/app/$FLATPAK_ID"
    exec xvfb-run -a env LD_PRELOAD="$ZYPAK_LD_PRELOAD:libX11.so.6" python3 "$XDG_CONFIG_HOME/proof.py"'
SH
chmod 700 "$AURORA_FLATPAK"
cat >"$dir/proof.py" <<'PY'
import ctypes as c
import os
import time

P = c.c_void_p
gtk = c.CDLL("libgtk-3.so.0")
gtk.g_set_prgname(b"QQ")
gtk.gtk_init(None, None)
gtk.gtk_window_new.restype = P

def frame(title):
    window = P(gtk.gtk_window_new(0))
    gtk.gtk_window_set_title(window, title)
    gtk.gtk_window_set_default_size(window, 420, 260)
    gtk.gtk_window_set_decorated(window, 0)
    gtk.gtk_widget_show_all(window)
    return window

def step(count):
    for _ in range(count):
        while gtk.gtk_events_pending():
            gtk.gtk_main_iteration()
        time.sleep(.01)

main = frame(b"Test")
step(240)
x = c.CDLL(None)
x.XOpenDisplay.restype = P
display = P(x.XOpenDisplay(None))
assert display.value
w, h = x.XDisplayWidth(display, 0), x.XDisplayHeight(display, 0)
assert (w, h) == (1120, 760), (w, h)
x.XGetImage.restype = P
image = P(x.XGetImage(display, x.XDefaultRootWindow(display), 0, 0, w, h, c.c_ulong(-1), 2))
assert image.value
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

for scene in reference capture; do
    export XDG_RUNTIME_DIR=$tmp/$scene AURORA_SESSION_FILE=$tmp/$scene.json
    mkdir -m700 "$XDG_RUNTIME_DIR"
    dbus-run-session -- bash -eu <<'SH' || { tail -30 "$tmp/qq.log"; exit 1; }
pids=()
trap 'kill "${pids[@]}" 2>/dev/null || true; wait || true' EXIT
# Place the pointer in the same position in both images. The reference
# exits before requesting permission. The capture clicks Allow Once.
options=(--test-click-frame 420)
if [[ $XDG_RUNTIME_DIR == "$tmp/reference" ]]; then
    options=(--test-click-frame 153 --screenshot-frame 207 --screenshot "$tmp/ground.png")
fi
"$bin/aurora-comp" --backend headless --no-xwayland --size 1120x760 --test-place 96,96 \
    "${options[@]}" --test-click 409,329 --socket "$WAYLAND_DISPLAY" --exit-after-frames 870 \
    >"$tmp/comp.log" 2>&1 & pids+=($!)
sleep .45
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=($!)
sleep .35
"$bin/aurora-appd" flatpak --user --id com.qq.QQ >"$tmp/qq.log" 2>&1 & pids+=($!)
wait "${pids[0]}"
SH
done
convert "$tmp/ground.png" -alpha off -depth 8 rgb:"$tmp/ground.rgb"
test -s "$dir/proof.rgb" || { tail -30 "$tmp/qq.log"; exit 1; }
# Independently rendered GLES frames can differ by one 8-bit rounding step.
# Compare every channel at its exact coordinate, including all four edges.
python3 - "$tmp/ground.rgb" "$dir/proof.rgb" <<'PYTEST'
import sys
from pathlib import Path

reference, actual = (Path(path).read_bytes() for path in sys.argv[1:])
assert len(actual) == len(reference) == 1120 * 760 * 3
delta = [abs(a - b) for a, b in zip(reference, actual)]
print(f"RGB channels differing: {sum(d != 0 for d in delta)}, max delta: {max(delta)}")
assert max(delta) <= 1
PYTEST
echo 'QQ runtime capture and selection window match the 1120x760 desktop'
