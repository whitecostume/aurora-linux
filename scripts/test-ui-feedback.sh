#!/usr/bin/env bash
# Studio §8 pointer feedback on two independent shell surfaces and Settings.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-settings -p aurora-portal
tmp=$(mktemp -d /tmp/aurora-ui-feedback.XXXXXX)
out="$PWD/out/ui-feedback"
export XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data" XDG_DATA_DIRS="$tmp/share"
export XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state" WAYLAND_DISPLAY=aurora-ui-feedback
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications"
source scripts/lib-wait.sh
export AURORA_LAYOUT_DUMP=1
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 20 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
settings() {
    printf '{"dock_pins":["org.aurora.Files"],"language":"zh-CN","text_size":100,"dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$@" > "$tmp/new-settings"
    mv "$tmp/new-settings" "$XDG_CONFIG_HOME/aurora/settings.json"
}
settings true 2 false false
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --socket "$WAYLAND_DISPLAY" \
    --test-place 130,80 > "$tmp/comp.log" 2>&1 & pids+=("$!")
for _ in {1..100}; do [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || break; sleep .03; done
"$bin/aurora-shell" > "$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-portal" > "$tmp/portal.log" 2>&1 & pids+=("$!")
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/selection"
app=org.aurora.TestClient
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .03
done
[[ $(call CreateSession "$object/request/scene/one" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/scene/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/scene/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]

px=0 py=0
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
button() { call NotifyPointerButton "$session" '{}' "$1" "$2" >/dev/null; }

"$bin/aurora-settings" > "$tmp/settings.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/settings.log" "settings-standard"
wait_for_log "$tmp/shell.log" "ribbon created"
capture() {
    sleep .42
    capture_headless "$out/$1.png"
}
move 600 850
capture idle
move 43 171
capture dock
move 220 204
capture hover
button 272 1
capture press
button 272 0
capture release
for variant in light mint blue violet amber reduce-motion reduce-transparency; do
    case "$variant" in
        light) settings false 2 false false ;;
        blue) settings true 0 false false ;;
        violet) settings true 1 false false ;;
        amber) settings true 3 false false ;;
        reduce-motion) settings true 2 true false ;;
        reduce-transparency) settings true 2 false true ;;
        *) settings true 2 false false ;;
    esac
    capture "$variant"
    if [[ $variant == reduce-motion ]]; then
        button 272 1
        capture reduced-press
        button 272 0
    fi
done
grep 'settings-standard' "$tmp/settings.log" | tail -1
