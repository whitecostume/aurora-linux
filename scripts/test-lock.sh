#!/usr/bin/env bash
# Session lock end to end: Super+L-equivalent request, full-screen lock UI,
# capture refused while locked, then PAM/dev-password unlock.
#
# Two scenes are rendered with the headless compositor:
#   1. locked:   the ribbon's account menu locks the session, captured on the
#      first confirmed frame.
#   2. unlocked: a correct password submitted with the password-field arrow,
#      captured on the first frame after the session unlocks.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-lock -p aurora-test-client

LOCKED="${1:-out/frame-lock.png}"
UNLOCKED="${2:-out/frame-unlock.png}"
WRONG="${3:-out/frame-lock-wrong.png}"
MINIMAL="${4:-out/frame-lock-minimal.png}"
LOCKED_EN="${5:-${LOCKED%.png}-en.png}"
mkdir -p "$(dirname "$LOCKED")" "$(dirname "$UNLOCKED")" "$(dirname "$WRONG")" \
    "$(dirname "$MINIMAL")" "$(dirname "$LOCKED_EN")"
rm -f "$LOCKED" "$UNLOCKED" "$WRONG" "$MINIMAL" "$LOCKED_EN"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

ACTIVE_PID=""
SHELL_PID=""
CLIENT_PID=""
DATA_ROOT="$(mktemp -d /tmp/aurora-lock-assets.XXXXXX)"

cleanup() {
    for pid in "$CLIENT_PID" "$SHELL_PID" "$ACTIVE_PID" "${BOOT_PID:-}"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
        fi
    done
    # Keep the trap's exit status out of the recipe result.
    if [[ -n "${RUNTIME_DIR_TMP:-}" ]]; then
        rm -rf "$RUNTIME_DIR_TMP" || true
    fi
    rm -rf "$DATA_ROOT"
    return 0
}
trap cleanup EXIT
bash scripts/install-assets.sh --destdir "$DATA_ROOT" --only icons >/dev/null
bash scripts/install-assets.sh --destdir "$DATA_ROOT" --only wallpapers >/dev/null
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
# Exercise the shared XDG lookup independently of the test host's /usr/share.
export XDG_DATA_HOME="$DATA_ROOT/data"
mkdir -p "$XDG_DATA_HOME/aurora"
ln -s "$DATA_ROOT/usr/share/backgrounds/aurora" "$XDG_DATA_HOME/aurora/backgrounds"

