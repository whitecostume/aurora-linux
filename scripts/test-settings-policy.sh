#!/usr/bin/env bash
# Permission toggle test: clicking the network switch in Settings must persist
# an app policy and append an audit entry.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-settings

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-settings-policy.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

APP_ID="org.example.Alpha"
HOME_DIR="$(mktemp -d /tmp/aurora-policy-home.XXXXXX)"
SOCKET="wayland-policy-$$"
COMP_LOG="$(mktemp)"
APP_LOG="$(mktemp)"
COMP_PID=""
APP_PID=""

cleanup() {
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$APP_LOG"
}
trap cleanup EXIT

mkdir -p "$HOME_DIR/.local/share/aurora/apps/$APP_ID/home"
mkdir -p "$HOME_DIR/.config/aurora"
printf '%s\n' '{"text_size":100}' >"$HOME_DIR/.config/aurora/settings.json"

# At 100% the first app row's toggle is at (1131, 438) when the
# 1120×720 frame is placed at (95, 43).
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 290 \
    --exit-after-frames 330 \
    --test-place 95,43 --test-click 1131,438 --test-click-frame 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
env -u XDG_DATA_HOME -u XDG_CONFIG_HOME -u XDG_STATE_HOME HOME="$HOME_DIR" \
    WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-settings" --permissions \
    >"$APP_LOG" 2>&1 &
APP_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
APP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Policy toggle test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$APP_LOG" >&2
    exit 1
fi

POLICY="$HOME_DIR/.config/aurora/policies/$APP_ID.json"
if [[ ! -s "$POLICY" ]]; then
    echo "Policy toggle test failed: no policy file at $POLICY" >&2
    cat "$COMP_LOG" >&2
    cat "$APP_LOG" >&2
    exit 1
fi
if ! grep -q '"network": true' "$POLICY"; then
    echo "Policy toggle test failed: network was not granted" >&2
    cat "$POLICY" >&2
    exit 1
fi
if [[ "$(stat -c %a "$POLICY")" != "600" ]]; then
    echo "Policy toggle test failed: policy file is not owner-only" >&2
    exit 1
fi

AUDIT="$HOME_DIR/.local/state/aurora/audit/apps.log"
if ! grep -q '"event":"policy"' "$AUDIT"; then
    echo "Policy toggle test failed: policy change was not audited" >&2
    cat "$AUDIT" >&2
    exit 1
fi

echo "Policy toggle test passed: $OUT (policy=$POLICY)"
