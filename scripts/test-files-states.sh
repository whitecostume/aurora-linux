#!/usr/bin/env bash
# Files empty and read-error states, rendered through the real window.
#
# The delivery's `states.html` has one `files/empty` pane (folder glyph,
# "此文件夹为空", explanatory line, 新建文件夹) and one `files/error` pane
# (danger warning triangle, "无法读取此位置", the permission sentence, 重试
# and 返回主目录). This script proves both are painted, that the error state
# replaces a previous listing instead of sitting over it, and that each button
# runs the action the pointer handler runs.
#
# The states are reached through `AURORA_FILES_*` hooks only because a
# headless capture cannot aim a pointer at a centred card. The click hook
# resolves the button by its laid-out region and goes through the same
# `run_state_action` as a real press, so a missing button fails the test
# rather than silently skipping the click.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-files

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-files-states.XXXXXX)"
COMP_PID=""
APP_PID=""
LAST_APP_LOG=""

cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    chmod -R u+rwx "$TMP" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Files states test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    echo "--- app ---" >&2
    tail -20 "$LAST_APP_LOG" 2>/dev/null || true
    exit 1
}

render() {
    local out="$1" extra="$2" name="$3"
    local comp_size="${4:-1280x800}"
    local comp_env="${5:-}"
    local socket="wayland-files-states-$$-$name"
    : >"$TMP/comp.log"
    LAST_APP_LOG="$TMP/app-$name.log"
    # shellcheck disable=SC2086
    env $comp_env RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --size "$comp_size" \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 60 \
        --exit-after-frames 110 \
        --no-xwayland \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    # shellcheck disable=SC2086
    env $extra \
        WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-files" >"$LAST_APP_LOG" 2>&1 &
    APP_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""
    [[ -s "$out" ]] || fail "no screenshot for $name"
    grep -q "mapped window" "$TMP/comp.log" || fail "the window never mapped ($name)"
}

# Light-on-dark ink, for "is anything drawn" assertions.
ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}

# Danger ink: the theme's `danger` is red-dominant (#D93535 dark, #B3261E
# light), so a pixel with a clear red lead is the warning glyph or heading.
danger_ink() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r > 110 && r > g + 40 && r > b + 40) n += $1+0 } END { print n+0 }'
}

mean() {
    convert "$1" -crop "$2" +repage -format '%[fx:mean]' info:
}

# ---- fixtures -------------------------------------------------------------
LISTING="$TMP/listing"
mkdir -p "$LISTING"
printf 'old listing row' >"$LISTING/stale.txt"

PLAIN="$TMP/plain.txt"
printf 'not a directory' >"$PLAIN"

EMPTY="$TMP/empty"
mkdir -p "$EMPTY"

HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR"
printf 'welcome' >"$HOME_DIR/welcome.txt"

# The state cards read `Theme`, so they must be captured in both palettes.
LIGHT_CONFIG="$TMP/light-config"
mkdir -p "$LIGHT_CONFIG/aurora"
printf '{"dark":false}\n' >"$LIGHT_CONFIG/aurora/settings.json"

# ---- 1. read error: a file path is not a directory (ENOTDIR) -------------
# The app first lists LISTING, then navigates to PLAIN. The failed read must
# replace the rows, not keep stale.txt under the error card.
ERROR_OUT="$OUT_DIR/frame-files-error.png"
rm -f "$ERROR_OUT"
render "$ERROR_OUT" \
    "AURORA_FILES_START=$LISTING AURORA_FILES_NAVIGATE=$PLAIN AURORA_FILES_DUMP_STATE=1" \
    error

grep -q "files-state reload directory=$PLAIN error=not-directory" "$LAST_APP_LOG" \
    || fail "the file path did not reach the not-a-directory error state"
grep -q "files-error-title 无法读取此位置" "$LAST_APP_LOG" \
    || fail "the error card title is not the design's 无法读取此位置"
grep -q "files-error-body 这不是文件夹。" "$LAST_APP_LOG" \
    || fail "the ENOTDIR body is not the translated not-a-folder sentence"
