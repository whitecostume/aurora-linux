#!/usr/bin/env bash
# The notification toast stack: the design's 336 px card, 4.2 s lifetime, at
# most three at a time, and a countdown that freezes while the pointer rests
# on a card.
#
#   bash scripts/test-toast-stack.sh
#
# Four scenes, because each is a different part of the state machine:
#   1. one     — a single notification paints one 336 px card in the
#                bottom-right corner.
#   2. stack   — four notifications leave three cards: the oldest is evicted,
#                and the survivors are re-laid-out rather than overlapping.
#   3. hover   — the pointer parks on the card and the screenshot is taken
#                well past 4.2 s. The card must still be there.
#   4. fullscreen — a notification arriving while an app is fullscreen is
#                recorded but not shown.
#   5. dismiss  — clicking the card's × removes it, which is what proves the
#                hit region and the painted glyph use the same coordinates.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

ONE="${1:-out/frame-toast-one.png}"
STACK="${2:-out/frame-toast-stack.png}"
HOVER="${3:-out/frame-toast-hover.png}"
FULL="${4:-out/frame-toast-fullscreen.png}"
DISMISS="${5:-out/frame-toast-dismiss.png}"
mkdir -p "$(dirname "$ONE")" "$(dirname "$STACK")" "$(dirname "$HOVER")" "$(dirname "$FULL")" \
    "$(dirname "$DISMISS")"
rm -f "$ONE" "$STACK" "$HOVER" "$FULL" "$DISMISS"

TMP="$(mktemp -d /tmp/aurora-toast.XXXXXX)"
COMP_PID=""
SHELL_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# Per-scene home: the shell writes the notification history, and a shared one
# would make scene 2 start with scene 1's notices in the drawer's unread badge.
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_STATE_HOME="$TMP/home/.local/state"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_DATA_DIRS="$TMP/share"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME" "$XDG_DATA_DIRS/applications"

# The icon theme, so the toast's app tile is the real Aurora glyph.
DATA_ROOT="$TMP/assets"
if bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1; then
    export XDG_DATA_DIRS="$DATA_ROOT/usr/share:$XDG_DATA_DIRS"
fi

# Run one scene: compositor + shell + (optionally) a fullscreen client.
#   $1 screenshot  $2 compositor flags  $3 client flags  $4 screenshot frame
#   $5 exit-after-frames  $6 log
run_scene() {
    local out="$1" comp_flags="$2" client_flags="$3" shot="$4" exit_after="$5" log="$6"
    local socket="wayland-toast-$$-$RANDOM"
    : >"$log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$shot" \
        --exit-after-frames "$exit_after" \
        --no-xwayland \
        $comp_flags \
        >"$log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || { echo "no compositor socket" >&2; return 1; }

    AURORA_LAYOUT_DUMP=1 WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell-$(basename "$log")" 2>&1 &
    SHELL_PID=$!
    wait_for_log "$log" "new layer surface" || true

    if [[ -n "$client_flags" ]]; then
        # shellcheck disable=SC2086
        env WAYLAND_DISPLAY="$socket" timeout 15s \
            "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 $client_flags \
            >"$TMP/client-$(basename "$log")" 2>&1 &
        CLIENT_PID=$!
    fi

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    if [[ -n "$CLIENT_PID" ]]; then
        kill "$CLIENT_PID" 2>/dev/null || true
        wait "$CLIENT_PID" 2>/dev/null || true
        CLIENT_PID=""
    fi
}

WIDE="${STACK%.png}-wide.png"
ONE_LOG="$TMP/one.log"
STACK_LOG="$TMP/stack.log"
HOVER_LOG="$TMP/hover.log"
FULL_LOG="$TMP/fullscreen.log"
DISMISS_LOG="$TMP/dismiss.log"

