#!/usr/bin/env bash
# Check the native grid, PTY size and input across live system text changes.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-term -p aurora-portal
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-term-size.XXXXXX)
out="$PWD/out/terminal-accessibility"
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

export AURORA_TERM_TEST_SIZE="$tmp/pty-size" AURORA_TERM_TEST_INPUT="$tmp/pty-input"
cat >"$tmp/shell" <<'EOF'
#!/usr/bin/env bash
printf '\033[32maurora\033[0m@\033[34maurora\033[0m ~ %% git status\n'
printf 'On branch main\n\nChanges not staged for commit:\n'
printf '  \033[32mmodified:\033[0m crates/aurora-shell/src/main.rs\n'
printf '  \033[32mmodified:\033[0m crates/aurora-motion/src/lib.rs\n'
printf '你好 Aurora\n\n'
while true; do
    stty size >"$AURORA_TERM_TEST_SIZE.next"
    mv "$AURORA_TERM_TEST_SIZE.next" "$AURORA_TERM_TEST_SIZE"
    if IFS= read -r -t .15 line; then printf '%s\n' "$line" >"$AURORA_TERM_TEST_INPUT"; fi
done
EOF
chmod +x "$tmp/shell"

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
scene() {
    export WAYLAND_DISPLAY="aurora-term-size-$1" AURORA_SESSION_FILE="$tmp/desktop-$1.json"
    rm -f -- "$AURORA_TERM_TEST_SIZE"
    if [[ "$1" == compact ]]; then
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Terminal","workspace":0,"x":95,"y":43,"width":698,"height":520,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    fi
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$2" --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
    SHELL="$tmp/shell" "$bin/aurora-term" >"$tmp/terminal.log" 2>&1 & pids+=("$!")
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    wait_for_log "$tmp/comp.log" 'mapped window'
    [[ $(call CreateSession "$object/request/terminal/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/terminal/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/terminal/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}

expect_grid() {
    local size="$1" rows="$2" width="$3" line cols reported
    for _ in {1..70}; do
        line=$(grep "width=$width height=520 text_size=$size rows=$rows cols=" "$tmp/terminal.log" | tail -1 || true)
        cols=$(sed -n 's/.* cols=\([0-9]*\) .*/\1/p' <<<"$line")
        reported=$(cat "$AURORA_TERM_TEST_SIZE" 2>/dev/null || true)
        if [[ -n "$cols" && "$reported" == "$rows $cols" ]]; then
            printf '%s\n' "$cols"
            return
        fi
        sleep .1
    done
    echo "Terminal grid did not match PTY: $line / $reported" >&2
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
cols125=$(expect_grid 125 20 800)
capture dark-125
configure 125 false 2
sleep .25
capture light-125
configure 150 true 2
cols150=$(expect_grid 150 17 800)
((cols150 < cols125))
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
cols100=$(expect_grid 100 26 800)
((cols100 > cols125))
stop_scene

configure 125 false 2 true
scene compact 800x600
cols125=$(expect_grid 125 20 698)
capture compact-125
configure 150 false 2 true
cols150=$(expect_grid 150 17 698)
((cols150 < cols125))
capture compact-150
call NotifyPointerMotion "$session" '{}' 650.0 500.0 >/dev/null
call NotifyPointerButton "$session" '{}' 273 1 >/dev/null
call NotifyPointerButton "$session" '{}' 273 0 >/dev/null
sleep .15
capture menu-150
key 1
key 30
key 48
key 28
for _ in {1..40}; do
    if [[ $(cat "$AURORA_TERM_TEST_INPUT" 2>/dev/null || true) == ab ]]; then break; fi
    sleep .1
done
[[ $(cat "$AURORA_TERM_TEST_INPUT") == ab ]]
echo "Terminal accessibility scenes passed: $out"
