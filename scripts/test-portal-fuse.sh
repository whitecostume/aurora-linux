#!/usr/bin/env bash
# FUSE document portal test:
#  * the portal mounts a real FUSE filesystem in XDG_RUNTIME_DIR,
#  * a sandboxed app sees only its own /app/home/portal directory,
#  * a >4 GiB sparse host file is read at a far offset on demand (no copy),
#  * writes through the portal land in the original host file,
#  * the portal holds the original descriptor, not a delivery copy.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-picker -p aurora-appd

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]] || ! command -v busctl >/dev/null; then
    echo "note: no session bus or busctl; document portal test skipped" >&2
    exit 0
fi
if [[ ! -e /dev/fuse ]] || ! command -v fusermount3 >/dev/null; then
    echo "note: /dev/fuse or fusermount3 unavailable; FUSE document portal test skipped" >&2
    exit 0
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-fuse-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi
DOC_ROOT="$RUNTIME_DIR/aurora/doc"
READY="$RUNTIME_DIR/aurora/doc-ready"
BINDING_DIR="$RUNTIME_DIR/aurora/doc-bindings"

OUT="${1:-out/frame-portal-fuse.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

APP_ID="org.example.Fuse"
HOME_DIR="$(mktemp -d /tmp/aurora-portal-fuse-home.XXXXXX)"
LARGE="$HOME_DIR/large.bin"
SIZE=$((5 * 1024 * 1024 * 1024))
truncate -s "$SIZE" "$LARGE"
printf 'AURORA-FAR' | dd of="$LARGE" bs=1 seek=$((SIZE - 10)) conv=notrunc status=none

SERVICE="org.freedesktop.impl.portal.desktop.aurora"
SOCKET="wayland-portal-fuse-$$"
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
    echo "FUSE portal test failed: $SERVICE is already owned" >&2
    exit 1
}

# The portal unlinks a stale mount itself; make sure a previous aborted run
# cannot leave the test path busy.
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
    --test-click 297,270 --test-click 664,572 \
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
    echo "FUSE portal test failed: service did not appear" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if ! grep -q " $DOC_ROOT " /proc/self/mountinfo; then
    echo "FUSE portal test failed: document filesystem is not mounted" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if [[ ! -s "$READY" ]]; then
    echo "FUSE portal test failed: readiness marker missing" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

# The sandbox starts first and waits for the picked document to appear. appd
# binds this app's FUSE subdirectory over /app/home/portal and records that
# the current mount is in use.
APP_SCRIPT=$(cat <<'EOS'
set -eu
DOC=/app/home/portal/large.bin
i=0
while [ ! -f "$DOC" ]; do
    i=$((i + 1))
    if [ "$i" -gt 300 ]; then
        echo "document did not appear" >&2
        exit 20
    fi
    sleep 0.05
done
SIZE=5368709120
GOT=$(stat -c %s "$DOC")
if [ "$GOT" -ne "$SIZE" ]; then
    echo "wrong size: $GOT" >&2
    exit 21
fi
FAR=$(dd if="$DOC" iflag=skip_bytes,count_bytes skip=$((SIZE - 10)) count=10 bs=1M status=none)
if [ "$FAR" != "AURORA-FAR" ]; then
    echo "far read mismatch: $FAR" >&2
    exit 22
fi
printf 'AURORA-WROTE' | dd of="$DOC" bs=1 conv=notrunc status=none
{
    echo "size=$SIZE"
    echo "far=$FAR"
    echo "fstype=$(stat -f -c %T /app/home/portal)"
} > "$HOME/result.txt"
# Keep the sandbox alive until the test has checked the portal's pinned fd.
while [ ! -e "$HOME/release" ]; do
    sleep 0.05
done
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
    echo "FUSE portal test failed: appd did not bind the document portal" >&2
    cat "$APP_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.freedesktop.impl.portal.FileChooser OpenFile \
    osssa{sv} /org/freedesktop/portal/desktop/request/1/1 \
    "$APP_ID" "" "Open" 0 >"$CALL_LOG" 2>&1 &
CALL_PID=$!

wait "$CALL_PID" || true
CALL_PID=""

# Wait for the sandbox to finish reading/writing while it is still alive.
RESULT="$HOME_DIR/.local/share/aurora/apps/$APP_ID/home/result.txt"
for _ in $(seq 1 100); do
    [[ -s "$RESULT" ]] && break
    sleep 0.05
done

URI="$(grep -o 'file://[^" ]*' "$CALL_LOG" | head -1)"
if [[ "$URI" != "file:///app/home/portal/large.bin" ]]; then
    echo "FUSE portal test failed: unexpected URI '$URI'" >&2
    cat "$CALL_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if [[ "$URI" == *"$HOME_DIR"* ]]; then
    echo "FUSE portal test failed: host path leaked into the URI" >&2
    exit 1
