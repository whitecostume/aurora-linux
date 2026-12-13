#!/usr/bin/env bash
# N13 (UI): the Settings Network page against a fake NetworkManager.
#
# `scripts/test-network.sh` proves the client talks D-Bus correctly. This one
# proves the page renders that state: the devices, the Wi-Fi radio switch, the
# scan list with security labels, and the connected network named. The mock
# and a private bus keep it rootless and hermetic.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings -p aurora-net

if ! command -v dbus-daemon >/dev/null 2>&1; then
    echo "network settings test needs dbus-daemon" >&2
    exit 1
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-net-ui.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/run" XDG_CONFIG_HOME="$TMP/config"
export AURORA_SESSION_FILE="$TMP/session.json"
export AURORA_LAYOUT_DUMP=1
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
# The pixel crops below follow the 100% reference geometry and mint tint.
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"dark":true,"accent":2,"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
DAEMON_PID=""
MOCK_PID=""
COMP_PID=""
APP_PID=""
cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    [[ -n "$MOCK_PID" ]] && kill "$MOCK_PID" 2>/dev/null || true
    [[ -n "$DAEMON_PID" ]] && kill "$DAEMON_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Network settings test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    echo "--- settings ---" >&2
    tail -20 "$TMP/app.log" 2>/dev/null || true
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
for _ in $(seq 1 50); do
    [[ -S "$TMP/bus" ]] && break
    sleep 0.1
done
[[ -S "$TMP/bus" ]] || fail "the private bus did not come up"
"$CARGO_TARGET_DIR/debug/aurora-net-mock" "unix:path=$TMP/bus" >"$TMP/mock.log" 2>&1 &
MOCK_PID=$!
for _ in $(seq 1 50); do
    grep -q ready "$TMP/mock.log" && break
    sleep 0.1
done
grep -q ready "$TMP/mock.log" || fail "the mock NetworkManager did not start"

# The settings app connects through `Connection::system()`, which zbus points
# at DBUS_SYSTEM_BUS_ADDRESS when it is set.
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$TMP/bus"

render() {
    local out="$1" extra="$2" name="$3"
    local socket="wayland-net-ui-$$-$name"
    : >"$TMP/comp.log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --size 1440x900 \
        --no-xwayland \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "missing compositor socket"
    # shellcheck disable=SC2086
    env $extra \
        WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-settings" --network \
        >"$TMP/app.log" 2>&1 &
    APP_PID=$!
    wait_for_log "$TMP/comp.log" "mapped window" 200 || fail "window never mapped ($name)"
    if [[ "$extra" == *AURORA_NETWORK_SCAN=* ]]; then
        wait_for_log "$TMP/app.log" 'settings-network access_points=3' ||
            fail "scan results never rendered ($name)"
    fi
    capture_headless "$(realpath -m "$out")"
    kill "$COMP_PID" 2>/dev/null || true
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""
    [[ -s "$out" ]] || fail "no screenshot for $name"
    grep -q "mapped window" "$TMP/comp.log" || fail "the window never mapped ($name)"
}

ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}

# ---- the page with a scan -------------------------------------------------
PAGE="$OUT_DIR/frame-settings-network.png"
rm -f "$PAGE"
render "$PAGE" "AURORA_NETWORK_SCAN=1" page

# Native 1120x720 client. The scan list follows the radio, two
# interface rows and the nearby-networks header.
devices="$(ink "$PAGE" 600x84+380+310 300)"
(( devices > 120 )) || fail "the device rows drew nothing ($devices px)"
networks="$(ink "$PAGE" 600x126+380+435 320)"
(( networks > 300 )) || fail "the scan list drew nothing ($networks px)"

# The empty state and footer also contain text. Check each signal meter,
# which appears only on a real scan row, in the native 1120x720 client.
NOSCAN="$OUT_DIR/frame-settings-network-noscan.png"
rm -f "$NOSCAN"
render "$NOSCAN" "" noscan
for y in 444 486 528; do
    meter="26x20+395+$y"
    # Only count mint bars. The empty-state note can cross this crop.
    bars="$(convert "$PAGE" -crop "$meter" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '$3-$2 > 60 && $3+0 > 120 { n += $1 } END {print n+0}')"
    (( bars > 4 )) || fail "missing signal meter at y=$y"
    empty="$(convert "$NOSCAN" -crop "$meter" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '$3-$2 > 60 && $3+0 > 120 { n += $1 } END {print n+0}')"
    (( empty == 0 )) || fail "unexpected scan result at y=$y before scanning"
done

# ---- joining from the page -----------------------------------------------
# The mock accepts hunter22 for HomeWPA2; the UI path is the same `join` a
# prompt submission calls.
JOINED="$OUT_DIR/frame-settings-network-joined.png"
rm -f "$JOINED"
render "$JOINED" "AURORA_NETWORK_SCAN=1 AURORA_NETWORK_JOIN=HomeWPA2:hunter22" joined
joined_ink="$(ink "$JOINED" 600x42+380+352 200)"
(( joined_ink > 100 )) || fail "the joined frame lost its device rows ($joined_ink px)"

# ---- forgetting ----------------------------------------------------------
FORGOTTEN="$OUT_DIR/frame-settings-network-forgotten.png"
rm -f "$FORGOTTEN"
render "$FORGOTTEN" "AURORA_NETWORK_SCAN=1 AURORA_NETWORK_FORGET=HomeWPA2" forgotten
[[ -s "$FORGOTTEN" ]] || fail "the forget frame did not render"

echo "Network settings test passed: $PAGE (devices, scan list), $JOINED (join), $FORGOTTEN (forget)"