run_scene() {
    local out="$1" mode="$2" log="$3" lock_log="$4"
    local socket="wayland-lock-$$-$RANDOM"
    local config="$DATA_ROOT/config/$mode"
    local scene_env=(XDG_CONFIG_HOME="$config" AURORA_SESSION_FILE="$config/session.json")
    mkdir -p "$config/aurora"
    : >"$lock_log"
    : >"$log"

    local args=(
        --backend headless
        --size 1440x900
        --socket "$socket"
        --screenshot "$out"
        --exit-after-ms 20000
    )
    case "$mode" in
    lock)
        args+=(--screenshot-on-lock --test-click-frame 72
            --test-click 1416,16 --test-click 1270,109)
        ;;
    unlock)
        args+=(--screenshot-on-unlock --test-lock --test-lock-password demo
            --test-lock-type-only --test-click-frame 120 --test-click 866,560)
        ;;
    wrong)
        # The wrong password is typed and submitted; the shot is taken at frame
        # 90 so the design's 350 ms shake is over and the card has settled with
        # its red error line. The screenshot-on-lock hook fires on the first
        # confirmed frame, so this scene picks a frame number instead.
        args+=(--test-lock --test-lock-password wrong --screenshot-frame 90 --test-click 1040,120)
        ;;
    minimal)
        # The 锁屏 settings page can turn the media card and the summary off.
        # The lock client reads the shared settings file at startup, so this
        # scene runs with its own `XDG_CONFIG_HOME` holding a lock block with
        # both switches off and asserts the two corners are empty.
        args+=(--screenshot-on-lock --test-lock)
        printf '{"lock":{"media":false,"notifications":false,"users":false}}' \
            >"$config/aurora/settings.json"
        ;;
    english)
        # The lock client reads the same language the Settings page writes.
        args+=(--screenshot-on-lock --test-lock)
        printf '{"language":"en"}' >"$config/aurora/settings.json"
        ;;
    power)
        args+=(--test-lock --screenshot-frame 175 --test-click-frame 140 --test-click 1360,39)
        ;;
    input)
        args+=(--test-lock --test-lock-password demo --test-lock-type-only --screenshot-frame 90)
        printf '{"reduce_motion":true}' >"$config/aurora/settings.json"
        ;;
    *)
        args+=(--screenshot-on-lock --test-lock)
        printf '%s\n' "$5" >"$config/aurora/settings.json"
        ;;
    esac

    # The 1x16 caret and titlebar click coordinates below use the 100% PNG.
    # Large type has its own lock-accessibility suite.
    local prefs="$config/aurora/settings.json"
    [[ -f "$prefs" ]] || echo '{}' >"$prefs"
    sed -i 's/^{/{"text_size":100,/;s/,}/}/' "$prefs"
    env AURORA_LOCK_DEV_PASSWORD=demo "${scene_env[@]}" \
        RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" "${args[@]}" \
        >"$log" 2>&1 &
    ACTIVE_PID=$!

    # The shell connects at startup, so the compositor must be listening first.
    wait_for_socket "$socket"
    env WAYLAND_DISPLAY="$socket" \
        RUST_LOG="aurora_shell=info" "${scene_env[@]}" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >>"$lock_log" 2>&1 &
    SHELL_PID=$!

    sleep 0.1
    WAYLAND_DISPLAY="$socket" "$CARGO_TARGET_DIR/debug/aurora-test-client" \
        >/dev/null 2>&1 &
    CLIENT_PID=$!

    wait "$ACTIVE_PID" || true
    ACTIVE_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
}

LOCK_LOG="$(mktemp)"
UNLOCK_LOG="$(mktemp)"
COMP_LOG="$(mktemp)"
COMP2_LOG="$(mktemp)"
WRONG_LOG="$(mktemp)"
WRONG_LOCK_LOG="$(mktemp)"
MINIMAL_LOG="$(mktemp)"
MINIMAL_LOCK_LOG="$(mktemp)"
EN_LOG="$(mktemp)"
EN_LOCK_LOG="$(mktemp)"

run_scene "$LOCKED" lock "$COMP_LOG" "$LOCK_LOG"
run_scene "$UNLOCKED" unlock "$COMP2_LOG" "$UNLOCK_LOG"
run_scene "$WRONG" wrong "$WRONG_LOG" "$WRONG_LOCK_LOG"
run_scene "$MINIMAL" minimal "$MINIMAL_LOG" "$MINIMAL_LOCK_LOG"
run_scene "$LOCKED_EN" english "$EN_LOG" "$EN_LOCK_LOG"
LOCK_POWER="${LOCKED%.png}-power.png"
run_scene "$LOCK_POWER" power "$DATA_ROOT/power.log" "$DATA_ROOT/power-shell.log"

fail() {
    echo "Lock test failed: $1" >&2
    echo "--- scene 1 compositor log ---" >&2
    cat "$COMP_LOG" >&2 || true
    echo "--- scene 1 shell/lock log ---" >&2
    cat "$LOCK_LOG" >&2 || true
    echo "--- scene 2 compositor log ---" >&2
    cat "$COMP2_LOG" >&2 || true
    echo "--- scene 2 shell/lock log ---" >&2
    cat "$UNLOCK_LOG" >&2 || true
    exit 1
}

[[ -s "$LOCKED" ]] || fail "missing locked screenshot"
[[ -s "$UNLOCKED" ]] || fail "missing unlocked screenshot"

