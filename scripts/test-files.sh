#!/usr/bin/env bash
# Files scene test: sidebar geometry, icons, active place, listing.
#
# The sidebar is checked twice: `AURORA_LAYOUT_DUMP=1` gives the exact layout
# rects (178 px column, 26 px headings, the measured 28 px rows and the
# margin-top:auto footer), and a 1440×900 capture proves the pixels: the
# hairline at x=177, an icon in every row, the active Home pill and both
# themes. The window is placed at (130,150), so the client content starts at
# (131,185) with the compositor's 1 px border + 35 px titlebar inset.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export LIBGL_ALWAYS_SOFTWARE=1
export GALLIUM_DRIVER=llvmpipe
export MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files

COMP="$CARGO_TARGET_DIR/debug/aurora-comp"
FILES="$CARGO_TARGET_DIR/debug/aurora-files"

OUT="${1:-out/frame-files.png}"
LIGHT_OUT="${OUT%.png}-light.png"
mkdir -p "$(dirname "$OUT")"

FIXTURE="$(mktemp -d /tmp/aurora-files-XXXXXX)"
mkdir -p "$FIXTURE/Documents" "$FIXTURE/Pictures" "$FIXTURE/Projects"
printf 'alpha\n' >"$FIXTURE/notes.txt"
printf 'beta\n' >"$FIXTURE/README.md"

TMP="$(mktemp -d /tmp/aurora-files-test.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime"
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
export AURORA_SESSION_FILE="$TMP/session.json"
rm -f "$AURORA_SESSION_FILE"

COMP_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$FIXTURE" "$TMP"
}
trap cleanup EXIT

fail() {
    echo "Files test failed: $*" >&2
    exit 1
}

