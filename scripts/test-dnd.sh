#!/usr/bin/env bash
# Cross-window / cross-application drag and drop.
#
# The compositor is the only component that can accept `wl_data_device.start_drag`
# (the press serial must belong to its implicit grab), so this test drives a real
# pointer through the headless compositor rather than calling client-side hooks:
#
#   1. Files is the source. A synthetic press lands on the first row, the drag
#      is moved out of the window (which creates the wl_data_source and the
#      icon), then over a second client and released.
#   2. It is repeated with the terminal as the target, which must insert the
#      shell-quoted path without executing it.
#   3. Escape over the target must cancel: the source sees `cancelled`, the
#      target opens nothing, and the screenshot shows the highlight cleared.
#   4. A single-window run proves the existing in-window folder drop still
#      moves the file and never creates a data source.
#
# `--test-dnd` places both windows deterministically and stages the pointer.
# `--screenshot-on-dnd` / `--screenshot-on-dnd-end` capture at drag stages, not
# at a frame number: clients map at unpredictable frames.
#
# Assertions use the protocol state each client logs from the code that acts
# (source events, opened path, exact PTY bytes), the compositor's record that
# it rendered the icon, and pixels for the drop highlight. A screenshot cannot
# be read back as text, so the logs are the source of truth for the data that
# crossed the process boundary.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files -p aurora-editor -p aurora-term

BIN="$CARGO_TARGET_DIR/debug"

# A private runtime dir: the shared WSLg/wsl-script one can still hold a
# previous scene's shell socket or lock surface, and the drag test needs a
# clean seat and pointer grab.
RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
chmod 700 "$RUNTIME_DIR"
export XDG_RUNTIME_DIR="$RUNTIME_DIR"

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-dnd.XXXXXX)"
COMP_PID=""
APP_PID=""
TARGET_PID=""

cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$TARGET_PID" ]] && kill "$TARGET_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP" "$RUNTIME_DIR"
    return 0
}
trap cleanup EXIT

