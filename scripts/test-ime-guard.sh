#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-ime -p aurora-shell -p aurora-lock
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d)
export XDG_RUNTIME_DIR="$tmp" XDG_CONFIG_HOME="$tmp/config" AURORA_SESSION_FILE="$tmp/session"
export XDG_DATA_HOME="$tmp/data" HOME="$tmp/home"
mkdir "$HOME"
pids=()
stop() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" || true; done
    pids=()
}
cleanup() {
    if (($?)); then tail -n 12 "$tmp/$scene".{comp,shell,client,stderr} >&2 || true; fi
    stop
    rm -rf "$tmp"
}
trap cleanup EXIT
for scene in normal password pin stall missing crash; do
    export WAYLAND_DISPLAY="wayland-$scene"
    log="$tmp/$scene"
    RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --no-xwayland \
        --socket "$WAYLAND_DISPLAY" --test-click 300,200 --test-ime --exit-after-frames 158 >"$log.comp" 2>&1 &
    comp=$!
    pids+=("$comp")
    wait_for_socket "$WAYLAND_DISPLAY"
    purpose=normal
    if [[ $scene == password || $scene == pin ]]; then purpose=$scene; fi
    "$bin/aurora-text-input" --purpose "$purpose" --out "$log.state" >"$log.client" 2>&1 &
    pids+=("$!")
    if [[ $scene != missing ]]; then
        args=()
        if [[ $scene == stall ]]; then args+=(--stall); fi
        "$bin/aurora-ime" "${args[@]}" --log "$log.ime" >"$log.stderr" 2>&1 &
        ime=$!
        pids+=("$ime")
        wait_for_log "$log.ime" '^ready'
        if [[ $scene == crash ]]; then
            wait_for_log "$log.ime" '^activate'
            kill -KILL "$ime"
        fi
    fi
    "$bin/aurora-shell" >"$log.shell" 2>&1 &
    pids+=("$!")
    wait "$comp"
    grep -q 'dock created' "$log.shell"
    if [[ $scene == normal ]]; then
        grep -q 'commit=你好' "$log.state"
    else
        [[ $(grep -c 'direct key .*Pressed' "$log.client") == 6 ]]
        [[ $(grep -c 'direct key .*Released' "$log.client") == 6 ]]
    fi
    if [[ $scene == stall ]]; then
        grep -q '^stalled' "$log.ime"
        grep -q 'input method timeout' "$log.comp"
    elif grep -q 'input method timeout' "$log.comp"; then exit 1; fi
    if [[ $purpose != normal ]] && grep -Eq '^(activate|key)' "$log.ime"; then exit 1; fi
    stop
    echo "PASS ime-$scene"
done

# Crash a connected IME while a real lock client takes focus. The existing
# lock scene covers boot authentication and unlocking with no IME installed.
scene=lock
log="$tmp/$scene"
export WAYLAND_DISPLAY=wayland-ime-lock
AURORA_LOCK_DEV_PASSWORD=demo RUST_LOG=aurora_comp=info "$bin/aurora-comp" \
    --backend headless --no-xwayland --socket "$WAYLAND_DISPLAY" --test-lock \
    --test-lock-password demo --screenshot-on-unlock --screenshot "$log.png" \
    --exit-after-ms 12000 >"$log.comp" 2>&1 &
comp=$!
pids+=("$comp")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" >"$log.shell" 2>&1 &
pids+=("$!")
"$bin/aurora-ime" --log "$log.ime" >"$log.stderr" 2>&1 &
ime=$!
pids+=("$ime")
wait_for_log "$log.ime" '^ready'
wait_for_log "$log.comp" 'session lock requested'
kill -KILL "$ime"
wait "$comp"
grep -q 'session lock confirmed' "$log.comp"
grep -q 'session unlocked' "$log.comp"
grep -q 'dock created' "$log.shell"
[[ -s $log.png ]]
stop
echo "PASS ime-lock"
