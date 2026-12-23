#!/usr/bin/env bash
# Files as a drag-and-drop target for another application.
#
# `scripts/test-dnd.sh` proves Files as a *source*; this script pins the other
# direction with a real `wl_data_source` in a separate process:
#
#   1. `aurora-test-client --drag-uri` offers two local files as
#      `text/uri-list`/`text/plain`, and starts the drag from the synthetic
#      press `aurora-comp --test-dnd` delivers. The compositor owns the pointer
#      for the rest of the gesture, so the offer reaches the real Files window.
#   2. Hovering Files must accept the offer and paint the accent target
#      highlight; the capture is asserted in pixels.
#   3. Dropping copies into the folder under the pointer (or into the shown
#      directory over empty space), leaves the source files alone, renames
#      name collisions with the existing ` (2)` strategy, and calls
#      `wl_data_offer.finish` so the source sees `dnd_finished`.
#   4. Escape over the target clears the highlight and copies nothing; the
#      source sees `cancelled`.
#
# The compositor's harness identifies its drag source and target by app id
# (`org.aurora.Files` / `org.aurora.Editor`), so the source test client takes
# the Files id and the real file manager takes the Editor id through the
# test-only `AURORA_FILES_APP_ID` override. The app id is a shell label, not a
# trust boundary, and both processes are the real binaries under test.
#
# The runtime dir is private: a parallel agent's compositor or shell socket
# must not decide this test. The script builds and cleans up only its own PIDs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files -p aurora-test-client

BIN="$CARGO_TARGET_DIR/debug"

RUNTIME_DIR="$(mktemp -d /tmp/aurora-files-drop.XXXXXX)"
chmod 700 "$RUNTIME_DIR"
export XDG_RUNTIME_DIR="$RUNTIME_DIR"

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-files-drop-data.XXXXXX)"
COMP_PID=""
SOURCE_PID=""
FILES_PID=""
SOCKET=""

cleanup() {
    local status=$?
    [[ -n "$FILES_PID" ]] && kill "$FILES_PID" 2>/dev/null || true
    [[ -n "$SOURCE_PID" ]] && kill "$SOURCE_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    wait "$FILES_PID" "$SOURCE_PID" "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP" "$RUNTIME_DIR"
    # An EXIT trap's own status becomes the script's status; keep the real one
    # so a failed assertion cannot exit 0.
    exit "$status"
}
trap cleanup EXIT