grep -q "files-state-actions retry,home" "$LAST_APP_LOG" \
    || fail "the error card did not lay out both retry and home buttons"

# The warning triangle and the danger heading are red; the box sits in the
# centre of the list area.
red="$(danger_ink "$ERROR_OUT" 520x240+330+330)"
(( red > 120 )) || fail "no danger-coloured warning/title in the error card ($red px)"

# The old listing's first row is gone. A row of stale.txt would sit at the
# top of the list area (y=197, before the centred card at y~319).
stale="$(ink "$ERROR_OUT" 500x40+320+200 500)"
(( stale < 20 )) || fail "the previous listing survived under the error card ($stale px)"

# A missing path is the third read failure the design's copy must not claim
# as a permission problem.
MISSING_OUT="$OUT_DIR/frame-files-error-missing.png"
rm -f "$MISSING_OUT"
render "$MISSING_OUT" \
    "AURORA_FILES_START=$TMP/no-such-folder AURORA_FILES_DUMP_STATE=1" \
    missing
grep -q "files-state reload directory=$TMP/no-such-folder error=not-found" "$LAST_APP_LOG" \
    || fail "the missing path did not reach the not-found error state"
grep -q "files-error-body 此位置不存在。" "$LAST_APP_LOG" \
    || fail "the missing-path body is not the translated not-found sentence"
missing_red="$(danger_ink "$MISSING_OUT" 520x240+330+330)"
(( missing_red > 120 )) || fail "missing path lost the error card ($missing_red red px)"

# ---- 2. retry -------------------------------------------------------------
# Retrying an unreadable path must re-run the read (a second reload for the
# same directory) and keep the same error, not blank the card or panic.
RETRY_OUT="$OUT_DIR/frame-files-error-retry.png"
rm -f "$RETRY_OUT"
render "$RETRY_OUT" \
    "AURORA_FILES_START=$PLAIN AURORA_FILES_CLICK=retry AURORA_FILES_DUMP_STATE=1" \
    error-retry

grep -q "files-state-actions retry,home" "$LAST_APP_LOG" \
    || fail "the retry scene did not find both error buttons"
grep -q "files-state click directory=$PLAIN error=not-directory" "$LAST_APP_LOG" \
    || fail "retry did not reload the same unreadable directory"
reloads="$(grep -c "files-state reload directory=$PLAIN error=not-directory" "$LAST_APP_LOG" || true)"
(( reloads >= 2 )) || fail "retry did not issue a second read ($reloads reloads)"
retry_red="$(danger_ink "$RETRY_OUT" 520x240+330+330)"
(( retry_red > 120 )) || fail "retry lost the error card ($retry_red red px)"

# ---- 3. go home -----------------------------------------------------------
# The design's second action leaves the unreadable location for $HOME.
HOME_OUT="$OUT_DIR/frame-files-error-home.png"
rm -f "$HOME_OUT"
render "$HOME_OUT" \
    "AURORA_FILES_START=$PLAIN HOME=$HOME_DIR AURORA_FILES_CLICK=home AURORA_FILES_DUMP_STATE=1" \
    error-home

grep -q "files-state click directory=$HOME_DIR error=ok prompt=none" "$LAST_APP_LOG" \
    || fail "返回到主目录 did not navigate to HOME"
# The home listing's first row is back where the list starts, not an error.
home_rows="$(ink "$HOME_OUT" 500x40+320+200 500)"
(( home_rows > 40 )) || fail "the home listing drew no rows after the error ($home_rows px)"

