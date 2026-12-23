#!/usr/bin/env bash
# Input-method trust gate + text-input-v3 test:
#  * only the trusted aurora-ime executable can bind input-method-v2;
#  * a text field receives preedit and commit events from the IME;
#  * the IME keyboard grab receives injected keys;
#  * the candidate popup surface is composited above the window.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-ime

OUT="${1:-out/frame-ime.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-ime-$$"
COMP_LOG="$(mktemp)"
APP_LOG="$(mktemp)"
IME_LOG="$(mktemp)"
FAKE_LOG="$(mktemp)"
STATE="$(mktemp)"
rm -f "$STATE"
COMP_PID=""
APP_PID=""
IME_PID=""

cleanup() {
    if [[ -n "$IME_PID" ]]; then
        kill "$IME_PID" 2>/dev/null || true
    fi
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
        wait "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$APP_LOG" "$IME_LOG" "$IME_LOG.stderr" "$FAKE_LOG" "$STATE"
    rm -f "$CARGO_TARGET_DIR/debug/aurora-ime-fake"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 130 \
    --exit-after-frames 240 \
    --test-click 300,200 \
    --test-ime \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/$SOCKET" ]] && break
    sleep 0.05
done
if [[ ! -S "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/$SOCKET" ]]; then
    echo "IME test failed: compositor socket did not appear" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-text-input" --out "$STATE" \
    >"$APP_LOG" 2>&1 &
APP_PID=$!
sleep 0.2

WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-ime" --log "$IME_LOG" \
    >"$IME_LOG.stderr" 2>&1 &
IME_PID=$!

# The compositor injects the click and the two IME keys on fixed frames.
for _ in $(seq 1 100); do
    if grep -q '^commit=你好$' "$STATE" 2>/dev/null; then
        break
    fi
    sleep 0.05
done

if ! grep -q '^commit=你好$' "$STATE" 2>/dev/null; then
    echo "IME test failed: text field did not receive the committed string" >&2
    echo "--- state" >&2; cat "$STATE" >&2 || true
    echo "--- ime" >&2; cat "$IME_LOG" "$IME_LOG.stderr" >&2 || true
    echo "--- app" >&2; cat "$APP_LOG" >&2
    echo "--- comp" >&2; cat "$COMP_LOG" >&2
    exit 1
fi

for marker in activate "preedit" "commit"; do
    if ! grep -qi "$marker" "$IME_LOG" 2>/dev/null; then
        echo "IME test failed: missing '$marker' in IME log" >&2
        cat "$IME_LOG" "$IME_LOG.stderr" >&2 || true
        exit 1
    fi
done

# A renamed copy is not the trusted executable and must not see the
# input-method-v2 global at all.
cp "$CARGO_TARGET_DIR/debug/aurora-ime" "$CARGO_TARGET_DIR/debug/aurora-ime-fake"
set +e
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-ime-fake" >"$FAKE_LOG" 2>&1
FAKE_STATUS=$?
set -e
if (( FAKE_STATUS == 0 )); then
    echo "IME test failed: untrusted binary bound input-method-v2" >&2
    exit 1
fi
if ! grep -Eq "trusted-only|Protocol error|Connection reset|reading globals" "$FAKE_LOG"; then
    echo "IME test failed: untrusted binary failed for the wrong reason" >&2
    cat "$FAKE_LOG" >&2
    exit 1
fi

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "IME test failed: no screenshot" >&2
    exit 1
fi
if [[ ! -s "$STATE" ]]; then
    echo "IME test failed: empty text-input state" >&2
    exit 1
fi
if ! grep -q '^preedit=$' "$STATE"; then
    echo "IME test failed: preedit was not cleared after commit" >&2
    cat "$STATE" >&2
    exit 1
fi

# Popup origin: window at (96,96), SSD content origin (97,132), app cursor
# rectangle (20,30) -> (117,162). Green candidate card at (150,180).
read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{150,180}.r)] %[fx:int(255*p{150,180}.g)] %[fx:int(255*p{150,180}.b)]' info:)"
if (( r >= 80 || g <= 180 || b >= 180 )); then
    echo "IME test failed: candidate popup missing at (150,180) rgb=$r,$g,$b" >&2
    exit 1
fi

echo "Input method test passed: $OUT (rgb=$r,$g,$b, state=$(tr '\n' ' ' <"$STATE"))"