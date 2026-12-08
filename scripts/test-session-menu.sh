#!/usr/bin/env bash
# Drive the ribbon's user menu and confirm/cancel path at the Studio size.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell

TMP="$(mktemp -d /tmp/aurora-session-menu.XXXXXX)"
OUT="${1:-out/session-menu}"
mkdir -p "$OUT" "$TMP/config/aurora"
mkdir -m 700 "$TMP/runtime"
export XDG_CONFIG_HOME="$TMP/config" XDG_RUNTIME_DIR="$TMP/runtime"
export AURORA_SESSION_FILE="$TMP/session.json"
bash scripts/install-assets.sh --destdir "$TMP/data" >/dev/null
export XDG_DATA_DIRS="$TMP/data/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

COMP_PID="" SHELL_PID=""
cleanup() {
    for pid in "$SHELL_PID" "$COMP_PID"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true
    done
    rm -rf "$TMP"
}
trap cleanup EXIT

fail() {
    echo "Session menu test failed: $1" >&2
    tail -25 "$TMP/comp.log" "$TMP/shell.log" >&2 || true
    exit 1
}

scene() {
    local name="$1" settings="$2"
    shift 2
    local socket="wayland-menu-$name"
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    rm -f "$OUT/$name.png"
    NO_COLOR=1 RUST_LOG=aurora_comp=info,smithay=error \
        "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
        --size 1440x900 --socket "$socket" --screenshot "$OUT/$name.png" \
        --screenshot-frame 155 --exit-after-ms 20000 --test-click-frame 60 \
        --test-click 1416,16 "$@" >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "Wayland didn't start"
    WAYLAND_DISPLAY="$socket" "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || fail "the compositor exited during $name"
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    [[ -s "$OUT/$name.png" ]] || fail "no screenshot for $name"
    [[ "$(identify -format '%wx%h' "$OUT/$name.png")" == 1440x900 ]] || fail "wrong reference size"
    grep -q '"aurora-session-menu"' "$TMP/comp.log" || fail "the ribbon click did not open the menu"
    if grep -qE 'power action .* requested' "$TMP/shell.log"; then
        fail "a power action was submitted during an open/cancel scene"
    fi
}

scene user-menu-dark '{"dark":true}'
scene user-menu-light '{"dark":false}'
for accent in 1 2 3; do
    scene "user-menu-accent-$accent" "{\"dark\":true,\"accent\":$accent}"
done
scene user-menu-reduced-motion '{"reduce_motion":true}'
scene user-menu-opaque '{"reduce_transparency":true}'
scene power-off-dark '{"dark":true}' --test-click 1270,268
scene restart-light '{"dark":false}' --test-click 1270,238
scene cancelled '{"dark":true}' --test-click 1270,268 --test-click 737,494

crop() {
    convert "$OUT/$1.png" -crop "$2" +repage "$TMP/$1-crop.png"
}

# The menu extends 210 × 253 from (1220,36), and disappears on Cancel.
crop user-menu-dark 210x253+1220+36
crop cancelled 210x253+1220+36
changed="$(compare -metric AE "$TMP/user-menu-dark-crop.png" "$TMP/cancelled-crop.png" null: 2>&1 || true)"
awk -v pixels="$changed" 'BEGIN { exit !(pixels > 45000) }' || fail "menu anchor or cancellation failed"
for y in 103 133 163 202 232 262; do
    # Each row paints an icon and its label. The gutter contains no wallpaper details at this crop.
    ink="$(convert "$OUT/user-menu-dark.png" -crop "78x14+1233+$y" +repage \
        -colorspace Gray -threshold 36% -format '%[fx:mean]' info:)"
    awk -v ink="$ink" 'BEGIN { exit !(ink > 0.01) }' || fail "missing menu row near y=$y"
done

for name in power-off-dark restart-light; do
    # The amber countdown sits inside the 250 × 128 centered confirmation.
    amber="$(convert "$OUT/$name.png" -crop 70x35+603+423 +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ if ($2+0 > 180 && $3+0 > 110 && $4+0 < 140) total += $1+0 }
            END { print total+0 }')"
    (( amber > 50 )) || fail "missing countdown in $name"
done
echo "Session menu test passed: six rows, theme variants, both confirmations and cancellation in $OUT"