fi

if ! grep -q '^size=5368709120$' "$RESULT" 2>/dev/null; then
    echo "FUSE portal test failed: sandbox did not report the document size" >&2
    cat "$RESULT" 2>/dev/null >&2 || true
    cat "$APP_LOG" >&2
    exit 1
fi
if ! grep -q '^far=AURORA-FAR$' "$RESULT"; then
    echo "FUSE portal test failed: far-offset read did not reach the app" >&2
    cat "$RESULT" >&2
    exit 1
fi
if ! grep -q '^fstype=fuseblk$' "$RESULT"; then
    echo "FUSE portal test failed: /app/home/portal is not the FUSE mount" >&2
    cat "$RESULT" >&2
    exit 1
fi

# The write from inside the sandbox must be visible in the original host file.
GOT_FIRST="$(dd if="$LARGE" iflag=count_bytes count=12 bs=1M status=none)"
if [[ "$GOT_FIRST" != "AURORA-WROTE" ]]; then
    echo "FUSE portal test failed: write-through did not reach the original" >&2
    printf 'got: %q\n' "$GOT_FIRST" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
GOT_FAR="$(dd if="$LARGE" iflag=skip_bytes,count_bytes skip=$((SIZE - 10)) count=10 bs=1M status=none)"
if [[ "$GOT_FAR" != "AURORA-FAR" ]]; then
    echo "FUSE portal test failed: original changed outside the written range" >&2
    exit 1
fi

# No 4 GiB copy is made: the app space has no document and the portal holds
# an open descriptor for the original instead.
SPACE="$HOME_DIR/.local/share/aurora/apps/$APP_ID"
if [[ -e "$SPACE/home/portal/large.bin" ]]; then
    echo "FUSE portal test failed: a copy appeared in the app space" >&2
    exit 1
fi
if ! ls -l "/proc/$PORTAL_PID/fd" 2>/dev/null | grep -q "large.bin"; then
    echo "FUSE portal test failed: portal does not hold the original file open" >&2
    ls -l "/proc/$PORTAL_PID/fd" >&2 || true
    exit 1
fi
USED="$(du -sb "$SPACE" | cut -f1)"
if (( USED > 64 * 1024 * 1024 )); then
    echo "FUSE portal test failed: app space grew to $USED bytes" >&2
    exit 1
fi

# Let the sandbox exit; the lifecycle watcher should then drop its documents.
touch "$SPACE/home/release"
set +e
wait "$APP_PID"
APP_STATUS=$?
set -e
APP_PID=""
wait "$COMP_PID" || true
COMP_PID=""
if (( APP_STATUS != 0 )); then
    echo "FUSE portal test failed: sandboxed reader exited $APP_STATUS" >&2
    cat "$APP_LOG" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
for _ in $(seq 1 80); do
    ! busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
        org.aurora.DocumentPortal1 ListDocuments 2>/dev/null | grep -q "$APP_ID" && break
    sleep 0.05
done
if busctl --user call "$SERVICE" /org/freedesktop/portal/desktop \
    org.aurora.DocumentPortal1 ListDocuments 2>/dev/null | grep -q "$APP_ID"; then
    echo "FUSE portal test failed: document survived the app exit" >&2
    exit 1
fi

# SIGTERM unmounts the FUSE filesystem and removes the readiness marker.
kill -TERM "$PORTAL_PID" 2>/dev/null || true
for _ in $(seq 1 100); do
    kill -0 "$PORTAL_PID" 2>/dev/null || break
    sleep 0.05
done
wait "$PORTAL_PID" 2>/dev/null || true
PORTAL_PID=""
if grep -q " $DOC_ROOT " /proc/self/mountinfo; then
    echo "FUSE portal test failed: mount survived portal shutdown" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
if [[ -e "$READY" ]]; then
    echo "FUSE portal test failed: readiness marker survived shutdown" >&2
    exit 1
fi

if [[ ! -s "$OUT" ]]; then
    echo "FUSE portal test failed: no screenshot" >&2
    exit 1
fi

echo "FUSE document portal test passed: $OUT (uri=$URI)"
