#!/usr/bin/env bash
# Files interface-language captures: launch the headless compositor and the
# file manager once per language and write out/i18n/files-<tag>.png.
#
# The captures are for the design-fidelity review: they must show the sidebar
# groups and places, the toolbar, the four column headers, the type column and
# the status line without clipped labels at the reference window size. A
# missing capture or a crashed client fails the script (non-zero).
#
# The language comes from the same settings.json every first-party client
# reads; the en-XA scene additionally sets AURORA_PSEUDO_LOCALE so the shared
# pseudo-locale expansion is visible in the app catalogue too.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-files

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="$ROOT/out/i18n"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-files-i18n.XXXXXX)"
HOME_DIR="$TMP/home"
CONFIG="$TMP/config"
DATA="$TMP/data"
TRASH_ONE="$TMP/trash-one"
FIXTURE="$HOME_DIR/Files"
# The light-theme scenes flip this before `run_scene`; `write_language` writes
# it into the same settings.json the app already polls.
THEME_DARK="${THEME_DARK:-true}"
mkdir -p "$FIXTURE/Documents" "$FIXTURE/Pictures" "$FIXTURE/Projects"
mkdir -p "$CONFIG/aurora" "$DATA/Trash/files" "$DATA/Trash/info"
mkdir -p "$TRASH_ONE/Trash/files" "$TRASH_ONE/Trash/info"

printf 'alpha\n' >"$FIXTURE/notes.txt"
printf '# readme\n' >"$FIXTURE/README.md"
printf 'draft\n' >"$FIXTURE/Documents/draft.md"
# Regression fixture for the nowrap+ellipsis rule: this used to wrap onto a
# second line inside the 37 px row and collide with the next file.
LONG_DE="Benachrichtigungseinstellungen-fuer-alle-Nutzer-und-Geraete.txt"
printf 'long\n' >"$FIXTURE/$LONG_DE"

# Two parked entries under the same XDG_DATA_HOME the app reads, so the trash
# scene exercises the translated trash status line and the
# restore/permanent-delete menu labels instead of the empty state.
printf 'old\n' >"$DATA/Trash/files/old-notes.txt"
printf 'pic\n' >"$DATA/Trash/files/old-picture.png"
cat >"$DATA/Trash/info/old-notes.txt.trashinfo" <<EOF
[Trash Info]
Path=$FIXTURE/notes.txt
DeletionDate=2026-01-02T10:00:00
EOF
cat >"$DATA/Trash/info/old-picture.png.trashinfo" <<EOF
[Trash Info]
Path=$FIXTURE/Pictures/old-picture.png
DeletionDate=2026-01-03T11:30:00
EOF

# A one-entry trash root for the singular status ("1 Element im Papierkorb").
printf 'one\n' >"$TRASH_ONE/Trash/files/only.txt"
cat >"$TRASH_ONE/Trash/info/only.txt.trashinfo" <<EOF
[Trash Info]
Path=$FIXTURE/one.txt
DeletionDate=2026-01-02T10:00:00
EOF

COMP_PID=""
APP_PID=""
cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT

fail() {
    echo "Files i18n test failed: $1" >&2
    exit 1
}

write_language() {
    printf '{"language":"%s","dark":%s,"text_size":100}\n' "$1" "$THEME_DARK" >"$CONFIG/aurora/settings.json"
}

# Light-on-dark ink, for "the window actually painted" assertions.
ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}

# The long German name must stay on one line. At the headless reference size
# the client content starts at (98,131), the list at y=200 and its fourth row
# (the directories sort first, then this name) at y=311. The row text starts
# at content+14 (header-aligned) + 23: x=313. The first line occupies
# y=321..334; a wrapped second line would land in the 337..348 band.
assert_long_name_single_line() {
    local file="$1"
    local wrapped
    wrapped="$(ink "$file" "250x11+313+337" 200)"
    (( wrapped < 30 )) || fail "the long German file name wrapped to a second line ($wrapped px in $file)"
}

# A menu's text must be visible in the panel the hook opened at client (240,120),
# which is absolute (338,251) in the headless frame.
assert_menu_ink() {
    local file="$1" height="$2"
    local lit
    lit="$(ink "$file" "210x${height}+338+251" 120)"
    (( lit > 150 )) || fail "the context menu drew no labels ($lit px in $file)"
}

pixel() {
    convert "$1" -format "%[pixel:p{$2,$3}]" info:
}