fail() {
    echo "DnD test failed: $1" >&2
    for log in "$TMP"/*.log; do
        [[ -f "$log" ]] || continue
        echo "--- $(basename "$log") ---" >&2
        tail -40 "$log" >&2 || true
    done
    exit 1
}

# Per-run isolation: a remembered window position must not decide the layout,
# and a previous run's trash/settings must not leak into this one.
export XDG_CONFIG_HOME="$TMP/config"
export HOME="$TMP/home"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -p "$XDG_CONFIG_HOME" "$HOME"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"

LISTING="$TMP/listing"
mkdir -p "$LISTING"
# A space in the name is what proves the URI percent-encoding on the wire and
# the shell quoting in the terminal.
SOURCE_FILE="$LISTING/drag me.txt"
printf 'opened by the drag-and-drop test\n' >"$SOURCE_FILE"

WINDOW_DIR="$TMP/window"
mkdir -p "$WINDOW_DIR/sub"
printf 'moved inside the window\n' >"$WINDOW_DIR/dropme.txt"

# Accent-coloured ink: the drop highlight is the only strongly saturated
# pixel on the editor pane's left edge and on the terminal's outer border.
# The accent is configurable (all four design accents, and the default is
# mint), so this must not hardcode one hue: a bright pixel whose channels are
# far apart is accent, while the theme's greys, text-3 and accent-soft tints
# stay below the thresholds.
accent_pixels() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            max = r > g ? r : g; if (b > max) max = b;
            min = r < g ? r : g; if (b < min) min = b;
            if (max > 120 && max - min > 60) n += $1+0 } END { print n+0 }'
}

kill_pair() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$TARGET_PID" ]] && kill "$TARGET_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    wait "$TARGET_PID" 2>/dev/null || true
    APP_PID=""
    TARGET_PID=""
}

# Start the headless compositor and wait for its socket. `name` selects the
# socket and the log file; the remaining arguments are the compositor flags.
start_compositor() {
    local name="$1"
    shift
    local socket="aurora-dnd-$$-$name"
    : >"$TMP/$name-comp.log"
    : >"$TMP/files-app.log"
    : >"$TMP/editor-app.log"
    : >"$TMP/term-app.log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$BIN/aurora-comp" \
        --backend headless \
        --no-xwayland \
        --socket "$socket" \
        --test-layout-log "$TMP/files-app.log" \
        --test-layout-log "$TMP/editor-app.log" \
        --test-layout-log "$TMP/term-app.log" \
        "$@" \
        >"$TMP/$name-comp.log" 2>&1 &
    COMP_PID=$!
    SOCKET="$socket"
    sleep 0.5
}

# Wait for the compositor to exit (the screenshot stages end the run), then
# stop whichever clients are still attached.
finish_scene() {
    wait "$COMP_PID" || true
    COMP_PID=""
    kill_pair
}

start_editor() {
    local log="$1"
    AURORA_LAYOUT_DUMP=1 AURORA_EDITOR_DROP_LOG="$log" WAYLAND_DISPLAY="$SOCKET" \
        "$BIN/aurora-editor" >"$TMP/editor-app.log" 2>&1 &
    TARGET_PID=$!
}

start_terminal() {
    local log="$1"
    AURORA_LAYOUT_DUMP=1 AURORA_TERM_DROP_LOG="$log" WAYLAND_DISPLAY="$SOCKET" \
        "$BIN/aurora-term" >"$TMP/term-app.log" 2>&1 &
    TARGET_PID=$!
}

start_files() {
    local log="$1"
    AURORA_LAYOUT_DUMP=1 AURORA_FILES_START="$LISTING" AURORA_FILES_DND_LOG="$log" \
        WAYLAND_DISPLAY="$SOCKET" "$BIN/aurora-files" >"$TMP/files-app.log" 2>&1 &
    APP_PID=$!
}

# ---- 1. Files -> Editor, held over the target ------------------------------
# The hold run captures the drag icon and the editor highlight together; it
# never releases, so the editor's drop log must stay empty.
HOVER_EDITOR="$OUT_DIR/frame-dnd-editor-hover.png"
rm -f "$HOVER_EDITOR"
EDITOR_HOLD_LOG="$TMP/editor-hold-drop.log"
FILES_HOLD_LOG="$TMP/files-hold.log"
start_compositor editor-hold \
    --test-dnd "files->editor" \
    --screenshot "$HOVER_EDITOR" \
    --screenshot-on-dnd \
    --exit-after-ms 20000
start_files "$FILES_HOLD_LOG"
sleep 0.2
start_editor "$EDITOR_HOLD_LOG"
finish_scene

[[ -s "$HOVER_EDITOR" ]] || fail "no screenshot while the drag hovered the editor"
grep -q "drag and drop started" "$TMP/editor-hold-comp.log" \
    || fail "the compositor never accepted a client drag"
grep -q "drawing the drag icon at the pointer" "$TMP/editor-hold-comp.log" \
    || fail "the icon surface was never rendered"
grep -q "^source-start$" "$FILES_HOLD_LOG" 2>/dev/null \
    || fail "the file manager did not create a wl_data_source"
[[ ! -s "$EDITOR_HOLD_LOG" ]] \
    || fail "the editor applied a drop that was never released"

# The compositor pins the source to the top-right and the target to the
# bottom-left (both frames must fit on screen; see `place_test_window`). At
# 1280x800 the editor's content starts at (89, 279), including the 88 px
# Dock work area. The pane highlight begins after the editor's rail.
hover_editor_accent="$(accent_pixels "$HOVER_EDITOR" "4x180+266+420")"
(( hover_editor_accent > 120 )) \
    || fail "the editor's drop highlight is missing ($hover_editor_accent px)"

# ---- 2. Files -> Editor, released -----------------------------------------
EDITOR_DROP="$OUT_DIR/frame-dnd-editor.png"
rm -f "$EDITOR_DROP"
EDITOR_LOG="$TMP/editor-drop.log"
FILES_EDITOR_LOG="$TMP/files-editor.log"
start_compositor editor \
    --test-dnd "files->editor" \
    --screenshot "$EDITOR_DROP" \
    --screenshot-on-dnd-end \
    --exit-after-ms 20000
start_files "$FILES_EDITOR_LOG"
sleep 0.2
start_editor "$EDITOR_LOG"
finish_scene

[[ -s "$EDITOR_DROP" ]] || fail "no screenshot after the editor drop"
grep -q "^source-start$" "$FILES_EDITOR_LOG" 2>/dev/null \
    || fail "the drag source was never created (editor run)"
grep -q "^drop-performed$" "$FILES_EDITOR_LOG" \
    || fail "the source was not told a drop was performed"
grep -q "^finished$" "$FILES_EDITOR_LOG" \
    || fail "the destination never finished the offer"
grep -Fqx "open $SOURCE_FILE" "$EDITOR_LOG" 2>/dev/null \
    || fail "the editor did not open the dropped file: $(cat "$EDITOR_LOG" 2>/dev/null)"
[[ -f "$SOURCE_FILE" ]] \
    || fail "the external drop must copy, not move, the source file"
grep -q "drag and drop ended" "$TMP/editor-comp.log" \
    || fail "the compositor never ended the drag"
# tracing styles the field name and the `=` with separate ANSI sequences, so
# the raw log contains `validated<esc>=<esc>true`; match across the escapes.
grep -qE "validated.*true" "$TMP/editor-comp.log" \
    || fail "the drop was not negotiated as copy"

# ---- 3. Files -> Terminal, released ---------------------------------------
# First a hold run, for the terminal's drop highlight and the icon over it.
TERM_HOVER="$OUT_DIR/frame-dnd-terminal-hover.png"
rm -f "$TERM_HOVER"
TERM_HOLD_LOG="$TMP/term-hold-drop.log"
FILES_TERM_HOLD_LOG="$TMP/files-term-hold.log"
start_compositor terminal-hold \
    --test-dnd "files->term" \
    --screenshot "$TERM_HOVER" \
    --screenshot-on-dnd \
    --exit-after-ms 20000
start_files "$FILES_TERM_HOLD_LOG"
sleep 0.2
start_terminal "$TERM_HOLD_LOG"
finish_scene

[[ -s "$TERM_HOVER" ]] || fail "no screenshot while the drag hovered the terminal"
grep -q "drawing the drag icon at the pointer" "$TMP/terminal-hold-comp.log" \
    || fail "the drag icon was never rendered over the terminal"
[[ ! -s "$TERM_HOLD_LOG" ]] \
    || fail "the terminal inserted a path that was never dropped"
# The terminal's highlight occupies the first two content columns.
term_hover_accent="$(accent_pixels "$TERM_HOVER" "4x160+88+420")"
(( term_hover_accent > 100 )) \
    || fail "the terminal's drop highlight is missing ($term_hover_accent px)"

TERM_DROP="$OUT_DIR/frame-dnd-terminal.png"
rm -f "$TERM_DROP"
TERM_LOG="$TMP/term-drop.log"
FILES_TERM_LOG="$TMP/files-term.log"
start_compositor terminal \
    --test-dnd "files->term" \
    --screenshot "$TERM_DROP" \
    --screenshot-on-dnd-end \
    --exit-after-ms 20000
start_files "$FILES_TERM_LOG"
sleep 0.2
start_terminal "$TERM_LOG"
finish_scene

[[ -s "$TERM_DROP" ]] || fail "no screenshot after the terminal drop"
grep -q "^source-start$" "$FILES_TERM_LOG" 2>/dev/null \
    || fail "the drag source was never created (terminal run)"
grep -Fqx "'$SOURCE_FILE'" "$TERM_LOG" 2>/dev/null \
    || fail "the terminal did not insert the shell-quoted path: $(cat "$TERM_LOG" 2>/dev/null)"
grep -q "^finished$" "$FILES_TERM_LOG" \
    || fail "the terminal never finished the offer"
[[ -f "$SOURCE_FILE" ]] \
    || fail "the terminal drop must not move the file"
# The path is inserted without a newline; a shell prompt would show it as the
# current input line. The exact-bytes log above is the behavioural check, the
# screenshot is the visual artifact.
grep -q "drawing the drag icon at the pointer" "$TMP/terminal-comp.log" \
    || fail "the drag icon was never rendered over the terminal"

# ---- 4. Escape cancels -----------------------------------------------------
ESCAPE_OUT="$OUT_DIR/frame-dnd-escape.png"
rm -f "$ESCAPE_OUT"
ESCAPE_EDITOR_LOG="$TMP/editor-escape.log"
ESCAPE_FILES_LOG="$TMP/files-escape.log"
start_compositor escape \
    --test-dnd "files->editor:escape" \
    --screenshot "$ESCAPE_OUT" \
    --screenshot-on-dnd-end \
    --exit-after-ms 20000
start_files "$ESCAPE_FILES_LOG"
sleep 0.2
start_editor "$ESCAPE_EDITOR_LOG"
finish_scene

[[ -s "$ESCAPE_OUT" ]] || fail "no screenshot after Escape"
grep -q "^cancelled$" "$ESCAPE_FILES_LOG" 2>/dev/null \
    || fail "Escape did not cancel the source: $(cat "$ESCAPE_FILES_LOG" 2>/dev/null)"
[[ ! -s "$ESCAPE_EDITOR_LOG" ]] \
    || fail "the editor opened a file after Escape"
grep -q "drag and drop cancelled" "$TMP/escape-comp.log" \
    || fail "the compositor did not cancel the drag"
grep -qE "validated.*false" "$TMP/escape-comp.log" \
    || fail "the cancelled drag ended as a validated drop"
escape_accent="$(accent_pixels "$ESCAPE_OUT" "4x180+266+420")"
(( escape_accent < 30 )) \
    || fail "the editor kept its drop highlight after Escape ($escape_accent px)"

# ---- 5. In-window drop still moves ---------------------------------------
# The legacy gesture runs inside one window and never creates a wl_data_source;
# this is the regression guard for the pointer grab added above.
FILES_WINDOW_LOG="$TMP/files-window.log"
start_compositor window --exit-after-ms 6000
AURORA_FILES_START="$WINDOW_DIR" \
AURORA_FILES_DRAG="dropme.txt->sub" \
AURORA_FILES_DRAG_DROP=1 \
AURORA_FILES_DND_LOG="$FILES_WINDOW_LOG" \
WAYLAND_DISPLAY="$SOCKET" "$BIN/aurora-files" >"$TMP/files-window-app.log" 2>&1 &
APP_PID=$!
finish_scene

[[ -f "$WINDOW_DIR/sub/dropme.txt" ]] \
    || fail "the in-window drop did not move the file into the folder"
[[ ! -e "$WINDOW_DIR/dropme.txt" ]] \
    || fail "the in-window drop left the source in place"
if [[ -f "$FILES_WINDOW_LOG" ]] && grep -q "^source-start$" "$FILES_WINDOW_LOG"; then
    fail "the in-window drag created an external data source"
fi

echo "DnD test passed: editor open, terminal insert, escape cancel, in-window move"
