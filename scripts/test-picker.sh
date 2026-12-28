#!/usr/bin/env bash
# File chooser layout & UF3 (path bar, directory tree, Blender-style filters,
# small-window non-overlap) at reference and narrow desktop sizes.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-picker

TMP="$(mktemp -d)"
COMP= PICKER=
cleanup() {
    for pid in "$PICKER" "$COMP"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$TMP"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$TMP/docs/Folder" "$XDG_CONFIG_HOME/aurora" out/picker
printf 'Notes\n' >"$TMP/docs/Design Notes.txt"
printf 'BLENDER\n' >"$TMP/docs/scene.blend"
cat >"$TMP/blender-filters.json" <<'JSON'
{
  "filters": [
    {"label": "Blender files (*.blend)", "rules": [{"kind": 0, "pattern": "*.blend"}, {"kind": 1, "pattern": "application/x-blender"}]},
    {"label": "All files", "rules": [{"kind": 0, "pattern": "*"}]}
  ],
  "current_filter": 0
}
JSON
OUT="${1:-out/frame-picker.png}"
mkdir -p "$(dirname "$OUT")"

scene() {
    local name="$1" theme="$2" size="$3" position="$4"
    shift 4
    local socket="wayland-picker-$name"
    rm -f "$AURORA_SESSION_FILE"
    printf '%s\n' "$theme" >"$XDG_CONFIG_HOME/aurora/settings.json"
    "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
        --size "$size" --test-place "$position" --socket "$socket" \
        --screenshot "out/picker/$name.png" --screenshot-frame 60 --exit-after-frames 95 \
        >"$TMP/comp.log" 2>&1 &
    COMP=$!
    for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break; sleep .025; done
    WAYLAND_DISPLAY="$socket" AURORA_LAYOUT_DUMP=1 "$CARGO_TARGET_DIR/debug/aurora-picker" \
        --start "$TMP/docs" --out "$TMP/choice" "$@" >"$TMP/picker.log" 2>&1 &
    PICKER=$!
    wait "$COMP"
    COMP=
    kill "$PICKER" 2>/dev/null || true
    wait "$PICKER" 2>/dev/null || true
    PICKER=
    python3 - "$TMP/picker.log" "out/picker/$name.png" <<'PY'
import re, sys
from pathlib import Path
log = Path(sys.argv[1]).read_text()
png = Path(sys.argv[2])
assert png.exists() and png.stat().st_size > 0, f"missing screenshot {png}"
def rect(name):
    m = re.search(rf"layout name={re.escape(name)} x=(\d+) y=(\d+) w=(\d+) h=(\d+)", log)
    assert m, f"missing {name} in picker layout log"
    return tuple(map(int, m.groups()))
path_r = rect("picker.path")
copy_r = rect("picker.copy_path")
list_r = rect("picker.list")
cancel_r = rect("picker.cancel")
primary_r = rect("picker.primary")
assert path_r[2] >= 80 and list_r[2] >= 120 and list_r[3] >= 60
assert path_r[0] + path_r[2] <= copy_r[0], (path_r, copy_r)
assert cancel_r[0] + cancel_r[2] <= primary_r[0], (cancel_r, primary_r)
assert list_r[1] + list_r[3] <= cancel_r[1], (list_r, cancel_r)
if "layout name=picker.filter " in log:
    filt_r = rect("picker.filter")
    same_row = filt_r[1] == cancel_r[1]
    if same_row:
        assert filt_r[0] + filt_r[2] <= cancel_r[0], (filt_r, cancel_r)
    else:
        assert filt_r[1] + filt_r[3] <= cancel_r[1], (filt_r, cancel_r)
PY
}

scene open-dark '{"dark":true,"accent":2}' 1440x900 399,192
scene open-light '{"dark":false,"accent":2}' 1440x900 399,192
scene blue '{"dark":true,"accent":0}' 1440x900 399,192
scene violet '{"dark":true,"accent":1}' 1440x900 399,192
scene amber '{"dark":true,"accent":3}' 1440x900 399,192
scene save-dark '{"dark":true,"accent":2}' 1440x900 399,192 --save --name 'Design Notes.txt'
scene blender-filter '{"dark":true,"accent":2}' 1440x900 399,192 --filters-file "$TMP/blender-filters.json"
scene folder-narrow '{"dark":true,"accent":2,"reduce_motion":true,"reduce_transparency":true}' \
    800x600 79,42 --directory
# Narrow + high text scale + long directory path & long filename must keep
# Open, Cancel, Filter, Path, and Copy Path visible and non-overlapping.
LONG_DIR="$TMP/long-docs/very-long-project-folder-name-for-narrow-window-uf3-check/nested-assets"
mkdir -p "$LONG_DIR"
printf 'BLENDER\n' >"$LONG_DIR/extremely_long_blender_scene_filename_for_narrow_picker_check_2026.blend"
WAYLAND_DISPLAY=wayland-picker-long AURORA_LAYOUT_DUMP=1 \
    "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
    --size 800x600 --test-place 40,20 --socket wayland-picker-long \
    --test-layout-log "$TMP/picker-long.log" \
    --test-layout-action "55:click:picker.copy_path" \
    --screenshot "out/picker/narrow-long-150.png" --screenshot-frame 70 --exit-after-frames 90 >"$TMP/comp.log" 2>&1 &
COMP=$!
for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/wayland-picker-long" ]] && break; sleep .025; done
printf '{"dark":true,"accent":2,"text_size":150}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
WAYLAND_DISPLAY=wayland-picker-long AURORA_LAYOUT_DUMP=1 "$CARGO_TARGET_DIR/debug/aurora-picker" \
    --start "$LONG_DIR" --out "$TMP/choice-long" --filters-file "$TMP/blender-filters.json" >"$TMP/picker-long.log" 2>&1 &
PICKER=$!
wait "$COMP"
COMP=
kill "$PICKER" 2>/dev/null || true
wait "$PICKER" 2>/dev/null || true
PICKER=
grep -q "picker-path-copied path=$LONG_DIR" "$TMP/picker-long.log"
grep -q "picker-state dir=$LONG_DIR filter=0 entries=1 tree_synced=true" "$TMP/picker-long.log"
[[ ! -e "$TMP/choice" ]]

# Submit with Blender `*.blend` default filter active: Folder is row 0,
# `scene.blend` is row 1 (`Design Notes.txt` is filtered out!).
"$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
    --size 1440x900 --test-place 399,192 --socket wayland-picker-submit \
    --test-layout-log "$TMP/picker-submit.log" \
    --test-layout-action "60:click:picker.row.1" \
    --test-layout-action "90:click:picker.primary" \
    --screenshot "$OUT" --screenshot-frame 110 --exit-after-frames 130 >"$TMP/comp.log" 2>&1 &
COMP=$!
for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/wayland-picker-submit" ]] && break; sleep .025; done
WAYLAND_DISPLAY=wayland-picker-submit AURORA_LAYOUT_DUMP=1 "$CARGO_TARGET_DIR/debug/aurora-picker" \
    --start "$TMP/docs" --out "$TMP/choice" --filters-file "$TMP/blender-filters.json" \
    --filter-out "$TMP/filter-out" >"$TMP/picker-submit.log" 2>&1 &
PICKER=$!
wait "$COMP"
COMP=
wait "$PICKER" || true
PICKER=
[[ -s "$OUT" && "$(cat "$TMP/choice")" == "$TMP/docs/scene.blend" ]]
[[ "$(cat "$TMP/filter-out")" == "0" ]]

# Regression: opening a small network permission card (448x194) must not poison
# session.json for the file picker (640x480), and even a stale tiny saved entry
# for org.aurora.Picker must be clamped to min_size so the directory tree stays
# visible.
PERM_SESSION="$TMP/session-after-perm.json"
rm -f "$PERM_SESSION"
AURORA_SESSION_FILE="$PERM_SESSION" "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless --no-xwayland --size 1440x900 --socket wayland-picker-perm \
    --exit-after-frames 50 >"$TMP/comp.log" 2>&1 &
COMP=$!
for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/wayland-picker-perm" ]] && break; sleep .025; done
WAYLAND_DISPLAY=wayland-picker-perm "$CARGO_TARGET_DIR/debug/aurora-picker" \
    --confirm-network --app 'Firefox (org.mozilla.firefox)' >"$TMP/perm.log" 2>&1 &
PICKER=$!
wait "$COMP"
COMP=
kill "$PICKER" 2>/dev/null || true
wait "$PICKER" 2>/dev/null || true
PICKER=

AURORA_SESSION_FILE="$PERM_SESSION" "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless --no-xwayland --size 1440x900 --socket wayland-picker-after-perm \
    --exit-after-frames 70 >"$TMP/comp.log" 2>&1 &
COMP=$!
for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/wayland-picker-after-perm" ]] && break; sleep .025; done
WAYLAND_DISPLAY=wayland-picker-after-perm AURORA_LAYOUT_DUMP=1 \
    "$CARGO_TARGET_DIR/debug/aurora-picker" --start "$TMP/docs" --out "$TMP/choice-perm" \
    >"$TMP/picker-after-perm.log" 2>&1 &
PICKER=$!
wait "$COMP"
COMP=
kill "$PICKER" 2>/dev/null || true
wait "$PICKER" 2>/dev/null || true
PICKER=

STALE_SESSION="$TMP/session-stale.json"
cat >"$STALE_SESSION" <<'JSON'
{
  "windows": [
    {
      "app_id": "org.aurora.Picker",
      "workspace": 0,
      "x": 100,
      "y": 100,
      "width": 448,
      "height": 194,
      "maximized": false
    }
  ]
}
JSON
AURORA_SESSION_FILE="$STALE_SESSION" "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless --no-xwayland --size 1440x900 --socket wayland-picker-stale \
    --exit-after-frames 70 >"$TMP/comp.log" 2>&1 &
COMP=$!
for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/wayland-picker-stale" ]] && break; sleep .025; done
WAYLAND_DISPLAY=wayland-picker-stale AURORA_LAYOUT_DUMP=1 \
    "$CARGO_TARGET_DIR/debug/aurora-picker" --start "$TMP/docs" --out "$TMP/choice-stale" \
    >"$TMP/picker-stale.log" 2>&1 &
PICKER=$!
wait "$COMP"
COMP=
kill "$PICKER" 2>/dev/null || true
wait "$PICKER" 2>/dev/null || true
PICKER=

python3 - "$TMP/picker-after-perm.log" "$TMP/picker-stale.log" <<'PY'
import re, sys
from pathlib import Path

def last_rect(text, name):
    matches = re.findall(rf"layout name={re.escape(name)} x=(\d+) y=(\d+) w=(\d+) h=(\d+)", text)
    assert matches, f"missing {name}"
    return tuple(map(int, matches[-1]))

after_perm = Path(sys.argv[1]).read_text()
tree_perm = last_rect(after_perm, "picker.tree")
list_perm = last_rect(after_perm, "picker.list")
# Full 640x480 picker keeps the directory tree and list tall (~306px body).
assert tree_perm[3] >= 250 and list_perm[3] >= 250, (tree_perm, list_perm)

stale = Path(sys.argv[2]).read_text()
tree_stale = last_rect(stale, "picker.tree")
list_stale = last_rect(stale, "picker.list")
# Clamped to min_size (420x320) -> ~146px body so tree and file rows remain visible.
assert tree_stale[3] >= 120 and list_stale[3] >= 120, (tree_stale, list_stale)
PY

echo 'Picker UF3 passed: path bar, directory tree, Blender *.blend filter, narrow non-overlap, open/save/folder variants'