# A light-theme window covers ~40 % of the 1280x800 frame; a mean well above
# the dark wallpaper proves the app actually repainted with the light tokens.
assert_light_theme() {
    local file="$1"
    local mean
    mean="$(convert "$file" -format '%[fx:mean]' info:)"
    awk -v m="$mean" 'BEGIN { exit !(m > 0.30) }' \
        || fail "the light-theme capture stayed dark (mean $mean in $file)"
}

# A dialog dims the window, so its card is the part that must be light.
assert_light_patch() {
    local file="$1" x="$2" y="$3"
    local mean
    mean="$(convert "$file" -crop "10x10+$x+$y" +repage -format '%[fx:mean]' info:)"
    awk -v m="$mean" 'BEGIN { exit !(m > 0.50) }' \
        || fail "the dialog card stayed dark (mean $mean at $x,$y in $file)"
}

# $1 tag (log/file stem), $2 settings language, $3 pseudo locale (yes/no),
# $4 output name, rest: extra KEY=VALUE environment entries.
run_scene() {
    local tag="$1" language="$2" pseudo="$3" output="$4"
    shift 4
    local extra=("$@")
    local out="$OUT_DIR/$output.png"
    local socket="wayland-files-i18n-$$-$RANDOM"
    local comp_log="$TMP/comp-$tag.log"
    local app_log="$TMP/app-$tag.log"

    rm -f "$out"
    write_language "$language"

    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 140 \
        --exit-after-frames 240 \
        --no-xwayland \
        >"$comp_log" 2>&1 &
    COMP_PID=$!

    wait_for_socket "$socket" || {
        echo "Files i18n test failed: the compositor never listened ($tag)" >&2
        cat "$comp_log" >&2
        exit 1
    }

    local pseudo_env=()
    if [[ "$pseudo" == yes ]]; then
        pseudo_env=(AURORA_PSEUDO_LOCALE=en-XA)
    fi

    env -u XDG_CONFIG_HOME \
        -u AURORA_PSEUDO_LOCALE \
        -u AURORA_FILES_TRASH \
        -u AURORA_FILES_SELECT \
        -u AURORA_FILES_DRAG \
        -u AURORA_FILES_DRAG_DROP \
        -u AURORA_FILES_OPEN \
        -u AURORA_FILES_SORT \
        -u AURORA_FILES_GRID \
        -u AURORA_FILES_HOVER \
        -u AURORA_FILES_MENU \
        -u AURORA_FILES_DIALOG \
        -u AURORA_FILES_DUMP_TRASH \
        HOME="$HOME_DIR" \
        XDG_CONFIG_HOME="$CONFIG" \
        XDG_DATA_HOME="$DATA" \
        WAYLAND_DISPLAY="$socket" \
        AURORA_FILES_START="$FIXTURE" \
        "${pseudo_env[@]}" \
        "${extra[@]}" \
        "$CARGO_TARGET_DIR/debug/aurora-files" \
        >"$app_log" 2>&1 &
    APP_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""

    [[ -s "$out" ]] || {
        echo "Files i18n test failed: no capture for $tag ($out)" >&2
        cat "$comp_log" >&2
        cat "$app_log" >&2
        exit 1
    }
    if grep -Eqi 'panicked|files draw failed|files redraw failed' "$app_log"; then
        echo "Files i18n test failed: the client reported a failure ($tag)" >&2
        cat "$app_log" >&2
        exit 1
    fi
    grep -q "mapped window" "$comp_log" || {
        echo "Files i18n test failed: the window never mapped ($tag)" >&2
        cat "$comp_log" >&2
        exit 1
    }

    # A screenshot with no light text means the window never painted its
    # chrome; this is deliberately coarse, the captures are reviewed by eye
    # for clipping.
    local lit
    lit="$(ink "$out" "1280x800+0+0" 120)"
    (( lit > 5000 )) || {
        echo "Files i18n test failed: the capture is blank ($tag, $lit px)" >&2
        exit 1
    }
    echo "captured $out ($lit lit px)"
}

# The five languages the acceptance names, plus the pseudo-locale scene.
# A selection is armed in each listing scene so the status line uses the
# selected-count template rather than the shortest form.
run_scene zh-CN zh-CN no files-zh-CN \
    AURORA_FILES_SELECT="notes.txt,README.md"
run_scene en en no files-en \
    AURORA_FILES_SELECT="notes.txt,README.md"
run_scene de de no files-de \
    AURORA_FILES_SELECT="notes.txt,README.md"
assert_long_name_single_line "$OUT_DIR/files-de.png"
run_scene ru ru no files-ru \
    AURORA_FILES_SELECT="notes.txt,README.md"
run_scene ja ja no files-ja \
    AURORA_FILES_SELECT="notes.txt,README.md"
run_scene en-XA en yes files-en-XA \
    AURORA_FILES_SELECT="notes.txt,README.md"

