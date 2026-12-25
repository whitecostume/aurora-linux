#!/usr/bin/env bash
# Boot the headless compositor, run the layer-shell panel and capture a frame.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-shell.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

# Install the committed icon theme into a throwaway data dir, so the Dock
# resolves the real Aurora artwork. Without this every cell falls back to an
# initial-letter tile and the test would happily pass on a broken icon path —
# which is exactly what its first run did.
DATA_ROOT="$(mktemp -d /tmp/aurora-shell-data.XXXXXX)"
bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1 ||
    {
        echo "Shell test failed: install-assets.sh could not build the icon theme" >&2
        exit 1
    }
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export XDG_CONFIG_HOME="$DATA_ROOT/config"
# The shell reads XDG_DATA_DIRS once, at startup; it must not see the system
# themes first or a stale Aurora from a previous build could win.
SOCKET="wayland-shell-$$"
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
    rm -rf "$DATA_ROOT"
    rm -f "$COMP_LOG" "$SHELL_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --size 1280x800 \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-click 44,169 \
    --test-click-frame 85 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

wait_for_socket "$SOCKET" || {
    echo "Shell test failed: the compositor never created its socket" >&2
    cat "$COMP_LOG" >&2
    exit 1
}

WAYLAND_DEBUG=client WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

# A live mode change must reconfigure the existing ribbon to the reference
# width (.c-topbar), even if the client has not committed another buffer.
wait_for_log "$SHELL_LOG" 'configure(.*1280, 32)'
python3 - "$RUNTIME_DIR/aurora-control.sock" <<'PY'
import json, socket, sys
def request(payload):
    connection = socket.socket(socket.AF_UNIX)
    connection.settimeout(3)
    connection.connect(sys.argv[1])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    connection.sendall(json.dumps(payload).encode() + b"\n")
    return connection

def response(connection):
    reply = json.loads(connection.makefile().readline())
    assert reply["ok"], reply
    return reply["data"]

# A pending sample must not stall the modeset or hide a mixed-size run.
with request(dict(kind="perf.sample", duration_ms=400)) as sample:
    with request(dict(kind="display.mode", width=1440, height=900)) as change:
        response(change)
    report = json.loads(response(sample))
    assert report["layout_changed"], report
    output = report["outputs"][0]
    assert (output["width"], output["height"]) == (1440, 900), output
PY
wait_for_log "$SHELL_LOG" 'configure(.*1440, 32)' || {
    echo "Shell test failed: the ribbon did not follow the new output width" >&2
    grep 'configure(' "$SHELL_LOG" >&2 || true
    exit 1
}
WAYLAND_DISPLAY="$SOCKET" timeout 10s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --app-id org.aurora.Files --color 3B82F6 \
    >/dev/null 2>&1 &
CLIENT_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true

if [[ ! -s "$OUT" ]]; then
    echo "Shell test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "new layer surface" "$COMP_LOG"; then
    echo "Shell test failed: compositor did not create a layer surface" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi

SHELL_SOCKET="$RUNTIME_DIR/aurora-shell.sock"
if [[ ! -S "$SHELL_SOCKET" ]]; then
    echo "Shell test failed: missing shell IPC socket" >&2
    exit 1
fi
if [[ "$(stat -c %a "$SHELL_SOCKET")" != "600" ]]; then
    echo "Shell test failed: shell IPC socket is not owner-only" >&2
    exit 1
fi

if ! grep -q "snapshot windows=1" "$SHELL_LOG"; then
    echo "Shell test failed: panel did not receive the window snapshot" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "Activate { id:" "$COMP_LOG"; then
    echo "Shell test failed: the first Dock app click did not activate its window" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# Both chrome surfaces must exist as separate layer surfaces, not one panel.
# The log carries ANSI colour codes that also sit *between* a field name and
# its `=`, so match the quoted namespace value rather than `namespace=<value>`.
for namespace in aurora-ribbon aurora-dock; do
    grep -q "\"$namespace\"" "$COMP_LOG" ||
        {
            echo "Shell test failed: the compositor never created $namespace" >&2
            grep "new layer surface" "$COMP_LOG" >&2
            exit 1
        }
