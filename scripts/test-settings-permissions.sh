#!/usr/bin/env bash
# Settings Permissions tab: render with no sandbox data and with two app
# spaces plus audit entries; the dynamic content must change the frame.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

EMPTY="${1:-out/frame-settings-permissions-empty.png}"
DATA_OUT="${2:-out/frame-settings-permissions.png}"
mkdir -p "$(dirname "$EMPTY")" "$(dirname "$DATA_OUT")"
rm -f "$EMPTY" "$DATA_OUT"

EMPTY_HOME="$(mktemp -d /tmp/aurora-settings-empty.XXXXXX)"
DATA_HOME="$(mktemp -d /tmp/aurora-settings-data.XXXXXX)"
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
    rm -rf "$EMPTY_HOME" "$DATA_HOME"
    rm -f "$COMP_LOG" "$APP_LOG"
}
trap cleanup EXIT

APPS="$DATA_HOME/.local/share/aurora/apps"
mkdir -p "$APPS/org.example.Alpha" "$APPS/org.example.Beta"
mkdir -p "$DATA_HOME/.config/aurora/policies"
cat >"$DATA_HOME/.config/aurora/policies/org.example.Alpha.json" <<'JSON'
{ "network": true, "wayland": true, "gpu": false, "memory_max_mb": 512 }
JSON
AUDIT="$DATA_HOME/.local/state/aurora/audit"
mkdir -p "$AUDIT"
cat >"$AUDIT/apps.log" <<'JSON'
{"time":1700000000,"id":"org.example.Alpha","app_space":"/tmp/a","program":"alpha","policy":{"network":true}}
{"time":1700000100,"id":"org.example.Beta","app_space":"/tmp/b","program":"beta","policy":{"network":false}}
JSON

run_scene() {
    local home="$1"
    local out="$2"
    local socket="wayland-settings-perms-$$-$RANDOM"
    COMP_LOG="$(mktemp)"

    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 120 \
        --exit-after-frames 240 \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!

    sleep 0.4
    env -u XDG_DATA_HOME -u XDG_CONFIG_HOME -u XDG_STATE_HOME HOME="$home" \
        WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-settings" --permissions \
        >"$APP_LOG" 2>&1 &
    APP_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""

    if [[ ! -s "$out" ]]; then
        echo "Settings permissions test failed: no screenshot for $out" >&2
        cat "$COMP_LOG" >&2
        cat "$APP_LOG" >&2
        exit 1
    fi
    rm -f "$COMP_LOG"
    COMP_LOG=""
}

run_scene "$EMPTY_HOME" "$EMPTY"
run_scene "$DATA_HOME" "$DATA_OUT"

different="$(compare -metric AE "$EMPTY" "$DATA_OUT" null: 2>&1 || true)"
if (( different < 500 )); then
    echo "Settings permissions test failed: dynamic content differs by only $different pixels" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "empty: $EMPTY"
    echo "data:  $DATA_OUT"
fi

echo "Settings permissions test passed: $DATA_OUT (differing pixels=$different)"