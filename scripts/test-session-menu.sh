#!/usr/bin/env bash
# Drive the ribbon's user menu and confirm/cancel path at the Studio size.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell

TMP="$(mktemp -d /tmp/aurora-session-menu.XXXXXX)"
OUT="${1:-out/session-menu}"
mkdir -p "$OUT" "$TMP/config/aurora"
mkdir -m 700 "$TMP/runtime"
export XDG_CONFIG_HOME="$TMP/config" XDG_RUNTIME_DIR="$TMP/runtime"
export AURORA_SESSION_FILE="$TMP/session.json" AURORA_LAYOUT_DUMP=1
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
    tail -n 25 "$TMP/comp.log" "$TMP/shell.log" >&2 || true
    exit 1
}

scene() {
    local name="$1" settings="$2"
    shift 2
    local socket="wayland-menu-$name" size=${SCENE_SIZE:-1440x900}
    local width=${size%x*}
    local frames=(--screenshot "$OUT/$name.png" --screenshot-frame 155)
    # Keep the compositor advancing to the synthetic click frames even
    # when the desktop is idle and captures are requested over IPC.
    if [[ "$name" == *-live ]]; then frames=(--exit-after-frames 1200); fi
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    rm -f "$OUT/$name.png"
    NO_COLOR=1 RUST_LOG=aurora_comp=info,smithay=error \
        "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
        --size "$size" --socket "$socket" "${frames[@]}" \
        --exit-after-ms 20000 --test-click-frame 60 \
        --test-click "$((width-24)),16" "$@" >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "Wayland didn't start"
    WAYLAND_DISPLAY="$socket" "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    if [[ "$name" == *-live ]]; then
        live_sizes "${name%-live}"
        kill "$COMP_PID" 2>/dev/null || true
        wait "$COMP_PID" 2>/dev/null || true
    else
        wait "$COMP_PID" || fail "the compositor exited during $name"
        [[ -s "$OUT/$name.png" ]] || fail "no screenshot for $name"
        [[ "$(identify -format '%wx%h' "$OUT/$name.png")" == "$size" ]] || fail "wrong reference size"
    fi
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    grep -q '"aurora-session-menu"' "$TMP/comp.log" || fail "the ribbon click did not open the menu"
    if grep -qE 'power action .* requested' "$TMP/shell.log"; then
        fail "a power action was submitted during an open/cancel scene"
    fi
}

# Resize an already open surface. The compositor exits before the 30 s deadline.
live_sizes() {
    local kind="$1" variant patch size
    wait_for_log "$TMP/shell.log" "layout name=session.$kind " || fail "no $kind surface"
    sleep .35
    for variant in dark-125 dark-150 light-125 blue violet amber reduced-motion opaque; do
        size=125
        case "$variant" in
            dark-125) patch='"dark":true' ;;
            dark-150) patch='"dark":true'; size=150 ;;
            light-125) patch='"dark":false' ;;
            blue) patch='"accent":0' ;;
            violet) patch='"accent":1' ;;
            amber) patch='"accent":3' ;;
            reduced-motion) patch='"reduce_motion":true' ;;
            opaque) patch='"reduce_transparency":true' ;;
        esac
        printf '{"language":"zh-CN","text_size":%d,%s}\n' "$size" "$patch" >"$TMP/next"
        mv "$TMP/next" "$XDG_CONFIG_HOME/aurora/settings.json"
        sleep .3
        capture_headless "$(realpath "$OUT")/$kind-$variant.png"
    done
    python3 - "$TMP/shell.log" "$OUT" "$kind" <<'PY'
import re, sys
from PIL import Image
log, out, kind = sys.argv[1:]
data = open(log).read()
def rects(tag):
    return [tuple(map(int, item)) for item in re.findall(
        rf"layout name=session\.{kind}{tag} x=(\d+) y=(\d+) w=(\d+) h=(\d+)", data)]
