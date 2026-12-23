#!/usr/bin/env bash
# Capture the native login chooser and exercise it with compositor seat input.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
if [[ "${1:-}" != --private-bus ]]; then
    exec dbus-run-session -- bash "$0" --private-bus
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe AURORA_LAYOUT_DUMP=1
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-lock
bin="$CARGO_TARGET_DIR/debug"
out="$ROOT/out/greeter"
tmp="$(mktemp -d /tmp/aurora-greeter-test.XXXXXX)"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_SESSION_FILE="$tmp/session.json" AURORA_POWER_DRY_RUN=1
export AURORA_MPRIS_BUS="$DBUS_SESSION_BUS_ADDRESS"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora"
trap 'rm -rf "$tmp"' EXIT
trap 'echo "Greeter scene failed at line $LINENO. Logs are in $out." >&2' ERR
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share"

scene() {
    local name="$1" mode="$2" size="$3" prefs="$4"
    shift 4
    local -a capture=(--screenshot-on-lock)
    if (($#)); then
        capture=(--test-lock-keys "$1" --screenshot-frame 175 --exit-after-frames 185)
    fi
    printf '{%s,"lock":{"users":true,"media":false,"notifications":false}}\n' \
        "$prefs" >"$XDG_CONFIG_HOME/aurora/settings.json"
    rm -f "$out/$name.png"
    AURORA_TEST_GREETER="$mode" RUST_LOG=aurora_comp=info,smithay=error \
        "$bin/aurora-comp" --backend headless --no-xwayland \
        --socket "wayland-greeter-$name" --size "$size" --test-lock \
        --exit-after-ms 12000 --screenshot "$out/$name.png" "${capture[@]}" \
        >"$out/$name.log" 2>&1
    [[ $(identify -format '%wx%h' "$out/$name.png") == "$size" ]]
    grep -q 'session lock confirmed' "$out/$name.log"
    grep -q 'headless lock screenshot written' "$out/$name.log"
    if grep -Eq 'unlocked after|session unlocked' "$out/$name.log"; then
        echo "Greeter scene $name unexpectedly unlocked the compositor" >&2
        return 1
    fi
}

# .greeter-card and .greeter-accounts share their geometry across appearance
# variants. Capture each variant on the Studio baseline for visual comparison.
scene avatar-blue avatar 1440x900 '"language":"zh-CN","text_size":100,"dark":true,"accent":2'
scene boot-dark boot 1440x900 '"language":"zh-CN","text_size":100,"dark":true,"accent":2'
scene boot-light boot 1440x900 '"language":"zh-CN","text_size":100,"dark":false,"accent":2'
scene accent-blue boot 1440x900 '"language":"zh-CN","text_size":100,"dark":true,"accent":0'
scene accent-violet boot 1440x900 '"language":"zh-CN","text_size":100,"dark":true,"accent":1'
scene accent-amber boot 1440x900 '"language":"zh-CN","text_size":100,"dark":true,"accent":3'
scene reduced-motion boot 1440x900 '"language":"zh-CN","text_size":150,"reduce_motion":true' '15,15,106,28,32,18,50,24,28'
grep -q 'greeter rejected 1' "$out/reduced-motion.log"
scene reduced-transparency switch 1440x900 '"language":"zh-CN","text_size":150,"reduce_transparency":true'
scene lock-dark lock 1440x900 '"language":"zh-CN","text_size":100'
scene switch-light switch 1440x900 '"language":"zh-CN","text_size":100,"dark":false'
scene overflow-dark overflow 1440x900 '"language":"zh-CN","text_size":100'
scene single-dark single 1440x900 '"language":"zh-CN","text_size":100'
scene empty-dark empty 1440x900 '"language":"zh-CN","text_size":100'
scene compact-light-contrast switch 800x600 \
    '"language":"zh-CN","text_size":150,"dark":false,"high_contrast":true'
scene compact-long-label switch 800x600 \
    '"language":"de","text_size":150,"dark":false,"high_contrast":true'

# Tab from Password to Submit and the account group. Move right, select the
# next account, then submit a password to the rejecting test authenticator.
scene failure-dark boot 1440x900 \
    '"language":"zh-CN","text_size":100,"reduce_motion":true' '15,15,106,28,32,18,50,24,28'
grep -q 'greeter selected 1' "$out/failure-dark.log"
grep -q 'greeter rejected 1' "$out/failure-dark.log"

# The third Tab reaches Next. Its first activation moves to the second page
# and focuses the sixth account. Only the next activation selects it.
scene overflow-second-page overflow 1440x900 '"language":"zh-CN","text_size":100' '15,15,15,28,28'
grep -q 'greeter selected 5' "$out/overflow-second-page.log"

python3 - "$out" <<'PY'
import re
import sys
from pathlib import Path

output = Path(sys.argv[1])
rect_pattern = re.compile(
    r"layout name=(\S+) x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)"
)

def rects(scene):
    log = (output / f"{scene}.log").read_text()
    return {
        name: tuple(map(int, bounds))
        for name, *bounds in rect_pattern.findall(log)
    }

def near(actual, expected):
    # CSS uses fractional logical pixels and the software client rounds them.
    assert all(abs(a - b) <= 1 for a, b in zip(actual, expected, strict=True)), (
        actual, expected
    )

def accounts(layout):
    return [
        rect for name, rect in sorted(layout.items())
        if name.startswith("greeter.account.")
    ]

for scene in (
    "boot-dark", "boot-light", "accent-blue", "accent-violet", "accent-amber",
    "switch-light", "failure-dark", "avatar-blue",
):
    layout = rects(scene)
    near(layout["lock.card"], (540, 391.5, 360, 197))
    near(layout["lock.password"], (556, 508.5, 328, 38))
    assert accounts(layout) == [
        (1284, 842, 40, 40), (1329, 842, 40, 40), (1374, 842, 40, 40)
    ], (scene, accounts(layout))
    assert "lock.media" not in layout, scene
    assert "greeter.switch" not in layout, scene
    assert ("greeter.cancel" in layout) == (scene == "switch-light"), scene

for scene in ("reduced-motion", "reduced-transparency"):
    layout = rects(scene)
    near(layout["lock.card"], (520, 342.25, 400, 295.5))
    near(layout["lock.password"], (544, 517.75, 352, 57))
    assert ("greeter.cancel" in layout) == (scene == "reduced-transparency")

from PIL import Image
avatar = Image.open(output / "avatar-blue.png").convert("RGB")
for point in [(705,435), (1298,862)]:
    assert max(abs(a-b) for a,b in zip(avatar.getpixel(point),(64,110,255))) <= 3, point
assert avatar.getpixel((1343,862)) == (139,92,246)
assert avatar.getpixel((1388,862)) == (61,219,160)

overflow = rects("overflow-dark")
assert len(accounts(overflow)) == 5, accounts(overflow)
assert overflow["greeter.previous"][2:] == (34, 34), overflow
assert overflow["greeter.next"] == (1380, 845, 34, 34), overflow
assert accounts(overflow) == [(1155 + 45 * i, 842, 40, 40) for i in range(5)], overflow
second_page = rects("overflow-second-page")
assert second_page["greeter.account.5"] == (1290, 842, 40, 40), second_page
assert second_page["greeter.account.6"] == (1335, 842, 40, 40), second_page

lock = rects("lock-dark")
x, y, w, h = lock["greeter.switch"]
assert (x + w, y + h, h) == (1414, 882, 34) and w >= 110, lock
assert "greeter.cancel" not in lock and not accounts(lock), lock

single = rects("single-dark")
empty = rects("empty-dark")
assert not accounts(single) and not accounts(empty)
assert "lock.password" in single and "lock.password" not in empty, (single, empty)
near(empty["lock.card"], (540, 391.5, 360, 197))

compact = rects("compact-light-contrast")
near(compact["lock.card"], (200, 187.25, 400, 295.5))
near(compact["lock.password"], (224, 362.75, 352, 57))
assert accounts(compact) == [
    (644, 542, 40, 40), (689, 542, 40, 40), (734, 542, 40, 40)
], compact
x, y, w, h = compact["greeter.cancel"]
assert (x, y + h, h) == (26, 582, 51) and w >= 165, compact
assert x + w < accounts(compact)[0][0], compact
long_label = rects("compact-long-label")
x, y, w, h = long_label["greeter.cancel"]
assert x + w < accounts(long_label)[0][0], long_label
PY

echo "Greeter geometry and authentication rejection passed. Captures are in $out."
