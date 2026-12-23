#!/usr/bin/env bash
# File manager operations (P2): sorting, multi-selection, view switching and
# the rendered columns, checked through the real window.
#
# The rules themselves — sort order per key, Ctrl/Shift selection, history
# branches, paste collisions, the trash record — are unit tested in
# `crates/aurora-files-core` against real directories. This script proves the
# window renders those states.
#
# The states are reached through `AURORA_FILES_*` hooks that call exactly the
# code the pointer and keyboard handlers call, so what is rendered is what a
# real click produces. Aiming a synthetic pointer at a column header proved to
# depend on where the compositor placed the window, which is not what this test
# is about.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-files-ops.XXXXXX)"
export XDG_CONFIG_HOME="$TMP/config" AURORA_SESSION_FILE="$TMP/session.json"
mkdir -p "$XDG_CONFIG_HOME/aurora"
# Keep the original blue selection fixture and use the reference geometry.
printf '{"dark":true,"accent":0,"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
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
    echo "Files ops test failed: $1" >&2
    echo "--- Files ---" >&2
    tail -20 "$TMP/app.log" 2>/dev/null || true
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    exit 1
}

# ---- A directory whose orders all differ ----------------------------------
LISTING="$TMP/listing"
mkdir -p "$LISTING/Folder-one" "$LISTING/Folder-two"
printf 'aaaaaaaaaa' >"$LISTING/a-small.txt"
printf 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' >"$LISTING/b-large.log"
printf 'aaaaa' >"$LISTING/c-tiny.md"
touch -d '2024-01-01 10:00' "$LISTING/a-small.txt"
touch -d '2024-06-01 10:00' "$LISTING/b-large.log"
touch -d '2025-01-01 10:00' "$LISTING/c-tiny.md"

