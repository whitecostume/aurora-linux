#!/usr/bin/env bash
# Real fcitx5 integration test (skipped when fcitx5 is not installed):
#  * fcitx5 runs through `aurora-appd ime`, i.e. in the same sandbox the
#    session's aurora-ime.service uses, outside an app scope;
#  * the trusted process binds input-method-v2 and virtual-keyboard;
#  * a text-input-v3 client receives a pinyin commit ("你好");
#  * the candidate popup is created through input-popup-surface and rendered.
# Optionally pass a screenshot path and a directory of prebuilt Aurora binaries.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v fcitx5 >/dev/null || ! command -v fcitx5-remote >/dev/null; then
    echo "note: fcitx5 not installed; real IME integration skipped" >&2
    exit 0
fi
if [[ ! -f /usr/lib64/fcitx5/libpinyin.so ]] &&
    ! compgen -G '/usr/lib/*/fcitx5/libpinyin.so' >/dev/null; then
    echo "note: fcitx5 pinyin addon not installed; real IME integration skipped" >&2
    exit 0
fi
if [[ -n ${DBUS_SESSION_BUS_ADDRESS:-} ]] && fcitx5-remote --check >/dev/null 2>&1; then
    echo "note: an fcitx5 instance is already running; real IME integration skipped" >&2
    exit 0
fi

BIN_DIR="${2:-}"
if [[ -n "$BIN_DIR" ]]; then
    BIN_DIR="$(realpath -e "$BIN_DIR")"
else
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
    cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-ime -p aurora-appd -p aurora-editor -p aurora-term -p aurora-store
    BIN_DIR="$CARGO_TARGET_DIR/debug"
fi

OUT="${1:-out/frame-ime-fcitx.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

TMP="$(mktemp -d /tmp/aurora-fcitx-test.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_DATA_HOME="$TMP/data"
export XDG_CONFIG_HOME="$TMP/config" XDG_STATE_HOME="$TMP/state"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 0700 "$XDG_RUNTIME_DIR"
# fcitx5 runs inside the IME sandbox, so its configuration lives in the IME
# app space (XDG_CONFIG_HOME=/app/config there), not in the test's home.
SPACE="$XDG_DATA_HOME/aurora/apps/org.freedesktop.fcitx5"
mkdir -p "$SPACE/config/fcitx5" "$SPACE/data" "$SPACE/cache" "$SPACE/runtime"
# The launcher seeds the default profile. In probe mode, exercise the real
# Ctrl+Space trigger shortcut (with ActiveByDefault off, matching the shipped
# image) so regressions in the compositor's IME stall watchdog are caught.
if [[ ${AURORA_TEST_IME_APP:-probe} != probe || ${AURORA_TEST_IME_EDITOR:-0} == 1 ]]; then
    cat >"$SPACE/config/fcitx5/config" <<'EOF'
[Behavior]
ActiveByDefault=True
EOF
fi

SOCKET="wayland-fcitx-test-$$"
COMP_LOG="$TMP/comp.log"
FCITX_LOG="$TMP/fcitx.log"
APP_LOG="$TMP/app.log"
STATE="$TMP/state.txt"
CLIENT="${AURORA_TEST_IME_APP:-probe}"
if [[ ${AURORA_TEST_IME_EDITOR:-0} == 1 ]]; then
    CLIENT=editor
fi
COMP_PID=""
APP_PID=""
FCITX_PID=""

