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

mkdir "$tmp/AppDir"
# AppRun itself is an existing real GUI client. This ensures the upstream
# runtime must extract and execute the image to make a Wayland connection.
install -m 0755 "$client" "$tmp/AppDir/AppRun"
mksquashfs "$tmp/AppDir" "$tmp/payload.squashfs" \
    -noappend -no-progress -processors 1 -all-root >/dev/null
cat "$runtime" "$tmp/payload.squashfs" >"$tmp/WestonSmoke.AppImage"
"$bin/aurora-appimage" install "$tmp/WestonSmoke.AppImage" >"$tmp/install.log" 2>&1

RUST_LOG=aurora_comp=info "$bin/aurora-comp" --no-xwayland --backend headless \
    --size 1440x900 --socket "$WAYLAND_DISPLAY" --exit-after-ms 30000 >"$tmp/comp.log" 2>&1 &
comp_pid=$!
wait_for_socket "$WAYLAND_DISPLAY"
wait_for_socket aurora-control.sock
"$bin/aurora-appd" app-image --id westonsmoke >"$tmp/app.log" 2>&1 &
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
