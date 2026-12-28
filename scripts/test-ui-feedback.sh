#!/usr/bin/env bash
# Studio §8 pointer feedback on two independent shell surfaces and Settings.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-settings -p aurora-portal
tmp=$(mktemp -d /tmp/aurora-ui-feedback.XXXXXX)
out="$PWD/out/ui-feedback"
export XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data" XDG_DATA_DIRS="$tmp/share"
export XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state" WAYLAND_DISPLAY=aurora-ui-feedback
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications"
source scripts/lib-wait.sh
export AURORA_LAYOUT_DUMP=1
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 20 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
settings() {
    appearance="dark=$1 accent=$2 reduce_motion=$3 reduce_transparency=$4"
    printf '{"dock_pins":["org.aurora.Files"],"language":"zh-CN","text_size":100,"dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$@" > "$tmp/new-settings"
    mv "$tmp/new-settings" "$XDG_CONFIG_HOME/aurora/settings.json"
}
settings true 2 false false
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --socket "$WAYLAND_DISPLAY" \
    --test-place 130,80 > "$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" > "$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-portal" > "$tmp/portal.log" 2>&1 & pids+=("$!")
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/selection"
app=org.aurora.TestClient
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .03
done
[[ $(call CreateSession "$object/request/scene/one" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/scene/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/scene/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]

px=0 py=0
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
button() { call NotifyPointerButton "$session" '{}' "$1" "$2" >/dev/null; }

"$bin/aurora-settings" > "$tmp/settings.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/settings.log" "settings-reflow"
wait_for_log "$tmp/shell.log" "ribbon created"
capture() {
    sleep .55
    capture_headless "$out/$1.png"
}
# The output contains the 1120 x 720 outer Settings window. The
# compositor owns the 34 px titlebar and border. The 12-page reflow
# layout fits the remaining 1118 x 684 client area with a 224 px nav rail.
grep -q 'settings-reflow page=Appearance width=1118 height=684 nav=224 scale=1' "$tmp/settings.log"
move 600 850
capture idle
move 43 171
capture dock
# settings.html .nav-item, first row (client x=10..204, y=78..108 -> desktop
# x=141..335, y=193..223). Clicking the current page keeps its contents stable,
# isolating the animation from navigation.
move 210 208
capture hover
button 272 1
capture press
button 272 0
# Software rendering can still be presenting the previous buffer when
# the analytical spring settles. Wait for the original pixels, not a frame count.
for _ in {1..6}; do
    capture release
    if python3 - "$out" <<'PY'
import sys
from PIL import Image
from pathlib import Path
def row(name):
    return Image.open(Path(sys.argv[1]) / (name + '.png')).crop((141,193,335,223)).tobytes()
sys.exit(row('release') != row('hover'))
PY
    then break; fi
done
variants=(light mint blue violet amber reduce-motion reduce-transparency)
apply_variant() {
    case "$1" in
        light) settings false 2 false false ;;
        blue) settings true 0 false false ;;
        violet) settings true 1 false false ;;
        amber) settings true 3 false false ;;
        reduce-motion) settings true 2 true false ;;
        reduce-transparency) settings true 2 false true ;;
        mint) settings true 2 false false ;;
    esac
}
for variant in "${variants[@]}"; do
    apply_variant "$variant"
    capture "$variant"
    if [[ $variant == reduce-motion ]]; then
        button 272 1
        capture reduced-press
        button 272 0
    fi
done
settings true 2 false false
sleep .3
move 720 800
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key 125 1
key 30 1
key 30 0
key 125 0
wait_for_log "$tmp/shell.log" 'quick.tile.wifi'
# Match the last settled frame. An earlier idle frame for the same theme
# must not satisfy the wait when the pointer leaves the tile.
capture_quick() {
    local expected="quick feedback $appearance dnd_hover=$2"
    for _ in {1..60}; do
        if [[ $(grep '^quick feedback ' "$tmp/shell.log" | tail -1) == "$expected" ]]; then
            capture "$1"
            return
        fi
        sleep .1
    done
    echo "Timed out waiting for $expected" >&2
    return 1
}
# The 402 px drawer is flush right. Hover over the third tile in the first
# row and move back outside the drawer so the highlight can fade out.
for variant in "${variants[@]}"; do
    apply_variant "$variant"
    capture_quick "quick-$variant" false
    move 1410 134
    capture_quick "quick-$variant-hover" true
    move 720 800
    if [[ $variant == mint ]]; then capture_quick quick false; fi
done
python3 - "$out" "$tmp/shell.log" "${variants[@]}" <<'PY'
from pathlib import Path
from PIL import Image, ImageChops
import re
import sys

root = Path(sys.argv[1])
def crop(name, box):
    with Image.open(root / (name + '.png')) as image:
        assert image.size == (1440, 900)
        return image.crop(box).convert('RGB')

def diff(a, b, box):
    return ImageChops.difference(crop(a, box), crop(b, box)).getbbox()

# Exclude the cursor and text. The hover tint reaches the right edge,
# which retreats on press and returns exactly when released.
row = (141, 193, 335, 223)
edge = (300, 198, 335, 218)
assert diff('idle', 'hover', edge), 'missing hover background'
assert diff('hover', 'press', edge), 'missing press transform'
assert not diff('release', 'hover', row), 'release did not settle'
assert not diff('reduce-motion', 'reduced-press', row), 'reduced motion moved'
assert not diff('hover', 'press', (150, 228, 330, 248)), 'adjacent item moved'
assert diff('idle', 'dock', (23, 144, 65, 167)), 'Dock did not lift'
assert not diff('idle', 'dock', (23, 90, 65, 125)), 'Dock orb moved'
for name in sys.argv[3:]:
    crop(name, row)
log = Path(sys.argv[2]).read_text()
def rect(name):
    pattern = rf'layout name=quick\.{name} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)'
    return tuple(map(int, re.findall(pattern, log)[-1]))
tiles = [rect('tile.'+name) for name in ('wifi','bt','dnd','moon','cast','battery')]
assert [t[0] for t in tiles] == [17, 142, 267] * 2, tiles
assert [t[1] for t in tiles] == [rect('viewport')[1]+72*(n//3) for n in range(6)], tiles
assert all(t[2:] == (119, 66) for t in tiles), tiles
assert rect('footer') == (17, 856, 369, 30)

x, y, w, h = tiles[2]
x += 1440 - 402
assert x <= 1410 < x + w and y <= 134 < y + h, tiles[2]
# Keep the pointer outside the samples. A 6 px tint reaches the corner
# sample, while the .q-tile's 11 px tint leaves it clear.
edge = (x + 10, y + 2, x + w - 10, y + 8)
corner = (x + 2, y + 2, x + 3, y + 3)
content = (x + 30, y + 12, x + w - 30, y + h - 8)
for variant in sys.argv[3:]:
    idle = 'quick-' + variant
    hover = idle + '-hover'
    assert diff(idle, hover, edge), f'{variant}: DND tile did not highlight'
    assert not diff(idle, hover, corner), f'{variant}: DND hover extends beyond the tile radius'
    # Hover uses a translucent tint; an opaque overlay would flatten the icon and label.
    lo, hi = crop(hover, content).convert('L').getextrema()
    assert hi - lo >= 20, f'{variant}: DND hover occluded tile content (luma range {lo}..{hi})'
assert not diff('quick-mint', 'quick', edge), 'DND highlight did not fade out'
print('UI feedback passed at 1440x900 with a 1120x720 Settings window')
PY