# ---- 4. permission error copy (only when the test is not root) ------------
# A chmod 000 directory still reads as root, so this scene only runs for an
# unprivileged test user. It is the one state the design's sentence describes;
# ENOTDIR must not borrow it.
if [[ "$(id -u)" != 0 ]]; then
    SECRET="$TMP/secret"
    mkdir -p "$SECRET"
    chmod 000 "$SECRET"
    PERM_OUT="$OUT_DIR/frame-files-error-permission.png"
    rm -f "$PERM_OUT"
    render "$PERM_OUT" \
        "AURORA_FILES_START=$SECRET AURORA_FILES_DUMP_STATE=1" \
        permission
    chmod 700 "$SECRET"
    grep -q "files-state reload directory=$SECRET error=permission-denied" "$LAST_APP_LOG" \
        || fail "the unreadable directory did not report permission-denied"
    grep -q "files-error-body 权限不足。系统空间只读，应用只能访问自己的 App Space。" \
        "$LAST_APP_LOG" \
        || fail "the permission state did not use the design's sentence"
fi

# ---- 5. empty folder ------------------------------------------------------
EMPTY_OUT="$OUT_DIR/frame-files-empty.png"
rm -f "$EMPTY_OUT"
render "$EMPTY_OUT" \
    "AURORA_FILES_START=$EMPTY AURORA_FILES_DUMP_STATE=1" \
    empty

grep -q "files-empty-heading 此文件夹为空" "$LAST_APP_LOG" \
    || fail "the empty folder kept its design heading"
grep -q "files-state-actions new-folder" "$LAST_APP_LOG" \
    || fail "the empty folder has no 新建文件夹 button"
empty_ink="$(ink "$EMPTY_OUT" 400x150+386+350 300)"
(( empty_ink > 160 )) || fail "the empty folder card drew almost nothing ($empty_ink px)"

# The 新建文件夹 button must answer the pointer like the sidebar/toolbar
# buttons do: the card-hover token is one step brighter than the window
# surface the resting button uses.
HOVER_OUT="$OUT_DIR/frame-files-empty-hover.png"
rm -f "$HOVER_OUT"
render "$HOVER_OUT" \
    "AURORA_FILES_START=$EMPTY AURORA_FILES_HOVER=state:new-folder" \
    empty-hover
resting="$(mean "$EMPTY_OUT" 60x18+555+460)"
hovered="$(mean "$HOVER_OUT" 60x18+555+460)"
awk -v resting="$resting" -v hovered="$hovered" \
    'BEGIN { exit !(hovered > resting + 0.0005) }' \
    || fail "the new-folder button has no hover fill ($resting vs $hovered)"

# ---- 6. the empty folder's new-folder button opens the prompt -------------
EMPTY_CLICK_OUT="$OUT_DIR/frame-files-empty-prompt.png"
rm -f "$EMPTY_CLICK_OUT"
render "$EMPTY_CLICK_OUT" \
    "AURORA_FILES_START=$EMPTY AURORA_FILES_CLICK=new-folder AURORA_FILES_DUMP_STATE=1" \
    empty-click

grep -q "files-state click directory=$EMPTY error=ok prompt=new-folder" "$LAST_APP_LOG" \
    || fail "新建文件夹 did not open the new-folder prompt"
# The prompt card is 520x130 centred in the window; its title and field are
# drawn over the dimmed list.
prompt_ink="$(ink "$EMPTY_CLICK_OUT" 400x100+280+350 300)"
(( prompt_ink > 100 )) || fail "the new-folder prompt drew no text ($prompt_ink px)"

# ---- 7. the empty trash keeps its own copy and has no create button -------
TRASH_DATA="$TMP/trash-data"
mkdir -p "$TRASH_DATA/Trash/files" "$TRASH_DATA/Trash/info"
TRASH_OUT="$OUT_DIR/frame-files-trash-empty.png"
rm -f "$TRASH_OUT"
render "$TRASH_OUT" \
    "XDG_DATA_HOME=$TRASH_DATA AURORA_FILES_TRASH=1 AURORA_FILES_CLICK=new-folder AURORA_FILES_DUMP_STATE=1" \
    trash-empty

grep -q "files-empty-heading 废纸篓是空的" "$LAST_APP_LOG" \
    || fail "the empty trash lost its own heading"
grep -q "files-state-actions none" "$LAST_APP_LOG" \
    || fail "the empty trash exposed a new-folder button"
