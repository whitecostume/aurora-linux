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
if [ -f /app/home/live ]; then
    grim /app/home/shot.png
    while [ ! -f /app/home/again ]; do sleep .05; done
    exec grim /app/home/second.png
fi
# A second window from the same launch must not obscure the prompt.
(sleep 1; exec weston-simple-shm) &
grim -t png /app/home/shot.png
SH
chmod +x "$tmp/payload/AppRun"
mksquashfs "$tmp/payload" "$tmp/fs" -noappend -processors 1 -no-progress -all-root >/dev/null
cat "$runtime" "$tmp/fs" > "$tmp/TestShot.AppImage"
"$bin/aurora-appimage" install "$tmp/TestShot.AppImage"
mkdir -p "$XDG_CONFIG_HOME/aurora"
settings="$XDG_CONFIG_HOME/aurora/settings.json"
echo '{"language":"zh-CN","text_size":100,"unrelated":"keep"}' >"$settings"
shot="$XDG_DATA_HOME/aurora/apps/testshot/home/shot.png"

check_grant(){
    python3 - "$settings" "$1" <<'EOF'
import json,sys
doc=json.load(open(sys.argv[1]))
assert doc["unrelated"]=="keep"
assert bool(doc.get("screenshot_grants",{}).get("testshot")) == (sys.argv[2]=="yes"),doc
EOF
    [[ ! -e "$XDG_CONFIG_HOME/aurora/policies/testshot.json" ]]
}

# Restart the portal between requests to prove that approval is durable.
for action in deny once always saved revoke revoked enable enabled replaced; do
    echo "Checking $action"
    rm -f "$shot" "$AURORA_SESSION_FILE"
    options=(--test-place 96,96 --test-click-frame 150)
    case "$action" in
        revoke|enable)
            # Open the only application before touching the screenshot row.
            options=(--test-place 95,43 --test-click-frame 140 --test-click 530,205 --test-click 1080,315
                     --screenshot-frame 275 --screenshot "$out/$action.png");;
        once) options+=(--test-click 369,289);;
        always) options+=(--test-click 473,289);;
        saved|enabled) options=();;
        replaced)
            image="$XDG_DATA_HOME/aurora/appimages/TestShot.AppImage"
            cp "$image" "$image.new"
            mv "$image.new" "$image"
            options+=(--test-click 264,289);;
        *) options+=(--test-click 264,289);;
    esac
    "$bin/aurora-comp" --backend headless --size 1440x900 --no-xwayland \
        --socket "$WAYLAND_DISPLAY" --exit-after-frames 360 "${options[@]}" \
        >"$out/$action-comp.log" 2>&1 &
    comp=$!
    sleep .4
    if [[ "$action" == revoke || "$action" == enable ]]; then
        if [[ "$action" == revoke ]]; then
            # Leave both the proxy and app alive across the Settings edit.
            touch "${shot%/*}/live"
            "$bin/aurora-portal" >"$out/live-portal.log" 2>&1 &
            portal=$!
            for _ in {1..60}; do
                grep -qs 'aurora-portal ready' "$out/live-portal.log" && break
                sleep .05
            done
            timeout 12 "$bin/aurora-appd" app-image --id testshot >"$out/live-app.log" 2>&1 &
            live=$!
            for _ in {1..40}; do [[ ! -s "$shot" ]] || break; sleep .04; done
            [[ -s "$shot" ]]
        fi
        timeout 10 "$bin/aurora-settings" --permissions >"$out/$action-settings.log" 2>&1 &
        settings_pid=$!
        if [[ "$action" == revoke ]]; then
            for _ in {1..160}; do
                if ! grep -q 'screenshot_grants' "$settings"; then break; fi
                sleep .04
            done
            check_grant no
            touch "${shot%/*}/again"
            # The second call must prompt again. Compositor exit dismisses it.
            if wait "$live"; then exit 1; fi
            grep -q 'No screenshot permission' "$out/live-app.log"
            [[ ! -e "${shot%/*}/second.png" ]]
            rm -f "${shot%/*}/live" "${shot%/*}/again"
            kill "$portal" 2>/dev/null || true
            wait "$portal" || true
            portal=
        fi
        wait "$settings_pid" || true
        wait "$comp"
        comp=
        [[ -s "$out/$action.png" ]]
        if [[ "$action" == revoke ]]; then check_grant no; else check_grant yes; fi
        continue
    fi
    : >"$out/$action-portal.log"
    "$bin/aurora-portal" >"$out/$action-portal.log" 2>&1 &
    portal=$!
    for _ in {1..60}; do
        grep -q 'aurora-portal ready' "$out/$action-portal.log" && break
        sleep .05
    done
    status=0
    timeout 12 "$bin/aurora-appd" app-image --id testshot >"$out/$action-app.log" 2>&1 || status=$?
    if [[ "$action" == deny || "$action" == revoked || "$action" == replaced ]]; then
        [[ $status != 0 && ! -e "$shot" ]]
        grep -q 'No screenshot permission' "$out/$action-app.log"
    else
        [[ $status == 0 ]]
        [[ $(identify -format '%m %wx%h' "$shot") == "PNG 1440x900" ]]
        cp "$shot" "$out/received.png"
    fi
    if [[ "$action" != saved && "$action" != enabled ]]; then
        grep -q "injecting test pointer" "$out/$action-comp.log"
    fi
    case "$action" in
        deny|once|revoked) check_grant no;;
        always|saved|enabled) check_grant yes;;
    esac
    kill "$portal" "$comp" 2>/dev/null || true
    wait "$portal" || true
    wait "$comp" || true
    comp= portal=
done
echo 'AppImage screenshot once, always, settings revocation and replacement passed'