# Compare clear patches of the scene against the scaled PNG exports with their
# expected veil. This catches an opaque gradient, a wrong choice and a crop
# that stretches the artwork, without depending on the clock or user name.
for studio in dark light; do
    convert "$XDG_DATA_HOME/aurora/backgrounds/studio-$studio-3840x2160.png" \
        -resize '1498x936^' -gravity center -extent 1440x900 +repage \
        -blur 0x1 "$DATA_ROOT/$studio-reference.png"
done

assert_empty_caret() {
    local shot="$1" theme="$2"
    # .lock-input is 326x38 at (557,541) in the current card layout.
    # Its focused native input needs a visible 1x16 caret at x=588 even
    # when empty. This distinguishes a typing cursor from the mouse pointer.
    local caret_ink
    caret_ink="$(convert "$shot" -crop 1x16+588+552 +repage -colorspace Gray \
        -threshold 70% -format '%[fx:mean]' info:)"
    if [[ "$theme" == light ]]; then
        awk -v ink="$caret_ink" 'BEGIN { exit !(ink < 0.1) }' || fail "missing dark caret in $shot"
    else
        awk -v ink="$caret_ink" 'BEGIN { exit !(ink > 0.9) }' || fail "missing light caret in $shot"
    fi
}

assert_wallpaper() {
    local shot="$1" studio="$2" theme="$3"
    [[ "$(identify -format '%wx%h' "$shot")" == 1440x900 ]] || fail "wrong scene size for $shot"
    local x y sample reference actual
    for sample in '1010 240' '320 680'; do
        read -r x y <<<"$sample"
        local format='%[fx:255*mean.r] %[fx:255*mean.g] %[fx:255*mean.b]'
        reference="$(convert "$DATA_ROOT/$studio-reference.png" -crop "40x40+$x+$y" +repage -format "$format" info:)"
        actual="$(convert "$shot" -crop "40x40+$x+$y" +repage -format "$format" info:)"
        awk -v reference="$reference" -v actual="$actual" -v theme="$theme" -v y="$y" 'BEGIN {
            split(reference, src); split(actual, result)
            t = (y + 20) / 900
            if (theme == "dark") {
                alpha = 0.22 + 0.36 * t
                veil[1] = 3; veil[2] = 6; veil[3] = 8
            } else {
                alpha = 0.26 + 0.36 * t
                veil[1] = 240 - 8 * t; veil[2] = 246 - 6 * t; veil[3] = 243 - 7 * t
            }
            for (i = 1; i <= 3; i++) {
                delta = result[i] - (src[i] * (1 - alpha) + veil[i] * alpha)
                if (delta < -7 || delta > 7) exit 1
            }
        }' || fail "Studio $studio wallpaper or $theme veil differs at $x,$y in $shot"
    done
}

assert_wallpaper "$LOCKED" dark dark
wallpaper_scene() {
    local mode="$1" settings="$2" studio="$3" theme="$4"
    local shot="${LOCKED%.png}-$mode.png"
    rm -f "$shot"
    run_scene "$shot" "$mode" "$DATA_ROOT/variant.log" "$DATA_ROOT/variant-shell.log" "$settings"
    assert_wallpaper "$shot" "$studio" "$theme"
}
wallpaper_scene light '{"dark":false}' light light
wallpaper_scene explicit-light '{"dark":true,"wallpaper":"light"}' light dark
# Mint is the default (index 2); cover Blue, Violet and Amber as well.
for accent in 0 1 3; do
    wallpaper_scene "accent-$accent" "{\"accent\":$accent}" dark dark
done
wallpaper_scene reduced-motion '{"reduce_motion":true}' dark dark
wallpaper_scene light-reduced-motion '{"dark":false,"reduce_motion":true}' light light
# Animated scenes can land in either half of the 1100 ms blink cycle.
# Measure the exact caret pixels in both themes with a steady cursor.
assert_empty_caret "${LOCKED%.png}-reduced-motion.png" dark
assert_empty_caret "${LOCKED%.png}-light-reduced-motion.png" light
wallpaper_scene reduced-transparency '{"reduce_transparency":true}' dark dark

