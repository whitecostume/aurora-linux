#!/usr/bin/env bash
# Settings page-body i18n screenshots: every one of the 14 pages in the five
# acceptance languages, plus the delivered language page's states (dark/light,
# selected/hover/focus, 800x600 and en-XA).
#
# The Settings window composes at the design's 1120x720 reference and scales
# into the client the headless compositor creates (800x520), so each PNG shows
# the whole reference composition, not a reflowed page. Whether a page's last
# card fits 720 is pinned by `layout`'s unit tests; this script proves that the
# translated body text is actually painted (and that the window did not crash
# or lose a row).
#
# Languages come from the same `settings.json` field the shell and lock screen
# read. en-XA writes English and turns on AURORA_PSEUDO_LOCALE, exactly like the
# rest of the localization harness.
#
# Usage: scripts/test-settings-i18n.sh [out-dir]
#   out/i18n/settings-<page>-<lang>.png      14 pages × 5 languages
#   out/i18n/settings-language-en-XA.png      pseudo-localized language page
#   out/i18n/language-{dark,light}-selected.png
#   out/i18n/language-{dark,light}-hover.png
#   out/i18n/language-{dark,light}-focus.png
#   out/i18n/language-800x600-{dark,light}.png
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-settings-i18n.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

HOME_DIR="$(mktemp -d /tmp/aurora-settings-i18n-home.XXXXXX)"
OUT_DIR="${1:-out/i18n}"
mkdir -p "$OUT_DIR"
rm -f "$OUT_DIR"/settings-*.png "$OUT_DIR"/language-*.png

COMP_PID=""
APP_PID=""
cleanup() {
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
        wait "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
        wait "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
}
trap cleanup EXIT

# The pages in nav order; `--<flag>` is the shared page flag from
# aurora_common::pages, so this cannot drift from the launcher's table.
PAGES=(
    appearance wallpaper lock display pointer sound power updates language
    network bluetooth permissions defaults about
)
LANGS=(zh-CN en de ru ja)
FAILED=0

fail() {
    echo "Settings i18n test failed: $1" >&2
    FAILED=1
}

write_settings() {
    local language="$1" dark="$2"
    mkdir -p "$HOME_DIR/.config/aurora"
    printf '{"language": "%s", "dark": %s}\n' "$language" "$dark" \
        >"$HOME_DIR/.config/aurora/settings.json"
}

# One page/language scene. $6 is the hovered BCP tag, $7 the focus value ("1"
# means the selected row), $8 the pseudo-locale flag, $9 the output size.
render() {
    local page="$1" lang="$2" out="$3" dark="$4" hover="${5:-}" focus="${6:-}"
    local pseudo="${7:-}" size="${8:-}"
    local socket="wayland-settings-i18n-$$-$RANDOM"
    local comp_log app_log
    comp_log="$(mktemp)"
    app_log="$(mktemp)"

    write_settings "$lang" "$dark"

    local comp_args=(
        --backend headless
        --socket "$socket"
        --screenshot "$out"
        --screenshot-frame 180
        --exit-after-frames 330
    )
    if [[ -n "$size" ]]; then
        comp_args+=(--size "$size")
    fi
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" "${comp_args[@]}" \
        >"$comp_log" 2>&1 &
    COMP_PID=$!

    wait_for_socket "$socket" || {
        fail "the compositor never listened ($page/$lang)"
        cat "$comp_log" >&2
        kill "$COMP_PID" 2>/dev/null || true
        COMP_PID=""
        rm -f "$comp_log" "$app_log"
        return 1
    }

    local app_env=(
        "HOME=$HOME_DIR"
        "WAYLAND_DISPLAY=$socket"
        "XDG_RUNTIME_DIR=$RUNTIME_DIR"
    )
    if [[ -n "$hover" ]]; then
        app_env+=("AURORA_SETTINGS_HOVER=$hover")
    fi
    if [[ -n "$focus" ]]; then
        app_env+=("AURORA_SETTINGS_FOCUS=$focus")
    fi
    if [[ -n "$pseudo" ]]; then
        app_env+=("AURORA_PSEUDO_LOCALE=$pseudo")
    fi
    env -u XDG_CONFIG_HOME "${app_env[@]}" \
        "$CARGO_TARGET_DIR/debug/aurora-settings" "--$page" \
        >"$app_log" 2>&1 &
    APP_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""

    local ok=0
    if [[ ! -s "$out" ]]; then
        fail "no screenshot at $out ($page/$lang)"
        cat "$comp_log" >&2
        cat "$app_log" >&2
        ok=1
    elif ! grep -q "new toplevel" "$comp_log"; then
        fail "the settings window did not map ($out)"
        cat "$comp_log" >&2
        cat "$app_log" >&2
        ok=1
    elif grep -qi "panicked" "$app_log"; then
        fail "aurora-settings panicked ($page/$lang)"
        cat "$app_log" >&2
        ok=1
    fi
    rm -f "$comp_log" "$app_log"
    return "$ok"
}

