#!/usr/bin/env bash
# Editor localization: render the window chrome in all nine interface
# languages, plus en-XA, through the headless compositor.
#
# Every scene edits the same fixture, so any pixel difference between the
# English capture and another language can only come from the chrome: the
# compositor's titlebar (window title), the tab strip (name and saved state),
# the rail heading (resource tree heading) and the status bar (position, line
# count, state). A capture set with no differences means settings.json was not
# read, which is the regression this script exists to catch. The English scene
# also samples the current row for accent-soft, and a pointer-injected scene
# samples the hovered row for the `card` token.
#
# Output: out/i18n/editor-<language>.png plus editor-en-hover.png (default
# directory; pass another directory as $1). The script exits non-zero when a
# capture is missing, the editor died before the frame, a non-English capture
# is identical to the English one, or either sampled rail row has the wrong
# background token.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-editor

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-editor-i18n-runtime.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-$ROOT/out/i18n}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-editor-i18n.XXXXXX)"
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
    echo "Editor i18n test failed: $1" >&2
    for log in "$TMP"/comp-*.log "$TMP"/app-*.log; do
        [[ -f "$log" ]] || continue
        echo "--- $log ---" >&2
        cat "$log" >&2
    done
    exit 1
}

EDITOR="$CARGO_TARGET_DIR/debug/aurora-editor"

# One document for every scene: the code pane and gutter must be identical, so
# a diff cannot be blamed on different content.
PROJECT="$TMP/project"
mkdir -p "$PROJECT/docs"
cat >"$PROJECT/notes.txt" <<'NOTES'
Aurora editor localization
second line
third line with 你好世界
fourth line
fifth line
NOTES
printf 'readme\n' >"$PROJECT/README.md"
printf 'chapter\n' >"$PROJECT/docs/chapter.md"

# A separate root for the failure scene: `binary.bin` cannot be decoded as
# UTF-8, so clicking its row must paint OpenFailed in danger, not success mint.
ERROR_PROJECT="$TMP/error-project"
mkdir -p "$ERROR_PROJECT/docs"
printf '\377\376\000bad' >"$ERROR_PROJECT/binary.bin"
# Same content as the main document: the status position/line count must be
# identical between the normal and error captures, so the ink comparison below
# only sees a truncation, not different text.
cp "$PROJECT/notes.txt" "$ERROR_PROJECT/notes.txt"

# Settings::load resolves XDG_CONFIG_HOME, so each language gets its own file
# and the developer's real configuration is never read or written.
write_settings() {
    local language="$1"
    local config="$2"
    mkdir -p "$config/aurora"
    printf '{"language": "%s", "text_size": 100}\n' "$language" >"$config/aurora/settings.json"
}