done
if ! grep -Eq 'set_size\([0-9]+, 516\)' "$SHELL_LOG" \
    || ! grep -Eq 'set_margin\(76, 0, 0, 14\)' "$SHELL_LOG"; then
    echo "Shell test failed: expected a 516 px Dock at (14,76) for six pinned apps" >&2
    exit 1
fi

# Pixel checks on the frame. The design's bands are fixed, so these are exact:
#   - the ribbon occupies y < 32 across the full width and is dark;
#   - the Dock pill occupies 14 <= x < 76 starting at y = 76, and is dark;
#   - the gap between the ribbon and the Dock and the strip right of the pill
#     are wallpaper, i.e. the Dock surface is not painting its tooltip strip.
if command -v convert >/dev/null 2>&1; then
    pixel() {
        convert "$OUT" -crop "1x1+$1+$2" +repage \
            -format '%[fx:int(255*p{0,0}.r)],%[fx:int(255*p{0,0}.g)],%[fx:int(255*p{0,0}.b)]' info:
    }
    # A band is "dark chrome" when all three channels are low. The wallpaper is
    # a gradient with a mint aurora, so it is never uniformly dark; the test
    # only needs a threshold well below the glass and well above nothing.
    is_chrome() {
        local value r g b
        value="$(pixel "$1" "$2")"
        IFS=, read -r r g b <<<"$value"
        (( r < 60 && g < 60 && b < 60 ))
    }

    # Ribbon: three points across the top band.
    for point in "300 10" "720 10" "1100 10"; do
        # shellcheck disable=SC2086
        set -- $point
        is_chrome "$1" "$2" ||
            { echo "Shell test failed: the ribbon is missing at ($1,$2)" >&2; exit 1; }
    done

    # Dock: the pill's left column, below the ribbon.
    for point in "20 90" "20 200" "20 300"; do
        # shellcheck disable=SC2086
        set -- $point
        is_chrome "$1" "$2" ||
            { echo "Shell test failed: the Dock pill is missing at ($1,$2)" >&2; exit 1; }
    done

    # The Dock's tooltip strip (right of the pill) is transparent: it exists so
    # the hover tooltip has somewhere to be painted, and clicks there must
    # reach the window underneath. A pixel threshold cannot prove that here —
    # the wallpaper near the top-left is dark too — so compare the strip with
    # the pill. If the strip were painted with the pill's glass the two would
    # be the same colour; wallpaper is a smooth gradient and will not match.
    for pair in "40 200 120 200" "40 300 150 300" "40 400 130 400"; do
        # shellcheck disable=SC2086
        set -- $pair
        pill="$(pixel "$1" "$2")"
        strip="$(pixel "$3" "$4")"
        if [[ "$pill" == "$strip" ]]; then
            echo "Shell test failed: the Dock paints its tooltip strip" \
                "(same colour as the pill at $1,$2 and $3,$4); it must stay" \
                "transparent" >&2
            exit 1
        fi
    done

    # The Dock sits at x = 14, not at the screen edge: sample the 14 px gutter
    # left of the pill and require it to differ from the pill's own colour.
    if [[ "$(pixel 4 200)" == "$(pixel 40 200)" ]]; then
        echo "Shell test failed: the Dock is flush against the left edge;" \
            "its left margin must be 14 px" >&2
        exit 1
    fi

    # The two samples sit beside Files and Terminal, away from the fixture
    # window's yellow left edge. Only the hovered row should carry bright ink.
    tooltip_ink="$(convert "$OUT" -crop 22x13+106+159 +repage \
        -colorspace Gray -threshold 55% -format '%[fx:mean]' info:)"
    next_row_ink="$(convert "$OUT" -crop 22x13+106+210 +repage \
        -colorspace Gray -threshold 55% -format '%[fx:mean]' info:)"
    awk -v hovered="$tooltip_ink" -v next_row="$next_row_ink" \
        'BEGIN { exit !(hovered > next_row + 0.03) }' ||
        { echo "Shell test failed: the Dock tooltip did not follow the hovered cell" >&2; exit 1; }
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- shell ---"
    cat "$SHELL_LOG"
fi

echo "Shell test passed: $OUT"