render() {
    local out="$1" extra="$2" name="$3"
    shift 3
    local socket="wayland-files-ops-$$-$name"
    local screenshot_frame=60 exit_frames=110
    if (( $# > 0 )); then
        screenshot_frame=170
        exit_frames=180
    fi
    : >"$TMP/comp.log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --size 1440x900 --test-place 130,150 \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$screenshot_frame" \
        --exit-after-frames "$exit_frames" \
        --test-click-frame 95 "$@" \
        --no-xwayland \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "no Wayland socket for $name"
    # shellcheck disable=SC2086
    env AURORA_FILES_START="$LISTING" $extra \
        WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-files" >"$TMP/app.log" 2>&1 &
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

mean() {
    convert "$1" -crop "$2" +repage -format '%[fx:mean]' info:
}

changed_pixels() {
    local before="$1" after="$2" crop="$3"
    convert "$before[$crop]" "$after[$crop]" +repage \
        -compose difference -composite -colorspace gray -threshold 4% \
        -format '%[fx:mean*w*h]' info:
}

# The 800×520 client starts at (131,185), with the 178 px sidebar.
# `.files-toolbar` ends at y=225 and `.files-head` at y=254.
TOOLBAR_CROP="624x40+309+185"
HEADER_CROP="624x29+309+225"
ROW_CROP="624x185+309+254"
SIZE_CROP="64x185+647+254"

# ---- 1. the list ----------------------------------------------------------
LIST="$OUT_DIR/frame-files-list.png"
rm -f "$LIST"
render "$LIST" "" list

toolbar="$(ink "$LIST" "$TOOLBAR_CROP" 420)"
(( toolbar > 900 )) || fail "the toolbar drew nothing ($toolbar px)"
headers="$(ink "$LIST" "$HEADER_CROP" 200)"
(( headers > 150 )) || fail "the column headers drew nothing ($headers px)"
# Thresholds are ink counts, not a layout contract: the exact Inter 4.001
# variable face is lighter than the old distro static Regular at the same
# weight, so a row that drew ~380 px of ink before now draws ~270. Keep the
# assertion well above noise, not tied to the old font file.
rows="$(ink "$LIST" "$ROW_CROP" 500)"
(( rows > 200 )) || fail "the list rows drew nothing ($rows px)"
sizes="$(ink "$LIST" "$SIZE_CROP" 200)"
(( sizes > 60 )) || fail "the size column drew nothing ($sizes px)"

# ---- 2. sorting by size ---------------------------------------------------
SORTED="$OUT_DIR/frame-files-sorted.png"
rm -f "$SORTED"
render "$SORTED" "AURORA_FILES_SORT=size" sorted
sorted_rows="$(ink "$SORTED" "$ROW_CROP" 500)"
(( sorted_rows > 200 )) || fail "the list vanished after sorting ($sorted_rows px)"

# Folders stay first whatever the key, so the order change shows in the first
# *file* row (the third row: two folders precede it). A changed glyph in the
# same font can have almost the same total ink as the original.
file_change="$(changed_pixels "$LIST" "$SORTED" 400x30+320+328)"
awk -v count="$file_change" 'BEGIN { exit !(count > 50) }' \
    || fail "sorting did not reorder the first file row ($file_change changed pixels)"

# The first two rows retain their folder glyphs. Their names may switch
# order when the folders have the same size.
for crop in 20x27+320+258 20x27+320+295; do
    folder_change="$(changed_pixels "$LIST" "$SORTED" "$crop")"
    awk -v count="$folder_change" 'BEGIN { exit !(count < 25) }' \
        || fail "sorting moved a folder below the files ($folder_change changed pixels)"
done

# The sort indicator is a one-character suffix (`^` or `v`), too small to
# detect by region mean. What matters is that the sort reached the browser at
# all, which the reordered file row above proves; the arrow itself is covered
# by the renderer's sort-state unit test.

# ---- 3. the grid ----------------------------------------------------------
GRID="$OUT_DIR/frame-files-grid.png"
rm -f "$GRID"
render "$GRID" "AURORA_FILES_GRID=1" grid
grid_ink="$(ink "$GRID" 700x300+320+150 420)"
(( grid_ink > 700 )) || fail "the grid drew no tiles ($grid_ink px)"

# ---- 4. multi-selection ---------------------------------------------------
PICKED="$OUT_DIR/frame-files-selected.png"
rm -f "$PICKED"
render "$PICKED" "AURORA_FILES_SELECT=a-small.txt,c-tiny.md" selected

# Both selected rows must change their background. The primary uses accent
# soft; the other uses card hover, so the old blue-pixel count missed it.
for y in 342 416; do
    before="$(mean "$LIST" "30x10+890+$y")"
    after="$(mean "$PICKED" "30x10+890+$y")"
    awk -v a="$before" -v b="$after" 'BEGIN { exit !(b > a + .005) }' ||
        fail "no selection highlight at y=$y"
done

# The status bar reports the count instead of a type.
status_ink="$(ink "$PICKED" 400x24+420+681 200)"
(( status_ink > 40 )) || fail "the status bar is empty with a multi-selection ($status_ink px)"

# ---- 5. the trash view ----------------------------------------------------
# Populate the trash with two freedesktop records, then open the trash view.
# The rows must be the deleted items, not the directory.
TRASH_OUT="$OUT_DIR/frame-files-trash.png"
rm -f "$TRASH_OUT"
TRASH_DATA="$TMP/trash-data"
DOOMED="$TMP/doomed"
mkdir -p "$DOOMED"
printf 'one' >"$DOOMED/first.txt"
printf 'two-two-two' >"$DOOMED/second.txt"
# `XDG_DATA_HOME` decides where the trash lives; point it at the fixture so the
# real trash is untouched. The layout and the record format are the ones the
# freedesktop trash spec (and `ops::trash`) use, which the core crate's tests
# check byte for byte.
mkdir -p "$TRASH_DATA/Trash/files" "$TRASH_DATA/Trash/info"
for name in first.txt second.txt; do
    mv "$DOOMED/$name" "$TRASH_DATA/Trash/files/$name"
    {
        echo "[Trash Info]"
        echo "Path=$DOOMED/$name"
        echo "DeletionDate=2024-05-01T12:00:00"
    } >"$TRASH_DATA/Trash/info/$name.trashinfo"
done
# Put first.txt first in record order while size sorting puts second.txt first.
sed -i 's/2024-05-01/2024-05-02/' "$TRASH_DATA/Trash/info/first.txt.trashinfo"

render "$TRASH_OUT" "HOME=$LISTING XDG_DATA_HOME=$TRASH_DATA AURORA_FILES_TRASH=1 AURORA_FILES_GRID=1 AURORA_LAYOUT_DUMP=1 AURORA_FILES_DUMP_TRASH=1" trash
grep -Eq '^layout name=files\.trash\.crumb x=240 y=12 w=[0-9]+ h=16$' "$TMP/app.log" \
    || fail 'trash did not use its virtual location in the toolbar'
[[ "$(grep -c '^trash-row ' "$TMP/app.log")" == 2 ]] || fail 'the trash did not list exactly two entries'
# Starting in grid mode must still show a trash list. The accent New button
# would paint an opaque colour at the far right of the normal toolbar.
trash_new="$(convert "$TRASH_OUT" -crop 86x24+830+193 +repage -format '%[fx:mean]' info:)"
awk -v mean="$trash_new" 'BEGIN { exit !(mean < 0.16) }' || fail 'trash toolbar still shows New'
# The trash view has only two rows, so it must sample from the first row; the
# old +258 crop started below them once the window landed at y=97.
trash_rows="$(ink "$TRASH_OUT" 700x140+320+195 500)"
(( trash_rows > 100 )) || fail "the trash view drew no rows ($trash_rows px)"
# The sidebar's Trash entry must be present in every frame (it is one of the
# places), so the list frame is a control.
sidebar_list="$(ink "$LIST" 178x300+131+185 200)"
sidebar_trash="$(ink "$TRASH_OUT" 178x300+131+185 200)"
(( sidebar_trash > 100 )) || fail "the sidebar drew nothing in the trash view ($sidebar_trash px)"
[[ "$sidebar_list" -gt 0 ]] || fail "the sidebar drew nothing in the list view"
home_pill="$(mean "$TRASH_OUT" 12x8+278+231)"
trash_pill="$(mean "$TRASH_OUT" 12x8+278+469)"
awk -v home="$home_pill" -v trash="$trash_pill" 'BEGIN { exit !(trash > home + .012) }' \
    || fail "the sidebar kept its home selection behind the trash"

# Click Size, open the menu on the first row and select Restore. Repark the
# same entry and repeat for Delete permanently. Both must act on second.txt,
# which is visible first after the column sort, leaving first.txt untouched.
trash_env="XDG_DATA_HOME=$TRASH_DATA AURORA_FILES_TRASH=1"
restore_frame="$OUT_DIR/frame-files-trash-restore.png"
rm -f "$restore_frame"
render "$restore_frame" "$trash_env" restore \
    --test-click 675,240 --test-click 420,268,right --test-click 445,285
[[ -f "$DOOMED/second.txt" && ! -e "$DOOMED/first.txt" ]] \
    || fail 'restore did not follow the sorted selection'
[[ ! -e "$TRASH_DATA/Trash/info/second.txt.trashinfo" ]] \
    || fail 'restore kept the old record'
mv "$DOOMED/second.txt" "$TRASH_DATA/Trash/files/second.txt"
printf '[Trash Info]\nPath=%s\nDeletionDate=2024-05-01T12:00:00\n' "$DOOMED/second.txt" \
    >"$TRASH_DATA/Trash/info/second.txt.trashinfo"
delete_frame="$OUT_DIR/frame-files-trash-delete.png"
rm -f "$delete_frame"
render "$delete_frame" "$trash_env" delete \
    --test-click 675,240 --test-click 420,268,right --test-click 445,315
[[ ! -e "$TRASH_DATA/Trash/files/second.txt" && -f "$TRASH_DATA/Trash/files/first.txt" ]] \
    || fail 'permanent delete did not follow the sorted selection'
[[ ! -e "$TRASH_DATA/Trash/info/second.txt.trashinfo" && -f "$TRASH_DATA/Trash/info/first.txt.trashinfo" ]] \
    || fail 'permanent delete did not clear the matching record'

# ---- 6. grid thumbnails ---------------------------------------------------
# A photo folder must show picture content, not extension tiles. The fixture is
# a solid pure-green PNG, a colour nothing in the UI uses, plus a corrupt
# `.png` whose decode fails and which therefore keeps the extension tile.
PHOTOS="$TMP/photos"
mkdir -p "$PHOTOS"
convert -size 160x120 xc:'#00E000' "$PHOTOS/green.png"
printf 'not a png' >"$PHOTOS/broken.png"

THUMBS_OUT="$OUT_DIR/frame-files-thumbnails.png"
rm -f "$THUMBS_OUT"
render "$THUMBS_OUT" "AURORA_FILES_START=$PHOTOS AURORA_FILES_GRID=1" thumbnails

# The first tile's icon area: content starts at x=320, the first tile at +24,
# its icon at +28, 56x44 from y=241.
GREEN_PIXELS="$(convert "$THUMBS_OUT" -crop 600x180+344+195 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (g > 150 && r < 100 && b < 100) n += $1+0 } END { print n+0 }')"
(( GREEN_PIXELS > 1200 )) || fail "no decoded thumbnail pixels in the grid ($GREEN_PIXELS px)"

# The list view is the control: no thumbnails are drawn there, so the same
# colour must be absent.
LIST_PHOTOS="$OUT_DIR/frame-files-photos-list.png"
rm -f "$LIST_PHOTOS"
render "$LIST_PHOTOS" "AURORA_FILES_START=$PHOTOS" photos-list
LIST_GREEN="$(convert "$LIST_PHOTOS" -crop 600x180+344+195 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (g > 150 && r < 100 && b < 100) n += $1+0 } END { print n+0 }')"
(( LIST_GREEN < 100 )) || fail "the list view drew thumbnail pixels ($LIST_GREEN px)"

# ---- 7. drag and drop -----------------------------------------------------
# Drag the small file onto `Folder-one`. The drag frame must highlight the
# folder row and label the drag; the drop frame must have actually moved the
# file (the same `move_into` the pointer release calls).
DRAG_OUT="$OUT_DIR/frame-files-drag.png"
rm -f "$DRAG_OUT"
render "$DRAG_OUT" "AURORA_FILES_DRAG=a-small.txt->Folder-one" drag

# The folder row is tinted accent blue while it is the drop target; the plain
# list frame is the control.
row_plain="$(mean "$LIST" 400x30+320+258)"
row_target="$(mean "$DRAG_OUT" 400x30+320+258)"
awk -v plain="$row_plain" -v target="$row_target" \
    'BEGIN { exit !(target > plain + 0.004) }' \
    || fail "the drop target was not highlighted ($row_plain vs $row_target)"

# The drag label is a dark plate with the dragged name; look for its ink just
# right of the folder row's centre.
label_ink="$(ink "$DRAG_OUT" 100x22+635+286 420)"
(( label_ink > 60 )) || fail "the drag label drew nothing ($label_ink px)"

DROP_OUT="$OUT_DIR/frame-files-drop.png"
rm -f "$DROP_OUT"
render "$DROP_OUT" "AURORA_FILES_DRAG=a-small.txt->Folder-one AURORA_FILES_DRAG_DROP=1" drop
[[ -f "$LISTING/Folder-one/a-small.txt" ]] \
    || fail "the drop did not move a-small.txt into Folder-one"
[[ ! -e "$LISTING/a-small.txt" ]] || fail "the source survived the move"

# The listing was re-read: four items left, so the fifth row is now empty. The
# list frame is the control (its fifth row is `c-tiny.md`).
fifth_before="$(ink "$LIST" 500x30+320+402 400)"
fifth_after="$(ink "$DROP_OUT" 500x30+320+402 400)"
(( fifth_before > 40 )) || fail "the fifth row was empty before the drop ($fifth_before px)"
(( fifth_after < 10 )) || fail "the listing kept a stale fifth row after the drop ($fifth_after px)"

# ---- 8. dropping on the trash ---------------------------------------------
# The same drag, onto the sidebar's Trash entry: the file must end up in a
# `files/` + `info/` trash root under a private XDG_DATA_HOME, not the real one.
TRASH_LISTING="$TMP/trash-listing"
mkdir -p "$TRASH_LISTING"
printf 'doomed' >"$TRASH_LISTING/doomed.txt"
DRAG_DATA="$TMP/drag-data"
mkdir -p "$DRAG_DATA"
TRASH_DRAG="$OUT_DIR/frame-files-drag-trash.png"
rm -f "$TRASH_DRAG"
before="$(TZ=Asia/Shanghai date +%FT%T)"
render "$TRASH_DRAG" "TZ=Asia/Shanghai XDG_DATA_HOME=$DRAG_DATA AURORA_FILES_START=$TRASH_LISTING AURORA_FILES_DRAG=doomed.txt->trash AURORA_FILES_DRAG_DROP=1" trash-drag
after="$(TZ=Asia/Shanghai date +%FT%T)"
[[ ! -e "$TRASH_LISTING/doomed.txt" ]] || fail "the file survived a drop on the trash"
[[ -f "$DRAG_DATA/Trash/files/doomed.txt" ]] \
    || fail "the drop on the trash did not park the file in $DRAG_DATA/Trash/files"
[[ -f "$DRAG_DATA/Trash/info/doomed.txt.trashinfo" ]] \
    || fail "the drop on the trash wrote no .trashinfo record"
stamp="$(sed -n 's/^DeletionDate=//p' "$DRAG_DATA/Trash/info/doomed.txt.trashinfo")"
[[ -n "$stamp" && ! "$stamp" < "$before" && ! "$stamp" > "$after" ]] \
    || fail "the trash record did not store the deletion time in local wall time"
# The listing was re-read, so the dropped item's row is gone.
trash_drag_rows="$(ink "$TRASH_DRAG" 500x40+320+258 400)"
(( trash_drag_rows < 200 )) || fail "the listing kept a row after the trash drop ($trash_drag_rows px)"

echo "Files ops test passed: $LIST (toolbar, columns, rows), $SORTED (size order), $GRID (tiles), $PICKED (multi-select), $TRASH_OUT (trash view), $THUMBS_OUT (thumbnails), $DRAG_OUT / $DROP_OUT (drag and drop), $TRASH_DRAG (drop on the trash)"
