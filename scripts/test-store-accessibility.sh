#!/usr/bin/env bash
# Check catalog cards, search and detail focus at enlarged text sizes.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-store -p aurora-portal
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-store-size.XXXXXX)
out="$PWD/out/store-accessibility"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1 AURORA_ASSET_DIR="$PWD/resources/assets"
export RUST_LOG=aurora_comp=info,smithay=error
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$out"
pids=()
stop_scene() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    if (($? != 0)); then tail -n 20 -- "$tmp/"*.log >&2; fi
    stop_scene
    rm -rf "$tmp"
}
trap cleanup EXIT

export AURORA_STORE_BUILTIN="$tmp/catalog.json" AURORA_STORE_URL="file://$tmp/catalog.json"
export AURORA_STORE_CACHE="$tmp/cache/catalog.json" AURORA_STORE_APPSTREAM_BASE="file://$tmp/catalog-metadata"
export AURORA_STORE_STATE_DUMP=1
python3 - "$tmp/catalog.json" <<'PYFIX'
import json, sys
apps = [{
    "id": f"org.example.App{index:02}",
    "name": f"Studio App {index:02}" if index else "Studio Editor",
    "summary": "Edit and review plain text with a long localized title.",
    "developer": "Aurora",
    "description": "A simple application for testing enlarged text in the store.",
    "categories": ["Productivity"],
} for index in range(20)]
with open(sys.argv[1], "w") as file:
    json.dump({"apps": apps, "featured": ["org.example.App00"]}, file)
PYFIX

configure() {
    local path="$XDG_CONFIG_HOME/aurora/settings.json"
    printf '{"language":"zh-CN","text_size":%s,"dark":%s,"accent":%s,"high_contrast":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$1" "$2" "$3" "${4:-false}" "${5:-false}" "${6:-false}" >"$path.tmp"
    mv "$path.tmp" "$path"
}

object=/org/freedesktop/portal/desktop
session="$object/session/terminal/textsize"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}
pointer() {
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' "$1.0" "$2.0" >/dev/null
}
scene() {
    export WAYLAND_DISPLAY="aurora-store-size-$1" AURORA_SESSION_FILE="$tmp/desktop-$1.json"
    if [[ "$2" == 800x600 ]]; then
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Store","workspace":0,"x":95,"y":43,"width":698,"height":520,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    else
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Store","workspace":0,"x":95,"y":95,"width":1118,"height":684,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    fi
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$2" --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
    "$bin/aurora-store" >"$tmp/store.log" 2>&1 & pids+=("$!")
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    wait_for_log "$tmp/comp.log" 'mapped window'
    [[ $(call CreateSession "$object/request/terminal/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/terminal/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/terminal/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}

expect_layout() {
    wait_for_log "$tmp/store.log" "$1" 120
}

expect_resize() {
    local previous="$1" pattern="$2"
    for ((attempt=0; attempt<120; attempt++)); do
        if tail -n "+$((previous + 1))" "$tmp/store.log" | grep -q -- "$pattern"; then
            return
        fi
        kill -0 "${pids[-1]}" || return 1
        sleep .1
    done
    echo "Store did not resize to $pattern" >&2
    return 1
}

capture() {
    local target="$out/$1.png"
    rm -f -- "$target"
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$target" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(20)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    conn.sendall(json.dumps({"kind": "screenshot", "path": sys.argv[2]}).encode() + b"\n")
    assert json.loads(conn.makefile().readline())["ok"]
PY
    wait_for_log "$tmp/comp.log" "portal screenshot written .*$1.png"
    test -s "$target"
}

configure 125 true 2
scene wide 1440x900
expect_layout 'window=1118x684 .*toolbar=100 text_size=125 .*card_h=90 columns=2'
expect_layout 'layout name=store.wallpaper '
capture dark-125
configure 125 false 2
sleep .25
capture light-125
configure 150 true 2
expect_layout 'window=1118x684 .*toolbar=120 text_size=150 .*card_h=108 columns=2'
capture dark-150
for variant in light blue violet amber reduced-motion reduced-transparency; do
    case "$variant" in
        light) configure 150 false 2 ;;
        blue) configure 150 true 0 ;;
        violet) configure 150 true 1 ;;
        amber) configure 150 true 3 ;;
        reduced-motion) configure 150 true 2 false true ;;
        reduced-transparency) configure 150 true 2 false false true ;;
    esac
    sleep .25
    capture "$variant-150"
