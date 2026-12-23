#!/usr/bin/env bash
# Activate storage commands through the normal Files pointer regions.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files

fixture="$(mktemp -d /tmp/aurora-files-storage.XXXXXX)"
out="$PWD/out/files-storage"
export XDG_CONFIG_HOME="$fixture/config" XDG_DATA_HOME="$fixture/data"
export XDG_RUNTIME_DIR="$fixture/run" HOME="$fixture/home" AURORA_SESSION_FILE="$fixture/session"
export AURORA_LAYOUT_DUMP=1 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME" "$HOME" "$out"
stage_scene_binaries "$fixture/bin" aurora-comp aurora-files
printf '{"language":"en","text_size":100,"dark":true,"accent":2}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
printf 'Aurora Files\n' >"$HOME/hello.txt"
compositor=""
files=""
cleanup() {
    if [[ -n "$files" ]]; then kill "$files" 2>/dev/null || true; wait "$files" 2>/dev/null || true; fi
    if [[ -n "$compositor" ]]; then kill "$compositor" 2>/dev/null || true; wait "$compositor" 2>/dev/null || true; fi
    rm -rf -- "$fixture"
}
trap cleanup EXIT
trap 'tail -n 30 "$fixture/comp.log" "$fixture/files.log" 2>/dev/null || true' ERR

scene() {
    local name="$1" shown="$2"
    shift 2
    local socket="wayland-storage-$name"
    local shot="$out/$name.png"
    rm -f "$shot"
    "$fixture/bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
        --test-place 130,150 --test-click-frame 100 --socket "$socket" \
        --screenshot "$shot" --screenshot-frame "$shown" --exit-after-frames "$((shown + 18))" \
        "$@" >"$fixture/comp.log" 2>&1 &
    compositor=$!
    wait_for_socket "$socket"
    WAYLAND_DISPLAY="$socket" "$fixture/bin/aurora-files" "$HOME" >"$fixture/files.log" 2>&1 &
    files=$!
    wait "$compositor"
    compositor=""
    kill "$files" 2>/dev/null || true
    wait "$files" 2>/dev/null || true
    files=""
    test "$(identify -format '%wx%h' "$shot")" = 1440x900
    grep -Eq '^layout name=files\.storage\.panel x=190 y=[0-9]+ w=420 h=[0-9]+$' "$fixture/files.log"
}

scene compress 185 --test-click 420,268,right --test-click 448,345 --test-click 684,492
test -s "$HOME/Archive.zip"
python3 -c 'import sys, zipfile; assert zipfile.ZipFile(sys.argv[1]).read("hello.txt") == b"Aurora Files\n"' "$HOME/Archive.zip"

scene extract 170 --test-click 420,268,right --test-click 448,373
cmp "$HOME/Archive/hello.txt" "$HOME/hello.txt"

scene devices 140 --test-click 213,505
scene network 140 --test-click 213,535
echo "Files storage passed: compress, extract, devices and network panels ($out)"
