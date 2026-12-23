#!/usr/bin/env bash
# Interface-language test: render the Settings language page in Chinese, switch
# it through the same path the segmented control uses, then paint the shell and
# launcher in both languages from the saved settings file.
#
# The switch is driven by AURORA_SETTINGS_LANGUAGE because a screenshot test
# has no pointer to aim at the control; the hook calls App::set_language, which
# is exactly what a click dispatches. The shell scenes read the same file, so
# they cover the live path a real settings window leaves behind.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-settings -p aurora-shell

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

# Isolate the settings file from the developer's real ~/.config.
HOME_DIR="$(mktemp -d /tmp/aurora-i18n.XXXXXX)"

OUT_ZH="${1:-out/frame-settings-language-zh.png}"
OUT_EN="${OUT_ZH%.png}-en.png"
OUT_JA="${OUT_ZH%.png}-ja.png"
OUT_SHELL_ZH="${OUT_ZH%.png}-shell-zh.png"
OUT_SHELL_EN="${OUT_ZH%.png}-shell-en.png"
OUT_AI_ZH="${OUT_ZH%.png}-ai-zh.png"
OUT_AI_EN="${OUT_ZH%.png}-ai-en.png"
OUT_RIBBON_ZH="${OUT_ZH%.png}-ribbon-zh.png"
OUT_RIBBON_EN="${OUT_ZH%.png}-ribbon-en.png"
OUT_QUICK_ZH="${OUT_ZH%.png}-quick-zh.png"
OUT_QUICK_EN="${OUT_ZH%.png}-quick-en.png"
OUT_QUICK_XA="${OUT_ZH%.png}-quick-en-XA-1440x900.png"
OUT_QUICK_EN_1440="${OUT_ZH%.png}-quick-en-1440x900.png"
OUT_QUICK_EN_800="${OUT_ZH%.png}-quick-en-800x600.png"
OUT_QUICK_XA_800="${OUT_ZH%.png}-quick-en-XA-800x600.png"
OUT_NOTIF_ZH="${OUT_ZH%.png}-notifications-zh.png"
OUT_NOTIF_EN="${OUT_ZH%.png}-notifications-en.png"
OUT_CAL_ZH="${OUT_ZH%.png}-calendar-zh.png"
OUT_CAL_EN="${OUT_ZH%.png}-calendar-en.png"
OUT_CLIP_ZH="${OUT_ZH%.png}-clipboard-zh.png"
OUT_CLIP_EN="${OUT_ZH%.png}-clipboard-en.png"
mkdir -p "$(dirname "$OUT_ZH")"
rm -f "$OUT_ZH" "$OUT_EN" "$OUT_JA" "$OUT_SHELL_ZH" "$OUT_SHELL_EN" "$OUT_AI_ZH" "$OUT_AI_EN" \
    "$OUT_RIBBON_ZH" "$OUT_RIBBON_EN" "$OUT_QUICK_ZH" "$OUT_QUICK_EN" \
    "$OUT_QUICK_XA" "$OUT_QUICK_EN_1440" "$OUT_QUICK_EN_800" "$OUT_QUICK_XA_800" \
    "$OUT_NOTIF_ZH" "$OUT_NOTIF_EN" "$OUT_CAL_ZH" "$OUT_CAL_EN" \
    "$OUT_CLIP_ZH" "$OUT_CLIP_EN"

COMP_PID=""
APP_PID=""
SHELL_PID=""
DATA_ROOT=""
cleanup() {
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
    [[ -n "$DATA_ROOT" ]] && rm -rf "$DATA_ROOT"
}
trap cleanup EXIT

