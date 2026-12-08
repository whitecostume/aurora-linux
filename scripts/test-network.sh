#!/usr/bin/env bash
# N13: NetworkManager over D-Bus, end to end.
#
# A real NetworkManager needs root and hardware, so this test runs the real
# client against a fake daemon: `aurora-net-mock` owns the well-known name
# `org.freedesktop.NetworkManager` on a private bus started here. What is under
# test is the part that only breaks against a real bus — property types,
# signature of AddAndActivateConnection2, the GetSettings shape, error names.
#
# The pure decisions (state buckets, security flags, passphrase rules,
# sorting) are unit tested in `crates/aurora-net`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-net

if ! command -v dbus-daemon >/dev/null 2>&1; then
    echo "aurora-net test needs dbus-daemon" >&2
    exit 1
fi

TMP="$(mktemp -d /tmp/aurora-net.XXXXXX)"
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
    echo "Network test failed: $1" >&2
    echo "--- daemon ---" >&2
    sed -n 1,40p "$TMP/daemon.log" 2>/dev/null || true
    echo "--- mock ---" >&2
    sed -n 1,40p "$TMP/mock.log" 2>/dev/null || true
    exit 1
}

# A private bus with no policy in the way: the point is the wire format, not
# D-Bus permissions (NetworkManager's own polkit policy is exercised on a real
# system).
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

"$CARGO_TARGET_DIR/debug/aurora-net-mock" "$ADDRESS" >"$TMP/mock.log" 2>&1 &
MOCK_PID=$!
for _ in $(seq 1 50); do
    grep -q ready "$TMP/mock.log" && break
    sleep 0.1
done
grep -q ready "$TMP/mock.log" || fail "the mock NetworkManager did not start"

net() {
    "$CARGO_TARGET_DIR/debug/aurora-net" --bus "$ADDRESS" "$@"
}

# ---- 1. status ------------------------------------------------------------
STATUS="$(net status --json)"
echo "$STATUS" | grep -q '"name": "eth0"' || fail "status lost the wired device: $STATUS"
echo "$STATUS" | grep -q '"name": "wlan0"' || fail "status lost the Wi-Fi device: $STATUS"
echo "$STATUS" | grep -q '"wireless_enabled": true' || fail "status reports the wrong radio state"
# The wired device is connected; the Wi-Fi one is not.
echo "$STATUS" | grep -q '"state": {' || fail "states are not tagged: $STATUS"

HUMAN="$(net status)"
echo "$HUMAN" | grep -q "Wired · eth0" || fail "the human summary picked the wrong link: $HUMAN"

# ---- 2. the scan list -----------------------------------------------------
LIST="$(net list --json)"
echo "$LIST" | grep -q "CafeOpen" || fail "the open network is missing: $LIST"
echo "$LIST" | grep -q "HomeWPA2" || fail "the WPA2 network is missing"
echo "$LIST" | grep -q "OfficeWPA3" || fail "the WPA3 network is missing"
echo "$LIST" | grep -q '"security": "wpa2"' || fail "WPA2 flags decoded wrong"
echo "$LIST" | grep -q '"security": "wpa3"' || fail "WPA3 flags decoded wrong"
echo "$LIST" | grep -q '"security": "open"' || fail "the open network decoded wrong"
# Strongest first: HomeWPA2 (82) before CafeOpen (55) before OfficeWPA3 (30).
wpa2_line="$(echo "$LIST" | grep -n "HomeWPA2" | cut -d: -f1)"
open_line="$(echo "$LIST" | grep -n "CafeOpen" | cut -d: -f1)"
(( wpa2_line < open_line )) || fail "the scan list is not strongest-first"

# ---- 3. a wrong passphrase is a refusal, not a crash ----------------------
set +e
OUT="$(net connect HomeWPA2 --psk wrong-password 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "a rejected key should exit 3, got $CODE: $OUT"
echo "$OUT" | grep -q "rejected the credentials" || fail "the refusal was not explained: $OUT"

# A malformed passphrase is refused locally, before any call.
set +e
OUT="$(net connect HomeWPA2 --psk short 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "a short passphrase should exit 3, got $CODE"
echo "$OUT" | grep -q "8 to 63" || fail "the length rule was not explained: $OUT"

# ---- 4. connecting --------------------------------------------------------
net connect HomeWPA2 --psk hunter22 >/dev/null || fail "the correct passphrase was refused"
STATUS="$(net status --json)"
echo "$STATUS" | grep -q '"ssid": "HomeWPA2"' || fail "status does not show the joined SSID: $STATUS"
echo "$STATUS" | grep -q '"state": {' || fail "status lost its states"
CONNECTED="$(net status)"
echo "$CONNECTED" | grep -q "Wi-Fi · HomeWPA2" || fail "the summary does not show the connection: $CONNECTED"

# A passphrase read from stdin works the same way (the settings window and any
# script use this rather than putting it in argv).
net disconnect >/dev/null
echo "hunter22" | net connect HomeWPA2 >/dev/null || fail "stdin passphrase refused"
net status | grep -q "Wi-Fi · HomeWPA2" || fail "the stdin connection did not stick"

# ---- 5. forgetting --------------------------------------------------------
net forget HomeWPA2 | grep -q "forgot HomeWPA2" || fail "forget reported nothing"
set +e
OUT="$(net forget HomeWPA2 2>&1)"
CODE=$?
set -e
[[ "$CODE" == "3" ]] || fail "forgetting twice should exit 3, got $CODE"
echo "$OUT" | grep -q "no saved network" || fail "the second forget was not explained: $OUT"

# ---- 6. the radio switch --------------------------------------------------
net wifi off | grep -q "Wi-Fi off" || fail "wifi off said nothing"
net status --json | grep -q '"wireless_enabled": false' || fail "the radio did not switch off"
# The wired link is still up, so the one-line summary correctly keeps
# "Wired · eth0"; the Wi-Fi device itself must read as disconnected.
net status | grep -q "wlan0.*Disconnected" \
    || fail "the Wi-Fi device is not shown as disconnected after the radio switch"
net wifi on | grep -q "Wi-Fi on" || fail "wifi on said nothing"
net status --json | grep -q '"wireless_enabled": true' || fail "the radio did not switch on"

# An unknown command is a usage error, not a success.
set +e
net nonsense >/dev/null 2>&1
CODE=$?
set -e
[[ "$CODE" == "2" ]] || fail "an unknown command should exit 2, got $CODE"

echo "Network test passed: status, scan list, refusal, connect (argv and stdin), forget, radio switch, usage"
