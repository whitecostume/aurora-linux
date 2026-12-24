#!/usr/bin/env bash
# Application grid (N6): the launcher is a fullscreen Launchpad-style grid fed
# by the shared `aurora-apps` registry.
#
# Two scenes:
#   1. all applications — a fixture XDG data directory with three desktop
#      entries and one AppImage. The screenshot must fill the whole output
#      (the old launcher was a 520x400 card), show the "Aurora" wordmark and
#      the search field, and paint a distinct coloured fallback tile for an
#      entry with no icon in the fixture icon theme.
#   2. filtered — the compositor types `zebra`; the grid becomes the grouped
#      result list and only the matching row may be painted.
#
# The registry's own parsing/search/MIME rules are unit-tested in
# `crates/aurora-apps`; this script proves the shell renders and filters it.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"
ALL_OUT="$OUT_DIR/frame-grid-all.png"
FILTERED_OUT="$OUT_DIR/frame-grid-filtered.png"
rm -f "$ALL_OUT" "$FILTERED_OUT"

TMP="$(mktemp -d /tmp/aurora-grid-test.XXXXXX)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# ---- A self-contained application tree -------------------------------------
# HOME/XDG_DATA_HOME point here, so the real host applications do not leak in
# and the expected tile set is fixed.
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_DATA_DIRS="$TMP/share"
export XDG_CONFIG_HOME="$TMP/home/.config"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_DATA_DIRS/applications" \
    "$XDG_DATA_HOME/aurora/appimages" "$XDG_CONFIG_HOME"

# The pixel and click assertions below use the Studio 54 px search
# field and 44 px results. The default 125% layout has separate scenes
# in test-launcher-accessibility.sh.
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"text_size":100}\n' > "$XDG_CONFIG_HOME/aurora/settings.json"

write_entry() {
    local dir="$1" id="$2" name="$3" exec="$4" icon="$5"
    cat >"$dir/$id.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=$name
Exec=$exec
Icon=$icon
ENTRY
}

# Two entries with icons in the fixture theme.
mkdir -p "$XDG_DATA_DIRS/icons/hicolor/64x64/apps"
convert -size 64x64 xc:'#2EA06E' "$XDG_DATA_DIRS/icons/hicolor/64x64/apps/alpha.png"
convert -size 64x64 xc:'#8B4ED6' "$XDG_DATA_DIRS/icons/hicolor/64x64/apps/beta.png"
write_entry "$XDG_DATA_DIRS/applications" org.example.Alpha "Alpha Editor" alpha alpha
printf 'StartupWMClass=AlphaWindow\n' >>"$XDG_DATA_DIRS/applications/org.example.Alpha.desktop"
write_entry "$XDG_DATA_DIRS/applications" org.example.Beta "Beta Browser" beta beta
# One entry with an icon name the theme does not contain: the grid must fall
# back to the tinted initial tile.
write_entry "$XDG_DATA_DIRS/applications" org.example.Zebra "Zebra Notes" zebra missing-icon
# One AppImage, discovered from the install directory with no desktop file.
printf '#!/bin/sh\nexit 0\n' >"$XDG_DATA_HOME/aurora/appimages/Fancy Tool.AppImage"
chmod 0755 "$XDG_DATA_HOME/aurora/appimages/Fancy Tool.AppImage"

run_scene() {
    local out="$1" log="$2"
    shift 2
    local socket="wayland-grid-$$-$RANDOM"
    : >"$log"
    NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --size 1440x900 \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "${GRID_FRAME:-150}" \
        --exit-after-frames 335 \
        "$@" \
        >"$log" 2>&1 &
    COMP_PID=$!
    sleep 0.4
    env XDG_DATA_HOME="$XDG_DATA_HOME" XDG_DATA_DIRS="$XDG_DATA_DIRS" \
        HOME="$HOME" XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
        WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    if [[ ${GRID_EXISTING_WINDOW:-0} == 1 ]]; then
        # Lifetime follows the compositor. Under llvmpipe the fifth click
        # can land after eight seconds, long after the old timeout fired.
        WAYLAND_DISPLAY="$socket" "$CARGO_TARGET_DIR/debug/aurora-test-client" \
            --app-id AlphaWindow >/dev/null 2>&1 &
        client_pid=$!
    fi
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    if [[ -n ${client_pid:-} ]]; then
        kill "$client_pid" 2>/dev/null || true
        wait "$client_pid" 2>/dev/null || true
        unset client_pid
    fi
}

