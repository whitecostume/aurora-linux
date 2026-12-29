#!/usr/bin/env bash
# Minimize via the SSD button and restore from the matching Dock icon.
# Use the visible-Dock work area and the Studio .window.minimized scale.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-restore.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-restore-$$"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
COMP_PID=""
SHELL_PID=""
CLIENT_PID=""

cleanup() {
    if [[ -n "$CLIENT_PID" ]]; then
        kill "$CLIENT_PID" 2>/dev/null || true
    fi
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$SHELL_LOG"
    rm -rf "$config"
}
config="$(mktemp -d)"
export XDG_CONFIG_HOME="$config"
trap cleanup EXIT
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"dock":{"hide_on_maximize":false},"hide_topbar_on_maximize":false,"dock_pins":["org.aurora.Files"]}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
AURORA_LAYOUT_DUMP=1 NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --size 1440x900 \
    --screenshot "$OUT" \
    --screenshot-frame 165 \
    --exit-after-frames 240 \
    --test-maximize --test-click-frame 72 --test-click 1346,48 --test-click 300,720 \
    --test-click 1380,48 \
    --test-layout-action 100:click:dock.target.org.aurora.Files \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

sleep 0.2
WAYLAND_DISPLAY="$SOCKET" timeout 10s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    --app-id org.aurora.Files >/dev/null 2>&1 &
CLIENT_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true

if [[ ! -s "$OUT" ]]; then
    echo "Restore test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "minimizing window" "$COMP_LOG" || ! grep -q "restoring window" "$COMP_LOG" ||
    ! grep -q 'toggling maximize.*maximize=false' "$COMP_LOG"; then
    echo "Restore test failed: minimize/restore not both observed" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi

python3 - "$COMP_LOG" <<'PY'
from pathlib import Path
import sys
log = Path(sys.argv[1]).read_text()
frames = [dict(field.split('=') for field in line.split()[1:])
          for line in log.splitlines() if line.startswith('dock-motion ')]
for minimizing in ['true','false']:
    samples = [f for f in frames if f['minimizing'] == minimizing]
    assert any(0 < float(f['progress']) < 1 for f in samples), samples
    for f in samples:
        p = float(f['progress'])
        x,y,w,h = (int(f[key]) for key in ('x','y','w','h'))
        # dock_top 76 + 9 pad + 44 orb + 7 gap + 1 separator + 7 gap + 22.
        assert abs(x+w/2 - (764*(1-p)+45*p)) <= 1, f
        assert abs(y+h/2 - (466*(1-p)+166*p)) <= 1, f
        assert abs(w - 1352*(1-.8*p)) <= 1, f
        assert abs(h - 868*(1-.8*p)) <= 1, f
        assert abs(float(f['opacity'])-(1-p)) < .001, f
print('Verified Dock shrink and reverse path', len(frames), 'samples')
PY

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- shell ---"
    cat "$SHELL_LOG"
fi

echo "Restore test passed: $OUT"
