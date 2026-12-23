#!/usr/bin/env bash
# SaveFile portal test: the picker chooses a new name, the portal creates the
# host file, the sandbox writes through /app/home/portal and the host receives
# the bytes with no delivery copy in the app space.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-picker -p aurora-appd

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]] || ! command -v busctl >/dev/null; then
    echo "note: no session bus or busctl; SaveFile test skipped" >&2
    exit 0
fi
if [[ ! -e /dev/fuse ]] || ! command -v fusermount3 >/dev/null; then
    echo "note: /dev/fuse unavailable; SaveFile test skipped" >&2
    exit 0
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-save-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi
DOC_ROOT="$RUNTIME_DIR/aurora/doc"
READY="$RUNTIME_DIR/aurora/doc-ready"
BINDING_DIR="$RUNTIME_DIR/aurora/doc-bindings"

OUT="${1:-out/frame-save-file.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

APP_ID="org.example.Save"
HOME_DIR="$(mktemp -d /tmp/aurora-save-home.XXXXXX)"
export XDG_DATA_HOME="$HOME_DIR/.local/share"
SERVICE="org.freedesktop.impl.portal.desktop.aurora"
SOCKET="wayland-save-$$"
COMP_LOG="$(mktemp)"
PORTAL_LOG="$(mktemp)"
APP_LOG="$(mktemp)"
CALL_LOG="$(mktemp)"
COMP_PID=""
PORTAL_PID=""
CALL_PID=""
APP_PID=""

cleanup() {
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$CALL_PID" ]]; then
        kill "$CALL_PID" 2>/dev/null || true
    fi
    if [[ -n "$PORTAL_PID" ]]; then
        kill "$PORTAL_PID" 2>/dev/null || true
        wait "$PORTAL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
        wait "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$PORTAL_LOG" "$APP_LOG" "$CALL_LOG"
}
trap cleanup EXIT

busctl --user status "$SERVICE" >/dev/null 2>&1 && {
    echo "SaveFile test failed: $SERVICE is already owned" >&2
    exit 1
}

if grep -q " $DOC_ROOT " /proc/self/mountinfo 2>/dev/null; then
    fusermount3 -u -z "$DOC_ROOT" || true
fi
rm -f "$READY"

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 240 \
    --test-click 300,160 \
    --test-search-text "" \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.3
HOME="$HOME_DIR" WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-portal" >"$PORTAL_LOG" 2>&1 &
PORTAL_PID=$!

for _ in $(seq 1 100); do
    if busctl --user status "$SERVICE" >/dev/null 2>&1 \
        && [[ -s "$READY" ]] \
        && grep -q " $DOC_ROOT " /proc/self/mountinfo; then
        break
    fi
    sleep 0.05
done
if ! busctl --user status "$SERVICE" >/dev/null 2>&1; then
    echo "SaveFile test failed: service did not appear" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

APP_SCRIPT=$(cat <<'EOS'
set -eu
DOC=/app/home/portal/saved.txt
i=0
while [ ! -e "$DOC" ]; do
    i=$((i + 1))
    if [ "$i" -gt 300 ]; then
        echo "save document did not appear" >&2
        exit 20
    fi
    sleep 0.05
done
printf 'hello from SaveFile\n' > "$DOC"
printf 'ok\n' > "$HOME/save-result.txt"
EOS
)

HOME="$HOME_DIR" XDG_RUNTIME_DIR="$RUNTIME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "$APP_ID" -- \
    /bin/sh -c "$APP_SCRIPT" >"$APP_LOG" 2>&1 &
APP_PID=$!

MARKER="$BINDING_DIR/$APP_ID"
for _ in $(seq 1 100); do
    [[ -s "$MARKER" ]] && break
    sleep 0.05
done
if [[ ! -s "$MARKER" ]]; then
    echo "SaveFile test failed: appd did not bind the document portal" >&2
    cat "$APP_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.FileChooser SaveFile \
    osssa{sv} /org/freedesktop/portal/desktop/request/1/1 \
    "$APP_ID" "" "Save" 1 current_name s saved.txt >"$CALL_LOG" 2>&1 &
CALL_PID=$!

wait "$CALL_PID" || true
CALL_PID=""
set +e
wait "$APP_PID"
APP_STATUS=$?
set -e
APP_PID=""
wait "$COMP_PID" || true
COMP_PID=""

if (( APP_STATUS != 0 )); then
    echo "SaveFile test failed: sandboxed writer exited $APP_STATUS" >&2
    cat "$APP_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

URI="$(grep -o 'file://[^" ]*' "$CALL_LOG" | head -1)"
if [[ "$URI" != "file:///app/home/portal/saved.txt" ]]; then
    echo "SaveFile test failed: unexpected URI '$URI'" >&2
    cat "$CALL_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if [[ "$URI" == *"$HOME_DIR"* ]]; then
    echo "SaveFile test failed: host path leaked into the URI" >&2
    exit 1
fi

if [[ "$(cat "$HOME_DIR/saved.txt" 2>/dev/null)" != "hello from SaveFile" ]]; then
    echo "SaveFile test failed: host file not written through FUSE" >&2
    ls -la "$HOME_DIR" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if [[ ! -s "$HOME_DIR/.local/share/aurora/apps/$APP_ID/home/save-result.txt" ]]; then
    echo "SaveFile test failed: sandbox did not finish" >&2
    cat "$APP_LOG" >&2
    exit 1
fi
if [[ -e "$HOME_DIR/.local/share/aurora/apps/$APP_ID/home/portal/saved.txt" ]]; then
    echo "SaveFile test failed: a copy appeared in the app space" >&2
    exit 1
fi
if [[ ! -s "$OUT" ]]; then
    echo "SaveFile test failed: no screenshot" >&2
    exit 1
fi

# The app exited, so the lifecycle watcher must have revoked its documents.
for _ in $(seq 1 80); do
    if ! busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
        org.aurora.DocumentPortal1 ListDocuments 2>/dev/null | grep -q "$APP_ID"; then
        break
    fi
    sleep 0.05
done
if busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.aurora.DocumentPortal1 ListDocuments 2>/dev/null | grep -q "$APP_ID"; then
    echo "SaveFile test failed: document survived the app exit" >&2
    exit 1
fi
if [[ -e "$DOC_ROOT/$APP_ID/saved.txt" ]]; then
    echo "SaveFile test failed: revoked FUSE path still exists" >&2
    exit 1
fi

echo "SaveFile test passed: $OUT (uri=$URI)"