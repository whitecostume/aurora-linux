#!/usr/bin/env bash
# Verify the final composited pixels, not just what the client submitted.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export AURORA_PERF_OSD=0 RUST_LOG=aurora_comp=info
cargo build --locked --quiet -p aurora-comp --features aurora-comp/test-hooks
probe="$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release/aurora-skia-probe"
tmp=$(mktemp -d /tmp/aurora-skia.XXXXXX)
out="$PWD/out/skia-present"
mkdir -p "$out"
client= comp=
stop() {
    for pid in "$client" "$comp"; do
        if [[ -n $pid ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    client= comp=
}
trap 'stop; rm -rf -- "$tmp"' EXIT
bash scripts/install-assets.sh --destdir "$tmp" --only fonts
fonts="$tmp/usr/share/fonts/aurora"
export AURORA_TEST_FONT_DIR="$fonts"
stage_scene_binaries "$tmp/bin" aurora-comp
for scale in 120 150 180 240; do
    factor=$(awk -v s="$scale" 'BEGIN { print s/120 }')
    for mode in shm egl; do
        name="$mode-$scale"
        export XDG_RUNTIME_DIR="$tmp/$name" WAYLAND_DISPLAY=wayland-skia
        export XDG_CONFIG_HOME="$tmp/$name/config" XDG_DATA_HOME="$tmp/$name/data"
        export AURORA_SESSION_FILE="$tmp/$name/session.json"
        mkdir -m 700 "$XDG_RUNTIME_DIR"
        mkdir -p "$XDG_CONFIG_HOME/aurora"
        echo '{"dark":true,"reduce_motion":true}' >"$XDG_CONFIG_HOME/aurora/settings.json"
        "$tmp/bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
            --socket "$WAYLAND_DISPLAY" --output-scale "$factor" --test-place 240,200 \
            >"$out/$name-comp.log" 2>&1 & comp=$!
        wait_for_socket "$WAYLAND_DISPLAY"
        # wait_for_log must not match the previous run before the child
        # has opened its redirected stdout.
        : >"$out/$name.log"
        EGL_PLATFORM=wayland "$probe" "$mode" "$fonts" >"$out/$name.log" 2>&1 & client=$!
        wait_for_log "$out/$name.log" "presented $mode scale=$scale .*frames=9" 120 || {
            tail -25 "$out/$name.log" "$out/$name-comp.log" >&2
            exit 1
        }
        grep '^layout=' "$out/$name.log" | cut -c8- >"$out/$name.json"
        capture_headless "$out/$name.png"
        echo "captured $name"
        stop
    done
    cmp "$out/shm-$scale.json" "$out/egl-$scale.json"
done
python3 scripts/compare-skia.py
