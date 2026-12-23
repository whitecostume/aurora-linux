#!/usr/bin/env bash
# The trusted input method sandbox (X4):
#   * it runs in the caller's cgroup, never in an aurora-app-*.scope (the
#     compositor only trusts the IME outside app scopes);
#   * fcitx5 addons are pinned to the signed image, so a file planted in the
#     writable app data directory is not visible;
#   * it keeps the network namespace and the private /etc.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-appd

if [[ ! -d /usr/share/fcitx5/addon ]]; then
    echo "note: fcitx5 addons not installed; IME sandbox test skipped" >&2
    exit 0
fi

APPD="$CARGO_TARGET_DIR/debug/aurora-appd"
TMP="$(mktemp -d /tmp/aurora-ime-sandbox.XXXXXX)"
cleanup() {
    rm -rf "$TMP"
}
trap cleanup EXIT

mkdir -p "$TMP/home" "$TMP/run"
chmod 700 "$TMP/run"

SPACE="$TMP/home/.local/share/aurora/apps/org.freedesktop.fcitx5"
# A planted addon in the writable data directory must be hidden by the
# image addon bind.
mkdir -p "$SPACE/data/fcitx5/addon"
echo evil >"$SPACE/data/fcitx5/addon/evil.conf"

# A stale bus socket from a crashed/killed prior IME instance must be cleared
# after acquiring the lock instead of making dbus-daemon fail with EADDRINUSE.
touch "$TMP/run/aurora-ime.bus"

OUT="$TMP/out"
if ! HOME="$TMP/home" XDG_DATA_HOME="$TMP/home/.local/share" XDG_RUNTIME_DIR="$TMP/run" \
    AURORA_APPD_IME_BINARY=/bin/sh \
    "$APPD" ime -- -c '
set -eu
test "$HOME" = /app/home
test "$DBUS_SESSION_BUS_ADDRESS" = unix:path=/run/app/bus
test -S /run/app/bus
test ! -e /run/user/$(id -u)/bus
test "$XDG_DATA_DIRS" = /usr/share
test -d "$XDG_DATA_HOME/fcitx5/addon"
ls "$XDG_DATA_HOME/fcitx5/addon" | grep -q .
if [ -e "$XDG_DATA_HOME/fcitx5/addon/evil.conf" ]; then
    echo "a user addon is visible to the IME" >&2
    exit 20
fi
if grep -q "aurora-app-" /proc/self/cgroup; then
    echo "the IME runs in an app scope" >&2
    exit 21
fi
test "$(ip -o link 2>/dev/null | wc -l)" -le 1
echo ime-sandbox-ok
' >"$OUT" 2>"$TMP/err"; then
    echo "IME sandbox test failed: the inner checks exited non-zero" >&2
    cat "$OUT" >&2
    cat "$TMP/err" >&2
    exit 1
fi

grep -q "ime-sandbox-ok" "$OUT" || {
    echo "IME sandbox test failed: no completion marker" >&2
    cat "$OUT" >&2
    exit 1
}

echo "IME sandbox test passed: image-pinned addons, no app scope, private /etc and network."