#!/usr/bin/env bash
# Exercise the full Skia + aurora-scene launcher at 1440x900 across themes,
# accents, accessibility options, text sizes, IME composition and font fallback.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export AURORA_PERF_OSD=0 AURORA_LAYOUT_DUMP=1 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export AURORA_ASSET_DIR="$PWD/resources/assets"
tmp=$(mktemp -d /tmp/aurora-launcher-skia.XXXXXX)
out="$PWD/out/skia-launcher"
mkdir -p "$out"
comp= shell= helper=
stop() {
    for pid in "$helper" "$shell" "$comp"; do
        if [[ -n $pid ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    comp= shell= helper=
}
trap 'stop; rm -rf -- "$tmp"' EXIT
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
# Seed all 12 Studio desktop entries so the 2x6 launcher grid renders real PNG icons.
mkdir -p "$tmp/assets/usr/share/applications"
for entry in \
    "aurora-files:Files:文件管理器:files:System" \
    "aurora-term:Terminal:终端:terminal:System" \
    "aurora-editor:Editor:文本编辑器:editor:Development" \
    "aurora-store:Store:应用商店:store:System" \
    "aurora-browser:Browser:网页浏览器:browser:Network" \
    "aurora-settings:Settings:系统设置:settings:Settings" \
    "aurora-photos:照片:图片管理:photos:Graphics" \
    "aurora-music:音乐:本地播放:music:AudioVideo" \
    "aurora-mail:邮件:收发邮件:mail:Network" \
    "aurora-calendar:日历:日程安排:calendar:Office" \
    "aurora-calc:计算器:快速计算:calc:Utility" \
    "aurora-ai:Aurora AI:智能助手:ai:Utility"; do
    IFS=: read -r id name comment icon cat <<<"$entry"
    cat >"$tmp/assets/usr/share/applications/$id.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=$name
Comment=$comment
Exec=/bin/true
Icon=$icon
Categories=$cat;
EOF
done
# Seed 4 recent files matching the 4-card recent strip in prototype.html.
mkdir -p "$tmp/recent-docs/Documents" "$tmp/recent-docs/Projects"
touch "$tmp/recent-docs/Documents/设计笔记.md" \
      "$tmp/recent-docs/Projects/项目" \
      "$tmp/recent-docs/Documents/设计系统参考.html" \
      "$tmp/recent-docs/Projects/aurora-shell.log"
export XDG_DATA_DIRS="$tmp/assets/usr/share"
programs=(aurora-comp aurora-ime)
if [[ ${AURORA_SKIA_FCITX:-0} == 1 ]]; then programs+=(aurora-appd); fi
stage_scene_binaries "$tmp/skia" "${programs[@]}"
ln "$1" "$tmp/skia/aurora-shell"

run() {
    local name=$1 backend=$2
    shift 2
    export XDG_RUNTIME_DIR="$tmp/run-$name" WAYLAND_DISPLAY=wayland-launcher
    export XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config" XDG_DATA_HOME="$XDG_RUNTIME_DIR/data"
    export AURORA_SESSION_FILE="$XDG_RUNTIME_DIR/session.json"
    export AURORA_LAUNCHER_SCENE_JSON="$out/$name-scene.json"
    rm -f "$AURORA_LAUNCHER_SCENE_JSON"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
    mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME"
    cat >"$XDG_DATA_HOME/recently-used.xbel" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0" xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info">
  <bookmark href="file://$tmp/recent-docs/Projects/aurora-shell.log" visited="2026-12-20T10:00:00Z"><title>aurora ~ %</title><info><metadata><mime:mime-type type="text/plain"/></metadata></info></bookmark>
  <bookmark href="file://$tmp/recent-docs/Documents/设计系统参考.html" visited="2026-12-20T11:00:00Z"><title>设计系统参考</title><info><metadata><mime:mime-type type="text/html"/></metadata></info></bookmark>
  <bookmark href="file://$tmp/recent-docs/Projects/项目" visited="2026-12-21T14:28:00Z"><title>项目</title><info><metadata><mime:mime-type type="inode/directory"/></metadata></info></bookmark>
  <bookmark href="file://$tmp/recent-docs/Documents/设计笔记.md" visited="2026-12-21T15:06:00Z"><title>设计笔记.md</title><info><metadata><mime:mime-type type="text/markdown"/></metadata></info></bookmark>
</xbel>
EOF
    printf '{"language":"zh-CN","dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s,"text_size":%s}\n' \
        "$@" >"$XDG_CONFIG_HOME/aurora/settings.json"
    # Click the launcher icon on the left Dock (x=45, y=98) to open full-screen Launcher.
    local args=(--test-click-frame 50 --test-click 45,98 --screenshot "$out/$name.png" --screenshot-frame 135)
    if [[ $name == ime ]]; then
        args=(--test-click-frame 50 --test-click 45,98 --test-ime --screenshot "$out/$name.png" --screenshot-frame 150)
    fi
    : >"$out/$name.log"
    "$tmp/skia/aurora-comp" --backend headless --no-xwayland --size "${SCENE_SIZE:-1440x900}" \
        --socket "$WAYLAND_DISPLAY" "${args[@]}" >"$out/$name-comp.log" 2>&1 & comp=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    if [[ $name == ime ]]; then
        "$tmp/skia/aurora-ime" --log "$out/ime-method.log" >"$out/ime-method.stderr" 2>&1 & helper=$!
    fi
    "$tmp/skia/aurora-shell" >"$out/$name.log" 2>&1 & shell=$!
    wait "$comp"; comp=
    stop
    [[ $(identify -format '%wx%h' "$out/$name.png") == "${SCENE_SIZE:-1440x900}" ]]
    grep -q "launcher surface backend=$backend" "$out/$name.log" || {
        echo "missing launcher surface backend=$backend in $name.log" >&2
        tail -40 "$out/$name.log" >&2
        exit 1
    }
}

SCENE_SIZE=1280x800 run small skia true 2 false false 100
run dark skia true 2 false false 100
run light skia false 2 false false 100
run blue skia true 0 false false 100
run violet skia true 1 false false 100
run amber skia true 3 false false 100
run reduce-motion skia true 2 true false 100
run reduce-transparency skia true 2 false true 100
run large skia true 2 false false 125
run largest skia true 2 false false 150
run ime skia true 2 true false 100
AURORA_TEST_FONT_DIR="$tmp/absent" run fallback skia-system true 2 true false 100

python3 - "$out" <<'PY'
import json, re, subprocess, sys
from pathlib import Path

out = Path(sys.argv[1])

def load_scene(name):
    data = json.loads((out / f"{name}-scene.json").read_text())
    by_label = {}
    for item in data:
        sem = item.get("semantics")
        if sem and sem.get("label"):
            by_label[sem["label"]] = item["bounds"]
    return by_label

# Structural assertions from prototype.html at both desktop sizes, 100% text size.
for name in ("small", "dark", "light", "blue", "violet", "amber", "reduce-motion", "reduce-transparency"):
    nodes = load_scene(name)
    search = nodes["launcher.search"]
    assert (search["left"], search["top"], search["right"] - search["left"], search["bottom"] - search["top"]) == (120 if name == "small" else 200, 140, 580, 54), (name, search)
    assert "launcher.title" in nodes and "launcher.footer" not in nodes, name
    for i in range(5):
        chip = nodes[f"launcher.chip.{i}"]
        assert chip["bottom"] - chip["top"] == 28, (name, i, chip)
    recents = [v for k, v in nodes.items() if k.startswith("launcher.recent.")]
    assert len(recents) == 4, (name, len(recents))
    for card in recents:
        assert card["bottom"] - card["top"] == 56, (name, card)
    tiles = [v for k, v in nodes.items() if k.startswith("launcher.tile.")]
    assert len(tiles) == 12, (name, len(tiles))
    for tile in tiles:
        assert tile["bottom"] - tile["top"] == 100, (name, tile)

# Enlarged text sizes scale search height and keep scene JSON valid.
for name, expected_h in (("large", 68), ("largest", 81)):
    nodes = load_scene(name)
    search = nodes["launcher.search"]
    assert search["bottom"] - search["top"] == expected_h, (name, search)

# IME composition + commit keeps preedit isolated, commits "你好", and transitions to Ask AI card.
ime_log = (out / "ime.log").read_text()
assert "launcher search backend=skia" in ime_log
assert "launcher ime preedit=true committed=0" in ime_log
assert "launcher ime preedit=false committed=2" in ime_log
assert re.search(r"launcher search .*你好", ime_log)
assert not re.search(r'launcher search "ni"', ime_log)
ime_nodes = load_scene("ime")
assert "launcher.ai" in ime_nodes, "expected Ask AI fallback card after unmatched Chinese query"

# System FontConfig fallback still renders via Skia + aurora-scene and writes valid scene JSON.
fallback_nodes = load_scene("fallback")
assert "launcher.search" in fallback_nodes and len([k for k in fallback_nodes if k.startswith("launcher.tile.")]) == 12

# Pixel sanity: dark vs light launcher backgrounds differ clearly and glyphs render inside title & search.
def mean_luma(name, crop):
    raw = subprocess.check_output(["convert", str(out / f"{name}.png"), "-crop", crop, "+repage", "-depth", "8", "gray:-"])
    return sum(raw) / len(raw), max(raw) - min(raw)

dark_bg, _ = mean_luma("dark", "100x100+10+10")
light_bg, _ = mean_luma("light", "100x100+10+10")
assert light_bg > dark_bg + 80, (dark_bg, light_bg)
_, title_contrast = mean_luma("dark", "180x36+245+86")
assert title_contrast > 100, f"launcher title glyphs missing: contrast={title_contrast}"
_, tile_contrast = mean_luma("dark", "200x100+200+280")
assert tile_contrast > 80, f"launcher tiles missing: contrast={tile_contrast}"

print("PASS full Skia + aurora-scene launcher across themes, accents, text sizes, IME and fallback")
PY

if [[ ${AURORA_SKIA_FCITX:-0} == 1 ]]; then
    AURORA_TEST_IME_APP=skia-launcher dbus-run-session -- bash scripts/test-ime-fcitx.sh \
        "$out/fcitx.png" "$tmp/skia"
fi
