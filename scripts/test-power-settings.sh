#!/usr/bin/env bash
# N16: power policy, end to end.
#
# A headless session has no idle time worth waiting for, so the compositor
# takes a test hook that fabricates it: `--test-idle <seconds>` advances the
# idle clock before the idle policy is evaluated. That exercises the real
# `tick_power` decision, the blanking frame and the log line, and the settings
# file's mtime poll, without a 10-minute sleep.
#
# The unit tests in `aurora_common::power` cover the decision table itself
# (blank/suspend/never/inhibitor/clamping); this proves the compositor acted.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-settings

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-power-settings.XXXXXX)"
COMP_PID=""
APP_PID=""
cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Power settings test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -40 "$TMP/comp.log" 2>/dev/null || true
    exit 1
}

export XDG_CONFIG_HOME="$TMP/config"
mkdir -p "$XDG_CONFIG_HOME/aurora"

# ---- 1. blanking after the configured idle time -------------------------
cat >"$XDG_CONFIG_HOME/aurora/settings.json" <<'EOF'
{
  "dark": true, "accent": 0, "reduce_motion": false, "reduce_transparency": false,
  "displays": [],
  "pointer": { "speed": 0.0, "acceleration": true },
  "power": { "blank_minutes": 10, "suspend_minutes": 30, "inhibit": false }
}
EOF

BLANK_FRAME="$OUT_DIR/frame-power-blanked.png"
rm -f "$BLANK_FRAME"
SOCKET="wayland-power-$$"
: >"$TMP/comp.log"
# 11 minutes of fabricated idle: past the blank timer, short of the suspend
# timer, so exactly one action fires.
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$BLANK_FRAME" \
    --screenshot-frame 80 \
    --exit-after-frames 120 \
    --test-idle 660 \
    --no-xwayland \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
wait "$COMP_PID" || true
COMP_PID=""

grep -q "blanking the display after idling" "$TMP/comp.log" \
    || fail "the compositor did not blank after the configured idle time"
[[ -s "$BLANK_FRAME" ]] || fail "no blanked screenshot"
# The frame must be black: a frozen last frame would leave the wallpaper.
mean="$(convert "$BLANK_FRAME" -format '%[fx:mean]' info:)"
awk -v mean="$mean" 'BEGIN { exit !(mean < 0.01) }' \
    || fail "the blanked frame is not black (mean $mean)"

# ---- 1b. input wakes a blanked display back to the desktop --------------
WAKE_FRAME="$OUT_DIR/frame-power-woke.png"
rm -f "$WAKE_FRAME"
SOCKET="wayland-power-wake-$$"
: >"$TMP/wake.log"
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$WAKE_FRAME" \
    --screenshot-frame 80 \
    --exit-after-frames 120 \
    --test-idle 660 \
    --test-click-frame 30 \
    --test-click 200,200 \
    --no-xwayland \
    >"$TMP/wake.log" 2>&1 &
COMP_PID=$!
wait "$COMP_PID" || true
COMP_PID=""

grep -q "blanking the display after idling" "$TMP/wake.log" \
    || fail "the compositor did not blank before wake test"
grep -q "waking the display" "$TMP/wake.log" \
    || fail "input did not wake the blanked display"
[[ -s "$WAKE_FRAME" ]] || fail "no woken screenshot"
woke_mean="$(convert "$WAKE_FRAME" -format '%[fx:mean]' info:)"
awk -v mean="$woke_mean" 'BEGIN { exit !(mean > 0.05) }' \
    || fail "the woken frame stayed dark (mean $woke_mean)"

