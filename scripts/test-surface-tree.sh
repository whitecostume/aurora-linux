#!/usr/bin/env bash
# A transparent root can carry a whole window in a child. Unmapping the
# root must remove both the cached contents and compositor decoration.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build -q -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client
bin="$CARGO_TARGET_DIR/debug"
tmp="$(mktemp -d)"
out=out/surface-tree
mkdir -p "$out"
export XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="$tmp"
cleanup() {
    if [[ -n ${comp:-} ]]; then kill "$comp" 2>/dev/null || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
for scene in empty child detached; do
    export WAYLAND_DISPLAY="tree-$scene" AURORA_SESSION_FILE="$tmp/session-$scene"
    rm -f "$out/$scene.png"
    "$bin/aurora-comp" --backend headless --size 1440x900 --test-place 96,96 \
        --socket "$WAYLAND_DISPLAY" --screenshot "$out/$scene.png" \
        --screenshot-frame 90 --exit-after-frames 105 >"$out/$scene.log" 2>&1 &
    comp=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    if [[ $scene != empty ]]; then
        args=(--csd --child-window)
        if [[ $scene == detached ]]; then args+=(--detach); fi
        "$bin/aurora-test-client" "${args[@]}" >"$out/$scene-client.log" 2>&1 &
        client=$!
    fi
    wait "$comp"
    comp=
    if [[ $scene != empty ]]; then wait "$client" || true; fi
    test -s "$out/$scene.png"
done
grep -q 'root detached' "$out/detached-client.log"
python3 - "$out" <<'PY'
from PIL import Image, ImageChops
import sys
def frame(name):
    return Image.open(f"{sys.argv[1]}/{name}.png").convert("RGB")
empty, child, detached = map(frame, ("empty", "child", "detached"))
cyan = (0, 255, 255)
for xy in [(110,110), (721,501), (416,306)]:
    assert child.getpixel(xy) == cyan, (xy, child.getpixel(xy))
for xy in [(90,300), (740,300), (420,520)]:
    assert child.getpixel(xy) != cyan, xy
diff = ImageChops.difference(empty, detached).crop((45,45,790,590))
assert diff.getbbox() is None, diff.getbbox()
PY
echo "Surface tree passed"