# Render one Settings scene on the language page. $1 is the output path and $2
# is an optional AURORA_SETTINGS_LANGUAGE value; no value means "load whatever
# settings.json says".
run_scene() {
    local out="$1"
    local language="${2:-}"
    local socket="wayland-i18n-$$-$RANDOM"
    local comp_log app_log
    comp_log="$(mktemp)"
    app_log="$(mktemp)"

    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 180 \
        --exit-after-frames 320 \
        >"$comp_log" 2>&1 &
    COMP_PID=$!

    wait_for_socket "$socket" || {
        echo "i18n test failed: the compositor never listened" >&2
        cat "$comp_log" >&2
        exit 1
    }
    if [[ -n "$language" ]]; then
        WAYLAND_DISPLAY="$socket" \
            env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
            AURORA_SETTINGS_LANGUAGE="$language" \
            "$CARGO_TARGET_DIR/debug/aurora-settings" --language \
            >"$app_log" 2>&1 &
    else
        WAYLAND_DISPLAY="$socket" \
            env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
            "$CARGO_TARGET_DIR/debug/aurora-settings" --language \
            >"$app_log" 2>&1 &
    fi
    APP_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""

    if [[ ! -s "$out" ]]; then
        echo "i18n test failed: no screenshot at $out" >&2
        cat "$comp_log" >&2
        cat "$app_log" >&2
        exit 1
    fi
    if ! grep -q "new toplevel" "$comp_log"; then
        echo "i18n test failed: the settings window did not map ($out)" >&2
        cat "$comp_log" >&2
        cat "$app_log" >&2
        exit 1
    fi
    rm -f "$comp_log" "$app_log"
}

# The page opens on the language tab in the default Chinese. The language page
# and its nav row must paint, so require the same text coverage the settings
# smoke test does rather than only a non-empty buffer.
run_scene "$OUT_ZH"

text_pixels() {
    convert "$1" -format %c histogram:info:- |
        awk -F'[(,)]' '{ if ($2+0 > 120 && $3+0 > 120 && $4+0 > 120) total += $1+0 }
            END { print total + 0 }'
}
zh_text="$(text_pixels "$OUT_ZH")"
(( zh_text > 400 )) || {
    echo "i18n test failed: the Chinese language page has almost no text ($zh_text px)" >&2
    exit 1
}

# Switch to English through the settings hook; the same call a segmented
# control click makes must persist the BCP-47 value.
run_scene "$OUT_EN" en
SETTINGS_FILE="$HOME_DIR/.config/aurora/settings.json"
if [[ ! -s "$SETTINGS_FILE" ]]; then
    echo "i18n test failed: switching the language did not write settings.json" >&2
    exit 1
fi
if ! grep -q '"language": "en"' "$SETTINGS_FILE"; then
    echo "i18n test failed: settings.json does not record the English choice" >&2
    cat "$SETTINGS_FILE" >&2
    exit 1
fi

en_text="$(text_pixels "$OUT_EN")"
(( en_text > 400 )) || {
    echo "i18n test failed: the English language page has almost no text ($en_text px)" >&2
    exit 1
}

# The two pages must not be the same image: if the switch were only written to
# disk, every label would still be Chinese and the comparison would be zero.
diff_pixels="$(compare -metric AE "$OUT_ZH" "$OUT_EN" null: 2>&1 || true)"
diff_pixels="${diff_pixels%% *}"
if [[ ! "$diff_pixels" =~ ^[0-9]+$ ]] || (( diff_pixels < 1000 )); then
    echo "i18n test failed: the painted page did not change (diff=$diff_pixels px)" >&2
    exit 1
fi

# A third language proves the picker is not hard-wired to the first two: the
# Japanese catalogue must paint a different page again.
run_scene "$OUT_JA" ja
ja_text="$(text_pixels "$OUT_JA")"
(( ja_text > 400 )) || {
    echo "i18n test failed: the Japanese language page has almost no text ($ja_text px)" >&2
    exit 1
}
ja_diff="$(compare -metric AE "$OUT_EN" "$OUT_JA" null: 2>&1 || true)"
ja_diff="${ja_diff%% *}"
if [[ ! "$ja_diff" =~ ^[0-9]+$ ]] || (( ja_diff < 1000 )); then
    echo "i18n test failed: the Japanese page did not change (diff=$ja_diff px)" >&2
    exit 1