# run_scene <settings-language> <output-slug> [pseudo-locale] [extra-args]
#           [document]
run_scene() {
    local language="$1"
    local slug="$2"
    local pseudo="${3:-}"
    local extra="${4:-}"
    local document="${5:-$PROJECT/notes.txt}"
    local -a extra_args=()
    if [[ -n "$extra" ]]; then
        read -r -a extra_args <<<"$extra"
    fi
    local out="$OUT_DIR/editor-$slug.png"
    local config="$TMP/config-$slug"
    local socket="wayland-editor-i18n-$$-$RANDOM"
    local comp_log="$TMP/comp-$slug.log"
    local app_log="$TMP/app-$slug.log"
    rm -f "$out"
    write_settings "$language" "$config"

    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --size 1280x800 \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 90 \
        --exit-after-frames 150 \
        --no-xwayland \
        "${extra_args[@]}" \
        >"$comp_log" 2>&1 &
    COMP_PID=$!

    wait_for_socket "$socket" || fail "the compositor never listened ($slug)"

    local -a environment=(
        "WAYLAND_DISPLAY=$socket"
        "XDG_CONFIG_HOME=$config"
        "HOME=$TMP/home"
    )
    if [[ "$pseudo" == "en-XA" ]]; then
        environment+=("AURORA_PSEUDO_LOCALE=en-XA")
    fi
    env "${environment[@]}" "$EDITOR" "$document" >"$app_log" 2>&1 &
    APP_PID=$!

    sleep 0.4
    kill -0 "$APP_PID" 2>/dev/null \
        || fail "the editor exited before the capture ($slug): $(cat "$app_log")"

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""

    [[ -s "$out" ]] || fail "missing screenshot $out"
    grep -q "new toplevel" "$comp_log" || fail "the editor window never mapped ($slug)"
    if grep -qi "panicked at" "$app_log"; then
        fail "the editor panicked ($slug)"
    fi
    local size
    size="$(identify -format '%wx%h' "$out")"
    [[ "$size" == "1280x800" ]] || fail "$out is $size, expected 1280x800"

    # The window is placed at 80,80 with a 17 px shadow and a 34 px titlebar,
    # so the client's tab strip sits around 97x131. Count light ink there (the
    # tab name and saved state) so an unconfigured or blank client buffer is a
    # failure even when the compositor's own titlebar still paints.
    local ink tab_ink
    ink="$(convert "$out" -crop 820x580+80+80 +repage \
        -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > 420) n += $1+0 } END { print n+0 }')"
    (( ink > 400 )) || fail "the editor window drew almost no text ($slug, $ink px)"
    tab_ink="$(convert "$out" -crop 780x30+105+140 +repage \
        -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > 420) n += $1+0 } END { print n+0 }')"
    (( tab_ink > 60 )) || fail "the editor tab strip drew no text ($slug, $tab_ink px)"

    echo "captured $out"
}

# Language::ALL order, which is also the order the settings picker offers.
for language in zh-CN en ja it de fr es ru pt-BR; do
    run_scene "$language" "$language"
done

# en-XA is not a Language: it pseudo-localizes the English catalogue and must
# stay distinguishable from the plain English capture.
run_scene en en-XA en-XA

# Hover: the compositor's --test-click injects a pointer move at frame 55, then
# a press and release. The move is the only pointer-injection hook available to
# a client test, and the row under (150,235) stays hovered through frame 90.
run_scene en en-hover "" "--test-click 150,235"

# Failure status: row 1 is binary.bin, which Document::open rejects as non-UTF-8.
# English plus the three long-position locales (de/fr/ru) must keep the whole
# caret position visible; only the transient danger message may be clipped.
run_scene en en-error "" "--test-click 150,235" "$ERROR_PROJECT/notes.txt"
for language in de fr ru; do
    run_scene "$language" "$language-error" "" "--test-click 150,235" "$ERROR_PROJECT/notes.txt"
done

# Every translated chrome must differ from English. The caret blinks between
# scenes (about 40 px), so a threshold in the hundreds ignores timing noise and
# still catches "the setting was written but never read".
reference="$OUT_DIR/editor-en.png"
for slug in zh-CN ja it de fr es ru pt-BR en-XA; do
    capture="$OUT_DIR/editor-$slug.png"
    diff_pixels="$(compare -metric AE "$reference" "$capture" null: 2>&1 || true)"
    diff_pixels="${diff_pixels%% *}"
    if [[ ! "$diff_pixels" =~ ^[0-9]+$ ]] || (( diff_pixels < 400 )); then
        fail "editor-$slug.png is not a translated chrome (diff from en: $diff_pixels px)"
    fi
done

pixel_rgb() {
    convert "$1" -crop "1x1+$2+$3" +repage \
        -format '%[fx:int(255*r)],%[fx:int(255*g)],%[fx:int(255*b)]' info:
}