# ---- 1c. CanSuspend=no suppresses auto-suspend while keeping blanking ---
cat >"$XDG_CONFIG_HOME/aurora/settings.json" <<'EOF'
{
  "dark": true, "accent": 0, "reduce_motion": false, "reduce_transparency": false,
  "displays": [],
  "pointer": { "speed": 0.0, "acceleration": true },
  "power": { "blank_minutes": 1, "suspend_minutes": 5, "inhibit": false }
}
EOF
SOCKET="wayland-power-nosuspend-$$"
: >"$TMP/nosuspend.log"
AURORA_CAN_SUSPEND=0 \
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --exit-after-frames 100 \
    --test-idle 2400 \
    --no-xwayland \
    >"$TMP/nosuspend.log" 2>&1 &
COMP_PID=$!
wait "$COMP_PID" || true
COMP_PID=""

grep -q "blanking the display after idling" "$TMP/nosuspend.log" \
    || fail "the display did not blank when suspend is unavailable"
grep -q "requesting suspend" "$TMP/nosuspend.log" \
    && fail "the compositor tried to suspend when AURORA_CAN_SUSPEND=0"

# ---- 2. an inhibitor blocks the suspend ---------------------------------
# 40 minutes of idle with "prevent sleep": the screen blanks, nothing sleeps.
cat >"$XDG_CONFIG_HOME/aurora/settings.json" <<'EOF'
{
  "dark": true, "accent": 0, "reduce_motion": false, "reduce_transparency": false,
  "displays": [],
  "pointer": { "speed": 0.0, "acceleration": true },
  "power": { "blank_minutes": 1, "suspend_minutes": 5, "inhibit": true }
}
EOF
SOCKET="wayland-power-inhibit-$$"
: >"$TMP/inhibit.log"
DBUS_SYSTEM_BUS_ADDRESS="unix:path=$TMP/missing-bus" \
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --exit-after-frames 100 \
    --test-idle 2400 \
    --no-xwayland \
    >"$TMP/inhibit.log" 2>&1 &
COMP_PID=$!
wait "$COMP_PID" || true
COMP_PID=""

grep -q "blanking the display after idling" "$TMP/inhibit.log" \
    || fail "the display did not blank with an inhibitor held"
grep -q "requesting suspend" "$TMP/inhibit.log" \
    && fail "the machine tried to sleep while an inhibitor was held"
# At most one failed bus connection per five seconds, even at 120 Hz.
attempts=$(grep -c "could not take a sleep inhibitor" "$TMP/inhibit.log" || true)
(( attempts == 1 )) || fail "unexpected number of inhibitor attempts: $attempts"

# ---- 3. the page renders the timers --------------------------------------
PAGE="$OUT_DIR/frame-settings-power.png"
rm -f "$PAGE"
SOCKET="wayland-power-page-$$"
: >"$TMP/page.log"
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$PAGE" \
    --screenshot-frame 100 \
    --exit-after-frames 150 \
    --no-xwayland \
    >"$TMP/page.log" 2>&1 &
COMP_PID=$!
sleep 0.5
WAYLAND_DISPLAY="$SOCKET" \
    AURORA_POWER_MODE=performance \
    "$CARGO_TARGET_DIR/debug/aurora-settings" --power \
    >"$TMP/app.log" 2>&1 &
APP_PID=$!
wait "$COMP_PID" || true
COMP_PID=""
kill "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
APP_PID=""
[[ -s "$PAGE" ]] || fail "no screenshot of the power page"
grep -q "mapped window" "$TMP/page.log" || fail "the settings window never mapped"
grep -q '"profile"[[:space:]]*:[[:space:]]*"performance"' "$XDG_CONFIG_HOME/aurora/settings.json" \
    || fail "power mode choice did not persist to settings.json: $(cat "$XDG_CONFIG_HOME/aurora/settings.json")"

# The card holds two timer rows and the inhibit switch; check ink in both.
rows="$(convert "$PAGE" -crop 700x120+400+280 +repage -format %c histogram:info:- |
    awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r+g+b > 300) n += $1+0 } END { print n+0 }')"
(( rows > 300 )) || fail "the power page drew no timer rows ($rows px)"

echo "Power settings test passed: $BLANK_FRAME (black frame), inhibitor blocked sleep, $PAGE (page)"