fi

# The shell reads the same settings file. Give it the icon theme the session
# ships so the Dock is the real one, then open the launcher with the
# compositor's injected click; the screenshot contains the ribbon, the chips,
# the search placeholder and the footer hints.
DATA_ROOT="$(mktemp -d /tmp/aurora-i18n-data.XXXXXX)"
if ! bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1; then
    echo "i18n test failed: install-assets.sh could not build the icon theme" >&2
    exit 1
fi
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

write_language() {
    mkdir -p "$HOME_DIR/.config/aurora"
    printf '{"language": "%s"}\n' "$1" >"$HOME_DIR/.config/aurora/settings.json"
}

run_shell_scene() {
    local out="$1"
    local language="$2"
    local mode="${3:-launcher}"
    local pseudo="${4:-}"
    local size="${5:-}"
    write_language "$language"
    local socket="wayland-i18n-shell-$$-$RANDOM"
    local comp_log shell_log
    comp_log="$(mktemp)"
    shell_log="$(mktemp)"

    local comp_args=(
        --backend headless
        --socket "$socket"
        --screenshot "$out"
        --screenshot-frame 240
        --exit-after-frames 380
    )
    if [[ -n "$size" ]]; then
        comp_args+=(--size "$size")
    fi
    if [[ "$mode" == "launcher" ]]; then
        comp_args+=(--test-click 45,98)
    fi
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" "${comp_args[@]}" \
        >"$comp_log" 2>&1 &
    COMP_PID=$!

    wait_for_socket "$socket" || {
        echo "i18n test failed: the compositor never listened" >&2
        cat "$comp_log" >&2
        exit 1
    }
    local shell_env=(AURORA_APPD_NO_CGROUP=1)
    if [[ -n "$pseudo" ]]; then
        shell_env+=("AURORA_PSEUDO_LOCALE=$pseudo")
    fi
    if [[ "$mode" == "ai" ]]; then
        shell_env+=(AURORA_AI_TAB=1)
    elif [[ "$mode" == "quick" || "$mode" == "notifications" ]]; then
        shell_env+=("AURORA_DRAWER_TAB=$mode")
    elif [[ "$mode" == "calendar" ]]; then
        shell_env+=(AURORA_CALENDAR_OPEN=1)
    elif [[ "$mode" == "clipboard" ]]; then
        shell_env+=(AURORA_CLIPBOARD_OPEN=1)
    fi
    WAYLAND_DISPLAY="$socket" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" "${shell_env[@]}" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" \
        >"$shell_log" 2>&1 &
    SHELL_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""

    if [[ ! -s "$out" ]]; then
        echo "i18n test failed: no shell screenshot at $out" >&2
        cat "$comp_log" >&2
        cat "$shell_log" >&2
        exit 1
    fi
    if ! grep -q "new layer surface" "$comp_log"; then
        echo "i18n test failed: the shell did not create a layer surface ($out)" >&2
        cat "$comp_log" >&2
        cat "$shell_log" >&2
        exit 1
    fi
    if [[ "$mode" == "launcher" ]] && ! grep -q "launcher open" "$shell_log"; then
        echo "i18n test failed: the injected click did not open the launcher ($out)" >&2
        cat "$shell_log" >&2
        exit 1
    fi
    rm -f "$comp_log" "$shell_log"
}

run_shell_scene "$OUT_SHELL_ZH" zh-CN
zh_shell_text="$(text_pixels "$OUT_SHELL_ZH")"
(( zh_shell_text > 800 )) || {
    echo "i18n test failed: the Chinese shell has almost no text ($zh_shell_text px)" >&2
    exit 1
}

run_shell_scene "$OUT_SHELL_EN" en
en_shell_text="$(text_pixels "$OUT_SHELL_EN")"
(( en_shell_text > 800 )) || {
    echo "i18n test failed: the English shell has almost no text ($en_shell_text px)" >&2
    exit 1
}

