#!/usr/bin/env bash
# Round 5 (A6) third-party Wayland protocol compatibility & security-context
# isolation test.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

TMP="$(mktemp -d /tmp/aurora-compat.XXXXXX)"
COMP_PID=""
cleanup() {
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$TMP/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"

# 1. Ordinary client sees all 11 required third-party Wayland globals and zero
#    trusted-only data-control globals.
SOCKET="wayland-compat-$$"
"$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
    --socket "$SOCKET" --exit-after-frames 120 >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
wait_for_socket "$SOCKET"
OUT="$(WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-test-client" --probe-compat)"
echo "$OUT"
grep -q "compat-globals-ok count=11" <<<"$OUT"
kill "$COMP_PID" 2>/dev/null || true
wait "$COMP_PID" 2>/dev/null || true
COMP_PID=""

# 2. Sandboxed client (`--test-app-scope`) must NOT see `wp_security_context_manager_v1`
#    or trusted layer/data-control globals.
SOCKET2="wayland-compat-sandbox-$$"
"$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
    --test-app-scope --socket "$SOCKET2" --exit-after-frames 120 >"$TMP/comp-sandbox.log" 2>&1 &
COMP_PID=$!
wait_for_socket "$SOCKET2"
if WAYLAND_DISPLAY="$SOCKET2" "$CARGO_TARGET_DIR/debug/aurora-test-client" --probe-compat >"$TMP/sandbox.out" 2>&1; then
    echo "FAIL: sandboxed client unexpectedly saw wp_security_context_manager_v1" >&2
    exit 1
fi
grep -q "missing required Round 5 Wayland global: wp_security_context_manager_v1" "$TMP/sandbox.out"
echo "Round 5 third-party compat passed: 11 globals advertised, trusted globals hidden, security-context sandbox-gated"
