#!/usr/bin/env bash
# File chooser layout at the Studio reference and small desktop sizes.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-picker

TMP="$(mktemp -d)"
COMP= PICKER=
cleanup() {
    for pid in "$PICKER" "$COMP"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$TMP"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$TMP/docs/Folder" "$XDG_CONFIG_HOME/aurora" out/picker
printf 'Notes\n' >"$TMP/docs/Design Notes.txt"
OUT="${1:-out/frame-picker.png}"
mkdir -p "$(dirname "$OUT")"

scene() {
    local name="$1" theme="$2" size="$3" position="$4" list_height="$5"
    shift 5
    local socket="wayland-picker-$name"
    rm -f "$AURORA_SESSION_FILE"
    printf '%s\n' "$theme" >"$XDG_CONFIG_HOME/aurora/settings.json"
    "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
        --size "$size" --test-place "$position" --socket "$socket" \
        --screenshot "out/picker/$name.png" --screenshot-frame 60 --exit-after-frames 95 \
        >"$TMP/comp.log" 2>&1 &
    COMP=$!
    for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break; sleep .025; done
    WAYLAND_DISPLAY="$socket" AURORA_LAYOUT_DUMP=1 "$CARGO_TARGET_DIR/debug/aurora-picker" \
        --start "$TMP/docs" --out "$TMP/choice" "$@" >"$TMP/picker.log" 2>&1 &
    PICKER=$!
    wait "$COMP"
    COMP=
    kill "$PICKER" 2>/dev/null || true
    wait "$PICKER" 2>/dev/null || true
    PICKER=
    if [[ ! -s "out/picker/$name.png" ]] \
        || ! grep -Fxq "layout name=picker.list x=20 y=100 w=600 h=$list_height" "$TMP/picker.log" \
        || ! grep -Fxq 'layout name=picker.primary x=524 y=426 w=96 h=34' "$TMP/picker.log"; then
        cat "$TMP/comp.log" "$TMP/picker.log" >&2
        return 1
    fi
}

scene open-dark '{"dark":true,"accent":2}' 1440x900 399,192 316
scene open-light '{"dark":false,"accent":2}' 1440x900 399,192 316
scene blue '{"dark":true,"accent":0}' 1440x900 399,192 316
scene violet '{"dark":true,"accent":1}' 1440x900 399,192 316
scene amber '{"dark":true,"accent":3}' 1440x900 399,192 316
scene save-dark '{"dark":true,"accent":2}' 1440x900 399,192 272 --save --name 'Design Notes.txt'
scene folder-narrow '{"dark":true,"accent":2,"reduce_motion":true,"reduce_transparency":true}' \
    800x600 79,42 316 --directory
[[ ! -e "$TMP/choice" ]]
"$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
    --size 1440x900 --test-place 399,192 --socket wayland-picker-submit \
    --test-click 550,407 --test-click 980,669 \
    --screenshot "$OUT" --screenshot-frame 110 >"$TMP/comp.log" 2>&1 &
COMP=$!
for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/wayland-picker-submit" ]] && break; sleep .025; done
WAYLAND_DISPLAY=wayland-picker-submit "$CARGO_TARGET_DIR/debug/aurora-picker" \
    --start "$TMP/docs" --out "$TMP/choice" >"$TMP/picker.log" 2>&1 &
PICKER=$!
wait "$COMP"
COMP=
wait "$PICKER" || true
PICKER=
[[ -s "$OUT" && "$(cat "$TMP/choice")" == "$TMP/docs/Design Notes.txt" ]]
echo 'Picker layouts passed: 640×480 client, 34 px actions, open/save/folder and appearance variants'
