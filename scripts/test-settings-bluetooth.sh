#!/usr/bin/env bash
# N14 (UI): the Settings Bluetooth page against a fake BlueZ.
#
# `scripts/test-bluetooth.sh` proves the client's D-Bus calls; this proves the
# page renders the adapter, the power switch and the discovered devices. The
# page shells out to `aurora-bt`, so the binary has to be on the path the
# settings window resolves — both live in the same target directory.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings -p aurora-bt

if ! command -v dbus-daemon >/dev/null 2>&1; then
    echo "bluetooth settings test needs dbus-daemon" >&2
    exit 1
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-bt-ui.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/run" XDG_CONFIG_HOME="$TMP/config"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
# The pixel crops below follow the 100% reference geometry.
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"dark":true,"accent":2,"text_size":100,"reduce_motion":true}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
export AURORA_LAYOUT_DUMP=1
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
    echo "Bluetooth settings test failed: $1" >&2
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
"$CARGO_TARGET_DIR/debug/aurora-bt-mock" "unix:path=$TMP/bus" >"$TMP/mock.log" 2>&1 &
MOCK_PID=$!
for _ in $(seq 1 50); do
    grep -q ready "$TMP/mock.log" && break
    sleep 0.1
done
grep -q ready "$TMP/mock.log" || fail "the mock BlueZ did not start"

render() {
    local out="$1" extra="$2" name="$3"
    local socket="wayland-bt-ui-$$-$name"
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
    # The page runs `aurora-bt`, which honours AURORA_BT_BUS for the private bus.
    # shellcheck disable=SC2086
    env AURORA_BT_BUS="unix:path=$TMP/bus" $extra \
        WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-settings" --bluetooth \
        >"$TMP/app.log" 2>&1 &
    APP_PID=$!
    wait_for_log "$TMP/comp.log" "mapped window" 200 || fail "window never mapped ($name)"
    if [[ "$extra" == *AURORA_BLUETOOTH_POWER=* ]]; then
        wait_for_log "$TMP/app.log" 'settings-bluetooth powered=true devices=2' ||
            fail "Bluetooth results never rendered ($name)"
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

# Saturated pixels inside a crop: the power switch changes from grey to the
# accent, which is the one thing that must differ between the off and on
# frames.
#
# This used to count "accent-blue" (b > 180, blue far above red and green),
# which silently stopped matching when P0 moved the accent to mint — every
# assertion here was passing on zero pixels. Saturation is the property that
# holds for all four accents: the off switch is grey, the on switch is not.
accent() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            hi = r; if (g > hi) hi = g; if (b > hi) hi = b;
            lo = r; if (g < lo) lo = g; if (b < lo) lo = b;
            if (hi - lo > 60 && hi > 120) n += $1+0 } END { print n+0 }'
}

# ---- the page, adapter off -----------------------------------------------
OFF_PAGE="$OUT_DIR/frame-settings-bluetooth-off.png"
rm -f "$OFF_PAGE"
render "$OFF_PAGE" "" off

adapter_ink="$(ink "$OFF_PAGE" 770x83+381+227 300)"
(( adapter_ink > 120 )) || fail "the adapter card drew nothing ($adapter_ink px)"

# ---- powered on and scanned ----------------------------------------------
# The hook powers on the adapter and starts discovery. The switch must take
# the accent color and the devices must be listed.
ON_PAGE="$OUT_DIR/frame-settings-bluetooth-on.png"
rm -f "$ON_PAGE"
render "$ON_PAGE" "AURORA_BLUETOOTH_POWER=1 AURORA_BLUETOOTH_SCAN=1" on

# Native 1120x720 Settings client, power switch at the right of Scan.
off_switch="$(accent "$OFF_PAGE" 36x24+1113+232)"
on_switch="$(accent "$ON_PAGE" 36x24+1113+232)"
(( on_switch > off_switch + 60 )) \
    || fail "the power switch did not turn on ($on_switch vs $off_switch px)"

# The device rows sit below the adapter's own row.
devices_ink="$(ink "$ON_PAGE" 500x84+381+311 250)"
(( devices_ink > 120 )) || fail "the device list is empty after scanning ($devices_ink px)"

# ---- pairing via the page ------------------------------------------------
PAIRED_PAGE="$OUT_DIR/frame-settings-bluetooth-paired.png"
rm -f "$PAIRED_PAGE"
render "$PAIRED_PAGE" "AURORA_BLUETOOTH_POWER=1 AURORA_BLUETOOTH_SCAN=1 AURORA_BLUETOOTH_PAIR=AA:BB:CC:DD:EE:01" paired
paired_ink="$(ink "$PAIRED_PAGE" 500x84+381+311 250)"
(( paired_ink > 120 )) || fail "the paired frame lost its device rows ($paired_ink px)"

echo "Bluetooth settings test passed: $OFF_PAGE (adapter), $ON_PAGE (devices), $PAIRED_PAGE (pair)"
