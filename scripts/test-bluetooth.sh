#!/usr/bin/env bash
# N14: BlueZ over D-Bus, end to end.
#
# A real adapter needs kernel hardware, so this test runs the real client
# against a fake BlueZ that owns `org.bluez` on a private bus. What it proves is
# the part that only breaks on a real bus: the `GetManagedObjects` dictionary
# shape, `Properties.Set` for power, the discovery methods, the agent
# registration pairing requires, and `RemoveDevice`.
#
# The pure decisions (icon mapping, ordering, address validation, the panel
# summary, RSSI bars) are unit tested in `crates/aurora-bt`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-bt

if ! command -v dbus-daemon >/dev/null 2>&1; then
    echo "aurora-bt test needs dbus-daemon" >&2
    exit 1
fi

TMP="$(mktemp -d /tmp/aurora-bt.XXXXXX)"
DAEMON_PID=""
MOCK_PID=""
cleanup() {
    [[ -n "$MOCK_PID" ]] && kill "$MOCK_PID" 2>/dev/null || true
    [[ -n "$DAEMON_PID" ]] && kill "$DAEMON_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Bluetooth test failed: $1" >&2
    echo "--- daemon ---" >&2
    sed -n 1,40p "$TMP/daemon.log" 2>/dev/null || true
    echo "--- mock ---" >&2
    sed -n 1,40p "$TMP/mock.log" 2>/dev/null || true
    exit 1
}

cat >"$TMP/session.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$TMP/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_type="method_call"/>
    <allow send_type="signal"/>
    <allow send_type="method_return"/>
    <allow send_type="error"/>
    <allow receive_type="method_call"/>
    <allow receive_type="signal"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
    <allow eavesdrop="true"/>
  </policy>
</busconfig>
EOF

dbus-daemon --config-file="$TMP/session.conf" --nofork >"$TMP/daemon.log" 2>&1 &
DAEMON_PID=$!
ADDRESS="unix:path=$TMP/bus"
for _ in $(seq 1 50); do
    [[ -S "$TMP/bus" ]] && break
    sleep 0.1
done
[[ -S "$TMP/bus" ]] || fail "the private bus did not come up"

"$CARGO_TARGET_DIR/debug/aurora-bt-mock" "$ADDRESS" >"$TMP/mock.log" 2>&1 &
MOCK_PID=$!
for _ in $(seq 1 50); do
    grep -q ready "$TMP/mock.log" && break
    sleep 0.1
done
grep -q ready "$TMP/mock.log" || fail "the mock BlueZ did not start"

bt() {
    "$CARGO_TARGET_DIR/debug/aurora-bt" --bus "$ADDRESS" "$@"
}

# ---- 1. the tree ----------------------------------------------------------
STATUS="$(bt status --json)"
echo "$STATUS" | grep -q '"address": "00:11:22:33:44:55"' || fail "status lost the adapter: $STATUS"
echo "$STATUS" | grep -q '"powered": false' || fail "the adapter should start powered off"
echo "$STATUS" | grep -q "Aurora Buds" || fail "status lost the headset"
echo "$STATUS" | grep -q "Aurora Keyboard" || fail "status lost the keyboard"
echo "$STATUS" | grep -q '"kind": "headset"' || fail "the audio-headset icon did not map"
echo "$STATUS" | grep -q '"kind": "keyboard"' || fail "the input-keyboard icon did not map"
bt status | grep -q "Bluetooth off" || fail "the summary does not report the adapter off"

# ---- 2. nothing works while powered off -----------------------------------
set +e
OUT="$(bt scan 0 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "scanning with the adapter off should exit 3, got $CODE: $OUT"
echo "$OUT" | grep -q "turn Bluetooth on" || fail "the refusal was not explained: $OUT"

set +e
OUT="$(bt pair "Aurora Buds" 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "pairing with the adapter off should exit 3, got $CODE: $OUT"

# ---- 3. power and discovery ----------------------------------------------
bt power on | grep -q "Bluetooth on" || fail "power on said nothing"
bt status --json | grep -q '"powered": true' || fail "the adapter did not power on"
bt scan 0 | grep -q "scanning" || fail "scan did not start"
bt status --json | grep -q '"discovering": true' || fail "discovery did not start"
bt status | grep -q "Bluetooth · scanning" || fail "the summary does not report scanning"

# ---- 4. pairing uses an agent and connects audio -------------------------
bt pair "Aurora Buds" | grep -q "paired and connected" \
    || fail "the headset did not pair and connect"
STATUS="$(bt status --json)"
echo "$STATUS" | grep -q '"paired": true' || fail "the headset is not marked paired: $STATUS"
echo "$STATUS" | grep -q '"connected": true' || fail "the headset is not marked connected"
bt status | grep -q "Bluetooth · Aurora Buds" || fail "the summary does not name the headset"

# A second pair is a refusal, not a silent success.
set +e
OUT="$(bt pair "Aurora Buds" 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "pairing an already-paired device should exit 3, got $CODE"
echo "$OUT" | grep -q "already paired" || fail "the second pair was not explained: $OUT"

# ---- 5. a device that refuses to connect --------------------------------
# The keyboard pairs (it is not audio, so no automatic connect), and a manual
# connect fails with a profile error that must surface as a refusal.
bt pair "Aurora Keyboard" | grep -q "paired" || fail "the keyboard did not pair"
set +e
OUT="$(bt connect "Aurora Keyboard" 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "the keyboard's connect failure should exit 3, got $CODE: $OUT"
echo "$OUT" | grep -q "did not accept" || fail "the connect failure was not explained: $OUT"

# ---- 6. disconnect and forget -------------------------------------------
bt disconnect "Aurora Buds" | grep -q "disconnected from" || fail "disconnect said nothing"
bt status --json | grep -q '"connected": false' || fail "the headset is still connected"

bt forget "Aurora Buds" | grep -q "forgot" || fail "forget said nothing"
bt status --json | grep -q "Aurora Buds" \
    && fail "the device survived forget"

# A device that is gone is a refusal.
set +e
OUT="$(bt forget "Aurora Buds" 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "forgetting a gone device should exit 3, got $CODE"
echo "$OUT" | grep -q "no device named" || fail "the missing device was not explained: $OUT"

# ---- 7. usage -------------------------------------------------------------
set +e
bt nonsense >/dev/null 2>&1
CODE=$?
set -e
[[ "$CODE" == "2" ]] || fail "an unknown command should exit 2, got $CODE"

echo "Bluetooth test passed: tree, powered-off refusal, power, discovery, agent pairing, connect failure, disconnect, forget, usage"