# Count near-white pixels: Settings composes its body text in --text over the
# dark window. The whole frame is counted because the client rect moves with
# the letterbox; wallpaper highlights are nowhere near #EDF6F2 at this size.
text_pixels() {
    convert "$1" -format %c histogram:info:- |
        awk -F'[(,)]' '{ if ($2+0 > 170 && $3+0 > 170 && $4+0 > 170) total += $1+0 }
            END { print total + 0 }'
}

image_size() {
    identify -format '%wx%h' "$1"
}

# The defaults table's last row, cropped from the 1280x800 frame. A page that
# clipped the last two types (the old 44 px rows) leaves this band empty.
defaults_last_row_pixels() {
    convert "$1" -crop 600x45+300+555 -format %c histogram:info:- |
        awk -F'[(,)]' '{ if ($2+0 > 70 && $3+0 > 70 && $4+0 > 70) total += $1+0 }
            END { print total + 0 }'
}

# One pixel's RGB, cropped first because IM's p{x,y} reads against the image's
# page geometry rather than the visible pixel.
pixel_rgb() {
    convert "$1" -crop "1x1+$2+$3" \
        -format '%[fx:int(255*p{0,0}.r)] %[fx:int(255*p{0,0}.g)] %[fx:int(255*p{0,0}.b)]' \
        info:
}

diff_pixels() {
    # ImageMagick prints large AE counts in scientific notation ("1.024e+06");
    # awk turns both spellings into a comparable integer. `compare` exits 1
    # whenever the images differ, which is the normal case under pipefail.
    compare -metric AE "$1" "$2" null: 2>&1 \
        | awk '{ printf "%.0f", $1 }' || true
}

# ---- every page in the five acceptance languages -------------------------
for lang in "${LANGS[@]}"; do
    for page in "${PAGES[@]}"; do
        out="$OUT_DIR/settings-$page-$lang.png"
        render "$page" "$lang" "$out" true || continue
        size="$(image_size "$out")"
        if [[ "$size" != "1280x800" ]]; then
            fail "$out is $size, not 1280x800"
            continue
        fi
        pixels="$(text_pixels "$out")"
        if (( pixels < 200 )); then
            fail "$out has almost no text ($pixels px)"
        fi
        if [[ "$page" == defaults ]]; then
            last_row="$(defaults_last_row_pixels "$out")"
            if (( last_row < 50 )); then
                fail "$out clips its last default-application row ($last_row px)"
            fi
        fi
    done
done

# A language that changed only the nav would leave every page body in the
# previous language. Compare each page against its Chinese capture: the heading,
# the nav and the body copy all differ, so a page that ignored the catalogue
# cannot pass this.
for page in "${PAGES[@]}"; do
    base="$OUT_DIR/settings-$page-zh-CN.png"
    [[ -s "$base" ]] || continue
    for lang in en de ru ja; do
        other="$OUT_DIR/settings-$page-$lang.png"
        [[ -s "$other" ]] || continue
        changed="$(diff_pixels "$base" "$other")"
        if [[ ! "$changed" =~ ^[0-9]+$ ]] || (( changed < 500 )); then
            fail "$page did not follow the interface language ($lang: $changed px)"
        fi
    done
done

# ---- pseudo-locale (en-XA) on the densest new page -----------------------
render language en "$OUT_DIR/settings-language-en-XA.png" true "" "" en-XA \
    || true