ink_widths = []
for percent in (125, 150):
    def px(n):
        return (n * percent + 50) // 100
    img = Image.open(f"{out}/{kind}-dark-{percent}.png").convert("RGB")
    assert img.size == (1440, 900)
    if kind == "menu":
        w, h = px(210), px(253)
        x, y = 1430 - w, 36
        assert (x, y, w, h) in rects("")
        rows = rects(r"\.row")
        for i in range(6):
            t = 58 + 30*i + (9 if i >= 3 else 0)
            assert (x + px(6), y + px(t), w - 2*px(6), px(t+30)-px(t)) in rows
        # Exclude the leading icon and trailing keyboard shortcut.
        ink = img.crop((x+px(34), y+px(58), x+px(140), y+px(88))).convert("L")
        box = ink.point(lambda v: 255 if v > 100 else 0).getbbox()
    else:
        w, h = px(250), px(128)
        x, y = (1440 - w)//2, (900 - h)//2
        assert (x, y, w, h) in rects("")
        buttons = sorted(set(r for r in rects(r"\.button") if r[3] == px(20)))
        assert len(buttons) == 3 and all(r[1] == y + px(98) for r in buttons), buttons
        assert x < buttons[0][0] and buttons[-1][0] + buttons[-1][2] == x+w-px(10)
        assert all(a[0]+a[2]+px(4) == b[0] for a,b in zip(buttons, buttons[1:]))
        ink = img.crop((x, y+px(40), x+px(80), y+px(77)))
        box = ink.getchannel("R").point(lambda v: 255 if v > 160 else 0).getbbox()
    assert box, (kind, percent)
    ink_widths.append(box[2]-box[0])
assert ink_widths[1] > ink_widths[0], (kind, ink_widths)
PY
}

SCENE_SIZE=1280x800 scene user-menu-small '{"dark":true,"text_size":100}'
grep -q 'layout name=session.menu x=1060 y=36 w=210 h=253' "$TMP/shell.log" || fail "compact menu bounds"
# The slide emits intermediate rows too. Check each settled position.
for y in 94 124 154 193 223 253; do
    grep -Fq "layout name=session.menu.row x=1066 y=$y w=198 h=30" "$TMP/shell.log" || fail "compact row at $y"
done
SCENE_SIZE=1280x800 scene power-small '{"dark":true,"text_size":100}' --test-click 1110,268
grep -q 'layout name=session.power x=515 y=336 w=250 h=128' "$TMP/shell.log" || fail "compact dialog bounds"
scene user-menu-dark '{"dark":true,"text_size":100}'
scene power-off-dark '{"dark":true,"text_size":100}' --test-click 1270,268
scene restart-light '{"dark":false,"text_size":100}' --test-click 1270,238
scene cancelled '{"dark":true,"text_size":100}' --test-click 1270,268 --test-click 737,494
scene menu-live '{"text_size":125}'
scene power-live '{"text_size":125}' --test-click 1270,326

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

# A wallpaper-only sample would erase the Dock and ribbon. Check both the
# remaining contrast and the loss of sharp edges under .power-backdrop.
python3 - "$OUT" <<'PY'
import sys
from PIL import Image, ImageChops

for name in ("power-small", "power-off-dark", "restart-light", "power-opaque"):
    img = Image.open(f"{sys.argv[1]}/{name}.png").convert("L")
    for part, box, contrast in (("dock", (10, 85, 62, 260), 45),
                                ("ribbon", (10, 3, 180, 30), 10)):
        area = img.crop(box)
        low, high = area.getextrema()
        assert high - low >= contrast, (name, part, low, high)
        left = area.crop((0, 0, area.width - 1, area.height))
        right = area.crop((1, 0, area.width, area.height))
        edge = ImageChops.difference(left, right).getextrema()[1]
        if name == "power-opaque":
            assert edge > 40, (name, part, edge)
        else:
            assert edge < (35 if name == "restart-light" else 14), (name, part, edge)
PY

for name in power-off-dark restart-light; do
    # The amber countdown sits inside the 250 × 128 centered confirmation.
    amber="$(convert "$OUT/$name.png" -crop 70x35+603+423 +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ if ($2+0 > 180 && $3+0 > 110 && $4+0 < 140) total += $1+0 }
            END { print total+0 }')"
    (( amber > 50 )) || fail "missing countdown in $name"
done
echo "Session menu test passed: six rows, theme variants, both confirmations and cancellation in $OUT"
