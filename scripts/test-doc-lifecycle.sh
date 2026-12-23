#!/usr/bin/env bash
# Per-document revocation: while the sandbox is still running and waiting on
# the document, RevokeDocument closes the portal's pinned descriptor and the
# FUSE path disappears. appd then exits normally and the lifecycle watcher
# removes the app's document table.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-picker -p aurora-appd

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]] || ! command -v busctl >/dev/null; then
    echo "note: no session bus or busctl; document lifecycle test skipped" >&2
    exit 0
fi
if [[ ! -e /dev/fuse ]] || ! command -v fusermount3 >/dev/null; then
    echo "note: /dev/fuse unavailable; document lifecycle test skipped" >&2
    exit 0
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-lifecycle-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi
DOC_ROOT="$RUNTIME_DIR/aurora/doc"
READY_FILE="$RUNTIME_DIR/aurora/doc-ready"
BINDING_DIR="$RUNTIME_DIR/aurora/doc-bindings"

OUT="${1:-out/frame-doc-lifecycle.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

APP_ID="org.example.Revoke"
HOME_DIR="$(mktemp -d /tmp/aurora-lifecycle-home.XXXXXX)"
printf 'revocable\n' >"$HOME_DIR/sample.txt"
SERVICE="org.freedesktop.impl.portal.desktop.aurora"
SOCKET="wayland-lifecycle-$$"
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
    echo "Document lifecycle test failed: $SERVICE is already owned" >&2
    exit 1
}
if grep -q " $DOC_ROOT " /proc/self/mountinfo 2>/dev/null; then
    fusermount3 -u -z "$DOC_ROOT" || true
fi
rm -f "$READY_FILE"

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 240 \
    --test-click 297,270 --test-click 664,572 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.3
HOME="$HOME_DIR" WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-portal" >"$PORTAL_LOG" 2>&1 &
PORTAL_PID=$!

for _ in $(seq 1 100); do
    if busctl --user status "$SERVICE" >/dev/null 2>&1 \
        && [[ -s "$READY_FILE" ]] \
        && grep -q " $DOC_ROOT " /proc/self/mountinfo; then
        break
    fi
    sleep 0.05
done
if ! busctl --user status "$SERVICE" >/dev/null 2>&1; then
    echo "Document lifecycle test failed: service did not appear" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

APP_SCRIPT=$(cat <<'EOS'
set -eu
DOC=/app/home/portal/sample.txt
i=0
while [ ! -f "$DOC" ]; do
    i=$((i + 1))
    if [ "$i" -gt 300 ]; then
        echo "document did not appear" >&2
        exit 20
    fi
    sleep 0.05
done
CONTENT=$(cat "$DOC")
if [ "$CONTENT" != "revocable" ]; then
    echo "wrong content: $CONTENT" >&2
    exit 21
fi
echo ready > "$HOME/ready.txt"
i=0
while [ -e "$DOC" ]; do
    i=$((i + 1))
    if [ "$i" -gt 200 ]; then
        echo "revoked=no" > "$HOME/revoke-result.txt"
        exit 22
    fi
    sleep 0.05
done
echo "revoked=yes" > "$HOME/revoke-result.txt"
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
    echo "Document lifecycle test failed: appd did not bind the portal" >&2
    cat "$APP_LOG" >&2
    exit 1
fi

busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.FileChooser OpenFile \
    osssa{sv} /org/freedesktop/portal/desktop/request/1/1 \
    "$APP_ID" "" "Open" 0 >"$CALL_LOG" 2>&1 &
CALL_PID=$!

# Wait until the sandbox has read the document and is waiting for revocation.
# The in-sandbox script allows itself 15 s; a full-suite run can be slower than
# a standalone one (FUSE mount, bubblewrap, cold page cache), so allow the same.
for _ in $(seq 1 400); do
    [[ -s "$HOME_DIR/.local/share/aurora/apps/$APP_ID/home/ready.txt" ]] && break
    sleep 0.05
done
if [[ ! -s "$HOME_DIR/.local/share/aurora/apps/$APP_ID/home/ready.txt" ]]; then
    echo "Document lifecycle test failed: app never read the document" >&2
    cat "$APP_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

REVOKE_LOG="$(busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.aurora.DocumentPortal1 RevokeDocument ss "$APP_ID" sample.txt 2>&1)"
if [[ "$REVOKE_LOG" != "b true" ]]; then
    echo "Document lifecycle test failed: revoke returned '$REVOKE_LOG'" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if [[ -e "$DOC_ROOT/$APP_ID/sample.txt" ]]; then
    echo "Document lifecycle test failed: revoked FUSE path still exists" >&2
    exit 1
fi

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
    echo "Document lifecycle test failed: app exited $APP_STATUS" >&2
    cat "$APP_LOG" >&2
    exit 1
fi
RESULT="$HOME_DIR/.local/share/aurora/apps/$APP_ID/home/revoke-result.txt"
if [[ "$(cat "$RESULT" 2>/dev/null)" != "revoked=yes" ]]; then
    echo "Document lifecycle test failed: app did not observe revocation" >&2
    cat "$RESULT" >&2 || true
    cat "$APP_LOG" >&2
    exit 1
fi
if ! grep -q "revoked document $APP_ID/sample.txt" "$PORTAL_LOG"; then
    echo "Document lifecycle test failed: portal did not audit the revoke" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
# The appd marker is gone, so the lifecycle watcher must also have dropped the
# (already empty) app table; the FUSE path stays unreachable.
for _ in $(seq 1 80); do
    [[ ! -e "$DOC_ROOT/$APP_ID" ]] && break
    sleep 0.05
done
if [[ -e "$DOC_ROOT/$APP_ID/sample.txt" ]]; then
    echo "Document lifecycle test failed: FUSE path survived the app exit" >&2
    exit 1
fi
if [[ ! -s "$OUT" ]]; then
    echo "Document lifecycle test failed: no screenshot" >&2
    exit 1
fi

echo "Document lifecycle test passed: $OUT (per-document revoke + auto-close)"
