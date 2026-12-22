#!/usr/bin/env bash
# Exercise the installed shell painting path, including layer-shell hit testing.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export AURORA_PERF_OSD=0 AURORA_LAYOUT_DUMP=1 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export AURORA_ASSET_DIR="$PWD/resources/assets"
tmp=$(mktemp -d /tmp/aurora-ribbon.XXXXXX)
out="$PWD/out/skia-ribbon"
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
export XDG_DATA_DIRS="$tmp/assets/usr/share"
programs=(aurora-comp aurora-ime aurora-test-client)
if [[ ${AURORA_SKIA_FCITX:-0} == 1 ]]; then programs+=(aurora-appd); fi
stage_scene_binaries "$tmp/skia" "${programs[@]}"
ln "$1" "$tmp/skia/aurora-shell"
run() {
    local name=$1 bin=$2 backend=$3 size=${SCENE_SIZE:-1440x900}
    shift 3
    export XDG_RUNTIME_DIR="$tmp/run-$name" WAYLAND_DISPLAY=wayland-clock
    export XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config" XDG_DATA_HOME="$XDG_RUNTIME_DIR/data"
    export AURORA_SESSION_FILE="$XDG_RUNTIME_DIR/session.json"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
    mkdir -p "$XDG_CONFIG_HOME/aurora"
    printf '{"language":"zh-CN","dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s,"text_size":%s}\n' \
        "$@" >"$XDG_CONFIG_HOME/aurora/settings.json"
    local args=()
    if [[ $name == ime ]]; then
        args=(--test-click-frame 55 --test-click 45,98 --test-ime --screenshot "$out/ime.png" --screenshot-frame 150)
    elif [[ $name == click ]]; then
        args=(--test-click-frame 100 --test-click 1160,15 --screenshot "$out/click.png" --screenshot-frame 165)
    fi
    : >"$out/$name.log"
    "$tmp/$bin/aurora-comp" --backend headless --no-xwayland --size "$size" \
        --socket "$WAYLAND_DISPLAY" "${args[@]}" >"$out/$name-comp.log" 2>&1 & comp=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    if [[ $name == ime ]]; then
        "$tmp/skia/aurora-ime" --log "$out/ime-method.log" >"$out/ime-method.stderr" 2>&1 & helper=$!
    fi
    "$tmp/$bin/aurora-shell" >"$out/$name.log" 2>&1 & shell=$!
    wait_for_log "$out/$name.log" "ribbon clock backend=$backend" 120 || { tail "$out/$name.log"; exit 1; }
    if [[ $name == ime ]]; then
        wait "$comp"; comp=
        grep -q 'launcher search backend=skia' "$out/ime.log"
        grep -q 'launcher ime preedit=true committed=0' "$out/ime.log"
        grep -q 'launcher ime preedit=false committed=2' "$out/ime.log"
        grep -q 'launcher search .*你好' "$out/ime.log"
    elif [[ $name == app ]]; then
        "$tmp/skia/aurora-test-client" --app-id org.aurora.Files >"$out/app-client.log" 2>&1 & helper=$!
        wait_for_log "$out/app.log" 'ribbon app backend=skia'
        sleep .4
        capture_headless "$out/app.png"
    elif [[ $name == click ]]; then
        wait "$comp"; comp=
        grep -q 'calendar open' "$out/$name.log"
    else
        sleep .45
        capture_headless "$out/$name.png"
    fi
    stop
    [[ $(identify -format '%wx%h' "$out/$name.png") == "$size" ]]
}
run ime skia skia true 2 true false 100
run app skia skia true 2 true false 100
run live skia skia true 2 false false 100
export AURORA_TEST_CLOCK="12月4日 周五 · 15:08"
run dark skia skia true 2 false false 100
SCENE_SIZE=1280x800 run small skia skia true 2 false false 100
run light skia skia false 2 false false 100
run blue skia skia true 0 false false 100
run violet skia skia true 1 false false 100
run amber skia skia true 3 false false 100
run reduce-motion skia skia true 2 true false 100
run reduce-transparency skia skia true 2 false true 100
run large skia skia true 2 false false 125
run largest skia skia true 2 false false 150
run click skia skia true 2 false false 100
AURORA_TEST_FONT_DIR="$tmp/absent" run fallback skia skia-system true 2 false false 100
python3 - "$out" <<'PY'
import re, subprocess, sys
from pathlib import Path
out = Path(sys.argv[1])
def box(name, field):
    content = (out / (name + ".log")).read_text()
    match = re.search(r"layout name=ribbon\." + re.escape(field) + r" x=(\d+) y=(\d+) w=(\d+) h=(\d+)", content)
    assert match, (name, field)
    return tuple(map(int, match.groups()))

app = (out / "app.log").read_text()
assert "ribbon app backend=skia" in app
assert "ribbon badge backend=skia" in app
assert re.search(r"layout name=ribbon.app x=119 y=6 w=[1-9]\d* h=20", app)
assert "ribbon surface backend=skia" in app
assert box("ime", "clock")[1] == 5
ime = (out/"ime.log").read_text()
assert "layout name=launcher.search x=200 y=140 w=580 h=54" in ime
assert not re.search(r'launcher search "ni"', ime)
for name in ("small", "dark", "light", "blue", "violet", "amber", "reduce-motion",
             "reduce-transparency", "large", "largest", "click", "fallback", "live"):
    content = (out / (name+".log")).read_text()
    backend = "skia-system" if name == "fallback" else "skia"
    for role in ("clock","workspace","ai","avatar"):
        assert f"ribbon {role} backend={backend}" in content, (name,role)
    x, y, w, h = box(name, "clock")
    a, b, c, d = box(name, "clock.line")
    ai, _, chip, _ = box(name, "ai")
    assert (x+w+2, y, h, a-x, w-c) == (ai, 5, 22, 7, 14), name
    width = 1280 if name == "small" else 1440
    assert ai+chip == width - 169 and chip >= 42, name
    if name in ("large", "largest"):
        assert chip > 42, name
    elif name != "fallback":
        assert x+w == width - 213, (name, x+w)
    assert y <= b and b+d <= y+h, name
    if name not in ("live", "fallback"):
        assert c == {"large": 134, "largest": 154}.get(name, 108), name
    data = subprocess.check_output(["convert", str(out / (name+".png")), "-crop",
        f"{c}x{d}+{a}+{b}", "+repage", "-depth", "8", "gray:-"])
    # Both ends must contain real glyphs in the composited frame.
    for start in (0, c-14):
        strip = [v for i,v in enumerate(data) if start <= i % c < start+14]
        assert max(strip)-min(strip) > 45, (name, start)
print("PASS live Skia ribbon, appearance, text sizes, calendar hit and fallback")
PY

if [[ ${AURORA_SKIA_FCITX:-0} == 1 ]]; then
    AURORA_TEST_IME_APP=skia-launcher dbus-run-session -- bash scripts/test-ime-fcitx.sh \
        "$out/fcitx.png" "$tmp/skia"
fi