shell_diff="$(compare -metric AE "$OUT_SHELL_ZH" "$OUT_SHELL_EN" null: 2>&1 || true)"
shell_diff="${shell_diff%% *}"
if [[ ! "$shell_diff" =~ ^[0-9]+$ ]] || (( shell_diff < 2000 )); then
    echo "i18n test failed: the shell did not follow settings.json (diff=$shell_diff px)" >&2
    exit 1
fi

# The ribbon and Dock with no overlay: the clock's date line and the Dock
# tooltips are the other surfaces whose text comes straight from settings.
run_shell_scene "$OUT_RIBBON_ZH" zh-CN desktop
run_shell_scene "$OUT_RIBBON_EN" en desktop
ribbon_diff="$(compare -metric AE "$OUT_RIBBON_ZH" "$OUT_RIBBON_EN" null: 2>&1 || true)"
ribbon_diff="${ribbon_diff%% *}"
if [[ ! "$ribbon_diff" =~ ^[0-9]+$ ]] || (( ribbon_diff < 150 )); then
    echo "i18n test failed: the ribbon did not follow settings.json (diff=$ribbon_diff px)" >&2
    exit 1
fi

# The smart centre's AI pane must follow too: it has the densest strings
# (suggestion chips, progress, history and the approval footer).
run_shell_scene "$OUT_AI_ZH" zh-CN ai
run_shell_scene "$OUT_AI_EN" en ai
ai_diff="$(compare -metric AE "$OUT_AI_ZH" "$OUT_AI_EN" null: 2>&1 || true)"
ai_diff="${ai_diff%% *}"
if [[ ! "$ai_diff" =~ ^[0-9]+$ ]] || (( ai_diff < 2000 )); then
    echo "i18n test failed: the AI pane did not follow settings.json (diff=$ai_diff px)" >&2
    exit 1
fi

# Quick settings and notifications: the tile labels, slider captions, status
# line and the two footer actions.
run_shell_scene "$OUT_QUICK_ZH" zh-CN quick
run_shell_scene "$OUT_QUICK_EN" en quick
quick_diff="$(compare -metric AE "$OUT_QUICK_ZH" "$OUT_QUICK_EN" null: 2>&1 || true)"
quick_diff="${quick_diff%% *}"
if [[ ! "$quick_diff" =~ ^[0-9]+$ ]] || (( quick_diff < 1000 )); then
    echo "i18n test failed: quick settings did not follow settings.json (diff=$quick_diff px)" >&2
    exit 1
fi

# Pseudo-localization (en-XA) is a QA mode, not a tenth language: the shell
# still loads English from settings.json, then accents every Latin word and
# grows it by ~40 % (localization.md §7). The quick-settings drawer is the
# densest surface the delivery has an en-XA baseline for, so the pseudo flag
# must visibly change it at the design's 1440×900 size without breaking the
# scene. Both images are produced at the same size; a font-size change could
# not pass as "pseudo-localization".
run_shell_scene "$OUT_QUICK_EN_1440" en quick "" 1440x900
run_shell_scene "$OUT_QUICK_XA" en quick en-XA 1440x900
xa_size="$(identify -format '%wx%h' "$OUT_QUICK_XA")"
if [[ "$xa_size" != "1440x900" ]]; then
    echo "i18n test failed: the en-XA scene is $xa_size, not 1440x900" >&2
    exit 1
fi
xa_text="$(text_pixels "$OUT_QUICK_XA")"
(( xa_text > 800 )) || {
    echo "i18n test failed: the en-XA quick settings pane has almost no text ($xa_text px)" >&2
    exit 1
}
xa_diff="$(compare -metric AE "$OUT_QUICK_EN_1440" "$OUT_QUICK_XA" null: 2>&1 || true)"
xa_diff="${xa_diff%% *}"
if [[ ! "$xa_diff" =~ ^[0-9]+$ ]] || (( xa_diff < 1000 )); then
    echo "i18n test failed: AURORA_PSEUDO_LOCALE did not change the English pane (diff=$xa_diff px)" >&2
    exit 1