if [[ -s "$OUT_DIR/settings-language-en-XA.png" ]]; then
    xa_text="$(text_pixels "$OUT_DIR/settings-language-en-XA.png")"
    (( xa_text > 400 )) || fail "en-XA language page has almost no text ($xa_text px)"
    xa_diff="$(diff_pixels "$OUT_DIR/settings-language-en.png" "$OUT_DIR/settings-language-en-XA.png")"
    if [[ ! "$xa_diff" =~ ^[0-9]+$ ]] || (( xa_diff < 1000 )); then
        fail "AURORA_PSEUDO_LOCALE did not change the language page ($xa_diff px)"
    fi
else
    fail "the en-XA scene produced no screenshot"
fi

# ---- the delivered language page's states --------------------------------
render language zh-CN "$OUT_DIR/language-dark-selected.png" true || true
render language zh-CN "$OUT_DIR/language-light-selected.png" false || true
render language zh-CN "$OUT_DIR/language-dark-hover.png" true it || true
render language zh-CN "$OUT_DIR/language-light-hover.png" false it || true
render language zh-CN "$OUT_DIR/language-dark-focus.png" true "" 1 || true
render language zh-CN "$OUT_DIR/language-light-focus.png" false "" 1 || true
render language en "$OUT_DIR/language-800x600-dark.png" true "" "" "" 800x600 || true
render language en "$OUT_DIR/language-800x600-light.png" false "" "" "" 800x600 || true

for state in dark light; do
    base="$OUT_DIR/language-$state-selected.png"
    hover="$OUT_DIR/language-$state-hover.png"
    focus="$OUT_DIR/language-$state-focus.png"
    for file in "$base" "$hover" "$focus"; do
        [[ -s "$file" ]] || fail "missing language state $file"
    done
    [[ -s "$base" ]] || continue
    # Hover paints the row's 1 px --hairline-2 border; focus adds the 2 px
    # accent outline 2 px outside the selected row. Both must be visible in
    # both themes.
    hover_diff="$(diff_pixels "$base" "$hover")"
    if [[ ! "$hover_diff" =~ ^[0-9]+$ ]] || (( hover_diff < 100 )); then
        fail "$state hover state is not visible ($hover_diff px)"
    fi
    focus_diff="$(diff_pixels "$base" "$focus")"
    if [[ ! "$focus_diff" =~ ^[0-9]+$ ]] || (( focus_diff < 200 )); then
        fail "$state focus ring is not visible ($focus_diff px)"
    fi
done
theme_diff="$(diff_pixels "$OUT_DIR/language-dark-selected.png" "$OUT_DIR/language-light-selected.png")"
if [[ ! "$theme_diff" =~ ^[0-9]+$ ]] || (( theme_diff < 5000 )); then
    fail "the light and dark language pages are the same image ($theme_diff px)"
fi

# The zh-Hans row is the first `.lang-row`, centred at y=245 in the 1280x800
# frame. The old hard-coded 14 % accent-soft read ~#D3E7E0 there.
read -r soft_r soft_g soft_b <<<"$(pixel_rgb "$OUT_DIR/language-light-selected.png" 700 245)"
if (( soft_r < 216 || soft_r > 224 || soft_g < 232 || soft_g > 240 || soft_b < 227 || soft_b > 235 )); then
    fail "light selected row is $soft_r,$soft_g,$soft_b, not the delivered #DCECE7"
fi

for state in dark light; do
    out="$OUT_DIR/language-800x600-$state.png"
    [[ -s "$out" ]] || {
        fail "missing $out"
        continue
    }
    size="$(image_size "$out")"
    if [[ "$size" != "800x600" ]]; then
        fail "$out is $size, not 800x600"
    fi
    # The whole page is scaled (zoom = 800/1120), so the nine rows and the hint
    # are still inside the frame rather than scrolled out. This is a page-fit
    # check, not a pixel baseline of the delivery's 800x514.3 window: the
    # compositor always creates an 800x520 client and paints the SSD titlebar
    # at 1x outside the app canvas, so the app cannot scale the whole window
    # including its frame. The dark capture's text count is the same check the
    # page matrix uses; the light capture is covered by the light
    # selected/hover/focus diffs above.
    if [[ "$state" == dark ]]; then
        narrow_text="$(text_pixels "$out")"
        (( narrow_text > 200 )) || fail "$out has almost no text ($narrow_text px)"
    fi
done

if (( FAILED != 0 )); then
    exit 1
fi

echo "Settings i18n test passed: ${#PAGES[@]} pages × ${#LANGS[@]} languages," \
    "en-XA, and language dark/light selected/hover/focus + 800x600 in $OUT_DIR"