fail() {
    echo "Files drop test failed: $1" >&2
    for log in "$TMP"/*.log; do
        [[ -f "$log" ]] || continue
        echo "--- $(basename "$log") ---" >&2
        tail -40 "$log" >&2 || true
    done
    exit 1
}

# Per-run isolation: remembered geometry, the trash root and the settings file
# must all be this run's.
export XDG_CONFIG_HOME="$TMP/config"
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/data"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -p "$XDG_CONFIG_HOME" "$HOME" "$XDG_DATA_HOME"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"

# The source files. The space and the non-ASCII name exercise the URI
# percent-encoding on the wire; both are copied and must survive byte for byte.
SOURCE_DIR="$TMP/source"
mkdir -p "$SOURCE_DIR"
SOURCE_A="$SOURCE_DIR/drop me.txt"
SOURCE_B="$SOURCE_DIR/second file.txt"
printf 'copied by the external drop\n' >"$SOURCE_A"
printf 'the second line of the uri list\n' >"$SOURCE_B"

kill_pair() {
    [[ -n "$FILES_PID" ]] && kill "$FILES_PID" 2>/dev/null || true
    [[ -n "$SOURCE_PID" ]] && kill "$SOURCE_PID" 2>/dev/null || true
    wait "$FILES_PID" "$SOURCE_PID" 2>/dev/null || true
    FILES_PID=""
    SOURCE_PID=""
}

# Start the headless compositor and wait for its socket. The remaining
# arguments are the test flags for the scene.
start_compositor() {
    local name="$1"
    shift
    SOCKET="aurora-files-drop-$$-$name"
    : >"$TMP/$name-comp.log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$BIN/aurora-comp" \
        --backend headless \
        --no-xwayland \
        --socket "$SOCKET" \
        --exit-after-ms 20000 \
        "$@" \
        >"$TMP/$name-comp.log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
}

# The drag source: a real Wayland client with a real wl_data_source. The app id
# is the one the compositor's --test-dnd harness presses on.
start_source() {
    local log="$1"
    AURORA_TEST_DRAG_LOG="$log" WAYLAND_DISPLAY="$SOCKET" \
        "$BIN/aurora-test-client" \
        --app-id org.aurora.Files \
        --width 800 --height 520 \
        --drag-uri "$SOURCE_A" \
        --drag-uri "$SOURCE_B" \
        >"$TMP/source-app.log" 2>&1 &
    SOURCE_PID=$!
}

# The real file manager as the drop target. The app-id override keeps the
# compositor's harness from mistaking it for the source; see the header.
start_files() {
    local name="$1" target="$2"
    AURORA_FILES_START="$target" \
        AURORA_FILES_APP_ID=org.aurora.Editor \
        AURORA_FILES_DND_LOG="$TMP/$name-files.log" \
        WAYLAND_DISPLAY="$SOCKET" \
        "$BIN/aurora-files" >"$TMP/$name-files-app.log" 2>&1 &
    FILES_PID=$!
}

wait_for_line() {
    local file="$1" pattern="$2" tries="${3:-60}"
    local i
    for ((i = 0; i < tries; i++)); do
        if grep -q "$pattern" "$file" 2>/dev/null; then
            return 0
        fi
        sleep 0.05
    done
    return 1
}

wait_compositor() {
    wait "$COMP_PID" || true
    COMP_PID=""
    kill_pair
}

# Accent-coloured ink. The highlight is the only strongly saturated green/blue
# in a blank strip of the list body, and the accent is configurable across the
# four design accents, so this cannot hardcode one hue: a bright pixel whose
# channels are far apart is accent, while the theme's greys and 14 % accent
# soft fill stay below both thresholds.
accent_pixels() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            max = r > g ? r : g; if (b > max) max = b;
            min = r < g ? r : g; if (b < min) min = b;
            if (max > 120 && max - min > 60) n += $1+0 } END { print n+0 }'
}

# The reference layout at 1280x800: `--test-dnd` pins the source frame to the
# top-right and the target to the bottom-left. The file manager's content is
# 800x520 inside a 1 px border and a 34 px titlebar, so its content starts at
# (89, 279) after the 88 px Dock work area and 1 px frame border.
TARGET_CONTENT_X=89
TARGET_CONTENT_Y=279
FILE_SIDEBAR=178
LIST_TOP=69
ROW_HEIGHT=37
ROWS_INSET=6
# Row 1 starts at LIST_TOP + ROW_HEIGHT = 106 and the fixed drop point is
# content + (238, 106), so two folders put the pointer over the second one.
FOLDER_HIGHLIGHT_CROP="6x30+$((TARGET_CONTENT_X + FILE_SIDEBAR + ROWS_INSET - 1))+$((TARGET_CONTENT_Y + LIST_TOP + ROW_HEIGHT + 5))"
CURRENT_HIGHLIGHT_CROP="6x140+$((TARGET_CONTENT_X + FILE_SIDEBAR + ROWS_INSET - 1))+$((TARGET_CONTENT_Y + LIST_TOP + 60))"

# ---- 1. Two folders: the pointer is over the second one -------------------
# Folders sort before files, so row 0 is Alpha and row 1 is Beta; the harness
# drop point lands on row 1. Beta already holds the same name as source A, so
# the copy must take the ` (2)` suffix and leave the old file alone.
FOLDER_TARGET="$TMP/folder-target"
mkdir -p "$FOLDER_TARGET/Alpha" "$FOLDER_TARGET/Beta"
printf 'the target already had this name\n' >"$FOLDER_TARGET/Beta/drop me.txt"

FOLDER_HOLD="$OUT_DIR/frame-files-drop-folder-hover.png"
rm -f "$FOLDER_HOLD"
start_compositor folder-hold \
    --test-dnd "files->editor" \
    --screenshot "$FOLDER_HOLD" \
    --screenshot-on-dnd
start_source "$TMP/folder-hold-source.log"
sleep 0.2
start_files folder-hold "$FOLDER_TARGET"
wait_compositor

[[ -s "$FOLDER_HOLD" ]] || fail "no screenshot while the external drag hovered Files"
grep -q "^source-start$" "$TMP/folder-hold-source.log" 2>/dev/null \
    || fail "the source never created its wl_data_source"
grep -q "^external-enter text/uri-list folder:Beta$" "$TMP/folder-hold-files.log" 2>/dev/null \
    || fail "Files did not accept the offer over the second folder: $(cat "$TMP/folder-hold-files.log" 2>/dev/null)"
grep -q "^external-drop" "$TMP/folder-hold-files.log" 2>/dev/null \
    && fail "the hold scene dropped the payload"
folder_accent="$(accent_pixels "$FOLDER_HOLD" "$FOLDER_HIGHLIGHT_CROP")"
(( folder_accent > 40 )) \
    || fail "the folder target highlight is missing ($folder_accent px)"

# ---- 2. Two folders: the drop copies into the second one ------------------
FOLDER_DROP="$OUT_DIR/frame-files-drop-folder.png"
rm -f "$FOLDER_DROP"
start_compositor folder-drop \
    --test-dnd "files->editor" \
    --screenshot "$FOLDER_DROP" \
    --screenshot-on-dnd-end
start_source "$TMP/folder-drop-source.log"
sleep 0.2
start_files folder-drop "$FOLDER_TARGET"
wait_for_line "$TMP/folder-drop-source.log" '^finished$' 60 \
    || fail "the source never received dnd_finished: $(cat "$TMP/folder-drop-source.log" 2>/dev/null)"
wait_compositor

[[ -s "$FOLDER_DROP" ]] || fail "no screenshot after the external drop"
grep -q "^external-drop text/uri-list folder:Beta$" "$TMP/folder-drop-files.log" \
    || fail "the drop did not resolve to Beta: $(cat "$TMP/folder-drop-files.log" 2>/dev/null)"
grep -q "^external-copied 2 " "$TMP/folder-drop-files.log" \
    || fail "the background copy did not report two files"
grep -q "^external-finish " "$TMP/folder-drop-files.log" \
    || fail "the offer was never finished"
grep -q "^send text/uri-list " "$TMP/folder-drop-source.log" \
    || fail "Files never read the uri-list payload: $(cat "$TMP/folder-drop-source.log" 2>/dev/null)"
grep -q "^drop-performed$" "$TMP/folder-drop-source.log" \
    || fail "the source was not told the drop was performed"
grep -q "^finished$" "$TMP/folder-drop-source.log" \
    || fail "the source never received dnd_finished"
# The source-side `accept` event is timing-dependent: the compositor forwards
# it from the target's accept, and a drop can finish before the source's queue
# dispatches it. The `send` line above is written only after Files received
# the offer and asked for `text/uri-list`, so it is the stable proof.

cmp -s "$SOURCE_A" "$FOLDER_TARGET/Beta/drop me (2).txt" \
    || fail "the copied file does not have the source's contents"
cmp -s "$SOURCE_B" "$FOLDER_TARGET/Beta/second file.txt" \
    || fail "the second uri-list entry was not copied"
grep -qx "the target already had this name" "$FOLDER_TARGET/Beta/drop me.txt" \
    || fail "the collision overwrote the target's existing file"
[[ -f "$SOURCE_A" && -f "$SOURCE_B" ]] \
    || fail "the external drop removed a source file"
[[ ! -e "$FOLDER_TARGET/drop me.txt" ]] \
    || fail "the drop landed in the current directory instead of Beta"

# ---- 3. No folders: the drop goes into the shown directory ----------------
# Row 0 is a file and the fixed drop point is below it, so the target is the
# current directory. The same name already exists there and must be renamed.
CURRENT_TARGET="$TMP/current-target"
mkdir -p "$CURRENT_TARGET"
printf 'the shown directory already had this name\n' >"$CURRENT_TARGET/drop me.txt"
printf 'keep me\n' >"$CURRENT_TARGET/note.txt"

CURRENT_HOLD="$OUT_DIR/frame-files-drop-current-hover.png"
rm -f "$CURRENT_HOLD"
start_compositor current-hold \
    --test-dnd "files->editor" \
    --screenshot "$CURRENT_HOLD" \
    --screenshot-on-dnd
start_source "$TMP/current-hold-source.log"
sleep 0.2
start_files current-hold "$CURRENT_TARGET"
wait_compositor

[[ -s "$CURRENT_HOLD" ]] || fail "no screenshot while hovering the current directory"
grep -q "^external-enter text/uri-list current$" "$TMP/current-hold-files.log" 2>/dev/null \
    || fail "Files did not target the shown directory over empty list space: $(cat "$TMP/current-hold-files.log" 2>/dev/null)"
current_accent="$(accent_pixels "$CURRENT_HOLD" "$CURRENT_HIGHLIGHT_CROP")"
(( current_accent > 120 )) \
    || fail "the current-directory highlight is missing ($current_accent px)"

CURRENT_DROP="$OUT_DIR/frame-files-drop-current.png"
rm -f "$CURRENT_DROP"
start_compositor current-drop \
    --test-dnd "files->editor" \
    --screenshot "$CURRENT_DROP" \
    --screenshot-on-dnd-end
start_source "$TMP/current-drop-source.log"
sleep 0.2
start_files current-drop "$CURRENT_TARGET"
wait_for_line "$TMP/current-drop-source.log" '^finished$' 60 \
    || fail "the source never received dnd_finished (current-directory drop)"
wait_compositor

[[ -s "$CURRENT_DROP" ]] || fail "no screenshot after the current-directory drop"
grep -q "^external-drop text/uri-list current$" "$TMP/current-drop-files.log" \
    || fail "the drop did not resolve to the shown directory"
grep -q "^external-copied 2 " "$TMP/current-drop-files.log" \
    || fail "the current-directory copy did not report two files"
cmp -s "$SOURCE_A" "$CURRENT_TARGET/drop me (2).txt" \
    || fail "the current-directory copy is missing or has the wrong contents"
cmp -s "$SOURCE_B" "$CURRENT_TARGET/second file.txt" \
    || fail "the second file was not copied into the current directory"
grep -qx "the shown directory already had this name" "$CURRENT_TARGET/drop me.txt" \
    || fail "the collision overwrote the current directory's file"
grep -qx "keep me" "$CURRENT_TARGET/note.txt" || fail "the drop disturbed another file"
[[ -f "$SOURCE_A" && -f "$SOURCE_B" ]] \
    || fail "the current-directory drop removed a source file"

# ---- 4. Escape clears the highlight and copies nothing --------------------
ESCAPE_TARGET="$TMP/escape-target"
mkdir -p "$ESCAPE_TARGET"
printf 'untouched\n' >"$ESCAPE_TARGET/drop me.txt"

ESCAPE_OUT="$OUT_DIR/frame-files-drop-escape.png"
rm -f "$ESCAPE_OUT"
start_compositor escape \
    --test-dnd "files->editor:escape" \
    --screenshot "$ESCAPE_OUT" \
    --screenshot-on-dnd-end
start_source "$TMP/escape-source.log"
sleep 0.2
start_files escape "$ESCAPE_TARGET"
wait_for_line "$TMP/escape-source.log" '^cancelled$' 60 \
    || fail "Escape did not cancel the source: $(cat "$TMP/escape-source.log" 2>/dev/null)"
wait_compositor

[[ -s "$ESCAPE_OUT" ]] || fail "no screenshot after Escape"
grep -q "^external-enter text/uri-list current$" "$TMP/escape-files.log" \
    || fail "Files never entered with the offer before Escape"
grep -q "^external-leave$" "$TMP/escape-files.log" \
    || fail "leave after Escape did not clear the offer"
grep -q "^external-drop" "$TMP/escape-files.log" \
    && fail "Files copied a payload that was escaped"
[[ ! -e "$ESCAPE_TARGET/drop me (2).txt" ]] \
    || fail "Escape still copied a file into the target"
[[ ! -e "$ESCAPE_TARGET/second file.txt" ]] \
    || fail "Escape still copied the second file"
escape_accent="$(accent_pixels "$ESCAPE_OUT" "$CURRENT_HIGHLIGHT_CROP")"
(( escape_accent < 30 )) \
    || fail "the target highlight survived Escape ($escape_accent px)"

echo "Files drop test passed: $FOLDER_HOLD (folder highlight), $FOLDER_DROP (copy into Beta, collision rename), $CURRENT_HOLD (current-directory highlight), $CURRENT_DROP (copy into the shown directory), $ESCAPE_OUT (Escape clears)"