done
configure 100 true 2
expect_layout 'window=1118x684 .*toolbar=80 .*card_h=72 columns=2'
expect_layout 'layout name=store.wallpaper .*w=862 h=228'
capture dark-100

# Resize the real SSD corner repeatedly while the last card has keyboard focus.
# Going back to two columns shortens the list and clamps the scroll position.
configure 150 true 2 false true
expect_layout 'window=1118x684 .*toolbar=120 text_size=150 .*columns=2'
pointer 1212 812
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
call NotifyPointerMotion "$session" '{}' -290.0 -60.0 >/dev/null
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
expect_layout 'window=828x624 .*toolbar=120 text_size=150 .*columns=1'
call NotifyKeyboardKeycode "$session" '{}' 42 1 >/dev/null
key 15
call NotifyKeyboardKeycode "$session" '{}' 42 0 >/dev/null
expect_layout 'window=828x624 .*columns=1 .*scroll=[1-9].*focus-visible=true'
capture drag-narrow-scrolled
for _ in {1..3}; do
    before=$(wc -l <"$tmp/store.log")
    pointer 922 752
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    for step in {1..5}; do
        call NotifyPointerMotion "$session" '{}' 58.0 12.0 >/dev/null
    done
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    expect_resize "$before" 'window=1118x684 .*toolbar=120 text_size=150 .*columns=2'
    before=$(wc -l <"$tmp/store.log")
    pointer 1212 812
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    for step in {1..5}; do
        call NotifyPointerMotion "$session" '{}' -58.0 -12.0 >/dev/null
    done
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    expect_resize "$before" 'window=828x624 .*toolbar=120 text_size=150 .*columns=1'
done
# The compositor can also configure a client below its preferred minimum.
before=$(wc -l <"$tmp/store.log")
pointer 922 752
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
call NotifyPointerMotion "$session" '{}' -700.0 0.0 >/dev/null
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
expect_resize "$before" 'window=320x624 .*columns=1'
before=$(wc -l <"$tmp/store.log")
pointer 414 752
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
call NotifyPointerMotion "$session" '{}' 508.0 0.0 >/dev/null
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
expect_resize "$before" 'window=828x624 .*columns=1'
kill -0 "${pids[-1]}"
capture drag-narrow-restored
stop_scene

configure 125 false 2 true
scene compact 800x600
expect_layout 'window=698x520 .*toolbar=100 text_size=125 .*card_h=90 columns=1'
capture compact-125
configure 150 false 2 true
expect_layout 'window=698x520 .*toolbar=120 text_size=150 .*card_h=108 columns=1'
capture compact-150
# Reverse Tab from the start can reach the final card, even below the fold.
call NotifyKeyboardKeycode "$session" '{}' 42 1 >/dev/null
key 15
call NotifyKeyboardKeycode "$session" '{}' 42 0 >/dev/null
expect_layout 'card_h=108 columns=1 .*scroll=[1-9].*focus-visible=true'
key 28
expect_layout 'window=698x520 .*toolbar=87 text_size=150 .*state=detail id=org.example.App19'
capture compact-detail-150
key 1
expect_layout 'toolbar=120 text_size=150 .*card_h=108 columns=1'
call NotifyKeyboardKeycode "$session" '{}' 29 1 >/dev/null
key 37
call NotifyKeyboardKeycode "$session" '{}' 29 0 >/dev/null
for code in 18 32 23 20 24 19; do key "$code"; done
expect_layout 'toolbar=120 text_size=150 .*card_h=108 columns=1 .*apps=1 source='
echo "Store accessibility scenes passed: $out"
