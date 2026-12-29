#!/usr/bin/env bash
# UF48 end-to-end test: verify aurora-shell negotiates wp_fractional_scale_v1 +
# wp_viewport and commits physical-resolution buffers at 1.25x, 1.5x, and 2x.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell

bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-shell-scale.XXXXXX)
out="$ROOT/out/shell-scale"
mkdir -p "$out" "$tmp/run" "$tmp/config/aurora"
chmod 700 "$tmp/run"

export XDG_RUNTIME_DIR="$tmp/run"
export XDG_CONFIG_HOME="$tmp/config"
export AURORA_ASSET_DIR="$ROOT/resources/assets"
export RUST_LOG=aurora_comp=info,smithay=error

DATA_ROOT="$tmp/share"
bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
printf '{"language":"zh-CN","dark":true,"accent":2,"reduce_motion":true}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"

pids=()
stop_all() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    if (($? != 0)); then
        tail -n 30 -- "$tmp/"*.log >&2 || true
    fi
    stop_all
    rm -rf "$tmp"
}
trap cleanup EXIT

run_scale() {
    local label="$1" scale="$2" scale_120="$3" phys_w="$4" phys_h="$5"
    local sock="aurora-scale-${label}-$$"
    local clog="$tmp/comp-${label}.log"
    local slog="$tmp/shell-${label}.log"
    local png="$out/scale-${label}.png"
    rm -f "$png"

    "$bin/aurora-comp" --backend headless --no-xwayland \
        --size 1440x900 --output-scale "$scale" --socket "$sock" \
        --screenshot "$png" --screenshot-frame 35 --exit-after-frames 50 \
        >"$clog" 2>&1 &
    pids+=("$!")
    wait_for_socket "$sock"

    WAYLAND_DEBUG=client WAYLAND_DISPLAY="$sock" "$bin/aurora-shell" >"$slog" 2>&1 &
    pids+=("$!")

    wait_for_log "$clog" "headless screenshot written" 120
    test -s "$png"

    grep -q "preferred_scale(${scale_120})" "$slog" || {
        echo "Scale ${scale}x failed: preferred_scale(${scale_120}) missing" >&2
        return 1
    }
    grep -q "set_destination(1440, 32)" "$slog" || {
        echo "Scale ${scale}x failed: wp_viewport.set_destination(1440, 32) missing" >&2
        return 1
    }
    grep -q "create_buffer(.* ${phys_w}, ${phys_h}," "$slog" || {
        echo "Scale ${scale}x failed: expected physical ribbon buffer ${phys_w}x${phys_h}" >&2
        grep 'create_buffer(' "$slog" | head -n 20 >&2 || true
        return 1
    }
    stop_all
    echo "PASS scale ${scale}x (scale_120=${scale_120}, ribbon=${phys_w}x${phys_h})"
}

run_scale 125 1.25 150 1800 40
run_scale 150 1.50 180 2160 48
run_scale 200 2.00 240 2880 64

echo "Shell physical scale (UF48) suite passed: $out"