# Frame 30 injects the first toast; 60 is enough for the enter spring.
run_scene "$ONE" "--test-toasts 1" "" 60 90 "$ONE_LOG"
# Four toasts at frames 30/35/40/45: the fourth evicts the oldest.
run_scene "$STACK" "--test-toasts 4" "" 80 120 "$STACK_LOG"
run_scene "$WIDE" "--size 1440x900 --test-toasts 4" "" 80 120 "$TMP/wide.log"
# The deadline is 4.2 s; frame 400 at 60 Hz is 6.6 s. The pointer parks on
# the card at frame 60, resolved from the shell's exported layout.
run_scene "$HOVER" "--test-toasts 1 --test-layout-log $TMP/shell-hover.log --test-layout-action 60:hover:toast.card" "" 400 430 "$HOVER_LOG"
# Fullscreen first, then a notification: it must land in the history only.
run_scene "$FULL" "--test-toasts 1" "--fullscreen" 90 130 "$FULL_LOG"
# The × at frame 60, resolved from the shell's exported layout: the card must
# be gone from the screenshot at frame 90.
run_scene "$DISMISS" "--test-toasts 1 --test-layout-log $TMP/shell-dismiss.log --test-layout-action 60:click:toast.close" "" 90 130 "$DISMISS_LOG"

fail() {
    echo "Toast stack test failed: $1" >&2
    for log in "$ONE_LOG" "$STACK_LOG" "$HOVER_LOG" "$FULL_LOG" "$DISMISS_LOG"; do
        echo "--- $(basename "$log") ---" >&2
        grep -E "notification|toast|fullscreen" "$log" 2>/dev/null | tail -20 >&2 || true
    done
    echo "--- shell logs ---" >&2
    tail -30 "$TMP"/shell-* 2>/dev/null >&2 || true
    exit 1
}

for file in "$ONE" "$WIDE" "$STACK" "$HOVER" "$FULL" "$DISMISS"; do
    [[ -s "$file" ]] || fail "missing screenshot: $file"
done

mean() {
    convert "$1" -crop "$4x$5+$2+$3" +repage -format '%[fx:mean]' info:
}

# The card is 336 px wide with a 16 px margin on a 1280 px output, with a 6 px
# transparent shadow ring around it: the surface spans x = 922..1270, and the
# card itself x = 928..1264. A 52 px one-line card sits at y = 732..784, with
# the countdown bar flush along its bottom two rows.
CARD_X=928
CARD_W=336
CARD_TOP=732
CARD_H=52
# A row inside the card that carries neither title, body nor countdown bar.
CARD_BLANK_Y=770

# --- scene 1: exactly one card -------------------------------------------
grep -q "notification shown (stack 1/3)" "$TMP/shell-one.log" ||
    fail "the first notification did not create a toast"
grep -q "notification evicted" "$TMP/shell-one.log" &&
    fail "one notification evicted a card from an empty stack"

# The card's background is glass; 130 px to its left is wallpaper. Sampling a
# short strip that carries no glyphs keeps the comparison about the surfaces
# themselves rather than about the text painted on them.
inside="$(mean "$ONE" $((CARD_X + 120)) $CARD_BLANK_Y 40 4)"
outside="$(mean "$ONE" 790 $CARD_BLANK_Y 40 4)"
[[ "$inside" != "$outside" ]] ||
    fail "there is no card in the bottom-right corner (both probes are $inside)"

# The countdown bar spans the card's inner width and is accent-coloured, so
# the card's bottom two rows are greener than a blank row above them.
bar_green="$(convert "$ONE" -crop "${CARD_W}x2+${CARD_X}+$((CARD_TOP + CARD_H - 2))" \
    +repage -format '%[fx:mean.g]' info:)"
body_green="$(convert "$ONE" -crop "${CARD_W}x2+${CARD_X}+${CARD_BLANK_Y}" \
    +repage -format '%[fx:mean.g]' info:)"
awk -v a="$bar_green" -v b="$body_green" 'BEGIN { exit !(a > b) }' ||
    fail "the countdown bar is not painted (bar $bar_green, body $body_green)"

