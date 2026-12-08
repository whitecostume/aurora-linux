#!/usr/bin/env bash
# Settings: the Network and Sound tabs render real sysfs data and degrade
# gracefully when no audio stack exists (as in this WSL image).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

NET_OUT="${1:-out/frame-settings-network.png}"
SOUND_OUT="${2:-out/frame-settings-sound.png}"
mkdir -p "$(dirname "$NET_OUT")" "$(dirname "$SOUND_OUT")"
rm -f "$NET_OUT" "$SOUND_OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-settings-home.XXXXXX)"
COMP_PID=""
SET_PID=""
COMP_LOG=""

cleanup() {
    [[ -n "$SET_PID" ]] && kill "$SET_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
    [[ -n "$COMP_LOG" ]] && rm -f "$COMP_LOG"
    return 0
}
trap cleanup EXIT

run_scene() {
    local out="$1" flag="$2"
    COMP_LOG="$(mktemp)"
    local socket="wayland-settings-$$-$RANDOM"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 120 \
        --exit-after-frames 220 \
        --no-xwayland \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!
    sleep 0.4
    WAYLAND_DISPLAY="$socket" env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-settings" "$flag" \
        >/dev/null 2>&1 &
    SET_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SET_PID" 2>/dev/null || true
    wait "$SET_PID" 2>/dev/null || true
    SET_PID=""
    if [[ ! -s "$out" ]]; then
        echo "Settings test failed: no screenshot for $flag" >&2
        cat "$COMP_LOG" >&2
        exit 1
    fi
    # A window that never mapped leaves a wallpaper-only frame; fail early
    # instead of asserting on the previous run's image.
    if ! grep -q "mapped window" "$COMP_LOG"; then
        echo "Settings test failed: no window mapped for $flag" >&2
        cat "$COMP_LOG" >&2
        exit 1
    fi
    rm -f "$COMP_LOG"
    COMP_LOG=""
}

# Text is light on the #1A1D26 card, so any pixel whose channels sum above 300
# is ink (backgrounds sit at 40-120). The 900x600 window sits roughly inside
# x=250..950, y=100..600 in the 1280x800 output.
count_ink() {
    convert "$1" -crop 700x500+250+100 +repage -format %c histogram:info:- \
        | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0; if (r+g+b > 300) n += $1+0 }
            END { print n+0 }'
}
count_accent() {
    convert "$1" -crop 700x500+250+100 +repage -format %c histogram:info:- \
        | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (b > 110 && b > r+30 && b > g+20) n += $1+0 }
            END { print n+0 }'
}

run_scene "$NET_OUT" "--network"
run_scene "$SOUND_OUT" "--sound"

net_ink="$(count_ink "$NET_OUT")"
net_accent="$(count_accent "$NET_OUT")"
(( net_ink > 2000 )) || {
    echo "Settings test failed: Network tab has no readable text ($net_ink px)" >&2
    exit 1
}
(( net_accent > 200 )) || {
    echo "Settings test failed: Network tab shows no connected interface ($net_accent px)" >&2
    exit 1
}

sound_ink="$(count_ink "$SOUND_OUT")"
(( sound_ink > 1500 )) || {
    echo "Settings test failed: Sound tab has no readable text ($sound_ink px)" >&2
    exit 1
}

echo "Settings test passed: $NET_OUT (ink=$net_ink accent=$net_accent) and $SOUND_OUT (ink=$sound_ink)"
