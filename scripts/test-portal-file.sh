#!/usr/bin/env bash
# File chooser portal test: D-Bus OpenFile spawns the native picker. Select a
# row and click Open, then check that the portal returns its confined URI.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-picker

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]] || ! command -v busctl >/dev/null; then
    echo "note: no session bus or busctl; file chooser test skipped" >&2
    exit 0
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-portal-file.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-portal-home.XXXXXX)"
export XDG_DATA_HOME="$HOME_DIR/.local/share"
echo "sample" >"$HOME_DIR/sample.txt"
SERVICE="org.freedesktop.impl.portal.desktop.aurora"
SOCKET="wayland-portal-file-$$"
COMP_LOG="$(mktemp)"
PORTAL_LOG="$(mktemp)"
CALL_LOG="$(mktemp)"
COMP_PID=""
PORTAL_PID=""
CALL_PID=""

cleanup() {
    if [[ -n "$CALL_PID" ]]; then
        kill "$CALL_PID" 2>/dev/null || true
    fi
    if [[ -n "$PORTAL_PID" ]]; then
        kill "$PORTAL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$PORTAL_LOG" "$CALL_LOG"
}
trap cleanup EXIT

busctl --user status "$SERVICE" >/dev/null 2>&1 && {
    echo "File chooser test failed: $SERVICE is already owned" >&2
    exit 1
}

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --size 1440x900 --test-place 96,96 \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 110 \
    --exit-after-frames 240 \
    --test-click 297,270 --test-click 664,572 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.3
HOME="$HOME_DIR" WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-portal" >"$PORTAL_LOG" 2>&1 &
PORTAL_PID=$!

for _ in $(seq 1 40); do
    if busctl --user status "$SERVICE" >/dev/null 2>&1; then
        break
    fi
    sleep 0.05
done
if ! busctl --user status "$SERVICE" >/dev/null 2>&1; then
    echo "File chooser test failed: service did not appear" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

denied=$(busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.FileChooser OpenFile \
    osssa{sv} /org/freedesktop/portal/desktop/request/1/2 \
    "" "" "Open Folder" 1 directory b true)
if [[ "$denied" != "ua{sv} 1 0" ]]; then
    echo "File chooser test failed: a direct caller requested a host directory: $denied" >&2
    exit 1
fi

busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.FileChooser OpenFile \
    osssa{sv} /org/freedesktop/portal/desktop/request/1/1 \
    org.example.App "" "Open" 0 >"$CALL_LOG" 2>&1 &
CALL_PID=$!

wait "$CALL_PID" || true
CALL_PID=""
wait "$COMP_PID" || true
COMP_PID=""

URI="$(grep -o 'file://[^" ]*' "$CALL_LOG" | head -1 || true)"
if [[ -z "$URI" ]]; then
    echo "File chooser test failed: no file URI returned" >&2
    cat "$CALL_LOG" >&2
    cat "$PORTAL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
PATH_SELECTED="${URI#file://}"
if [[ "$PATH_SELECTED" != "/app/home/portal/sample.txt" ]]; then
    echo "File chooser test failed: sandbox path was $PATH_SELECTED" >&2
    exit 1
fi
DELIVERED="$HOME_DIR/.local/share/aurora/apps/org.example.App/home/portal/sample.txt"
if [[ "$(cat "$DELIVERED" 2>/dev/null)" != "sample" ]]; then
    echo "File chooser test failed: app-space copy missing at $DELIVERED" >&2
    exit 1
fi
if [[ "$URI" == *"$HOME_DIR"* ]]; then
    echo "File chooser test failed: host path leaked into the URI" >&2
    exit 1
fi

# The app writes its copy; the portal mirrors it back to the original file.
printf 'updated\n' >"$DELIVERED"
sleep 1.2
if [[ "$(cat "$HOME_DIR/sample.txt")" != "updated" ]]; then
    echo "File chooser test failed: write-back did not reach the original" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

