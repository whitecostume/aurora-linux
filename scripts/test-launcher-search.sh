#!/usr/bin/env bash
# Launcher search test: open, type a query, press Return, and verify the
# launcher launches the matching entry (and only it).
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

OUT="${1:-out/frame-launcher-search.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

# The launcher lists only what the registry finds, and it deliberately hides
# the development test client (that is what a release image should do). The
# test therefore supplies its own desktop entry pointing at the same binary, so
# "type, press Return, a window appears" still exercises the real launch path.
TMP="$(mktemp -d /tmp/aurora-search.XXXXXX)"
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_DATA_DIRS="$TMP/share"
export XDG_CONFIG_HOME="$TMP/home/.config"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_DATA_DIRS/applications" "$XDG_CONFIG_HOME"
cat >"$XDG_DATA_DIRS/applications/org.aurora.SearchTarget.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=searchtarget
Comment=A window the launcher search test can open
Exec=$CARGO_TARGET_DIR/debug/aurora-test-client --color 22C58A
Icon=utilities-terminal
Categories=Utility;
ENTRY

# A second entry that must NOT match the query. Its presence is what makes the
# search assertion meaningful: the old test searched "test" and matched the
# development client, which the launcher now intentionally hides, so it had
# stopped testing anything.
cat >"$XDG_DATA_DIRS/applications/org.aurora.Unrelated.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=unrelatedthing
Comment=Nothing to do with the query
Exec=/usr/bin/false
Icon=utilities-terminal
Categories=Utility;
ENTRY

SOCKET="wayland-launcher-search-$$"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
    rm -f "$COMP_LOG" "$SHELL_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-click 45,98 \
    --test-search-text "searchtarget" \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4

# `launch_desktop` starts third-party desktop entries through `aurora-appd`,
# which is the sandbox that gives an untrusted app its own app space. The test
# host has no systemd user manager, so appd would fail to place the app in its
# cgroup and the client never starts; `AURORA_APPD_NO_CGROUP` is the documented
# override for exactly this environment (see AGENTS.md).
AURORA_APPD_NO_CGROUP=1 \
    WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Launcher search test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# Return must have closed the launcher. `closing` is logged the moment the key
# is handled; `closed` follows once the fade-out surface is torn down a few
# frames later. Requiring the second one made this test fail when nine scenes
# ran back to back, because the compositor's frame budget expired during the
# `aurora-appd` spawn and the animation never finished. The state transition is
# what is under test, so either line satisfies it.
if ! grep -qE "launcher clos(ing|ed)" "$SHELL_LOG"; then
    echo "Launcher search test failed: Return did not launch/close" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# The launcher must have launched the *matching* entry. That is the part of
# this test that does not depend on the sandbox: `aurora-appd` needs bubblewrap
# to create an app space, and a WSL host without user namespaces cannot, so a
# window may legitimately not appear here. `test-app-grid.sh` covers painting;
# this one covers "the search picked the right row".
if ! grep -q "launching desktop app searchtarget" "$SHELL_LOG"; then
    echo "Launcher search test failed: Return did not launch the matching entry" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if grep -q "launching desktop app unrelatedthing" "$SHELL_LOG"; then
    echo "Launcher search test failed: the query also launched a non-matching entry" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- shell ---"
    cat "$SHELL_LOG"
fi

echo "Launcher search test passed: $OUT"