INPUT="${LOCKED%.png}-input.png"
run_scene "$INPUT" input "$DATA_ROOT/input.log" "$DATA_ROOT/input-lock.log"
# Four password bullets must move the caret right from the empty prompt.
empty_column="$(convert "$INPUT" -crop 1x16+588+552 +repage -colorspace Gray -threshold 70% -format '%[fx:mean]' info:)"
awk -v ink="$empty_column" 'BEGIN { exit !(ink < 0.8) }' || fail "caret stayed before the password"
typed_columns="$(convert "$INPUT" -crop 70x16+589+552 +repage -colorspace Gray -threshold 70% \
    -scale 70x1\! -format '%[fx:maxima]' info:)"
awk -v ink="$typed_columns" 'BEGIN { exit !(ink > 0.95) }' || fail "missing caret after password bullets"

grep -q "session lock requested" "$COMP_LOG" || fail "the compositor never received a lock request"
grep -q "session lock confirmed" "$COMP_LOG" || fail "the lock was never confirmed"
grep -q "locked outputs=1" "$COMP2_LOG" || grep -q "locked outputs=1" "$COMP_LOG" \
    || fail "aurora-lock never created a lock surface"

grep -q "session unlocked" "$COMP2_LOG" || fail "the password did not unlock the session"
grep -q "unlocked after" "$COMP2_LOG" || fail "aurora-lock did not report a successful unlock"

# The design's exit animation: the card rises and fades before the lock is
# released. A lock that released the moment the password verified would
# satisfy every other assertion here, so the reported duration is what proves
# it ran. The bound is deliberately loose — the loop's deadline can stretch a
# frame — but zero means the animation was skipped.
anim_ms="$(sed -nE 's/.*unlocked after ([0-9]+) ms.*/\1/p' "$COMP2_LOG" | tail -1)"
[[ -n "$anim_ms" ]] || fail "the unlock did not report an animation duration"
(( anim_ms > 0 )) || fail "the exit animation was skipped (${anim_ms} ms)"

# The test client paints a bright checkerboard around (496, 356). While the
# session is locked that point must be dark lock UI; after unlocking the window
# content must be back.
read -r lr lg lb <<<"$(convert "$LOCKED" -format \
    '%[fx:int(255*p{496,356}.r)] %[fx:int(255*p{496,356}.g)] %[fx:int(255*p{496,356}.b)]' info:)"
read -r ur ug ub <<<"$(convert "$UNLOCKED" -format \
    '%[fx:int(255*p{496,356}.r)] %[fx:int(255*p{496,356}.g)] %[fx:int(255*p{496,356}.b)]' info:)"

locked_sum=$((lr + lg + lb))
unlocked_sum=$((ur + ug + ub))
if (( locked_sum > 200 )); then
    fail "locked frame still shows bright content at 496,356 (${lr},${lg},${lb})"
fi
if (( unlocked_sum < 250 )); then
    fail "unlocked frame did not restore the window at 496,356 (${ur},${ug},${ub})"
fi

# The lock UI draws a large clock near the top; require a real amount of
# bright ink there so the lock surface is proven to be rendered, not just a
# black screen.
bright_fraction="$(convert "$LOCKED" -crop 400x220+440+120 +repage \
    -colorspace Gray -threshold 70% -format '%[fx:mean]' info:)"
awk -v value="$bright_fraction" 'BEGIN { exit !(value > 0.01) }' \
    || fail "the lock clock region has no bright text (fraction $bright_fraction)"

[[ "$(identify -format '%wx%h' "$WRONG")" == 1440x900 ]] || fail "the lock used the wrong scene size"
cursor_ink="$(convert "$WRONG" -crop 18x24+1039+119 +repage \
    -colorspace Gray -threshold 72% -format '%[fx:mean]' info:)"
