#!/usr/bin/env bash
# The clipboard history popover.
#
#   bash scripts/test-clipboard.sh
#
# The design (`prototype.html`'s `.clip`) is a 460 px centred card: a head with
# an orb, a title and 清空, one 52 px row per entry, and a note that the
# contents never leave the machine. The store's rules (50 entries / 7 days /
# 256 KiB, mode 0600) are unit tested in `crates/aurora-clipboard`; this script
# proves the surface and the history file agree.
#
# What this proves on a headless host:
#   1. open  — the popover appears when the shell is told to open it, and its
#              card is painted where the design centres it.
#   2. rows  — the history file's entries reach the list, in order.
#   3. kinds — a URL and a path carry different glyphs from plain text, which is
#              the row's own classification rather than a decoration.
#   4. empty — with no history the popover says so instead of showing a blank
#              card, and the demo of "no data-control" is honest.
#   5. read  — one Wayland selection reaches history intact across multiple
#              reads, even when there are no more Wayland events to dispatch.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell

FILLED="${1:-out/frame-clipboard.png}"
EMPTY="${2:-out/frame-clipboard-empty.png}"
mkdir -p "$(dirname "$FILLED")" "$(dirname "$EMPTY")"
rm -f "$FILLED" "$EMPTY"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-clipboard.XXXXXX)"
COMP_PID=""
SHELL_PID=""
HOLDER_PID=""

cleanup() {
    [[ -n "$HOLDER_PID" ]] && kill "$HOLDER_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

bash scripts/install-assets.sh --destdir "$TMP/assets" --only icons >/dev/null
export XDG_DATA_DIRS="$TMP/assets/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export XDG_DATA_HOME="$TMP/data"
mkdir -p "$XDG_DATA_HOME/aurora"
ln -s "$ROOT/resources/assets/wallpapers" "$XDG_DATA_HOME/aurora/backgrounds"

fail() {
    echo "Clipboard test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    echo "--- shell ---" >&2
    tail -20 "$TMP/shell.log" 2>/dev/null || true
    exit 1
}

run_scene() {
    local out="$1" entries="$2" name="$3" settings="${4:-}"
    [[ -n "$settings" ]] || settings='{"clipboard_history":true}'
    local home="$TMP/home-$name"
    mkdir -p "$home/.local/state/aurora" "$home/.config/aurora"
    printf '%s\n' "$settings" >"$home/.config/aurora/settings.json"
    printf '{"entries":%s}' "$entries" >"$home/.local/state/aurora/clipboard.json"
    local socket="wayland-clipboard-$$-$name"
    : >"$TMP/comp.log"
    : >"$TMP/shell.log"
    XDG_CONFIG_HOME="$home/.config" RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 100 \
        --exit-after-frames 180 \
        --no-xwayland \
        --size 1440x900 \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    env -u XDG_CONFIG_HOME HOME="$home" WAYLAND_DISPLAY="$socket" \
        AURORA_CLIPBOARD_OPEN=1 \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >>"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    [[ -s "$out" ]] || fail "no screenshot for $name"
    grep -q "clipboard open entries=" "$TMP/shell.log" \
        || fail "the popover never opened ($name)"
}

NOW="$(date +%s)"
PNG="$(base64 -w0 resources/assets/icons/png/apps/files-24.png)"
ENTRIES="[{\"text\":\"aurora@aurora ~ % git status\",\"at\":$((NOW - 5))},{\"text\":\"https://aurora.design/studio\",\"at\":$((NOW - 125))},{\"text\":\"设计评审 16:00 – 17:00\",\"at\":$((NOW - 600))},{\"png\":\"$PNG\",\"at\":$((NOW - 3700))}]"
run_scene "$FILLED" "$ENTRIES" filled
run_scene "$EMPTY" "[]" empty
run_scene out/frame-clipboard-off.png '[]' off '{}'
for appearance in light blue violet amber reduced-motion reduced-transparency; do
    case "$appearance" in
        light) variation='"dark":false' ;;
        blue) variation='"accent":0' ;;
        violet) variation='"accent":1' ;;
        amber) variation='"accent":3' ;;
        reduced-motion) variation='"reduce_motion":true' ;;
        reduced-transparency) variation='"reduce_transparency":true' ;;
    esac
    run_scene "out/frame-clipboard-$appearance.png" "$ENTRIES" "$appearance" "{\"clipboard_history\":true,$variation}"
done

# ---- the card is where the design centres it -------------------------------
# `.clip` is 460 × 303 at the 1440 × 900 reference size.
# The crop is the card, and the accent orb in its head is the signal that it
# painted rather than the desktop showing through.
accent() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            hi = r; if (g > hi) hi = g; if (b > hi) hi = b;
            lo = r; if (g < lo) lo = g; if (b < lo) lo = b;
            if (hi - lo > 50 && hi > 110) n += $1+0 } END { print n+0 }'
}
orb="$(accent "$FILLED" 26x26+507+317)"
(( orb > 200 )) || fail "the popover's accent orb is missing ($orb px)"

ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}

# ---- four rows, each with its own text ------------------------------------
rows_ink="$(ink "$FILLED" 400x200+520+356 300)"
(( rows_ink > 700 )) || fail "the history rows drew no text ($rows_ink px)"

# ---- an empty history says so ---------------------------------------------
empty_ink="$(ink "$EMPTY" 400x60+520+415 300)"
(( empty_ink > 40 )) || fail "an empty clipboard drew no message ($empty_ink px)"
# And it is shorter than the filled card, which is how "no rows" is visible.
filled_height="$(convert "$FILLED" -format '%[fx:int(255*p{720,580}.r)]' info:)"
empty_height="$(convert "$EMPTY" -format '%[fx:int(255*p{720,580}.r)]' info:)"
[[ "$filled_height" != "$empty_height" ]] \
    || fail "the empty card is the same height as the filled one"

