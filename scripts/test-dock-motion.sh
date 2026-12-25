#!/usr/bin/env bash
# Exercise actual Dock placement, including a moved pin on a second output.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-dock-motion.XXXXXX)
out="$PWD/out/dock-motion"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe NO_COLOR=1
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora"
pids=()
stop() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    if (($? != 0)); then tail -n 18 "$tmp/"*.log >&2 || true; fi
    stop
    rm -rf "$tmp"
}
trap cleanup EXIT

scene() {
    local name="$1" reduce="$2" frame="$3"
    shift 3
    export WAYLAND_DISPLAY="wayland-$name" AURORA_SESSION_FILE="$tmp/$name.json"
    printf '{"text_size":100,"dock_pins":["org.aurora.Editor","org.aurora.Files"],"reduce_motion":%s}\n' \
        "$reduce" > "$XDG_CONFIG_HOME/aurora/settings.json"
    AURORA_LAYOUT_DUMP=1 RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless \
        --socket "$WAYLAND_DISPLAY" --size 1440x900 --no-xwayland \
        --test-click-frame 72 --screenshot "$out/$name.png" --screenshot-frame "$frame" \
        --exit-after-frames 139 "$@" >"$tmp/$name.log" 2>&1 &
    local comp=$!
    pids+=("$comp")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-shell" >"$tmp/$name-shell.log" 2>&1 & pids+=("$!")
    wait_for_log "$tmp/$name-shell.log" 'dock created for output 0'
    "$bin/aurora-test-client" --app-id org.aurora.Files --color 3B82F6 >"$tmp/$name-client.log" 2>&1 &
    pids+=("$!")
    wait "$comp"
    stop
    grep -q 'minimizing window' "$tmp/$name.log"
    grep -q 'restoring window' "$tmp/$name.log"
    grep -q 'minimized=1' "$tmp/$name-shell.log"
}

# The second application centre is y=169 + 44 + 7. A different application
# occupies the first slot, so a hard-coded Files anchor cannot pass.
scene secondary false 133 --output 1440x900+1440+128 --test-place 1650,250 \
    --test-click 2358,267 --test-click 1485,348
scene reduced true 133 --test-place 210,122 --test-click 918,139 --test-click 45,220
python3 - "$tmp" "$out" <<'PY'
from pathlib import Path
from PIL import Image
import sys
tmp, out = map(Path, sys.argv[1:])
log = (tmp/'secondary.log').read_text()
rows = [dict(s.split('=') for s in line.split()[1:])
        for line in log.splitlines() if line.startswith('dock-motion ')]
for phase in ('true','false'):
    samples = [r for r in rows if r['minimizing'] == phase]
    assert any(0.0 < float(r['progress']) < 1.0 for r in samples), samples
    for r in samples:
        assert r['output'] == '1'
        p = float(r['progress'])
        x, y, w, h = (int(r[k]) for k in ('x','y','w','h'))
        assert abs(x+w/2 - (2051*(1-p)+1485*p)) < 1.1, r
        assert abs(y+h/2 - (528*(1-p)+348*p)) < 1.1, r
assert 'dock-motion ' not in (tmp/'reduced.log').read_text()
assert Image.open(out/'secondary.png').size == (2880,1028)
assert Image.open(out/'reduced.png').size == (1440,900)
print('Verified secondary Dock centre, moved pin, restore and reduced motion')
PY
