#!/usr/bin/env bash
# Verify Files opens a .TTF, the preview writes nothing, and Fontconfig sees
# the user font after confirming through the native installer.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-picker -p aurora-files -p aurora-open

TMP="$(mktemp -d)"
COMP= APP=
cleanup() {
    if [[ -n "$APP" ]]; then kill "$APP" 2>/dev/null || true; fi
    if [[ -n "$COMP" ]]; then kill "$COMP" 2>/dev/null || true; fi
    rm -rf "$TMP"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config"
export XDG_DATA_HOME="$TMP/data" XDG_CACHE_HOME="$TMP/cache"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$TMP/source" out
SOURCE="$TMP/source/Noto Sans SC.TTF"
cp resources/assets/fonts/NotoSansSC-VF.ttf "$SOURCE"
printf 'invalid ttf' >"$TMP/source/Invalid.ttf"
FONT_DIR="$XDG_DATA_HOME/fonts/aurora"

scene() {
    local label="$1" file="$2" theme="$3" size="$4" position="$5"
    shift 5
    local socket="font-installer-$label"
    printf '%s\n' "$theme" >"$XDG_CONFIG_HOME/aurora/settings.json"
    "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
        --size "$size" --test-place "$position" --socket "$socket" \
        --screenshot "out/font-installer-$label.png" --screenshot-frame 110 --exit-after-frames 145 \
        "$@" >"$TMP/comp.log" 2>&1 &
    COMP=$!
    for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break; sleep .03; done
    if [[ "$label" == ready-dark ]]; then
        WAYLAND_DISPLAY="$socket" AURORA_FILES_START="$TMP/source" AURORA_FILES_OPEN="$file" \
            AURORA_LAYOUT_DUMP=1 "$CARGO_TARGET_DIR/debug/aurora-files" >"$TMP/files.log" 2>&1 &
    else
        WAYLAND_DISPLAY="$socket" AURORA_LAYOUT_DUMP=1 \
            "$CARGO_TARGET_DIR/debug/aurora-open" "$file" >"$TMP/files.log" 2>&1 &
    fi
    APP=$!
    wait "$COMP"
    COMP=
    kill "$APP" 2>/dev/null || true
    wait "$APP" 2>/dev/null || true
    APP=
    if [[ ! -s "out/font-installer-$label.png" ]] \
        || ! grep -q 'layout name=font.preview x=24 y=90 w=512 h=136' "$TMP/files.log"; then
        cat "$TMP/comp.log" "$TMP/files.log" >&2
        return 1
    fi
}

scene ready-dark "$SOURCE" '{"dark":true}' 1440x900 439,265
[[ ! -e "$FONT_DIR" ]]
scene installed-light "$SOURCE" '{"dark":false,"accent":2}' 1440x900 439,265 --test-click 930,594
target="$FONT_DIR/$(sha256sum "$SOURCE" | cut -d' ' -f1).ttf"
cmp "$SOURCE" "$target"
fc-list -f '%{file}\n' | grep -Fx "$target" >/dev/null
scene invalid "$TMP/source/Invalid.ttf" '{"dark":true,"reduce_motion":true,"reduce_transparency":true}' \
    800x600 119,115
[[ $(find "$FONT_DIR" -type f | wc -l) -eq 1 ]]
echo 'Font installer scene passed: Files routing, preview layout, account install and Fontconfig discovery'