# Turning the copy into a symlink must disable write-back, never follow it.
rm -f "$DELIVERED"
ln -s /etc/hostname "$DELIVERED"
sleep 0.8
if [[ "$(cat "$HOME_DIR/sample.txt")" != "updated" ]]; then
    echo "File chooser test failed: symlink write-back corrupted the original" >&2
    exit 1
fi
if ! grep -q "write-back refused" "$PORTAL_LOG"; then
    echo "File chooser test failed: symlink write-back was not refused" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if [[ ! -s "$OUT" ]]; then
    echo "File chooser test failed: no screenshot" >&2
    exit 1
fi

kill "$PORTAL_PID" 2>/dev/null || true
wait "$PORTAL_PID" 2>/dev/null || true
PORTAL_PID=""

# UF3 third-party portal filter check (Blender `*.blend` default filter):
# passing `filters` + `current_filter` via D-Bus OpenFile must open aurora-picker
# with `*.blend` active by default (hiding `.txt`), allow picking `scene.blend`,
# and return the active `current_filter` in the D-Bus result dictionary.
BLEND_DIR="$(mktemp -d /tmp/aurora-portal-blend.XXXXXX)"
trap 'rm -rf "$BLEND_DIR"; cleanup' EXIT
mkdir -p "$BLEND_DIR/SubDir"
printf 'notes\n' >"$BLEND_DIR/notes.txt"
printf 'BLENDER\n' >"$BLEND_DIR/scene.blend"
SOCKET2="wayland-portal-blend-$$"
PICKER_LOG="$BLEND_DIR/picker.log"
PORTAL_LOG2="$BLEND_DIR/portal.log"
CALL_LOG2="$BLEND_DIR/call.log"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless --no-xwayland \
    --size 1440x900 --test-place 96,96 \
    --socket "$SOCKET2" \
    --test-layout-log "$PICKER_LOG" \
    --test-layout-action "70:click:picker.row.1" \
    --test-layout-action "100:click:picker.primary" \
    --exit-after-frames 220 \
    >"$BLEND_DIR/comp.log" 2>&1 &
COMP_PID=$!
sleep 0.3
HOME="$BLEND_DIR" WAYLAND_DISPLAY="$SOCKET2" AURORA_LAYOUT_DUMP=1 \
    "$CARGO_TARGET_DIR/debug/aurora-portal" >"$PORTAL_LOG2" 2>"$PICKER_LOG" &
PORTAL_PID=$!
for _ in $(seq 1 40); do
    if busctl --user status "$SERVICE" >/dev/null 2>&1; then break; fi
    sleep 0.05
done
gdbus call --session --dest "$SERVICE" --object-path /org/freedesktop/portal/desktop \
    --method org.freedesktop.impl.portal.FileChooser.OpenFile \
    /org/freedesktop/portal/desktop/request/1/3 org.blender.Blender "" "Open Project" \
    "{'filters': <[('Blender files (*.blend)', [(uint32 0, '*.blend'), (uint32 1, 'application/x-blender')]), ('All files', [(uint32 0, '*')])]>, 'current_filter': <('Blender files (*.blend)', [(uint32 0, '*.blend'), (uint32 1, 'application/x-blender')])>}" \
    >"$CALL_LOG2" 2>&1 &
CALL_PID=$!
wait "$CALL_PID" || true
CALL_PID=""
wait "$COMP_PID" || true
COMP_PID=""
kill "$PORTAL_PID" 2>/dev/null || true
wait "$PORTAL_PID" 2>/dev/null || true
PORTAL_PID=""

grep -q 'scene\.blend' "$CALL_LOG2" || {
    echo "File chooser portal UF3 filter test failed: scene.blend not returned" >&2
    cat "$CALL_LOG2" "$PICKER_LOG" >&2
    exit 1
}
grep -q 'Blender files' "$CALL_LOG2" || {
    echo "File chooser portal UF3 filter test failed: current_filter not returned" >&2
    cat "$CALL_LOG2" >&2
    exit 1
}

echo "File chooser test passed: $OUT (uri=$URI) + Blender *.blend portal filter round-trip"