cleanup() {
    if [[ -n "$FCITX_PID" ]]; then
        kill "$FCITX_PID" 2>/dev/null || true
    fi
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
        wait "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT

# A slower frame clock gives fcitx5 time to load its pinyin engine before the
# click (frame 55) and the typed keys (frames 100–111).
# Limit software renderer threads so a parallel build cannot stretch a test
# key press into Pinyin's repeat interval.
export LP_NUM_THREADS="${LP_NUM_THREADS:-2}"
click=300,200
if [[ $CLIENT == store ]]; then click=700,167; fi
if [[ $CLIENT == skia-launcher ]]; then click=45,98; fi
if [[ $CLIENT == probe ]]; then export AURORA_TEST_IME_SWITCH=1 AURORA_TEST_IME_TRIGGER=1; fi
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$BIN_DIR/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --size 1440x900 \
    --socket "$SOCKET" \
    --refresh 15 \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 300 \
    --test-click "$click" \
    --test-ime \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/$SOCKET" ]] && break
    sleep 0.05
done
if [[ ! -S "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/$SOCKET" ]]; then
    echo "fcitx5 test failed: compositor socket did not appear" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# Start the client first: the synthetic click (frame 55) must land on a mapped
# window even when fcitx5 is still loading its pinyin engine.
if [[ $CLIENT == skia-launcher ]]; then
    WAYLAND_DEBUG=client WAYLAND_DISPLAY="$SOCKET" AURORA_LAYOUT_DUMP=1 \
        "$BIN_DIR/aurora-shell" >"$APP_LOG" 2>&1 &
elif [[ $CLIENT == editor ]]; then
    touch "$TMP/pinyin.txt"
    WAYLAND_DEBUG=client WAYLAND_DISPLAY="$SOCKET" \
        "$BIN_DIR/aurora-editor" "$TMP/pinyin.txt" >"$APP_LOG" 2>&1 &
elif [[ $CLIENT == terminal ]]; then
    cat >"$TMP/ime-shell" <<'EOF'
#!/bin/sh
stty -icanon min 1 time 0
dd bs=6 count=1 iflag=fullblock status=none of="$AURORA_TEST_IME_COMMIT"
sleep 20
EOF
    chmod +x "$TMP/ime-shell"
    WAYLAND_DEBUG=client WAYLAND_DISPLAY="$SOCKET" SHELL="$TMP/ime-shell" \
        AURORA_TEST_IME_COMMIT="$STATE" "$BIN_DIR/aurora-term" >"$APP_LOG" 2>&1 &
elif [[ $CLIENT == store ]]; then
    WAYLAND_DEBUG=client WAYLAND_DISPLAY="$SOCKET" AURORA_STORE_URL="file://$ROOT/store/index.json" \
        "$BIN_DIR/aurora-store" >"$APP_LOG" 2>&1 &
else
    WAYLAND_DISPLAY="$SOCKET" \
        "$BIN_DIR/aurora-text-input" --out "$STATE" >"$APP_LOG" 2>&1 &
fi
APP_PID=$!

HOME="$TMP" \
    XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=Aurora \
    WAYLAND_DISPLAY="$SOCKET" \
    "$BIN_DIR/aurora-appd" ime >"$FCITX_LOG" 2>&1 &
FCITX_PID=$!

# The pinyin engine loads asynchronously; wait for it before it receives the
# injected keys at frame 100.
for _ in $(seq 1 120); do
    if grep -q "Loaded addon pinyin" "$FCITX_LOG" 2>/dev/null; then
        break
    fi
    sleep 0.05
done
if ! grep -q "Loaded addon pinyin" "$FCITX_LOG" 2>/dev/null; then
    echo "fcitx5 test failed: pinyin engine did not load" >&2
    cat "$FCITX_LOG" >&2
    exit 1
fi

commit_received() {
    if [[ $CLIENT == skia-launcher ]]; then
        # The Rust Wayland backend prints nullable strings as Some("…").
        grep -q 'commit_string.*"你好"' "$APP_LOG" &&
            grep -q 'launcher ime preedit=true committed=0' "$APP_LOG" &&
            grep -q 'set_surrounding_text.*"你好".*6, 6' "$APP_LOG" &&
            grep -q 'set_cursor_rectangle' "$APP_LOG" &&
            grep -q 'launcher search backend=skia' "$APP_LOG" &&
            grep -q 'launcher search .*你好' "$APP_LOG"
    elif [[ $CLIENT == editor ]]; then
        grep -q 'commit_string("你好")' "$APP_LOG" &&
            grep -q 'set_title("• pinyin.txt' "$APP_LOG"
    elif [[ $CLIENT == terminal ]]; then
        [[ -f $STATE && $(cat "$STATE") == 你好 ]]
    elif [[ $CLIENT == store ]]; then
        grep -q 'commit_string("你好")' "$APP_LOG" &&
            grep -q 'set_cursor_rectangle' "$APP_LOG"
    else
        grep -q '^commit=你好$' "$STATE" 2>/dev/null
    fi
}
for _ in $(seq 1 200); do
    if commit_received; then
        break
    fi
    sleep 0.05
done

if ! commit_received; then
    echo "fcitx5 test failed: no pinyin commit reached text-input-v3" >&2
    echo "--- state" >&2; cat "$STATE" >&2 || true
    echo "--- fcitx" >&2; tail -40 "$FCITX_LOG" >&2 || true
    echo "--- app" >&2; cat "$APP_LOG" >&2 || true
    echo "--- comp" >&2; tail -40 "$COMP_LOG" >&2 || true
    exit 1
fi

if grep -q "rejecting input-method\|rejecting virtual-keyboard" "$COMP_LOG"; then
    echo "fcitx5 test failed: trusted fcitx5 was rejected" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if ! grep -q "input method popup shown\|input method panel shown" "$COMP_LOG"; then
    echo "fcitx5 test failed: candidate popup/panel was not created" >&2
    exit 1
fi

wait "$COMP_PID" || true
COMP_PID=""
if grep -q "input method timeout" "$COMP_LOG"; then
    echo "fcitx5 test failed: watchdog fired during normal typing" >&2
    exit 1
fi
if [[ $CLIENT == probe ]] && ! grep -q 'direct key .*Pressed' "$APP_LOG" &&
    ! grep -q '^commit=.*a' "$STATE"; then
    echo "fcitx5 test failed: no English input after Shift" >&2
    tail -15 "$APP_LOG" >&2
    cat "$STATE" >&2
    exit 1
fi
kill "$FCITX_PID" 2>/dev/null || true
FCITX_PID=""
if [[ ! -s "$OUT" ]]; then
    echo "fcitx5 test failed: no screenshot" >&2
    exit 1
fi

echo "fcitx5 integration passed: $OUT (pinyin commit reached the application)"