# The active tab must paint the `.ed-tab.on` surface panel and the 14 px app
# icon, not just the accent underline. (112,145) is inside the panel between its
# left edge and the icon; (300,145) is the plain tab strip to its right;
# (118,145) is the violet icon tile outside its document glyph.
panel_rgb="$(pixel_rgb "$reference" 112 145)"
strip_rgb="$(pixel_rgb "$reference" 300 145)"
icon_rgb="$(pixel_rgb "$reference" 118 145)"
IFS=, read -r panel_r panel_g panel_b <<<"$panel_rgb"
IFS=, read -r strip_r strip_g strip_b <<<"$strip_rgb"
IFS=, read -r icon_r icon_g icon_b <<<"$icon_rgb"
if (( panel_r < 10 || panel_r > 14 || panel_g < 16 || panel_g > 20 ||
    panel_b < 20 || panel_b > 24 )); then
    fail "the active tab has no --win panel (got $panel_rgb, strip $strip_rgb)"
fi
if (( strip_r < 14 || strip_g < 22 || strip_b < 26 )); then
    fail "the tab strip is not --titlebar beside the tab (got $strip_rgb)"
fi
[[ "$panel_rgb" != "$strip_rgb" ]] \
    || fail "the active tab panel is the same colour as the strip ($panel_rgb)"
if (( icon_r < 100 || icon_r > 180 || icon_g < 60 || icon_g > 140 || icon_b < 200 )); then
    fail "the tab app icon is not the shipped editor violet (got $icon_rgb)"
fi

# The current rail row must be the design's 14 % accent-soft (#102B25 over the
# #090E11 rail), not the old 25 % accent (#164135). Sample the empty right side
# of the notes.txt row, away from its icon and label.
current_rgb="$(pixel_rgb "$reference" 265 235)"
IFS=, read -r current_r current_g current_b <<<"$current_rgb"
if (( current_r < 13 || current_r > 19 || current_g < 39 || current_g > 47 ||
    current_b < 33 || current_b > 41 )); then
    fail "the current rail row is not accent-soft 14 % (got $current_rgb)"
fi

# The hovered row paints --card (#171D21 over the rail), which must differ from
# both the plain rail and the accent-soft current row.
hover_rgb="$(pixel_rgb "$OUT_DIR/editor-en-hover.png" 265 235)"
IFS=, read -r hover_r hover_g hover_b <<<"$hover_rgb"
if (( hover_r < 20 || hover_r > 26 || hover_g < 26 || hover_g > 32 ||
    hover_b < 30 || hover_b > 36 )); then
    fail "the hovered rail row is not card (got $hover_rgb)"
fi
[[ "$hover_rgb" != "$current_rgb" ]] \
    || fail "hover and current row use the same background ($hover_rgb)"

# A failed open must paint the message in theme.danger (#FF6B6B), never the
# success accent. The message sits before the right-aligned filename, so crop
# the status band and count red-dominant pixels.
status_left_ink() {
    convert "$1" -crop 230x20+285+628 +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > 300) n += $1+0 } END { print n+0 }'
}
for language in en de fr ru; do
    capture="$OUT_DIR/editor-$language-error.png"
    danger_pixels="$(convert "$capture" \
        -crop 390x20+400+628 +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r > 150 && g < 160 && b < 160) n += $1+0 } END { print n+0 }')"
    (( danger_pixels > 20 )) \
        || fail "the $language OpenFailed message is not danger ($danger_pixels px)"

    # The position string must be byte-identical between the normal and error
    # captures. A fit_line ellipsis would drop pixels, so an equal ink count in
    # the left slot proves the message and metadata yielded instead.
    normal_ink="$(status_left_ink "$OUT_DIR/editor-$language.png")"
    error_ink="$(status_left_ink "$capture")"
    ink_delta=$((normal_ink > error_ink ? normal_ink - error_ink : error_ink - normal_ink))
    (( ink_delta <= 10 )) \
        || fail "the $language status position was truncated in the error scene (normal $normal_ink px, error $error_ink px)"
done

echo "Editor i18n test passed: 9 languages + en-XA + hover + 4 error locales in $OUT_DIR"
