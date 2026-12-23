#!/usr/bin/env bash
# A4: typed ControlRequest, version negotiation on connect, unified error codes,
# and fault isolation across connections on aurora-control.sock.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp

TMP="$(mktemp -d /tmp/aurora-control-protocol.XXXXXX)"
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

SOCKET="wayland-control-protocol-$$"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --socket "$SOCKET" \
    --size 1280x800 \
    --exit-after-ms 20000 \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!

CONTROL="$XDG_RUNTIME_DIR/aurora-control.sock"
for _ in $(seq 1 80); do
    [[ -S "$CONTROL" ]] && break
    sleep 0.05
done
[[ -S "$CONTROL" ]] || {
    echo "Control protocol test failed: control socket did not appear" >&2
    cat "$TMP/comp.log" >&2
    exit 1
}

python3 - "$CONTROL" "$TMP/denied.png" <<'PY'
import json
import os
import socket
import sys

sock_path, denied_png = sys.argv[1], sys.argv[2]

def raw_roundtrip(lines):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(5)
        s.connect(sock_path)
        reader = s.makefile("r", encoding="utf-8")
        replies = []
        for line in lines:
            s.sendall(line.encode("utf-8") + b"\n")
            raw = reader.readline()
            if not raw:
                break
            reply = json.loads(raw)
            replies.append(reply)
            if not reply.get("ok"):
                break
        return replies

def call(payload, min_v=2, max_v=2):
    hello = json.dumps({"kind": "hello", "min_version": min_v, "max_version": max_v})
    req = payload if isinstance(payload, str) else json.dumps(payload)
    replies = raw_roundtrip([hello, req])
    return replies

# 1. Normal version negotiation + display.list & snapshot.
replies = call({"kind": "display.list"})
assert len(replies) == 2, replies
assert replies[0]["ok"] and replies[0]["version"] == 2, replies[0]
hello_data = json.loads(replies[0]["data"])
assert hello_data == {"version": 2, "min_version": 2, "max_version": 2}, hello_data
assert replies[1]["ok"] and replies[1]["version"] == 2, replies[1]
outputs = json.loads(replies[1]["data"])
assert len(outputs) == 1 and outputs[0]["width"] == 1280, outputs

# 2. Overlapping version range negotiates the highest shared version.
replies = call({"kind": "snapshot"}, min_v=1, max_v=5)
assert len(replies) == 2 and replies[0]["ok"] and replies[0]["version"] == 2, replies
assert replies[1]["ok"], replies[1]

# 3. Incompatible versions (too old, too new, inverted range).
for min_v, max_v in [(1, 1), (99, 100), (3, 2), (0, 2)]:
    replies = raw_roundtrip([json.dumps({"kind": "hello", "min_version": min_v, "max_version": max_v})])
    assert len(replies) == 1, (min_v, max_v, replies)
    r = replies[0]
    assert not r["ok"], r
    assert r["error_code"] == "incompatible_version", r
    assert r["version"] == 2 and r["error"], r

# 4. Request without handshake is rejected with handshake_required.
replies = raw_roundtrip([json.dumps({"kind": "snapshot"})])
assert len(replies) == 1 and not replies[0]["ok"], replies
assert replies[0]["error_code"] == "handshake_required", replies[0]

# 5. Unknown request kind after handshake.
replies = call({"kind": "no.such.command"})
assert len(replies) == 2 and replies[0]["ok"] and not replies[1]["ok"], replies
assert replies[1]["error_code"] == "unknown_request", replies[1]

# 6. Malformed requests (invalid JSON, missing required field, wrong field type, extra field, duplicate hello).
for bad in [
    "{not-json",
    "[]",
    json.dumps({"kind": "display.scale", "output": "Aurora-0"}),
    json.dumps({"kind": "display.scale", "output": "Aurora-0", "scale": "huge"}),
    json.dumps({"kind": "snapshot", "extra": True}),
    json.dumps({"kind": "hello", "min_version": 2, "max_version": 2}),
]:
    replies = call(bad)
    assert len(replies) == 2 and replies[0]["ok"] and not replies[1]["ok"], (bad, replies)
    assert replies[1]["error_code"] == "malformed_request", (bad, replies[1])

# 7. Unauthorized requests (input.* from non-portal, screenshot from untrusted peer).
replies = call({"kind": "input.key", "keycode": 28, "pressed": True})
assert len(replies) == 2 and not replies[1]["ok"], replies
assert replies[1]["error_code"] == "permission_denied", replies[1]
assert replies[1]["error"] == "permission denied", replies[1]

replies = call({"kind": "screenshot", "path": denied_png})
assert len(replies) == 2 and not replies[1]["ok"], replies
assert replies[1]["error_code"] == "permission_denied", replies[1]
assert not os.path.exists(denied_png)

# 8. Invalid argument on a typed request.
replies = call({"kind": "display.attach", "spec": "not-a-spec"})
assert len(replies) == 2 and not replies[1]["ok"], replies
assert replies[1]["error_code"] == "invalid_argument", replies[1]

# 9. Subsequent normal connection still succeeds cleanly after all error cases.
replies = call({"kind": "pointer.apply", "speed": 0.25, "acceleration": True})
assert len(replies) == 2 and replies[0]["ok"] and replies[1]["ok"], replies
payload = json.loads(replies[1]["data"])
assert abs(payload["speed"] - 0.25) < 1e-6 and payload["acceleration"] is True, payload

print("Control protocol test passed: handshake, errors, auth and recovery verified")
PY
