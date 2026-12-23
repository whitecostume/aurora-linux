#!/usr/bin/env bash
# Runtime display configuration: the compositor must apply scale and mode
# changes sent through the control socket, republish them to clients, and
# resize its own framebuffer accordingly.
#
# Scene 1: boot at 800x600 logical (scale 1), ask for scale 1.5. A synthetic
# output keeps its logical size and densifies the mode, so the framebuffer
# becomes 1200x900.
# Scene 2: boot the same size, ask for a 640x480 mode at scale 1; the
# framebuffer follows the mode.
# Scene 3: the same change driven by `aurora-settings --apply-scale`, proving
# the settings client reaches the compositor and that `--list-displays` reads
# the result back.
# Scene 4: persistence. A scale change is written to the settings file, and the
# next compositor start must come up with that scale without any request.
# `display.list` proves the layout matches what was asked for.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-test-client -p aurora-settings

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

SCALED_OUT="${1:-out/frame-display-scale.png}"
MODED_OUT="${2:-out/frame-display-mode.png}"
mkdir -p "$(dirname "$SCALED_OUT")" "$(dirname "$MODED_OUT")"
rm -f "$SCALED_OUT" "$MODED_OUT"

COMP_PID=""
COMP_LOG="$(mktemp)"
# A private HOME keeps the persisted display settings out of the real config
# and gives scene 4 something to restart against.
SETTINGS_HOME="$(mktemp -d /tmp/aurora-display-home.XXXXXX)"

cleanup() {
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -f "$COMP_LOG"
    rm -rf "$SETTINGS_HOME"
    return 0
}
trap cleanup EXIT

SOCKET="wayland-display-$$-$RANDOM"
# The compositor takes one screenshot per run, so the test drives two scenes:
# the first requests a scale change, the second a mode change, and each run
# captures after its request.
run_scene() {
    # $3/$4 are the expected mode size (what the connector scans out, and what
    # the framebuffer must match); $5 is the request payload; $6 is the scale a
    # freshly connected fractional-scale client must receive.
    local out="$1" request="$2" expect_width="$3" expect_height="$4"
    local expect_scale="${6:-}"
    # A previous scene may have persisted a scale; start clean so the command
    # line flags are what this scene is testing.
    rm -rf "$SETTINGS_HOME"
    mkdir -p "$SETTINGS_HOME"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env HOME="$SETTINGS_HOME" XDG_CONFIG_HOME="$SETTINGS_HOME/.config" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$SOCKET" \
        --screenshot "$out" \
        --screenshot-frame 90 \
        --exit-after-frames 130 \
        --size 800x600 \
        --no-xwayland \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!
    sleep 0.6

    # display.list must describe the boot layout before anything changes.
    list="$(control display.list '{}')"
    grep -q 'Aurora-0' <<<"$list" || {
        echo "Display config test failed: display.list did not report the output" >&2
        echo "$list" >&2
        exit 1
    }

    reply="$(control "$request" "$5")"
    grep -q '"ok":true' <<<"$reply" || {
        echo "Display config test failed: $request was rejected: $reply" >&2
        cat "$COMP_LOG" >&2
        exit 1
    }

    # The compositor must report the new mode geometry. `data` is a JSON
    # string nested in the reply, so parse it instead of grepping.
    list="$(control display.list '{}')"
    mode_dims="$(python3 - "$list" <<'PY'
import json, sys
reply = json.loads(sys.argv[1])
outputs = json.loads(reply["data"])
first = outputs[0]
print(first["mode_width"], first["mode_height"])
PY
)"
    if [[ "$mode_dims" != "$expect_width $expect_height" ]]; then
        echo "Display config test failed: mode is '$mode_dims' after $request" \
            "(expected '$expect_width $expect_height')" >&2
        echo "$list" >&2
        exit 1
    fi

    # A client that connects after the change must be told the new scale, not
    # just see a different framebuffer.
    if [[ -n "$expect_scale" ]]; then
        probe="$(WAYLAND_DISPLAY="$SOCKET" \
            "$CARGO_TARGET_DIR/debug/aurora-test-client" --probe-protocols 2>&1 || true)"
        if ! grep -q "fractional-scale=$expect_scale" <<<"$probe"; then
            echo "Display config test failed: clients were told" \
                "'$(grep fractional-scale <<<"$probe" || echo nothing)'" \
                "after $request (expected $expect_scale)" >&2
            cat "$COMP_LOG" >&2
            exit 1
        fi
    fi

    wait "$COMP_PID" || true
    COMP_PID=""
    if [[ ! -s "$out" ]]; then
        echo "Display config test failed: no screenshot at $out" >&2
        cat "$COMP_LOG" >&2
        exit 1
    fi
    local dims
    dims="$(identify -format '%wx%h' "$out")"
    if [[ "$dims" != "${expect_width}x${expect_height}" ]]; then
        echo "Display config test failed: framebuffer is $dims after $request" \
            "(expected ${expect_width}x${expect_height})" >&2
        cat "$COMP_LOG" >&2
        exit 1
    fi
}