# Hover is a real pointer state; the hook writes the same field `Motion`
# writes, so the capture shows what the design's `:hover` rules produce.
run_scene hover-de de no files-hover-de \
    AURORA_FILES_HOVER=Projects \
    AURORA_FILES_SELECT="notes.txt,README.md"
assert_long_name_single_line "$OUT_DIR/files-hover-de.png"
# The Projects row (y=274) is hover; the notes.txt row (y=348) is the
# non-primary selection. They must not share the same background.
hover_pixel="$(pixel "$OUT_DIR/files-hover-de.png" 610 292)"
selected_pixel="$(pixel "$OUT_DIR/files-hover-de.png" 610 366)"
[[ "$hover_pixel" != "$selected_pixel" ]] \
    || fail "hover and non-primary selection share a background ($hover_pixel)"
run_scene hover-sidebar-de de no files-hover-sidebar-de \
    AURORA_FILES_HOVER=trash \
    AURORA_FILES_SELECT="notes.txt,README.md"

# Context menus: the trash menu is the only surface that carries
# restore/permanent-delete/empty-trash.
run_scene menu-de de no files-menu-de \
    AURORA_FILES_MENU=item \
    AURORA_FILES_SELECT="notes.txt,README.md"
assert_menu_ink "$OUT_DIR/files-menu-de.png" 190
run_scene menu-hover-de de no files-menu-hover-de \
    AURORA_FILES_MENU=item \
    AURORA_FILES_HOVER=menu:5 \
    AURORA_FILES_SELECT="notes.txt,README.md"
assert_menu_ink "$OUT_DIR/files-menu-hover-de.png" 190

# Trash: files-trash-de has two parked entries and dumps the exact column
# strings, so the test can prove local wall time (10:00/11:30), the locale date
# and the plural status without OCR.
run_scene trash-de de no files-trash-de \
    AURORA_FILES_TRASH=1 \
    AURORA_FILES_DUMP_TRASH=1
trash_rows="$(ink "$OUT_DIR/files-trash-de.png" "700x140+300+200" 120)"
(( trash_rows > 300 )) || fail "the trash scene rendered no rows ($trash_rows px)"
grep -q "trash-row notes.txt 02.01.2026 10:00" "$TMP/app-trash-de.log" \
    || fail "the German trash date is not local 02.01.2026 10:00"
grep -q "trash-row old-picture.png 03.01.2026 11:30" "$TMP/app-trash-de.log" \
    || fail "the German trash date is not local 03.01.2026 11:30"
if grep -q "18:00\|19:30" "$TMP/app-trash-de.log"; then
    fail "the trash DeletionDate was shifted by the time-zone offset"
fi
grep -q "trash-status 2 Elemente im Papierkorb" "$TMP/app-trash-de.log" \
    || fail "the trash status did not use the plural German phrase"
run_scene trash-menu-de de no files-trash-menu-de \
    AURORA_FILES_TRASH=1 \
    AURORA_FILES_MENU=trash
assert_menu_ink "$OUT_DIR/files-trash-menu-de.png" 100
run_scene trash-one-de de no files-trash-one-de \
    AURORA_FILES_TRASH=1 \
    AURORA_FILES_DUMP_TRASH=1 \
    XDG_DATA_HOME="$TRASH_ONE"
grep -q "trash-status 1 Element im Papierkorb" "$TMP/app-trash-one-de.log" \
    || fail "the one-item trash did not use the singular German phrase"
run_scene trash-en-XA en yes files-trash-en-XA AURORA_FILES_TRASH=1

# Light-theme evidence for the menu, prompt and Open With dialog: these used
# to hard-code the dark palette and the old #406EFF accent.
THEME_DARK=false
run_scene light-menu-de de no files-menu-light-de \
    AURORA_FILES_MENU=item \
    AURORA_FILES_SELECT="notes.txt,README.md"
assert_menu_ink "$OUT_DIR/files-menu-light-de.png" 190
assert_light_theme "$OUT_DIR/files-menu-light-de.png"
run_scene light-prompt-de de no files-prompt-light-de \
    AURORA_FILES_DIALOG=new
assert_light_patch "$OUT_DIR/files-prompt-light-de.png" 245 330
run_scene light-picker-de de no files-picker-light-de \
    AURORA_FILES_DIALOG=picker
assert_light_patch "$OUT_DIR/files-picker-light-de.png" 295 268
THEME_DARK=true

echo "Files i18n test passed: $(find "$OUT_DIR" -maxdepth 1 -name 'files-*.png' | wc -l) captures in $OUT_DIR"