awk -v value="$cursor_ink" 'BEGIN { exit !(value > 0.04) }' \
    || fail "the lock suppressed the pointer after motion"

# The English scene uses the same lock UI with `settings.json` language=en.
# Its date line, account line and prompt must differ from the Chinese frame.
[[ -s "$LOCKED_EN" ]] || fail "missing English lock screenshot"
lock_diff="$(compare -metric AE "$LOCKED" "$LOCKED_EN" null: 2>&1 || true)"
lock_diff="${lock_diff%% *}"
if [[ ! "$lock_diff" =~ ^[0-9]+$ ]] || (( lock_diff < 300 )); then
    fail "the lock screen did not follow settings.json (diff=$lock_diff px)"
fi

# ---- Boot lock (N1) --------------------------------------------------------
# `aurora-lock --boot` is what the session launcher runs before any desktop
# exists. Its exit status is the launcher's gate: only a PAM-authenticated
# unlock may read as success, because a lock that dies without authenticating
# must keep the desktop hidden.
BOOT_LOG="$(mktemp)"
BOOT_DONE_LOG="$(mktemp)"
BOOT_PID=""

run_boot_scene() {
    local extra="$1" log="$2" password="${3:-}"
    local socket="wayland-bootlock-$$-$RANDOM"
    : >"$log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --no-xwayland \
        --exit-after-frames 400 \
        ${password:+--test-lock-password "$password"} \
        >"$COMP_LOG" 2>&1 &
    ACTIVE_PID=$!
    wait_for_socket "$socket"
    # shellcheck disable=SC2086
    env AURORA_LOCK_DEV_PASSWORD=demo WAYLAND_DISPLAY="$socket" \
        $extra "$CARGO_TARGET_DIR/debug/aurora-lock" --boot >>"$log" 2>&1 &
    BOOT_PID=$!
}

# 1) The right password authenticates and the client reports success. The
#    compositor injects the keystrokes because a headless test has no seat.
run_boot_scene "" "$BOOT_LOG" demo
BOOT_STATUS=0
wait "$BOOT_PID" || BOOT_STATUS=$?
BOOT_PID=""
kill "$ACTIVE_PID" 2>/dev/null || true
wait "$ACTIVE_PID" 2>/dev/null || true
ACTIVE_PID=""
[[ "$BOOT_STATUS" == 0 ]] || fail "boot lock did not exit 0 after a valid password (got $BOOT_STATUS)"
grep -q "boot lock requested" "$BOOT_LOG" || fail "the boot lock never requested ext-session-lock-v1"
grep -q "unlocked" "$BOOT_LOG" || fail "the boot lock never reported a successful unlock"
grep -q "session lock confirmed" "$COMP_LOG" || fail "the compositor never confirmed the boot lock"
grep -q "session unlocked" "$COMP_LOG" || fail "the compositor never recorded the boot unlock"

# 2) A lock whose session goes away without authenticating must not report
#    success. Killing the compositor finishes the lock; the exit status has to
#    be non-zero so the launcher keeps the desktop hidden.
: >"$BOOT_DONE_LOG"
run_boot_scene "AURORA_LOCK_DEV_PASSWORD=wrong" "$BOOT_DONE_LOG"
sleep 0.5
kill "$ACTIVE_PID" 2>/dev/null || true
wait "$ACTIVE_PID" 2>/dev/null || true
ACTIVE_PID=""
BOOT_ABORT_STATUS=0
wait "$BOOT_PID" || BOOT_ABORT_STATUS=$?
BOOT_PID=""
[[ "$BOOT_ABORT_STATUS" != 0 ]] || fail "an unauthenticated lock exit read as success"
grep -q "lock exited without authentication" "$BOOT_DONE_LOG" \
    || fail "the lock did not report the unauthenticated exit"

