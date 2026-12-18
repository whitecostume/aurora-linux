#!/usr/bin/env bash
# Portal backend test: call the xdg-desktop-portal Notification impl over D-Bus
# and verify the shell renders the forwarded toast.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal -p aurora-files

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]] || ! command -v busctl >/dev/null; then
    echo "note: no session bus or busctl; portal test skipped" >&2
    exit 0
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-portal.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SERVICE="org.freedesktop.impl.portal.desktop.aurora"
SOCKET="wayland-portal-$$"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
PORTAL_LOG="$(mktemp)"
DOWNLOADS="$(mktemp -d)"
COMP_PID=""
SHELL_PID=""
PORTAL_PID=""

cleanup() {
    if [[ -n "$PORTAL_PID" ]]; then
        kill "$PORTAL_PID" 2>/dev/null || true
    fi
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$SHELL_LOG" "$PORTAL_LOG"
    rm -rf "$DOWNLOADS"
}
trap cleanup EXIT

busctl --user status "$SERVICE" >/dev/null 2>&1 && {
    echo "Portal test failed: $SERVICE is already owned" >&2
    exit 1
}

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

sleep 0.4
AURORA_TEST_PORTAL_FRONTEND=/usr/bin/python3 \
    WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-portal" >"$PORTAL_LOG" 2>&1 &
PORTAL_PID=$!

for _ in $(seq 1 40); do
    if busctl --user status "$SERVICE" >/dev/null 2>&1; then
        break
    fi
    sleep 0.05
done
if ! busctl --user status "$SERVICE" >/dev/null 2>&1; then
    echo "Portal test failed: service did not appear" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

settings_reply="$(busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.Settings ReadAll as 1 'org.gnome.desktop.wm.*')"
[[ $settings_reply == *'button-layout'* && $settings_reply == *':minimize,maximize,close'* ]] || {
    echo "Portal test failed: expected the GTK window button layout, got $settings_reply" >&2
    exit 1
}

busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.Notification AddNotification \
    sssssasa{sv} n1 org.example.App "" Portal "Hello via D-Bus" 0 0

# Two connections use the same test executable. Only the current owner of
# the frontend bus name can reach capture. Never replace an existing owner.
SHOT_URI="$(/usr/bin/python3 - "$SERVICE" <<'PY'
import dbus, sys
frontend = dbus.SessionBus(private=True)
assert frontend.request_name("org.freedesktop.portal.Desktop", dbus.bus.NAME_FLAG_DO_NOT_QUEUE) == 1
def capture(bus):
    backend = bus.get_object(sys.argv[1], "/org/freedesktop/portal/desktop")
    return backend.Screenshot("/org/freedesktop/portal/desktop/request/1/1",
        "org.example.App", "", dbus.Dictionary(signature="sv"),
        dbus_interface="org.freedesktop.impl.portal.Screenshot")
code, result = capture(dbus.SessionBus(private=True))
assert code == 2 and not result, result
code, result = capture(frontend)
assert code == 0, result
print(result["uri"])
PY
)"
SHOT_PATH="${SHOT_URI#file://}"

touch "$DOWNLOADS/reveal me.txt"
busctl --user call org.freedesktop.FileManager1 /org/freedesktop/FileManager1 \
    org.freedesktop.FileManager1 ShowItems ass 1 "file://$DOWNLOADS/reveal%20me.txt" ''

wait "$COMP_PID" || true
COMP_PID=""
kill "$PORTAL_PID" 2>/dev/null || true
wait "$PORTAL_PID" 2>/dev/null || true
PORTAL_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Portal test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi
if ! grep -q "notification shown" "$SHELL_LOG"; then
    echo "Portal test failed: toast was not shown" >&2
    cat "$SHELL_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if ! grep -q "mapped window" "$COMP_LOG"; then
    echo "Portal test failed: the file manager did not open" >&2
    cat "$PORTAL_LOG" "$COMP_LOG" >&2
    exit 1
fi

if [[ -z "$SHOT_PATH" || ! -s "$SHOT_PATH" ]]; then
    echo "Portal test failed: screenshot portal returned no file" >&2
    echo "$SHOT_URI" >&2
    cat "$PORTAL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if [[ "$(identify -format '%wx%h' "$SHOT_PATH" 2>/dev/null)" != "1280x800" ]]; then
    echo "Portal test failed: screenshot has unexpected dimensions" >&2
    identify "$SHOT_PATH" >&2 || true
    exit 1
fi
if ! grep -q "portal screenshot written" "$COMP_LOG"; then
    echo "Portal test failed: compositor did not handle the screenshot request" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

white_pixels="$(convert "$OUT" -crop 380x120+890+0 +repage -format %c histogram:info:- \
    | awk '$0 ~ /2[0-5][0-9],2[0-5][0-9],2[0-5][0-9]/ { gsub(":", "", $1); total += $1 } END { print total + 0 }')"
if (( white_pixels < 30 )); then
    echo "Portal test failed: only $white_pixels toast text pixels" >&2
    exit 1
fi

echo "Portal test passed: $OUT (text pixels=$white_pixels, screenshot=$SHOT_PATH)"
