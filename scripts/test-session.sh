#!/usr/bin/env bash
# Session restore: a saved layout is applied when the same app-id maps again.
#
#   run 1: no saved layout -> the first window maps at the default (96,96);
#          the compositor must write org.aurora.TestClient into session.json.
#   run 2: a hand-written layout at (300,200) must place the window there.
#   run 3: a CSD window saved at (0,0) must restore inside the shell work area.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

DEFAULT_OUT="${1:-out/frame-session-default.png}"
RESTORED_OUT="${2:-out/frame-session-restored.png}"
mkdir -p "$(dirname "$DEFAULT_OUT")" "$(dirname "$RESTORED_OUT")"
rm -f "$DEFAULT_OUT" "$RESTORED_OUT"

STATE_DIR="$(mktemp -d /tmp/aurora-session-state.XXXXXX)"
SESSION_FILE="$STATE_DIR/aurora/session.json"
COMP_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$STATE_DIR"
    rm -f "${COMP_LOG:-}"
}
trap cleanup EXIT

run_scene() {
    local out="$1"
    shift
    rm -f "${COMP_LOG:-}"
    COMP_LOG="$(mktemp)"
    SOCKET="wayland-session-$$-$RANDOM"
    AURORA_SESSION_FILE="$SESSION_FILE" \
        RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --size 1440x900 \
        --socket "$SOCKET" \
        --screenshot "$out" \
        --screenshot-frame 100 \
        --exit-after-frames 160 \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!
    sleep 0.4
    WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-test-client" "$@" \
        >/dev/null 2>&1 &
    CLIENT_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
}

fail() {
    echo "Session test failed: $1" >&2
    cat "$COMP_LOG" >&2 || true
    [[ -f "$SESSION_FILE" ]] && { echo "--- session.json ---" >&2; cat "$SESSION_FILE" >&2; }
    exit 1
}

# --- run 1: default placement and persistence ---------------------------
run_scene "$DEFAULT_OUT"
[[ -s "$DEFAULT_OUT" ]] || fail "missing default-placement screenshot"
grep -q "mapped window" "$COMP_LOG" || fail "the client never mapped"
[[ -f "$SESSION_FILE" ]] || fail "no session file was written"

grep -q '"app_id": "org.aurora.TestClient"' "$SESSION_FILE" \
    || fail "the session file does not remember the test client"
grep -q '"x": 96' "$SESSION_FILE" || fail "the default x=96 was not persisted"
grep -q '"y": 96' "$SESSION_FILE" || fail "the default y=96 was not persisted"
# Client size is stored, not the decorated frame.
grep -q '"width": 800' "$SESSION_FILE" || fail "the client width 800 was not persisted"
grep -q '"height": 520' "$SESSION_FILE" || fail "the client height 520 was not persisted"

# Content sample inside the client at the default position:
# x = 96 + 1 border + 100, y = 96 + 36 titlebar + 100.
read -r dr dg db <<<"$(convert "$DEFAULT_OUT" -format \
    '%[fx:int(255*p{197,232}.r)] %[fx:int(255*p{197,232}.g)] %[fx:int(255*p{197,232}.b)]' info:)"
(( db > 150 && dg > 60 && dr < 140 )) \
    || fail "default window content is not at (197,232): $dr,$dg,$db"

# --- run 2: hand-written layout must be applied -------------------------
mkdir -p "$(dirname "$SESSION_FILE")"
cat >"$SESSION_FILE" <<'EOF'
{
  "windows": [
    {
      "app_id": "org.aurora.TestClient",
      "workspace": 0,
      "x": 300,
      "y": 200,
      "width": 800,
      "height": 520,
      "maximized": false
    }
  ]
}
EOF

run_scene "$RESTORED_OUT"
[[ -s "$RESTORED_OUT" ]] || fail "missing restored screenshot"

# Restored content point: x = 300 + 1 + 100, y = 200 + 36 + 100.
read -r rr rg rb <<<"$(convert "$RESTORED_OUT" -format \
    '%[fx:int(255*p{401,336}.r)] %[fx:int(255*p{401,336}.g)] %[fx:int(255*p{401,336}.b)]' info:)"
(( rb > 150 && rg > 60 && rr < 140 )) \
    || fail "restored window content is not at (401,336): $rr,$rg,$rb"

# The old default spot must now be the wallpaper, not the client.
read -r or og ob <<<"$(convert "$RESTORED_OUT" -format \
    '%[fx:int(255*p{197,232}.r)] %[fx:int(255*p{197,232}.g)] %[fx:int(255*p{197,232}.b)]' info:)"
if (( ob > 150 && og > 60 && or < 140 )); then
    fail "the window is still at the default position after restore"
fi

# The client draws its own chrome. A saved (0,0) frame would have an
# inaccessible titlebar under the 32 px ribbon and overlap the Dock.
CSD_OUT="$(dirname "$RESTORED_OUT")/frame-session-csd-work-area.png"
cat > "$SESSION_FILE" <<'EOF'
{"windows":[{"app_id":"org.aurora.TestClient","workspace":0,"x":0,"y":0,"width":800,"height":520,"maximized":false}]}
EOF
run_scene "$CSD_OUT" --csd
[[ $(identify -format '%wx%h' "$CSD_OUT") == 1440x900 ]] || fail "missing reference-size CSD scene"
grep -q '"x": 88' "$SESSION_FILE" || fail "restored CSD overlapped the Dock"
grep -q '"y": 32' "$SESSION_FILE" || fail "restored CSD overlapped the ribbon"

echo "Session test passed: default (96,96), restored (300,200), CSD work area (88,32)"