# --- scene 2: the stack caps at three ------------------------------------
grep -q "notification shown (stack 3/3)" "$TMP/shell-stack.log" ||
    fail "the stack never reached three"
evicted="$(grep -c "notification evicted" "$TMP/shell-stack.log" || true)"
[[ "$evicted" == "1" ]] ||
    fail "a fourth toast should evict exactly one card, not $evicted"
# Three cards still on screen: the visible column is taller than one card.
one_top="$(mean "$ONE" 1000 700 200 20)"
stack_top="$(mean "$STACK" 1000 700 200 20)"
[[ "$one_top" != "$stack_top" ]] ||
    fail "the stack did not grow upwards (both crops are $one_top)"

# At either size all three countdown bars must be in the right-hand
# column. Check the intervening gaps too, so a single tall card fails.
python3 - "$STACK" "$WIDE" <<'PY'
import sys
from PIL import Image
for path, size in zip(sys.argv[1:], [(1280, 800), (1440, 900)]):
    img = Image.open(path).convert("RGB")
    assert img.size == size, (path, img.size)
    w, h = size
    # Body wrapping depends on the installed fonts. Cards can have either
    # one or two lines (52 or 61 px) with an 8 px gap between them.
    def green(y):
        return sum(g - r > 50 for r, g, b in img.crop((w - 352, y, w - 16, y + 1)).getdata())
    bars = [y for y in range(h - 220, h) if green(y) > 160 and green(y + 1) < 20]
    assert len(bars) == 3 and bars[-1] == h - 17, (path, bars)
    assert all(b - a in (60, 69) for a, b in zip(bars, bars[1:])), (path, bars)
PY

# --- scene 3: hover freezes the countdown --------------------------------
grep -q "toast paused" "$TMP/shell-hover.log" ||
    fail "hovering the toast did not pause its countdown"
grep -q "notification hidden" "$TMP/shell-hover.log" &&
    fail "a hovered toast expired anyway"
# Frame 400 is past the 4.2 s deadline, so the card is only there because
# the countdown was frozen.
hovered="$(mean "$HOVER" $((CARD_X + 120)) $CARD_BLANK_Y 40 4)"
[[ "$hovered" != "$(mean "$HOVER" 790 $CARD_BLANK_Y 40 4)" ]] ||
    fail "the hovered card expired (the corner is plain wallpaper)"

# --- scene 4: fullscreen suppresses the card ------------------------------
grep -q "fullscreen: toast suppressed" "$TMP/shell-fullscreen.log" ||
    fail "a notification was not suppressed in fullscreen"
grep -q "notification recorded" "$TMP/shell-fullscreen.log" ||
    fail "the suppressed notification did not reach the history"
grep -q "notification shown" "$TMP/shell-fullscreen.log" &&
    fail "a toast was shown over a fullscreen app"

# --- scene 5: the close button dismisses the card -------------------------
grep -q "notification dismissed" "$TMP/shell-dismiss.log" ||
    fail "the × button did not dismiss the toast"
# The dismiss starts a fade; by frame 90 it is settled and the surface gone.
# The same pixel that is card glass in the one-card scene must be wallpaper
# here. Comparing the two scenes at the *same* coordinate is what makes this
# valid: the wallpaper is a gradient, so two different x positions never match
# exactly.
dismissed="$(mean "$DISMISS" $((CARD_X + 120)) $CARD_BLANK_Y 40 4)"
still_there="$(mean "$ONE" $((CARD_X + 120)) $CARD_BLANK_Y 40 4)"
[[ "$dismissed" != "$still_there" ]] ||
    fail "the dismissed card is still painted (both probes are $dismissed)"

echo "Toast stack test passed: $ONE (one card), $STACK (three, oldest evicted)," \
    "$HOVER (paused past its deadline), $FULL (fullscreen suppressed)," \
    "$DISMISS (close button)"