fail() {
    echo "App grid test failed: $1" >&2
    echo "--- compositor ---" >&2
    for log in "$TMP"/comp*.log; do tail -42 "$log" 2>/dev/null || true; done
    echo "--- shell ---" >&2
    cat "$TMP/shell.log" 2>/dev/null || true
    exit 1
}

# --- Scene 1: the full grid ------------------------------------------------
run_scene "$ALL_OUT" "$TMP/comp.log" --test-click 45,98
[[ -s "$ALL_OUT" ]] || fail "missing grid screenshot"
grep -q "launcher open" "$TMP/shell.log" || fail "the app grid never opened"

# The grid is fullscreen: the scrim reaches the corners of the 1440x900
# output. The old launcher was a 520x400 centred card, which left the
# corners showing the wallpaper.
corner="$(convert "$ALL_OUT" -crop 8x8+0+0 +repage -format '%[fx:mean]' info:)"
awk -v value="$corner" 'BEGIN { exit !(value < 0.12) }' \
    || fail "the grid does not cover the top-left corner (mean $corner)"

# The header is the design's content column: 1040 px wide, centred, starting
# 86 px down. On a 1440 px output that is x = 200..1240, so the orb, the
# "应用程序" title and the 580x54 search field all sit in y = 86..176. Sampling
# outside the column (as an earlier version did at x=330) lands on the scrim.
top_ink="$(convert "$ALL_OUT" -crop 700x110+190+80 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r+g+b > 330) n += $1+0 } END { print n+0 }')"
(( top_ink > 900 )) || fail "no search field / wordmark in the grid header ($top_ink px)"

# Category chips sit under the search field. The active "全部" chip carries the
# accent-soft fill, so an accent-tinted pixel there proves the chip row drew.
chip_top=$((86 + 34 + 20 + 54 + 14))
chips="$(convert "$ALL_OUT" -crop 400x28+200+$chip_top +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (g > 60 && g > r + 20 && b > 40) n += $1+0 } END { print n+0 }')"
(( chips > 100 )) || fail "the launcher drew no category chips ($chips px)"

# The tile row: six columns from x=200. The first tile is selected, so
# it has the accent-soft wash behind it. Count saturated tile pixels — the
# fixture's two PNG icons are green and purple, the two fallback tiles are
# tints — anywhere in the grid area rather than in one hardcoded cell.
# No recent section: the apps heading starts 50 px below the chips and the
# grid 24 px below the heading (15 px line box + 9 px gap).
grid_top=$((chip_top + 28 + 22 + 24))
tints="$(convert "$ALL_OUT" -crop 1040x260+200+$grid_top +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if ((r > 120 && g > 120 && b < 90) ||
            (r < 90 && g > 120 && b > 120) ||
            (r > 100 && g < 100 && b > 120)) n += $1+0 } END { print n+0 }')"
(( tints > 800 )) || fail "the grid painted no icon or fallback tiles ($tints px)"

# Four fixture apps must all be on screen: each tile draws its name, and the
# name is light text on the dark scrim. Check that the light-ink count over the
# label band is far above a single label's worth.
labels="$(convert "$ALL_OUT" -crop 1040x30+200+$((grid_top + 70)) +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r+g+b > 380) n += $1+0 } END { print n+0 }')"
(( labels > 250 )) || fail "the tiles drew no labels ($labels px)"

# --- Scene 2: a query switches to the grouped result list ------------------
run_scene "$FILTERED_OUT" "$TMP/comp2.log" --test-grid-search zebra
[[ -s "$FILTERED_OUT" ]] || fail "missing filtered screenshot"

grep -q 'launcher search "zebra": 1 apps, 0 settings, 0 files' "$TMP/shell.log" \
    || fail "the query did not produce one application result"

