#!/usr/bin/env bash
# A3: verify that production (default) aurora-comp builds expose zero test hooks
# while retaining normal control protocol and portal-only input authorization.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp

BIN="$CARGO_TARGET_DIR/debug/aurora-comp"

# 1. Production help output must contain zero --test-* flags.
if "$BIN" --help | grep -q -- '--test-'; then
    echo "Test-hooks isolation failed: production --help exposed a --test-* flag" >&2
    "$BIN" --help >&2
    exit 1
fi

# 2. Every removed/isolated test hook flag must be rejected as an unknown argument.
for flag in \
    "--test-click 10,10" \
    "--test-app-scope" \
    "--test-dnd files->editor" \
    "--test-layout-action 60:click:toast.close" \
    "--test-lock" \
    "--test-idle 600" \
    "--test-mica-checker" \
    "--screenshot-on-dnd"; do
    # shellcheck disable=SC2086
    if "$BIN" --backend headless $flag >/dev/null 2>&1; then
        echo "Test-hooks isolation failed: production binary accepted '$flag'" >&2
        exit 1
    fi
done

# 3. Production binary still boots headlessly and keeps portal-only input gate.
TMP="$(mktemp -d /tmp/aurora-test-hooks.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/run"
export XDG_CONFIG_HOME="$TMP/config"
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/aurora"
chmod 700 "$XDG_RUNTIME_DIR"
COMP_PID=""
cleanup() {
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

"$BIN" --backend headless --no-xwayland --socket "wayland-prod-$$" --exit-after-ms 10000 \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!

CONTROL="$XDG_RUNTIME_DIR/aurora-control.sock"
for _ in $(seq 1 80); do
    [[ -S "$CONTROL" ]] && break
    sleep 0.05
done
[[ -S "$CONTROL" ]] || {
    echo "Test-hooks isolation failed: production control socket did not appear" >&2
    cat "$TMP/comp.log" >&2
    exit 1
}

python3 - "$CONTROL" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as s:
    s.settimeout(5)
    s.connect(sys.argv[1])
    s.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(s.makefile().readline())["ok"]
    s.sendall(b'{"kind":"input.key","keycode":28,"pressed":true}\n')
    reply = json.loads(s.makefile().readline())
    assert not reply["ok"] and reply["error_code"] == "permission_denied", reply
PY

echo "Test-hooks isolation passed: production binary has zero test hooks and keeps portal-only input gate"