! grep -q "prompt=new-folder" "$LAST_APP_LOG" \
    || fail "clicking new-folder in the empty trash opened a prompt"

# ---- 8. light theme -------------------------------------------------------
# Both cards read the shared Theme; the light capture proves the card, title
# and buttons repaint instead of leaving a dark pane under a light toolbar.
ERROR_LIGHT="$OUT_DIR/frame-files-error-light.png"
rm -f "$ERROR_LIGHT"
render "$ERROR_LIGHT" \
    "AURORA_FILES_START=$PLAIN AURORA_FILES_DUMP_STATE=1 XDG_CONFIG_HOME=$LIGHT_CONFIG" \
    error-light
error_card_mean="$(mean "$ERROR_LIGHT" 40x20+340+330)"
awk -v m="$error_card_mean" 'BEGIN { exit !(m > 0.50) }' \
    || fail "the light error card stayed dark (mean $m)"

EMPTY_LIGHT="$OUT_DIR/frame-files-empty-light.png"
rm -f "$EMPTY_LIGHT"
render "$EMPTY_LIGHT" \
    "AURORA_FILES_START=$EMPTY AURORA_FILES_DUMP_STATE=1 XDG_CONFIG_HOME=$LIGHT_CONFIG" \
    empty-light
empty_card_mean="$(mean "$EMPTY_LIGHT" 40x20+390+355)"
awk -v m="$empty_card_mean" 'BEGIN { exit !(m > 0.50) }' \
    || fail "the light empty card stayed dark (mean $m)"

# ---- 9. the design's window size -----------------------------------------
# The delivery's Files window is 980x620. A saved session entry places the
# client there on a 1440x900 output, so the captures are the surface at its
# own reference size instead of the compositor's 800x520 default.
REF_STATE="$TMP/ref-state/aurora/session.json"
mkdir -p "$(dirname "$REF_STATE")"
cat >"$REF_STATE" <<'EOF'
{
  "windows": [
    {
      "app_id": "org.aurora.Files",
      "workspace": 0,
      "x": 230,
      "y": 120,
      "width": 980,
      "height": 620,
      "maximized": false
    }
  ]
}
EOF

REF_ERROR="$OUT_DIR/frame-files-error-980x620.png"
rm -f "$REF_ERROR"
render "$REF_ERROR" \
    "AURORA_FILES_START=$PLAIN AURORA_FILES_DUMP_STATE=1" \
    error-reference 1440x900 "AURORA_SESSION_FILE=$REF_STATE"
grep -q "files-state-size 980x620" "$LAST_APP_LOG" \
    || fail "the reference capture is not the 980x620 Files window"
# Content starts at (231,156); the 560-wide card is centred in the 802 px
# content area, and the danger glyph/title sit near its top.
ref_red="$(danger_ink "$REF_ERROR" 560x220+540+390)"
(( ref_red > 120 )) || fail "the reference error card drew no danger ink ($ref_red px)"

REF_EMPTY="$OUT_DIR/frame-files-empty-980x620.png"
rm -f "$REF_EMPTY"
render "$REF_EMPTY" \
    "AURORA_FILES_START=$EMPTY AURORA_FILES_DUMP_STATE=1" \
    empty-reference 1440x900 "AURORA_SESSION_FILE=$REF_STATE"
grep -q "files-state-size 980x620" "$LAST_APP_LOG" \
    || fail "the empty reference capture is not the 980x620 Files window"
ref_empty="$(ink "$REF_EMPTY" 420x165+600+407 300)"
(( ref_empty > 160 )) || fail "the reference empty card drew almost nothing ($ref_empty px)"

echo "Files states test passed: $ERROR_OUT (ENOTDIR card, danger glyph, retry+home), $RETRY_OUT (retry), $HOME_OUT (go home), $EMPTY_OUT (empty card, 新建文件夹), $EMPTY_CLICK_OUT (new-folder prompt), $TRASH_OUT (empty trash has no create button), $ERROR_LIGHT / $EMPTY_LIGHT (light cards), $REF_ERROR / $REF_EMPTY (980x620 reference)"