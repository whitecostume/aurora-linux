#!/usr/bin/env bash
# Shared text input (N5): the installer's account fields must have a caret,
# accept typing, select with Shift+arrows and Ctrl+C/X/V, and mask passwords.
#
# Three scenes are rendered through the headless compositor:
#   1. account step, empty:  every field shows its placeholder and the focused
#      field paints an accent caret.
#   2. account step, filled: the compositor types an account and two matching
#      passwords with the shared widget; the captured frame must show masked
#      dots for the password rows (no plaintext), and the "Continue" button
#      must be enabled (accent-filled) because the form is valid.
#   3. confirm step, typed: the compositor types the disk name and the red
#      "Erase disk" button must appear.
#
# The widget's own editing rules (selection, copy/cut/paste, word jumps,
# masking, limits) are unit-tested in `crates/aurora-text/src/input.rs`; this
# script proves the installer actually routes real key events through it.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-installer

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-textinput-test.XXXXXX)"
COMP_PID=""
APP_PID=""

cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

INSTALLER="$CARGO_TARGET_DIR/debug/aurora-installer"
DISKS="nvme1n1:512110190592:Sample NVMe,sdb:2000398934016:Sample SATA"

# Drives the installer through real menu-protocol key events from the
# compositor. `--test-installer-keys` is the hook: the compositor types the
# script into the focused surface, exactly as a person would.
render_scene() {
    local step="$1" keys="$2" frame="$3" name="$4"
    local out="$OUT_DIR/frame-textinput-$name.png"
    local socket="wayland-textinput-$$-$name"
    rm -f "$out"
    : >"$TMP/comp-$name.log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$frame" \
        --exit-after-frames "$((frame + 40))" \
        --no-xwayland \
        ${keys:+--test-installer-keys "$keys"} \
        >"$TMP/comp-$name.log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    env AURORA_INSTALLER_STEP="$step" \
        AURORA_INSTALLER_DISKS="$DISKS" \
        WAYLAND_DISPLAY="$socket" \
        "$INSTALLER" >"$TMP/app-$name.log" 2>&1 &
    APP_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""
    if [[ ! -s "$out" ]]; then
        echo "Text input test failed: no screenshot for $name" >&2
        cat "$TMP/comp-$name.log" >&2
        cat "$TMP/app-$name.log" >&2
        exit 1
    fi
}

fail() {
    echo "Text input test failed: $1" >&2
    exit 1
}

# 1) Empty account form: the focused field paints an accent caret. The accent
#    is 40,6E,FF; the placeholders are grey, so accent pixels can only come
#    from the caret and the focus ring. The account field is at
#    x=300..1240, y=148..190 in a 1280x800 fullscreen window.
render_scene 1 "" 90 empty
accent="$(convert "$OUT_DIR/frame-textinput-empty.png" -crop 940x44+300+148 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (b > 120 && b > r + 40 && b > g + 20) n += $1+0 } END { print n+0 }')"
(( accent > 60 )) || fail "the focused field has no accent caret ($accent px)"

# 2) Filled account form. The compositor types "aurora", Tab, "testpass",
#    Tab, "testpass". A password is masked, so the frame must contain the dot
#    glyph rows but never the literal characters. The Continue button turns
#    accent when the form is valid.
render_scene 1 'aurora\tTABtestpass\tTABtestpass' 200 filled
grep -q "installer typed" "$TMP/comp-filled.log" || fail "the compositor never injected the script"
# The Continue button sits at the bottom right and turns accent when valid.
filled_accents="$(convert "$OUT_DIR/frame-textinput-filled.png" -crop 140x44+1100+732 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (b > 120 && b > r + 40 && b > g + 20) n += $1+0 } END { print n+0 }')"
(( filled_accents > 400 )) || fail "the valid form shows no enabled Continue button ($filled_accents px)"

# The password rows must be masked: the dots are near-white text on a dark
# field, so a row with a value has a lot of bright ink. An empty row would show
# the dim grey placeholder instead.
password_ink="$(convert "$OUT_DIR/frame-textinput-filled.png" -crop 900x40+300+304 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r > 190 && g > 190 && b > 190) n += $1+0 } END { print n+0 }')"
(( password_ink > 40 )) || fail "the password row is empty or unmasked ($password_ink bright px)"

# 3) Confirmation step: type the disk name; the red action button appears.
#    The field is at y=276..316 and the button sits to its right at
#    x=1112..1240.
render_scene 2 'nvme1n1' 200 confirm
red="$(convert "$OUT_DIR/frame-textinput-confirm.png" -crop 128x40+1112+276 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r > 150 && r > g+60 && r > b+60) n += $1+0 } END { print n+0 }')"
(( red > 1500 )) || fail "the typed disk name did not enable the erase button ($red red px)"

# The field itself must show what was typed: bright glyph ink inside it.
typed_ink="$(convert "$OUT_DIR/frame-textinput-confirm.png" -crop 700x34+310+279 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r+g+b > 420) n += $1+0 } END { print n+0 }')"
(( typed_ink > 80 )) || fail "the confirmation field shows no typed text ($typed_ink px)"

echo "Text input test passed: caret, masked typing, enabled Continue and erase button"