# A non-empty query replaces the grid with the 44 px result list: one section
# heading under the chips, then the selected Zebra row. The row after it is
# bare scrim because nothing else matched.
list_top=$((chip_top + 28 + 22))
row_top=$((list_top + 24))
row_cell="$(convert "$FILTERED_OUT" -crop 240x44+200+$row_top +repage -format '%[fx:mean]' info:)"
empty_cell="$(convert "$FILTERED_OUT" -crop 240x44+200+$((row_top + 46)) +repage -format '%[fx:mean]' info:)"
awk -v row="$row_cell" -v empty="$empty_cell" 'BEGIN { exit !(row > empty + 0.005) }' \
    || fail "the search list has no result row (row $row_cell, empty $empty_cell)"

# The typed query is visible in the search field: bright glyph ink inside the
# field's 580x54 box, right of the 44 px magnifier gutter.
search_top=$((86 + 34 + 20))
query_ink="$(convert "$FILTERED_OUT" -crop 500x30+252+$((search_top + 12)) +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r+g+b > 420) n += $1+0 } END { print n+0 }')"
(( query_ink > 40 )) || fail "the search field does not show the typed query ($query_ink px)"

# The app tile resolves StartupWMClass, and blank space closes the grid after
# the search field and both launcher and Dock pin actions have been exercised.
GRID_EXISTING_WINDOW=1 GRID_FRAME=320 run_scene "$OUT_DIR/frame-grid-interaction.png" "$TMP/comp3.log" \
    --test-click 45,98 \
    --test-click 252,166 \
    --test-click 284,330,right \
    --test-click 310,380 \
    --test-click 284,330 \
    --test-click 45,475,right \
    --test-click 95,522 \
    --test-click 45,98 \
    --test-click 1300,780
grep -qF 'Activate { id:' "$TMP/comp3.log" \
    || fail "selecting a running app did not activate its window"
if grep -q 'launching desktop app .*org.example.Alpha' "$TMP/shell.log"; then
    fail "selecting a running app launched it again"
fi
grep -q 'dock pinned org.example.Alpha' "$TMP/shell.log" || fail "launcher menu did not pin the app"
grep -q 'dock unpinned org.example.Alpha' "$TMP/shell.log" || fail "Dock menu did not unpin the app"
[[ $(grep -c 'launcher closed' "$TMP/shell.log") -eq 2 ]] || fail "clicking blank space did not close the grid"

# A full page has four rows at 1440×900 with no recent section. Give the
# first tile on page two a unique icon, so the capture proves it turned.
for index in $(seq -w 1 21); do
    write_entry "$XDG_DATA_DIRS/applications" "org.example.Zzz$index" "Zzz $index" fake missing-icon
done
convert -size 64x64 xc:'#FF00CC' "$XDG_DATA_DIRS/icons/hicolor/64x64/apps/page-two.png"
write_entry "$XDG_DATA_DIRS/applications" org.example.Zzz21 'Zzz 21' fake page-two
page_icon() {
    # Sample inside the icon, clear of the hand cursor at the wheel event.
    convert "$1" -format '%[pixel:p{268,310}]' info:
}
# .app-tile is 100 px tall with a 6 px row gap. The arrows are centred
# 12 px below the last row, with four rows on page one and one on page two.
next_y=$((283 + 4 * 106 - 6 + 12))
prev_y=$((283 + 100 + 12))
for method in next previous wheel-down wheel-up; do
    out="$OUT_DIR/frame-grid-page-$method.png"
    case "$method" in
        next) clicks=(--test-click "760,$next_y"); expected='255,0,204' ;;
        previous) clicks=(--test-click "760,$next_y" --test-click "680,$prev_y"); expected='46,160,110' ;;
        wheel-down) clicks=(--test-click 284,320,scroll); expected='255,0,204' ;;
        wheel-up) clicks=(--test-click 284,320,scroll --test-click 284,320,scroll-up); expected='46,160,110' ;;
    esac
    GRID_FRAME=240 run_scene "$out" "$TMP/comp-page-$method.log" --test-click 45,98 "${clicks[@]}"
    [[ -s "$out" && "$(page_icon "$out")" == *"$expected"* ]] \
        || fail "$method did not show the expected page"
done

echo "App grid test passed: $ALL_OUT (fullscreen, icons + fallback tiles), $FILTERED_OUT (search), pin/activate/dismiss and pagination"
