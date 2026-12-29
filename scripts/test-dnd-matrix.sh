#!/usr/bin/env bash
# UF45: Comprehensive 6-path cross-application drag-and-drop regression matrix.
#
# Covers:
#   1. Files <-> Desktop (same-volume Move, Ctrl force-Copy, Escape & touch cancel)
#   2. Files / Desktop -> Dock Trash & Dock App icon (hover ring, 400 ms raise, safe trash)
#   3. Files -> Editor (file open, directory drop switching project tree, hover highlight, Escape)
#      & Files -> Terminal
#   4. Files -> Sandboxed apps (`application/vnd.portal.filetransfer` & FUSE `/app/home/portal/`,
#      zero hover leak, audit log chain)
#   5. Wayland <-> XWayland (XDND v5 bidirectional + Escape cancel)
#   6. Mid-drag Escape and touch cancel leaving zero filesystem changes
set -euo pipefail
cd "$(dirname "$0")/.."

echo "=== [1/6] Files <-> Desktop (Move, Ctrl Copy, Escape & Touch cancel) ==="
bash scripts/test-desktop-drop.sh

echo "=== [2/6] Files / Desktop -> Dock Trash & Dock App icon ==="
bash scripts/test-dnd-dock.sh

echo "=== [3/6] Files -> Editor (file + folder drop) & Terminal + Escape ==="
bash scripts/test-dnd.sh

echo "=== [4/6] Files -> Editor folder drop (project tree switch) ==="
dbus-run-session -- bash -euo pipefail -c '
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
tmp=$(mktemp -d /tmp/aurora-dnd-folder.XXXXXX)
bin="$tmp/bin"
pids=()
cleanup() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-editor aurora-test-client
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY="aurora-dnd-folder-$$" AURORA_SESSION_FILE="$tmp/session.json"
export AURORA_PORTAL_AUTO_APPROVE=1
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME/proj-a" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME" "$XDG_STATE_HOME"
printf "{\"text_size\":100}\n" >"$XDG_CONFIG_HOME/aurora/settings.json"
printf "hello project\n" >"$HOME/proj-a/main.rs"
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --exit-after-frames 1800 --test-place 600,100 --socket "$WAYLAND_DISPLAY" \
    >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
AURORA_EDITOR_DROP_LOG="$tmp/editor.log" \
    "$bin/aurora-editor" >"$tmp/ed.out" 2>&1 & pids+=("$!")
wait_for_log "$tmp/comp.log" "test hook: placed window"
AURORA_TEST_DRAG_LOG="$tmp/src.log" \
    "$bin/aurora-test-client" --drag-uri "$HOME/proj-a" \
    >"$tmp/src.out" 2>&1 & pids+=("$!")
wait_for_log "$tmp/src.out" "configure new_size="
sleep 0.25
source scripts/lib-scene-input.sh
# Editor is placed at (600,100) (x=600..1400); test-client maps centered at
# x=364..1164, y=206..760. Drag from uncovered left of test-client (440,360)
# onto uncovered right of Editor (1220,320).
move 440 360; button 1; move 470 360
wait_for_log "$tmp/src.log" "source-start"
move 1220 320; sleep .2; button 0
wait_for_log "$tmp/editor.log" "dir $HOME/proj-a"
'

echo "=== [5/6] Sandboxed third-party apps (FileTransfer + FUSE /app/home/portal/) ==="
bash scripts/test-dnd-sandbox.sh

echo "=== [6/6] Wayland <-> XWayland (XDND v5 bidirectional) ==="
bash scripts/test-dnd-xwayland.sh

echo "ALL 6 DnD MATRIX PATHS PASSED"