# One compositor + file manager pair. `theme` writes the matching settings;
# the app dumps its sidebar rects into the client log.
run_scene() {
    local theme="$1" shot="$2" log="$3"
    local socket="wayland-files-$theme-$$"
    local config="$TMP/config-$theme"
    mkdir -p "$config/aurora"
    # The Studio reference fixes a 12 px footer line. Larger type is
    # exercised separately by the live text scaling scenes.
    local dark=true
    if [[ "$theme" == "light" ]]; then dark=false; fi
    printf '{"dark":%s,"text_size":100}\n' "$dark" >"$config/aurora/settings.json"
    rm -f "$shot"

    XDG_CONFIG_HOME="$config" \
        RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$COMP" --backend headless --size 1440x900 --socket "$socket" \
        --screenshot "$shot" --screenshot-frame 120 --exit-after-frames 200 \
        --test-place 130,150 >"$TMP/comp-$theme.log" 2>&1 &
    COMP_PID=$!

    for _ in $(seq 1 200); do
        [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break
        sleep 0.05
    done

    HOME="$FIXTURE" XDG_CONFIG_HOME="$config" AURORA_FILES_START="$FIXTURE" \
        AURORA_LAYOUT_DUMP=1 WAYLAND_DISPLAY="$socket" timeout 15s "$FILES" \
        >"$log" 2>&1 &
    CLIENT_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""

    [[ -s "$shot" ]] || {
        cat "$TMP/comp-$theme.log" >&2
        cat "$log" >&2
        fail "$theme produced no screenshot"
    }
}

DARK_LOG="$TMP/files-dark.log"
LIGHT_LOG="$TMP/files-light.log"
run_scene dark "$OUT" "$DARK_LOG"
run_scene light "$LIGHT_OUT" "$LIGHT_LOG"

# One named field of one dumped rect.
rect() {
    local name="$1" field="$2" log="$3"
    awk -v n="$name" -v f="$field" \
        '$1 == "layout" && $2 == "name=" n { for (i = 2; i <= NF; i++) { split($i, kv, "="); if (kv[1] == f) print kv[2] } }' \
        "$log" | tail -1
}

# --- dumped geometry -----------------------------------------------------
for spec in "dark:$DARK_LOG" "light:$LIGHT_LOG"; do
    IFS=: read -r theme log <<<"$spec"
    [[ -s "$log" ]] || fail "$theme client log is empty"
    grep -q '^layout name=files.sidebar ' "$log" ||
        fail "$theme did not dump the sidebar layout"

    [[ "$(rect files.sidebar w "$log")" == "178" ]] ||
        fail "$theme sidebar width is not 178"
    [[ "$(rect files.sidebar.rule x "$log")" == "177" ]] ||
        fail "$theme sidebar rule is not at x=177"
    [[ "$(rect files.sidebar.rule w "$log")" == "1" ]] ||
        fail "$theme sidebar rule is not 1 px"
    HEIGHT="$(rect files.sidebar h "$log")"
    [[ "$(rect files.foot y "$log")" == "$((HEIGHT - 31))" ]] ||
        fail "$theme footer is not at H-31 (H=$HEIGHT)"
    [[ "$(rect files.foot x "$log")" == "17" && "$(rect files.foot w "$log")" == "144" ]] ||
        fail "$theme footer is not at (17,144)"

    for spec2 in "favorites:11" "locations:129" "other:248"; do
        IFS=: read -r name y <<<"$spec2"
        [[ "$(rect "files.title.$name" y "$log")" == "$y" ]] ||
            fail "$theme title $name is not at y=$y"
        [[ "$(rect "files.title.$name" h "$log")" == "26" ]] ||
            fail "$theme title $name is not 26 px"
    done

    for spec2 in \
        "home:39" "recent:69" "starred:99" "downloads:158" \
        "pictures:188" "documents:218" "trash:276"; do
        IFS=: read -r name y <<<"$spec2"
        [[ "$(rect "files.item.$name" x "$log")" == "9" ]] ||
            fail "$theme item $name does not start at x=9"
        [[ "$(rect "files.item.$name" y "$log")" == "$y" ]] ||
            fail "$theme item $name is not at y=$y"
        [[ "$(rect "files.item.$name" w "$log")" == "160" ]] ||
            fail "$theme item $name is not 160 px"
        [[ "$(rect "files.item.$name" h "$log")" == "28" ]] ||
            fail "$theme item $name is not 28 px"
    done
done

# --- screenshot pixels ---------------------------------------------------
# Content origin after `--test-place 130,150`: the compositor's 1 px border
# and 35 px titlebar inset.
CONTENT_X=131
CONTENT_Y=185
RULE_X=$((CONTENT_X + 177))
MID_Y=$((CONTENT_Y + 400))

pixel() {
    local image="$1" x="$2" y="$3"
    convert "$image" -format "%[fx:int(255*p{$x,$y}.r)] %[fx:int(255*p{$x,$y}.g)] %[fx:int(255*p{$x,$y}.b)]" info:
}

# The sidebar is 178 wide including the 1 px rule; sample a blank row below
# the last item (trash ends at 304) so no pill or glyph lies on the boundary.
read -r lr lg lb <<<"$(pixel "$OUT" $((RULE_X - 1)) "$MID_Y")"
read -r rr rg rb <<<"$(pixel "$OUT" "$RULE_X" "$MID_Y")"
diff=$(( (lr - rr) * (lr - rr) + (lg - rg) * (lg - rg) + (lb - rb) * (lb - rb) ))
(( diff > 40 )) || fail "no sidebar hairline at x=177 (rgb=$lr,$lg,$lb vs $rr,$rg,$rb)"

# The first (Home) row is active against the fixture's HOME. Sample two
# points away from the label/icon: x=+12, y=+20 inside both pills.
read -r ar ag ab <<<"$(pixel "$OUT" $((CONTENT_X + 12)) $((CONTENT_Y + 59)))"
read -r nr ng nb <<<"$(pixel "$OUT" $((CONTENT_X + 12)) $((CONTENT_Y + 89)))"
(( ag > ar + 8 && ag > ab + 3 )) ||
    fail "active Home pill is not accent-soft (rgb=$ar,$ag,$ab)"
! (( ng > nr + 8 && ng > nb + 3 )) ||
    fail "the Recent row also looks active (rgb=$nr,$ng,$nb)"

# Every row has a 13 px icon at (17, row.y+8).
ITEM_Y=(39 69 99 158 188 218 276)
for index in 0 1 2 3 4 5 6; do
    icon_y=$((CONTENT_Y + ITEM_Y[index] + 8))
    dev="$(convert "$OUT" -crop "13x13+$((CONTENT_X + 17))+$icon_y" +repage \
        -colorspace Gray -format "%[fx:standard_deviation]" info:)"
    awk -v d="$dev" 'BEGIN { exit !(d > 0.012) }' ||
        fail "sidebar row $index has no icon (deviation=$dev)"
done

# The 8.5 px heading and the monospace path both rasterize.
title_dev="$(convert "$OUT" -crop "144x12+$((CONTENT_X + 17))+$((CONTENT_Y + 20))" +repage \
    -colorspace Gray -format "%[fx:standard_deviation]" info:)"
awk -v d="$title_dev" 'BEGIN { exit !(d > 0.02) }' ||
    fail "no 收藏 heading (deviation=$title_dev)"

HEIGHT="$(rect files.sidebar h "$DARK_LOG")"
foot_dev="$(convert "$OUT" -crop "144x12+$((CONTENT_X + 17))+$((CONTENT_Y + HEIGHT - 31))" +repage \
    -colorspace Gray -format "%[fx:standard_deviation]" info:)"
awk -v d="$foot_dev" 'BEGIN { exit !(d > 0.02) }' ||
    fail "no current-path footer (deviation=$foot_dev)"

# Both themes actually painted: the sidebar background is dark in one capture
# and light in the other, and the active pill keeps its accent hue in both.
read -r dr dg db <<<"$(pixel "$OUT" $((CONTENT_X + 40)) "$MID_Y")"
read -r tr tg tb <<<"$(pixel "$LIGHT_OUT" "$((CONTENT_X + 40))" "$MID_Y")"
(( dr < 80 && dg < 80 && db < 80 )) || fail "dark sidebar is not dark (rgb=$dr,$dg,$db)"
(( tr > 180 && tg > 180 && tb > 180 )) || fail "light sidebar is not light (rgb=$tr,$tg,$tb)"
read -r lar lag lab <<<"$(pixel "$LIGHT_OUT" $((CONTENT_X + 12)) $((CONTENT_Y + 59)))"
(( lag > lar + 8 && lag > lab + 2 )) ||
    fail "light active Home pill is not accent-soft (rgb=$lar,$lag,$lab)"

# --- the rest of the window (the existing list assertions) --------------
# The default accent is mint (#3DDBA0 dark, #0E9B6C light), not the old blue.
# The scenes run with their own XDG_CONFIG_HOME, so a stale user settings file
# cannot change this. Count the active Home row's mint pixels (label + icon);
# the pill's blended 14 % background is too dark to match.
accent_pixels="$(convert "$OUT" -crop "160x28+$((CONTENT_X + 9))+$((CONTENT_Y + 39))" +repage \
    -format %c histogram:info:- \
    | sed -n 's/^ *\([0-9][0-9]*\): *(\([0-9]*\),\([0-9]*\),\([0-9]*\).*/\1 \2 \3 \4/p' \
    | awk '$2 < 120 && $3 > 140 && $4 < 200 && $3 > $2 + 50 && $3 > $4 + 20 { total += $1 } END { print total + 0 }')"
(( accent_pixels > 40 )) || fail "active row has no mint accent pixels ($accent_pixels px)"

listing_text="$(convert "$OUT" -crop "600x40+$((CONTENT_X + 178 + 12))+$CONTENT_Y" +repage -format %c histogram:info:- \
    | awk '$0 ~ /2[0-5][0-9],2[0-5][0-9],2[0-5][0-9]/ { gsub(":", "", $1); total += $1 } END { print total + 0 }')"
(( listing_text > 60 )) || fail "no listing text ($listing_text px)"

echo "Files test passed: $OUT and $LIGHT_OUT (accent=$accent_pixels listing=$listing_text)"
