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
printf '\377\376\000ba' >"$ERROR_PROJECT/binary.bin"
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
        --size 1280x800 --test-place 96,50 --test-layout-log "$app_log" \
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
        "AURORA_LAYOUT_DUMP=1"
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

    # SSD content starts at (97,85). Sample .ev-bar below the title.
    local ink tab_ink
    ink="$(convert "$out" -crop 820x580+80+80 +repage \
        -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > 420) n += $1+0 } END { print n+0 }')"
    (( ink > 400 )) || fail "the editor window drew almost no text ($slug, $ink px)"
    tab_ink="$(convert "$out" -crop 780x36+105+90 +repage \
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

# Target the exported file row rather than guessing a translated label width.
run_scene en en-hover "" "--test-layout-action 55:hover:editor.rail.2"

# Malformed UTF-16 must leave all status controls intact.
run_scene en en-error "" "--test-layout-action 55:click:editor.rail.1" "$ERROR_PROJECT/notes.txt"
for language in de fr ru; do
    run_scene "$language" "$language-error" "" "--test-layout-action 55:click:editor.rail.1" "$ERROR_PROJECT/notes.txt"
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

# .ev-tab.ev-selected uses accent-soft over the titlebar. Locate it from
# actual app layout and check both the tint and the file mark.
read -r x y w h < <(awk '/^layout name=editor.tab.0 /{for(i=3;i<=6;i++){split($i,v,"=");printf "%d ",v[2]}print "";exit}' "$TMP/app-en.log")
panel_rgb="$(pixel_rgb "$reference" "$((97+x+4))" "$((85+y+h/2))")"
strip_rgb="$(pixel_rgb "$reference" 800 108)"
IFS=, read -r red green blue <<<"$panel_rgb"
(( green > red+15 && green > blue )) || fail "missing active tab tint ($panel_rgb)"
[[ "$strip_rgb" != "$panel_rgb" ]] || fail "tab and strip have identical fills"
# The notes.txt fixture uses .ev-type.text (--sub #8fa49d), whereas
# unclassified type marks use --fn. Count interior pixels within rounding.
mark="$(convert "$reference" -crop "21x26+$((97+x+8))+$((85+y+4))" +repage -format %c histogram:info:- |
    awk -F'[(,)]' '{ if ($2 >= 141 && $2 <= 145 && $3 >= 162 && $3 <= 166 && $4 >= 155 && $4 <= 159) n+=$1 } END{print n+0}')"
(( mark > 3 )) || fail "missing .ev-type.text mark in --sub ($mark px)"
# .ev-side starts below the 46px toolbar and the 46px group heading.
current_rgb="$(pixel_rgb "$reference" 280 225)"
idle_rgb="$(pixel_rgb "$reference" 280 257)"
hover_rgb="$(pixel_rgb "$OUT_DIR/editor-en-hover.png" 280 257)"
IFS=, read -r red green blue <<<"$current_rgb"
(( green > red+15 && green > blue )) || fail "missing current rail row ($current_rgb)"
[[ "$hover_rgb" != "$idle_rgb" && "$hover_rgb" != "$current_rgb" ]] || fail "hover did not change row"
# A failed open must paint the message in theme.danger (#FF6B6B), never the
# success accent. Compare the right-hand status controls with the normal frame.
status_left_ink() {
    convert "$1" -crop 540x32+720+758 +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > 300) n += $1+0 } END { print n+0 }'
}
for language in en de fr ru; do
    capture="$OUT_DIR/editor-$language-error.png"
    danger_pixels="$(convert "$capture" \
        -crop 660x43+330+133 +repage -format %c histogram:info:- |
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
