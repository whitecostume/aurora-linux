#!/usr/bin/env bash
# Supply a verified Type 2 AppImage runtime, as for test-appimage-runtime.sh.
# Run under dbus-run-session with test-hooks compositor and debug portal/appd.
set -euo pipefail
cd "$(dirname "$0")/.."
runtime=$(realpath "${1:?Type 2 runtime required}")
bin=${CARGO_TARGET_DIR:-$PWD/target}/debug
tmp=$(mktemp -d)
out="$PWD/out/reference/appimage-screenshot"
mkdir -p "$tmp/payload" "$out"
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_STATE_HOME="$tmp/state" XDG_DATA_HOME="$tmp/data" XDG_CACHE_HOME="$tmp/cache"
export AURORA_APPD_NO_CGROUP=1 AURORA_DEV_UNSIGNED=1 AURORA_SESSION_FILE="$tmp/session"
export WAYLAND_DISPLAY=wayland-qq AURORA_ASSET_DIR="$PWD/resources/assets"
unset AURORA_NETWORK_PROMPTS
mkdir -m 700 "$XDG_RUNTIME_DIR" "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
comp= portal=
cleanup(){
    for pid in "$portal" "$comp"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true
    done
    if [[ -n "$portal" ]]; then wait "$portal" || true; fi
    if mountpoint -q "$tmp/run/aurora/doc"; then fusermount3 -u "$tmp/run/aurora/doc"; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
cat >"$tmp/payload/AppRun" <<'SH'
#!/bin/sh
set -eu
# A second window from the same launch must not obscure the prompt.
(sleep 1; exec weston-simple-shm) &
grim -t png /app/home/shot.png
SH
chmod +x "$tmp/payload/AppRun"
mksquashfs "$tmp/payload" "$tmp/fs" -noappend -processors 1 -no-progress -all-root >/dev/null
cat "$runtime" "$tmp/fs" > "$tmp/TestShot.AppImage"
"$bin/aurora-appimage" install "$tmp/TestShot.AppImage"
for action in deny allow; do
    x=369
    if [[ "$action" == allow ]]; then x=473; fi
    "$bin/aurora-comp" --backend headless --size 1440x900 --no-xwayland \
        --socket "$WAYLAND_DISPLAY" --test-place 96,96 --exit-after-frames 360 \
        --test-click-frame 150 --test-click "$x,289" \
        >"$out/$action-comp.log" 2>&1 &
    comp=$!
    sleep .4
    "$bin/aurora-portal" >"$out/$action-portal.log" 2>&1 &
    portal=$!
    for _ in {1..60}; do
        grep -q 'aurora-portal ready' "$out/$action-portal.log" && break
        sleep .05
    done
    status=0
    timeout 12 "$bin/aurora-appd" app-image --id testshot >"$out/$action-app.log" 2>&1 || status=$?
    shot="$XDG_DATA_HOME/aurora/apps/testshot/home/shot.png"
    if [[ "$action" == deny ]]; then
        [[ $status != 0 && ! -e "$shot" ]]
        grep -q 'No screenshot permission' "$out/$action-app.log"
    else
        [[ $status == 0 ]]
        [[ $(identify -format '%m %wx%h' "$shot") == "PNG 1440x900" ]]
        cp "$shot" "$out/received.png"
    fi
    grep -q "injecting test pointer" "$out/$action-comp.log"
    kill "$portal" "$comp" 2>/dev/null || true
    wait "$portal" || true
    wait "$comp" || true
    comp= portal=
done
echo 'AppImage screenshot denial and one-shot PNG delivery passed'
