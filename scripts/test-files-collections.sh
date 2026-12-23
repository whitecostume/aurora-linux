#!/usr/bin/env bash
# Exercise both places through the normal sidebar and pointer hit regions.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files -p aurora-open

TMP="$(mktemp -d /tmp/aurora-files-collections.XXXXXX)"
COMP_PID=""
FILES_PID=""
cleanup() {
    [[ -z "$FILES_PID" ]] || kill "$FILES_PID" 2>/dev/null || true
    [[ -z "$COMP_PID" ]] || kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT
trap 'tail -n 45 -- "$TMP"/*.log >&2 || true' ERR
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config"
export XDG_DATA_DIRS="$TMP/share" AURORA_SESSION_FILE="$TMP/session.json" HOME="$TMP/home"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME/aurora" "$HOME" "$TMP/share" "$TMP/bin" out
printf '{"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
bash scripts/install-assets.sh --only icons --destdir "$TMP/assets" >/dev/null
export XDG_DATA_DIRS="$TMP/assets/usr/share:$XDG_DATA_DIRS"
printf '%s\n' alpha >"$HOME/notes.txt"
printf '%s\n' beta >"$HOME/plan.txt"
cat >"$XDG_DATA_HOME/applications/org.aurora.TestEditor.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Test Editor
Exec=/bin/true %f
MimeType=text/plain;
EOF
printf '#!/bin/sh\nexit 0\n' >"$TMP/bin/aurora-appd"
chmod +x "$TMP/bin/aurora-appd"
BIN="$CARGO_TARGET_DIR/debug"

scene() {
    local name="$1" frame="$2"; shift 2
    local socket="wayland-collections-$name" shot="$ROOT/out/files-collections-$name.png"
    rm -f "$shot" "$AURORA_SESSION_FILE"
    "$BIN/aurora-comp" --backend headless --no-xwayland --size 1440x900 --socket "$socket" \
        --screenshot "$shot" --screenshot-frame "$frame" --exit-after-frames "$((frame + 25))" \
        --test-place 130,150 --test-click-frame 100 "$@" >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket"
    WAYLAND_DISPLAY="$socket" AURORA_FILES_START="$HOME" AURORA_LAYOUT_DUMP=1 \
        "$BIN/aurora-files" >"$TMP/files.log" 2>&1 &
    FILES_PID=$!
    wait "$COMP_PID"
    COMP_PID=""
    kill "$FILES_PID" 2>/dev/null || true
    wait "$FILES_PID" 2>/dev/null || true
    FILES_PID=""
    test "$(identify -format '%wx%h' "$shot")" = 1440x900
}

scene recent-empty 145 --test-click 180,266
grep -q 'name=files.collection.empty x=178 y=40 ' "$TMP/files.log"
! grep -q 'name=files.collection.row ' "$TMP/files.log"

# A native open creates a recent entry; a desktop XBEL entry also appears.
cp "$BIN/aurora-open" "$TMP/bin/aurora-open"
"$TMP/bin/aurora-open" --with org.aurora.TestEditor "$HOME/notes.txt"
cat >"$XDG_DATA_HOME/recently-used.xbel" <<EOF
<xbel version="1.0"><bookmark href="file://$HOME/plan.txt"><title>Plan</title></bookmark></xbel>
EOF
scene recent-dark 145 --test-click 180,266
grep -q 'name=files.collection.list x=178 y=72 ' "$TMP/files.log"
test "$(awk '/name=files.collection.row / && $6 == "h=37" {print $4}' "$TMP/files.log" | sort -u | wc -l)" = 2

# Open the directory context menu, add a star, and select Starred. The next
# scene starts a new process and removes the same star from its collection.
scene add-star 112 --test-click 460,270,right
scene starred-dark 205 --test-click 460,270,right --test-click 495,458 --test-click 180,296
python3 - "$XDG_CONFIG_HOME/aurora/settings.json" "$HOME/notes.txt" <<'PY'
import json, sys
with open(sys.argv[1]) as file:
    assert "file_places" not in json.load(file)
import os, pathlib
data = pathlib.Path(os.environ["XDG_DATA_HOME"]) / "aurora"
places = {**json.loads((data / "starred.json").read_text()), **json.loads((data / "recent.json").read_text())}
assert places['starred'] == [sys.argv[2]], places
assert [item['path'] for item in places['recent']] == [sys.argv[2]], places
PY
grep -q 'name=files.collection.row.* h=37' "$TMP/files.log"
for variant in light accent-1 accent-2 accent-3 reduced-motion reduced-transparency; do
    python3 - "$XDG_CONFIG_HOME/aurora/settings.json" "$variant" <<'PY'
import json, sys
with open(sys.argv[1]) as file:
    settings = json.load(file)
variant = sys.argv[2]
settings['dark'] = variant != 'light'
settings['accent'] = int(variant[-1]) if variant.startswith('accent-') else 0
settings['reduce_motion'] = variant == 'reduced-motion'
settings['reduce_transparency'] = variant == 'reduced-transparency'
with open(sys.argv[1], 'w') as file:
    json.dump(settings, file)
PY
    scene "starred-$variant" 145 --test-click 180,296
    grep -q 'name=files.collection.row.* h=37' "$TMP/files.log"
done
scene remove-star 145 --test-click 180,296 --test-click 460,270,right
scene starred-empty 205 --test-click 180,296 --test-click 460,270,right --test-click 494,374
grep -q 'name=files.collection.empty x=178 y=40 ' "$TMP/files.log"
python3 - "$XDG_DATA_HOME/aurora/starred.json" <<'PY'
import json, sys
with open(sys.argv[1]) as file:
    assert not json.load(file)['starred']
PY
test -f "$HOME/notes.txt"
echo 'Files collections passed: open history, add and remove a persistent star, 37 px rows, empty places and design variants'
