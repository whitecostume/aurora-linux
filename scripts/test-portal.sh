#!/usr/bin/env bash
# Portal backend test: call the xdg-desktop-portal Notification impl over D-Bus
# and verify the shell renders the forwarded toast.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
# Python drives the D-Bus frontend and never needs direct compositor access.
unset AURORA_TEST_SCREENSHOT_CLIENT

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal -p aurora-files

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]] || ! command -v busctl >/dev/null; then
    echo "note: no session bus or busctl; portal test skipped" >&2
    exit 0
fi

export XDG_RUNTIME_DIR
XDG_RUNTIME_DIR="$(mktemp -d /tmp/aurora-portal-test.XXXXXX)"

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
    local pid
    for pid in "$PORTAL_PID" "$SHELL_PID" "$COMP_PID"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true
    done
    for pid in "$PORTAL_PID" "$SHELL_PID" "$COMP_PID"; do
        [[ -z "$pid" ]] || wait "$pid" 2>/dev/null || true
    done
    fusermount3 -u -z "$XDG_RUNTIME_DIR/aurora/doc" 2>/dev/null || true
    rm -f "$COMP_LOG" "$SHELL_LOG" "$PORTAL_LOG"
    rm -rf "$DOWNLOADS" "$XDG_RUNTIME_DIR"
}
trap cleanup EXIT

fail() {
    echo "Portal test failed: $1" >&2
    cat "$COMP_LOG" "$SHELL_LOG" "$PORTAL_LOG" >&2
    exit 1
}

busctl --user status "$SERVICE" >/dev/null 2>&1 && {
    echo "Portal test failed: $SERVICE is already owned" >&2
    exit 1
}

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

wait_for_log "$COMP_LOG" "headless first frame rendered" 200 || fail "compositor did not render"
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!
wait_for_socket aurora-notify.sock || fail "shell notification socket did not appear"

AURORA_TEST_PORTAL_FRONTEND=/usr/bin/python3 \
    WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-portal" >"$PORTAL_LOG" 2>&1 &
PORTAL_PID=$!

gdbus wait --session --timeout 10 "$SERVICE" || fail "backend did not appear"

settings_reply="$(busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.Settings ReadAll as 1 'org.gnome.desktop.wm.*')"
[[ $settings_reply == *'button-layout'* && $settings_reply == *':minimize,maximize,close'* ]] || {
    echo "Portal test failed: expected the GTK window button layout, got $settings_reply" >&2
    exit 1
}

busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.Notification AddNotification \
    sssssasa{sv} n1 org.example.App "" Portal "Hello via D-Bus" 0 0
wait_for_log "$SHELL_LOG" "notification shown" 100 || fail "toast was not shown"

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
assert code == 2 and not result, (code, result)
code, result = capture(frontend)
assert code == 0, (code, result)
print(result["uri"])
PY
)" || fail "screenshot request returned an unexpected response"
SHOT_PATH="${SHOT_URI#file://}"

touch "$DOWNLOADS/reveal me.txt"
busctl --user call org.freedesktop.FileManager1 /org/freedesktop/FileManager1 \
    org.freedesktop.FileManager1 ShowItems ass 1 "file://$DOWNLOADS/reveal%20me.txt" ''

wait_for_log "$COMP_LOG" "mapped window" 100 || fail "the file manager did not open"

[[ -s "$SHOT_PATH" ]] || fail "screenshot portal returned no file ($SHOT_URI)"
if [[ "$(identify -format '%wx%h' "$SHOT_PATH" 2>/dev/null)" != "1280x800" ]]; then
    echo "Portal test failed: screenshot has unexpected dimensions" >&2
    identify "$SHOT_PATH" >&2 || true
    exit 1
fi
grep -q "portal screenshot written" "$COMP_LOG" || fail "compositor did not handle the screenshot request"

# Capture the toast through the portal so a scheduled capture cannot end
# the headless session while the screenshot requester is still running.
cp "$SHOT_PATH" "$OUT"

white_pixels="$(convert "$OUT" -crop 380x120+890+0 +repage -format %c histogram:info:- \
    | awk '$0 ~ /2[0-5][0-9],2[0-5][0-9],2[0-5][0-9]/ { gsub(":", "", $1); total += $1 } END { print total + 0 }')"
(( white_pixels >= 30 )) || fail "only $white_pixels toast text pixels"

echo "Portal test passed: $OUT (text pixels=$white_pixels)"