fi

# The acceptance size from docs/localization.md §7: the same pane at 800×600.
# Both the plain English and the pseudo build must paint; the pseudo image is
# compared against the English one at the same size, so a font-size change
# cannot pass as "pseudo-localization".
run_shell_scene "$OUT_QUICK_EN_800" en quick "" 800x600
run_shell_scene "$OUT_QUICK_XA_800" en quick en-XA 800x600
xa_800_size="$(identify -format '%wx%h' "$OUT_QUICK_XA_800")"
if [[ "$xa_800_size" != "800x600" ]]; then
    echo "i18n test failed: the narrow en-XA scene is $xa_800_size, not 800x600" >&2
    exit 1
fi
xa_800_text="$(text_pixels "$OUT_QUICK_XA_800")"
(( xa_800_text > 800 )) || {
    echo "i18n test failed: the 800x600 en-XA pane has almost no text ($xa_800_text px)" >&2
    exit 1
}
xa_800_diff="$(compare -metric AE "$OUT_QUICK_EN_800" "$OUT_QUICK_XA_800" null: 2>&1 || true)"
xa_800_diff="${xa_800_diff%% *}"
if [[ ! "$xa_800_diff" =~ ^[0-9]+$ ]] || (( xa_800_diff < 800 )); then
    echo "i18n test failed: AURORA_PSEUDO_LOCALE did not change the 800x600 pane (diff=$xa_800_diff px)" >&2
    exit 1
fi

run_shell_scene "$OUT_NOTIF_ZH" zh-CN notifications
run_shell_scene "$OUT_NOTIF_EN" en notifications
notif_diff="$(compare -metric AE "$OUT_NOTIF_ZH" "$OUT_NOTIF_EN" null: 2>&1 || true)"
notif_diff="${notif_diff%% *}"
if [[ ! "$notif_diff" =~ ^[0-9]+$ ]] || (( notif_diff < 150 )); then
    echo "i18n test failed: notifications did not follow settings.json (diff=$notif_diff px)" >&2
    exit 1
fi

run_shell_scene "$OUT_CAL_ZH" zh-CN calendar
run_shell_scene "$OUT_CAL_EN" en calendar
cal_diff="$(compare -metric AE "$OUT_CAL_ZH" "$OUT_CAL_EN" null: 2>&1 || true)"
cal_diff="${cal_diff%% *}"
if [[ ! "$cal_diff" =~ ^[0-9]+$ ]] || (( cal_diff < 300 )); then
    echo "i18n test failed: the calendar did not follow settings.json (diff=$cal_diff px)" >&2
    exit 1
fi

run_shell_scene "$OUT_CLIP_ZH" zh-CN clipboard
run_shell_scene "$OUT_CLIP_EN" en clipboard
clip_diff="$(compare -metric AE "$OUT_CLIP_ZH" "$OUT_CLIP_EN" null: 2>&1 || true)"
clip_diff="${clip_diff%% *}"
if [[ ! "$clip_diff" =~ ^[0-9]+$ ]] || (( clip_diff < 300 )); then
    echo "i18n test failed: the clipboard did not follow settings.json (diff=$clip_diff px)" >&2
    exit 1
fi

echo "i18n test passed: $OUT_ZH ($zh_text text px) -> $OUT_EN" \
    "($en_text text px, $diff_pixels changed); shell $OUT_SHELL_ZH -> $OUT_SHELL_EN" \
    "($zh_shell_text/$en_shell_text text px, $shell_diff changed); AI pane" \
    "$OUT_AI_ZH -> $OUT_AI_EN ($ai_diff changed); en-XA quick" \
    "$OUT_QUICK_XA ($xa_diff changed) and $OUT_QUICK_XA_800 ($xa_800_diff changed)"