# 3) A wrong password must show the design's error state: the card's border and
#    error line go red, and the session stays locked. The red is a fixed status
#    colour (#FF8A8A) rather than an accent, so this is a real colour test.
[[ -s "$WRONG" ]] || fail "missing wrong-password screenshot"
grep -q "unlocked" "$WRONG_LOCK_LOG" && fail "a wrong password unlocked the session"
grep -q "session unlocked" "$WRONG_LOG" && fail "a wrong password reached the compositor"

# The card's border is the reliable signal: it goes from a hairline to a 1 px
# red ring the whole width of the card. The ring is one pixel, so the crop is
# 40 rows starting a little above the card's measured top (420 on a 1440×900
# output) rather than a single guess at its exact row. The 8 px error text
# alone is a handful of pixels and would be a threshold nobody can reason
# about.
card_colours() {
    convert "$1" -crop 380x40+530+410 +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r > 120 && r > g + 30 && r > b + 30) total += $1+0 }
            END { print total + 0 }'
}
red_pixels="$(card_colours "$WRONG")"
(( red_pixels > 200 )) || fail "the card border did not turn red ($red_pixels px)"

# And the locked frame must not: the red is the error state, so its absence in
# the untouched scene is what makes the comparison meaningful.
locked_red="$(card_colours "$LOCKED")"
(( locked_red < 20 )) || fail "the locked frame already has a red border ($locked_red px)"

# 4) The 锁屏 settings page's switches must reach the lock client. This scene
#    starts with a settings file that turns the media card, the summary and the
#    user dots off, so the two bottom corners must be empty — the clock and the
#    card are still there, which is what makes "the corners are empty" a
#    statement about the switches rather than about a blank screen.
[[ -s "$MINIMAL" ]] || fail "missing minimal screenshot"
mean() {
    convert "$1" -crop "$4x$5+$2+$3" +repage -format '%[fx:mean]' info:
}
# The media card sits at (26, 900-24-54) and is 280x54; compare its own
# rectangle against the same rectangle in the default scene.
media_default="$(mean "$LOCKED" 40 830 240 40)"
media_off="$(mean "$MINIMAL" 40 830 240 40)"
[[ "$media_default" != "$media_off" ]] ||
    fail "the media card did not disappear when its switch was off"
# The summary text sits above the dots at the bottom right.
note_default="$(mean "$LOCKED" 1190 820 224 47)"
note_off="$(mean "$MINIMAL" 1190 820 224 47)"
[[ "$note_default" != "$note_off" ]] ||
    fail "the notification summary did not disappear when its switch was off"
# And the clock is still painted: the scene is a lock screen, not a blank one.
clock_mean="$(mean "$MINIMAL" 440 160 400 120)"
awk -v value="$clock_mean" 'BEGIN { exit !(value > 0.01) }' ||
    fail "the minimal lock screen lost its clock (mean $clock_mean)"

[[ "$(identify -format '%wx%h' "$LOCK_POWER")" == 1440x900 ]] || fail "wrong lock power reference size"
confirm_ink="$(convert "$LOCK_POWER" -crop 64x28+1339+105 +repage -format '%[fx:mean.g]' info:)"
awk -v value="$confirm_ink" 'BEGIN { exit !(value > 0.4) }' ||
    fail "clicking Restart did not paint the lock confirmation action"

rm -f "$COMP_LOG" "$COMP2_LOG" "$LOCK_LOG" "$UNLOCK_LOG" "$WRONG_LOG" \
    "$WRONG_LOCK_LOG" "$MINIMAL_LOG" "$MINIMAL_LOCK_LOG" "$BOOT_LOG" "$BOOT_DONE_LOG"
echo "Lock test passed: Studio wallpaper and theme variants, $LOCKED (locked), $UNLOCKED (unlocked), $WRONG (wrong" \
    "password), $MINIMAL (lock switches off), boot lock exit codes"