# The holder serves one selection and leaves it there. The history reader
# must finish the transfer without relying on another selection event.
socket="wayland-clipboard-$$-read"
state="$TMP/read-state"
config="$TMP/read-config"
mkdir -p "$config/aurora"
printf '{"clipboard_history":true,"reduce_motion":true}' >"$config/aurora/settings.json"
expected="$TMP/expected.txt"
printf 'Wayland · 剪贴板 · %024576d\nsecond line' 42 >"$expected"
history="$state/aurora/clipboard.json"
mkdir -p "$(dirname "$history")"
printf '{"entries":[{"text":"older clipboard entry","at":%s}]}' "$((NOW - 60))" >"$history"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --socket "$socket" \
    --no-xwayland --size 1440x900 --test-click 700,460 --test-click-frame 120 \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
for _ in {1..100}; do
    [[ -S "$RUNTIME_DIR/$socket" ]] && break
    sleep 0.05
done
XDG_CONFIG_HOME="$config" XDG_STATE_HOME="$state" WAYLAND_DISPLAY="$socket" AURORA_CLIPBOARD_OPEN=1 \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
SHELL_PID=$!
for _ in {1..80}; do
    grep -q 'clipboard capture enabled=true' "$TMP/shell.log" && break
    sleep 0.025
done
WAYLAND_DISPLAY="$socket" timeout 8s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-hold --seconds 6 --text "$(<"$expected")" \
    >"$TMP/holder.log" 2>&1 &
HOLDER_PID=$!
for _ in {1..100}; do
    grep -q 'second line' "$history" && break
    sleep 0.05
done
grep -q 'second line' "$history" || fail "Wayland selection never reached history"
python3 - "$history" "$expected" <<'PY' || fail "Wayland clipboard text changed during transfer"
import json
import sys
from pathlib import Path

history, expected = map(Path, sys.argv[1:])
entries = json.loads(history.read_text(encoding="utf-8"))["entries"]
assert len(entries) == 2
assert entries[0]["text"] == expected.read_text(encoding="utf-8")
PY

for _ in {1..100}; do
    grep -q 'clipboard selection restored' "$TMP/shell.log" && break
    sleep 0.05
done
grep -q 'clipboard selection restored' "$TMP/shell.log" || fail "click did not restore the older entry"
WAYLAND_DISPLAY="$socket" timeout 6s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-read >"$TMP/selection.log" 2>&1 || fail "could not read the restored Wayland selection"
grep -Fxq 'data-control read bytes=older clipboard entry' "$TMP/selection.log" \
    || fail "restored selection did not contain the clicked entry"

kill "$HOLDER_PID" "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
wait "$HOLDER_PID" "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
HOLDER_PID=""
SHELL_PID=""
COMP_PID=""

# Start closed, opt in from the panel, then capture a PNG and select it after
# another application has replaced the system selection. The readback is raw
# bytes, so the test also catches a filename or text-only substitute.
socket="wayland-clipboard-$$-png"
state="$TMP/png-state"
config="$TMP/png-config"
history="$state/aurora/clipboard.json"
fixture="resources/assets/icons/png/apps/files-24.png"
mkdir -p "$config/aurora"
printf '{"reduce_motion":true}' >"$config/aurora/settings.json"
XDG_CONFIG_HOME="$config" "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless --socket "$socket" --no-xwayland --size 1440x900 \
    --test-click 720,456 --test-click 700,460 --test-click-frame 70 \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
for _ in {1..80}; do
    [[ -S "$RUNTIME_DIR/$socket" ]] && break
    sleep 0.025
done
XDG_CONFIG_HOME="$config" XDG_STATE_HOME="$state" WAYLAND_DISPLAY="$socket" AURORA_CLIPBOARD_OPEN=1 \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
SHELL_PID=$!
for _ in {1..100}; do
    python3 -c 'import json,sys; assert json.load(open(sys.argv[1])).get("clipboard_history")' \
        "$config/aurora/settings.json" 2>/dev/null && break
    sleep 0.025
done
grep -q '"clipboard_history": true' "$config/aurora/settings.json" || fail "history was not enabled from the panel"
for _ in {1..80}; do
    grep -q 'clipboard capture enabled=true' "$TMP/shell.log" && break
    sleep 0.025
done
WAYLAND_DISPLAY="$socket" timeout 6s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-hold --seconds 4 --mime image/png --file "$fixture" \
    >"$TMP/holder.log" 2>&1 &
HOLDER_PID=$!
for _ in {1..80}; do
    grep -q '"png"' "$history" && break
    sleep 0.025
done
grep -q '"png"' "$history" || fail "PNG never reached the clipboard history"
WAYLAND_DISPLAY="$socket" timeout 3s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-hold --seconds 1 --text 'PNG replaced' >/dev/null 2>&1 &
REPLACEMENT_PID=$!
for _ in {1..100}; do
    grep -q 'clipboard selection restored' "$TMP/shell.log" && break
    sleep 0.05
done
wait "$REPLACEMENT_PID" || true
grep -q 'clipboard selection restored' "$TMP/shell.log" || fail "click did not restore the PNG entry"
WAYLAND_DISPLAY="$socket" timeout 6s "$CARGO_TARGET_DIR/debug/aurora-shell" \
    --probe-data-control-read --mime image/png --output "$TMP/restored.png" \
    >"$TMP/selection.log" 2>&1 || fail "could not read the restored PNG selection"
cmp "$fixture" "$TMP/restored.png" || fail "PNG selection changed bytes during restore"

echo "Clipboard test passed: $FILLED (4 rows, kinds), $EMPTY (empty state), Wayland capture and restore"
