#!/usr/bin/env bash
# Run as a non-root user with bubblewrap available. The supplied runtime
# must be the matching architecture's verified upstream Type 2 executable.
# Usage: bash scripts/test-appimage-runtime.sh /path/to/runtime-x86_64 [prebuilt-bin-dir]
set -euo pipefail

runtime="$(realpath "${1:?Supply a verified AppImage Type 2 runtime}")"
bin=${2:-}
if [[ -n "$bin" ]]; then bin="$(realpath "$bin")"; fi
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh

if ((EUID == 0)); then
    echo "Run this scene as a non-root user" >&2
    exit 2
fi
client="$(command -v weston-simple-shm)"
if [[ -z "$bin" ]]; then
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
    cargo build --quiet -p aurora-comp -p aurora-appd -p aurora-app-installer
    bin="$CARGO_TARGET_DIR/debug"
fi

tmp="$(mktemp -d -t aurora-runtime-scene.XXXXXX)"
app_pid=
comp_pid=
cleanup() {
    local status=$?
    for pid in "$app_pid" "$comp_pid"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    if ((status != 0)); then
        cat "$tmp/"*.log 2>/dev/null || true
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT

export XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data"
export XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_STATE_HOME="$tmp/state"
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_APPD_NO_CGROUP=1
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export WAYLAND_DISPLAY=wayland-appimage
unset AURORA_BWRAP AURORA_NETWORK_PROMPTS DISPLAY WAYLAND_SOCKET
mkdir -m 0700 "$XDG_RUNTIME_DIR"

# Both cases exit 126. Only an actual exec failure should offer removal.
mkdir "$tmp/Exit"
printf '#!/bin/sh\nexit 126\n' >"$tmp/Exit/AppRun"
chmod 755 "$tmp/Exit/AppRun"
mksquashfs "$tmp/Exit" "$tmp/exit.squashfs" -noappend -no-progress -processors 1 -all-root >/dev/null
cat "$runtime" "$tmp/exit.squashfs" >"$tmp/Exit.AppImage"
python3 scripts/make-test-appimage.py "$tmp/Broken.AppImage" --bare
for name in Exit Broken; do
    "$bin/aurora-appimage" install "$tmp/$name.AppImage" >"$tmp/$name.log" 2>&1
done
python3 - "$bin/aurora-appd" <<'PY'
import json, os, socket, subprocess, sys
path = os.path.join(os.environ["XDG_RUNTIME_DIR"], "aurora-notify.sock")
with socket.socket(socket.AF_UNIX) as listener:
    listener.bind(path)
    listener.listen()
    listener.settimeout(1)
    for app in ("exit", "broken"):
        proc = subprocess.run([sys.argv[1], "app-image", "--id", app],
                              env={k:v for k,v in os.environ.items() if k != "WAYLAND_DISPLAY"},
                              timeout=10)
        assert proc.returncode == 126, (app, proc.returncode)
    with listener.accept()[0] as client:
        message = json.loads(client.makefile().readline())
        assert (message["kind"], message["app_id"]) == ("launch-failure", "broken"), message
    listener.setblocking(False)
    try:
        listener.accept()
    except BlockingIOError:
        pass
    else:
        raise AssertionError("unexpected additional launch failure")
os.unlink(path)
PY

# The WeChat system wrapper needs disk-backed scratch for both the archive
# and its unpacked contents. A mismatched digest must still stop execution.
mkdir "$tmp/WeChat" "$tmp/WeChatPayload"
cat >"$tmp/WeChatPayload/wechat" <<'SH'
#!/bin/sh
case "$APPDIR" in /run/app/tmp/*/app) ;; *) exit 1 ;; esac
printf 'WeChat payload ran\n'
SH
chmod 755 "$tmp/WeChatPayload/wechat"
tar -C "$tmp/WeChatPayload" -cf "$tmp/WeChat/wechat-payload.tar" .
printf '#!/bin/sh\nexit 1\n' >"$tmp/WeChat/AppRun"
cp "$tmp/WeChat/AppRun" "$tmp/WeChat/install-apparmor.sh"
chmod 755 "$tmp/WeChat/AppRun"
sha256sum <"$tmp/WeChat/wechat-payload.tar" | cut -d ' ' -f 1 >"$tmp/WeChat/wechat-payload.sha256"
for variant in valid mismatch; do
    if [[ "$variant" == mismatch ]]; then
        printf '%064d\n' 0 >"$tmp/WeChat/wechat-payload.sha256"
    fi
    mksquashfs "$tmp/WeChat" "$tmp/wechat-$variant.squashfs" \
        -noappend -no-progress -processors 1 -all-root >/dev/null
    cat "$runtime" "$tmp/wechat-$variant.squashfs" >"$tmp/Renamed-$variant.AppImage"
    "$bin/aurora-appimage" install "$tmp/Renamed-$variant.AppImage" >/dev/null
done
"$bin/aurora-appd" app-image --id renamed-valid >"$tmp/wechat-valid.log" 2>&1
grep -qx 'WeChat payload ran' "$tmp/wechat-valid.log"
printf '{}\n' >"$XDG_DATA_HOME/aurora/appimages/Renamed-mismatch.json"
if "$bin/aurora-appd" app-image --id renamed-mismatch >"$tmp/wechat-mismatch.log" 2>&1; then
    echo 'WeChat launched with a mismatched payload digest' >&2
    exit 1
fi
grep -q 'WeChat payload checksum does not match' "$tmp/wechat-mismatch.log"
! grep -qx 'WeChat payload ran' "$tmp/wechat-mismatch.log" || exit 1

mkdir "$tmp/AppDir"
# AppRun itself is an existing real GUI client. This ensures the upstream
# runtime must extract and execute the image to make a Wayland connection.
install -m 0755 "$client" "$tmp/AppDir/AppRun"
mksquashfs "$tmp/AppDir" "$tmp/payload.squashfs" \
    -noappend -no-progress -processors 1 -all-root >/dev/null
mkdir "$tmp/Launcher"
cat "$runtime" "$tmp/payload.squashfs" >"$tmp/Launcher/Child.AppImage"
cat >"$tmp/Launcher/AppRun" <<'SH'
#!/bin/sh
set -eu
test "$APPIMAGE_EXTRACT_AND_RUN" = 1
test "$TMPDIR" = /run/app/tmp
test -w "$TMPDIR" && test -x "$TMPDIR"
test "$APPDIR" != /host/poison
test "${LD_LIBRARY_PATH:-}" != /host/poison
exec "$APPDIR/Child.AppImage"
SH
chmod 755 "$tmp/Launcher/"*
mksquashfs "$tmp/Launcher" "$tmp/outer.squashfs" -noappend -no-progress -processors 1 -all-root >/dev/null
cat "$runtime" "$tmp/outer.squashfs" >"$tmp/WestonSmoke.AppImage"
"$bin/aurora-appimage" install "$tmp/WestonSmoke.AppImage" >"$tmp/install.log" 2>&1

RUST_LOG=aurora_comp=info "$bin/aurora-comp" --no-xwayland --backend headless \
    --size 1440x900 --socket "$WAYLAND_DISPLAY" --exit-after-ms 30000 >"$tmp/comp.log" 2>&1 &
comp_pid=$!
wait_for_socket "$WAYLAND_DISPLAY"
wait_for_socket aurora-control.sock

# A menu launch can fall back only inside an active private X11 bridge.
mkdir "$tmp/Browser"
cat >"$tmp/Browser/AppRun" <<'SH'
#!/bin/sh
echo "$*" >>"$HOME/attempts"
if [ "${1:-}" = --ozone-platform=wayland ]; then
    echo "GPU process isn't usable. Goodbye." >&2
    exit 133
fi
if [ "$#" -eq 0 ]; then
    echo "[4:FATAL:content/browser/gpu/gpu_data_manager_impl_private.cc:417] GPU process isn't usable. Goodbye." >&2
    exit 133
fi
test "$DISPLAY" = unix/:0
SH
chmod 755 "$tmp/Browser/AppRun"
mksquashfs "$tmp/Browser" "$tmp/browser.squashfs" -noappend -no-progress -processors 1 -all-root >/dev/null
cat "$runtime" "$tmp/browser.squashfs" >"$tmp/Browser.AppImage"
"$bin/aurora-appimage" install "$tmp/Browser.AppImage" >/dev/null
attempts="$XDG_DATA_HOME/aurora/apps/browser/home/attempts"
result=0
"$bin/aurora-appd" app-image --id browser >"$tmp/browser.log" 2>&1 || result=$?
grep -q "GPU process isn't usable" "$tmp/browser.log"
if [[ -x /usr/bin/xwayland-satellite && -x /usr/bin/Xwayland ]]; then
    [[ $result == 0 && $(wc -l <"$attempts") == 2 ]]
    [[ $(tail -1 "$attempts") == '--ozone-platform=x11 --disable-gpu --disable-accelerated-video-decode --disable-accelerated-video-encode' ]]
else
    [[ $result == 133 && $(wc -l <"$attempts") == 1 ]]
fi
result=0
"$bin/aurora-appd" app-image --id browser -- --ozone-platform=wayland >"$tmp/explicit.log" 2>&1 || result=$?
[[ $result == 133 && $(tail -1 "$attempts") == --ozone-platform=wayland ]]
APPDIR=/host/poison LD_LIBRARY_PATH=/host/poison "$bin/aurora-appd" app-image --id westonsmoke >"$tmp/app.log" 2>&1 &
app_pid=$!
wait_for_log "$tmp/comp.log" 'mapped window' 150

python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" <<'PY'
import json
import socket
import sys
import time

for _ in range(30):
    with socket.socket(socket.AF_UNIX) as control:
        control.settimeout(2)
        control.connect(sys.argv[1])
        control.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
        assert json.loads(control.makefile().readline())["ok"]
        control.sendall(b'{"kind":"snapshot"}\n')
        reply = json.loads(control.makefile().readline())
    if not reply["ok"]:
        raise SystemExit(f"Could not inspect the compositor: {reply}")
    windows = json.loads(reply["data"])["windows"]
    if any(window["app_id"] == "org.freedesktop.weston.simple-shm" for window in windows):
        break
    time.sleep(0.1)
else:
    raise SystemExit(f"Weston did not map its Wayland window: {reply}")
PY

echo "AppImage runtime passed: Type 2 installation and Weston window through the appd sandbox"

# A saved grant must retain the private X11 launcher even if this host
# cannot provide an isolated forwarder. Inspect the real launch command.
mkdir -p "$XDG_CONFIG_HOME/aurora/policies"
printf '{"network":true}\n' >"$XDG_CONFIG_HOME/aurora/policies/westonsmoke.json"
export AURORA_TEST_BWRAP_ARGS="$tmp/granted-args"
cat >"$tmp/trace-bwrap" <<'SH'
#!/bin/sh
printf '%s\n' "$@" >"$AURORA_TEST_BWRAP_ARGS"
exec /usr/bin/bwrap "$@"
SH
chmod 0755 "$tmp/trace-bwrap"
kill "$app_pid"
wait "$app_pid" || true
AURORA_BWRAP="$tmp/trace-bwrap" "$bin/aurora-appd" app-image --id westonsmoke >"$tmp/app-granted.log" 2>&1 &
app_pid=$!
for _ in {1..100}; do
    [[ -s "$AURORA_TEST_BWRAP_ARGS" ]] && break
    sleep .1
done
grep -qx 'app-image-exec' "$AURORA_TEST_BWRAP_ARGS"
echo "AppImage runtime passed: saved network grant retains private XWayland"
