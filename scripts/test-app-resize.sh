#!/usr/bin/env bash
# Exercise AppRunner under eight configure events per compositor tick, for
# both a native node tree and a client that still uses the raster bridge.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-editor -p aurora-files
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d)
export XDG_RUNTIME_DIR="$tmp" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export AURORA_TEST_RESIZE_BURST=1
cleanup() {
    if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || true; fi
    if [[ -n ${client:-} ]]; then kill "$client" 2>/dev/null || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
mkdir -p "$tmp/docs"
printf '# Title\n\nSome text\n' > "$tmp/docs/example.md"
for app in editor files; do
    export WAYLAND_DISPLAY="resize-$app" AURORA_SESSION_FILE="$tmp/$app.json"
    out="out/app-resize/$app"
    mkdir -p "$out"
    "$bin/aurora-comp" --backend headless --size 1440x900 --no-xwayland \
        --socket "$WAYLAND_DISPLAY" --test-place 64,48 --test-resize \
        --exit-after-frames 155 >"$out/comp.log" 2>&1 &
    pid=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    file="$tmp/docs"
    if [[ $app == editor ]]; then file+="/example.md"; fi
    WAYLAND_DEBUG=client "$bin/aurora-$app" "$file" >"$tmp/client.log" 2>&1 &
    client=$!
    wait "$pid"
    pid=
    kill "$client" 2>/dev/null || true
    wait "$client" || true
    client=
    grep -E 'xdg_(surface|toplevel).*configure|wl_surface.*(commit|attach)' "$tmp/client.log" >"$out/trace.log"
    python3 - "$out" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
log = (p/'comp.log').read_text().splitlines()
w,h,fw,fh = next([int(x) for x in l.split()[1:]] for l in log if l.startswith('resize-start '))
frames = [(int(i), int(x), int(y), pending, int(vw), int(vh)) for l in log if l.startswith('resize-frame ')
          for _,i,x,y,pending,vw,vh in [l.split()]]
trace = (p/'trace.log').read_text()
count = trace.count('.ack_configure(')
draws = trace.count('.attach(')
drag = [row for row in frames if row[0] <= 77]
assert [r[0] for r in drag] == list(range(62, 78))
sizes = {(x,y) for _,x,y,*_ in drag}
def delta(i):
    return 8 * (8 - abs(i-69))
lag = [max(abs(x-w-delta(i)), abs(y-h-delta(i))) for i,x,y,*_ in drag]
edge = max(max(abs(vw-fw-delta(i)), abs(vh-fh-delta(i))) for i,_,_,_,vw,vh in drag)
done = next((i-78 for i,x,y,pending,vw,vh in frames
             if i>=78 and (x,y,pending,vw,vh)==(w,h,'false',fw,fh)),None)
assert any(x>w and y>h for x,y in sizes), 'client never resized both axes'
print(p.name, 'configures', count, 'attaches', draws, 'sizes during drag',len(sizes),
      'max edge error', edge, 'mean content lag px', round(sum(lag)/len(lag),1), 'frames after release',done,flush=True)
assert edge == 0 and count >= 130 and len(sizes) >= 3 and done is not None and done <= 12
assert draws <= 32, 'outdated configure events caused redundant repaints'
PY
done