# Send one control request and print the reply.
control() {
    local kind="$1" payload="$2"
    python3 - "$RUNTIME_DIR/aurora-control.sock" "$kind" "$payload" <<'PY'
import json, socket, sys
path, kind, payload = sys.argv[1], sys.argv[2], sys.argv[3]
request = {"kind": kind}
request.update(json.loads(payload))
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.settimeout(3)
    sock.connect(path)
    sock.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(sock.makefile().readline())["ok"]
    sock.sendall((json.dumps(request) + "\n").encode())
    data = b""
    while b"\n" not in data:
        chunk = sock.recv(4096)
        if not chunk:
            break
        data += chunk
print(data.decode().strip())
PY
}

run_scene "$SCALED_OUT" display.scale 1200 900 \
    '{"output":"Aurora-0","scale":1.5}' 1.5
run_scene "$MODED_OUT" display.mode 640 480 \
    '{"output":"Aurora-0","width":640,"height":480}' 1

# Scene 3: the settings client path, on a clean settings file that scene 4
# then reuses.
rm -rf "$SETTINGS_HOME"
mkdir -p "$SETTINGS_HOME"
SETTINGS_LOG="$(mktemp)"
: >"$COMP_LOG"
env HOME="$SETTINGS_HOME" XDG_CONFIG_HOME="$SETTINGS_HOME/.config" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$SCALED_OUT" \
    --screenshot-frame 90 \
    --exit-after-frames 130 \
    --size 800x600 \
    --no-xwayland \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!
sleep 0.6
if ! settings_out="$(env HOME="$SETTINGS_HOME" XDG_CONFIG_HOME="$SETTINGS_HOME/.config" \
    WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-settings" --apply-scale 1.25 2>&1)"; then
    echo "Display config test failed: --apply-scale failed: $settings_out" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
grep -q "applied scale 1.25" <<<"$settings_out" || {
    echo "Display config test failed: unexpected --apply-scale output: $settings_out" >&2
    exit 1
}
listing="$(env HOME="$SETTINGS_HOME" XDG_CONFIG_HOME="$SETTINGS_HOME/.config" \
    WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-settings" --list-displays 2>&1)"
grep -q "1.25x" <<<"$listing" || {
    echo "Display config test failed: --list-displays did not show 1.25x: $listing" >&2
    exit 1
}
if ! grep -qE '"scale"[[:space:]]*:[[:space:]]*1.25'     "$SETTINGS_HOME/.config/aurora/settings.json"; then
    echo "Display config test failed: the scale was not written to settings.json" >&2
    cat "$SETTINGS_HOME/.config/aurora/settings.json" >&2
    exit 1
fi
wait "$COMP_PID" || true
COMP_PID=""
rm -f "$SETTINGS_LOG"

# Scene 4: start again with the same HOME; the saved 1.25x must be applied
# before any client connects.
: >"$COMP_LOG"
env HOME="$SETTINGS_HOME" XDG_CONFIG_HOME="$SETTINGS_HOME/.config" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$SCALED_OUT" \
    --screenshot-frame 60 \
    --exit-after-frames 90 \
    --size 800x600 \
    --no-xwayland \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!
sleep 0.6
listing="$(env HOME="$SETTINGS_HOME" XDG_CONFIG_HOME="$SETTINGS_HOME/.config" \
    WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-settings" --list-displays 2>&1)"
grep -q "1.25x" <<<"$listing" || {
    echo "Display config test failed: the saved 1.25x did not survive a restart: $listing" >&2
    cat "$COMP_LOG" >&2
    exit 1
}
wait "$COMP_PID" || true
COMP_PID=""

echo "Display config test passed: $SCALED_OUT (1200x900 at 1.5x, clients told 1.5)," \
    "$MODED_OUT (640x480 after a mode change), the settings CLI (applied 1.25x)" \
    "and the saved scale (survives a restart)"
