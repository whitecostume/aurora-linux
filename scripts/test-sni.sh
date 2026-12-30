#!/usr/bin/env bash
# SNI third-party system tray end to end (`docs/system-tray.md`).
#
#   just sni
#
# One private session bus, mock StatusNotifierItem + DBusMenu clients
# (`aurora-sni-mock`), and the real compositor + shell at the Studio reference
# size (1440x900), 1280x800 and narrow collapse (800x600):
#
#   1. empty           — 0 items: no `.app-tray` regions, clock anchor recorded.
#   2. default         — 2 items: clock anchor identical to `empty`, both items
#                        25x24 left of the 1x12 separator, full-color pixmap
#                        drawn (not monochrome).
#   3. activate        — left-click on item 0 triggers `Activate(x, y)`.
#   4. menu            — right-click on item 0 opens `.tray-menu` (172 px wide,
#                        top: 36, 3 rows + 1 separator).
#   5. quit            — clicking "Quit Mock" in `.tray-menu` sends DBusMenu
#                        `Event("clicked")`, exits the mock, and removes it
#                        from the tray (`count=1`).
#   6. overflow        — 6 items at 1440x900 collapse to 4 inline + `+2`;
#                        clicking `+2` opens `.tray-overflow-menu` (2 rows).
#   7. overflow-narrow — 6 items at 800x600 collapse to 2 inline + `+4`.
#   8. light / opaque  — light theme and reduced-transparency + accent 1 states.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-sni

if ! command -v dbus-daemon >/dev/null 2>&1; then
    echo "SNI test needs dbus-daemon" >&2
    exit 1
fi
if ! command -v convert >/dev/null 2>&1; then
    echo "SNI test needs ImageMagick convert" >&2
    exit 1
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"
EMPTY="$OUT_DIR/frame-sni-empty.png"
DEFAULT="$OUT_DIR/frame-sni-default.png"
MENU="$OUT_DIR/frame-sni-menu.png"
OVERFLOW="$OUT_DIR/frame-sni-overflow.png"
NARROW="$OUT_DIR/frame-sni-narrow.png"
LIGHT="$OUT_DIR/frame-sni-light.png"
OPAQUE="$OUT_DIR/frame-sni-opaque.png"
rm -f "$EMPTY" "$DEFAULT" "$MENU" "$OVERFLOW" "$NARROW" "$LIGHT" "$OPAQUE"

TMP="$(mktemp -d /tmp/aurora-sni.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"

COMP_PID=""
SHELL_PID=""
DAEMON_PID=""
MOCK_PIDS=()

kill_mocks() {
    for pid in "${MOCK_PIDS[@]:-}"; do
        [[ -n "$pid" ]] && kill "$pid" 2>/dev/null || true
    done
    for pid in "${MOCK_PIDS[@]:-}"; do
        [[ -n "$pid" ]] && wait "$pid" 2>/dev/null || true
    done
    MOCK_PIDS=()
}

cleanup() {
    kill_mocks
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    [[ -n "$DAEMON_PID" ]] && kill "$DAEMON_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "SNI test failed: $1" >&2
    echo "--- daemon ---" >&2
    tail -n 20 "$TMP/daemon.log" 2>/dev/null || true
    echo "--- mocks ---" >&2
    tail -n 30 "$TMP"/mock-*.log 2>/dev/null || true
    echo "--- compositor ---" >&2
    tail -n 30 "$TMP"/comp-*.log 2>/dev/null || true
    echo "--- shell ---" >&2
    tail -n 40 "$TMP"/shell-*.log 2>/dev/null || true
    exit 1
}

# ---- private session bus --------------------------------------------------
cat >"$TMP/session.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$TMP/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_type="method_call"/>
    <allow send_type="signal"/>
    <allow send_type="method_return"/>
    <allow send_type="error"/>
    <allow receive_type="method_call"/>
    <allow receive_type="signal"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
    <allow eavesdrop="true"/>
  </policy>
</busconfig>
EOF
dbus-daemon --config-file="$TMP/session.conf" --nofork >"$TMP/daemon.log" 2>&1 &
DAEMON_PID=$!
for _ in $(seq 1 50); do
    [[ -S "$TMP/bus" ]] && break
    sleep 0.1
done
[[ -S "$TMP/bus" ]] || fail "the private bus did not come up"
BUS="unix:path=$TMP/bus"

DATA_ROOT="$TMP/assets"
bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1 ||
    fail "install-assets.sh could not build the icon theme"
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

start_mock() {
    local id="$1" title="$2" color="$3"
    local log="$TMP/mock-$id.log"
    : >"$log"
    env AURORA_SNI_MOCK_ID="$id" \
        AURORA_SNI_MOCK_TITLE="$title" \
        AURORA_SNI_MOCK_COLOR="$color" \
        "$CARGO_TARGET_DIR/debug/aurora-sni-mock" "$BUS" >>"$log" 2>&1 &
    MOCK_PIDS+=("$!")
    wait_for_log "$log" "ready id=$id " 50 || fail "mock $id failed to register"
}

layout_rect() {
    local log="$1" name="$2"
    python3 - "$log" "$name" <<'PY'
import re, sys
log, name = sys.argv[1], sys.argv[2]
matches = re.findall(
    rf"layout name={re.escape(name)} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)",
    open(log).read(),
)
if not matches:
    sys.exit(1)
print(*matches[-1])
PY
}

pixel() {
    convert "$1" -crop "1x1+$2+$3" +repage \
        -format '%[fx:int(255*p{0,0}.r)],%[fx:int(255*p{0,0}.g)],%[fx:int(255*p{0,0}.b)]' info:
}

# Start one live scene, spawn `$mock_count` mocks once the shell owns the
# watcher, optionally wait for compositor exit (when clicks are scheduled) or
# capture live via `aurora-control.sock`.
run_live_scene() {
    local name="$1" size="$2" settings="$3" out="$4" mock_count="$5"
    local socket="wayland-sni-$name-$$"
    local home="$TMP/home-$name"
    local comp_log="$TMP/comp-$name.log"
    local shell_log="$TMP/shell-$name.log"
    mkdir -p "$home/.config/aurora" "$home/.local/state" "$home/.local/share"
    printf '%s\n' "$settings" >"$home/.config/aurora/settings.json"
    : >"$comp_log"
    : >"$shell_log"

    RUST_LOG=aurora_comp=info,smithay=error \
        "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
        --size "$size" --socket "$socket" --exit-after-ms 25000 \
        >"$comp_log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "compositor did not listen ($name)"

    env HOME="$home" XDG_CONFIG_HOME="$home/.config" \
        XDG_STATE_HOME="$home/.local/state" XDG_DATA_HOME="$home/.local/share" \
        WAYLAND_DISPLAY="$socket" DBUS_SESSION_BUS_ADDRESS="$BUS" \
        AURORA_SNI_BUS="$BUS" AURORA_LAYOUT_DUMP=1 \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$shell_log" 2>&1 &
    SHELL_PID=$!
    wait_for_log "$shell_log" "layout name=ribbon.clock " 80 ||
        fail "shell never painted the ribbon ($name)"
    # Give the SNI watcher thread a brief moment to claim the well-known name.
    sleep 0.2

    if (( mock_count > 0 )); then
        local colors=("ff3ddba0" "ff5a9eff" "fff5b44c" "ffba8cff" "ff4fd8eb" "ffff6b81")
        local titles=("Mock Music" "Mock Sync" "Mock Mail" "Mock VPN" "Mock Notes" "Mock Proxy")
        for ((i = 0; i < mock_count; i++)); do
            start_mock "mock_$i" "${titles[$i]}" "${colors[$i]}"
        done
        wait_for_log "$shell_log" "SNI tray updated count=$mock_count " 80 ||
            fail "shell did not receive $mock_count SNI items ($name)"
        sleep 0.25
    fi

    capture_headless "$(realpath -m "$out")"
    kill_mocks
    kill "$SHELL_PID" 2>/dev/null || true
    kill "$COMP_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    wait "$COMP_PID" 2>/dev/null || true
    SHELL_PID=""
    COMP_PID=""
    [[ -s "$out" ]] || fail "missing screenshot $out"
}

run_click_scene() {
    local name="$1" size="$2" settings="$3" out="$4" mock_count="$5"
    shift 5
    local socket="wayland-sni-$name-$$"
    local home="$TMP/home-$name"
    local comp_log="$TMP/comp-$name.log"
    local shell_log="$TMP/shell-$name.log"
    mkdir -p "$home/.config/aurora" "$home/.local/state" "$home/.local/share"
    printf '%s\n' "$settings" >"$home/.config/aurora/settings.json"
    : >"$comp_log"
    : >"$shell_log"

    local args=(
        --backend headless --no-xwayland
        --size "$size" --socket "$socket"
        --screenshot "$out" --screenshot-frame 170
        --exit-after-frames 210
        --test-click-frame 95
    )
    for click in "$@"; do
        args+=(--test-click "$click")
    done

    RUST_LOG=aurora_comp=info,smithay=error \
        "$CARGO_TARGET_DIR/debug/aurora-comp" "${args[@]}" \
        >"$comp_log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "compositor did not listen ($name)"

    env HOME="$home" XDG_CONFIG_HOME="$home/.config" \
        XDG_STATE_HOME="$home/.local/state" XDG_DATA_HOME="$home/.local/share" \
        WAYLAND_DISPLAY="$socket" DBUS_SESSION_BUS_ADDRESS="$BUS" \
        AURORA_SNI_BUS="$BUS" AURORA_LAYOUT_DUMP=1 \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$shell_log" 2>&1 &
    SHELL_PID=$!
    wait_for_log "$shell_log" "layout name=ribbon.clock " 80 ||
        fail "shell never painted the ribbon ($name)"
    sleep 0.15

    local colors=("ff3ddba0" "ff5a9eff" "fff5b44c" "ffba8cff" "ff4fd8eb" "ffff6b81")
    local titles=("Mock Music" "Mock Sync" "Mock Mail" "Mock VPN" "Mock Notes" "Mock Proxy")
    for ((i = 0; i < mock_count; i++)); do
        start_mock "mock_$i" "${titles[$i]}" "${colors[$i]}"
    done
    wait_for_log "$shell_log" "SNI tray updated count=$mock_count " 80 ||
        fail "shell did not receive $mock_count SNI items ($name)"

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    kill_mocks
    [[ -s "$out" ]] || fail "missing screenshot $out"
}

DARK='{"dark":true,"text_size":100,"language":"zh-CN"}'
LIGHT_CFG='{"dark":false,"text_size":100,"language":"zh-CN"}'
OPAQUE_CFG='{"dark":true,"accent":1,"reduce_transparency":true,"reduce_motion":true,"text_size":100,"language":"zh-CN"}'

# 1) Empty: 0 items → no tray regions, record clock x/w baseline.
run_live_scene empty 1440x900 "$DARK" "$EMPTY" 0
if grep -q "layout name=ribbon.tray." "$TMP/shell-empty.log"; then
    fail "empty tray still emitted ribbon.tray.* regions"
fi
read -r empty_cx empty_cy empty_cw empty_ch < <(layout_rect "$TMP/shell-empty.log" "ribbon.clock")

# 2) Default: 2 items → identical clock anchor, 25x24 tiles left of 1x12 sep, color pixmap.
run_live_scene default 1440x900 "$DARK" "$DEFAULT" 2
read -r def_cx def_cy def_cw def_ch < <(layout_rect "$TMP/shell-default.log" "ribbon.clock")
[[ "$def_cx" == "$empty_cx" && "$def_cw" == "$empty_cw" ]] ||
    fail "clock shifted with tray items: empty=($empty_cx,$empty_cw) default=($def_cx,$def_cw)"
read -r i0x i0y i0w i0h < <(layout_rect "$TMP/shell-default.log" "ribbon.tray.item.0")
read -r i1x i1y i1w i1h < <(layout_rect "$TMP/shell-default.log" "ribbon.tray.item.1")
read -r sx sy sw sh < <(layout_rect "$TMP/shell-default.log" "ribbon.tray.sep")
(( i0w == 25 && i0h == 24 && i0y == 4 )) || fail "item 0 geometry wrong: $i0x $i0y $i0w $i0h"
(( i1w == 25 && i1h == 24 && i1y == 4 )) || fail "item 1 geometry wrong: $i1x $i1y $i1w $i1h"
(( sw == 1 && sh == 12 && sy == 10 )) || fail "separator geometry wrong: $sx $sy $sw $sh"
(( i0x + i0w < i1x && i1x + i1w < sx && sx < def_cx )) ||
    fail "tray ordering wrong: i0=$i0x i1=$i1x sep=$sx clock=$def_cx"

# Center of item 0 must carry the full-color emerald pixmap (#3ddba0).
i0_cx=$((i0x + i0w / 2))
i0_cy=$((i0y + i0h / 2))
p0="$(pixel "$DEFAULT" "$i0_cx" "$i0_cy")"
IFS=, read -r pr pg pb <<<"$p0"
(( pg > 160 && pb > 110 && pr < 120 )) ||
    fail "item 0 pixmap did not render emerald color at ($i0_cx,$i0_cy): $p0"

# 3) Left-click activates item 0.
run_click_scene activate 1440x900 "$DARK" "$TMP/frame-activate.png" 2 "$i0_cx,$i0_cy"
grep -q "activated id=mock_0 " "$TMP/mock-mock_0.log" ||
    fail "left-click on tray item 0 did not invoke Activate"

# 4) Right-click opens `.tray-menu` (172 px wide, y=36, 3 rows + 1 separator).
run_click_scene menu 1440x900 "$DARK" "$MENU" 2 "$i0_cx,$i0_cy,right"
grep -q '"aurora-tray-menu"' "$TMP/comp-menu.log" ||
    fail "right-click on tray item 0 did not open aurora-tray-menu"
read -r mx my mw mh < <(layout_rect "$TMP/shell-menu.log" "tray.menu")
(( mw == 172 && my == 36 )) || fail "tray menu geometry wrong: $mx $my $mw $mh"
read -r qx qy qw qh < <(layout_rect "$TMP/shell-menu.log" "tray.menu.row.3")
grep -q "layout name=tray.menu.sep.2 " "$TMP/shell-menu.log" ||
    fail "tray menu missing separator row"

# A dynamic submenu has no children until AboutToShow(2).
read -r sx sy sw sh < <(layout_rect "$TMP/shell-menu.log" "tray.menu.row.1")
status="$((sx+sw/2)),$((sy+sh/2))"
export AURORA_SNI_MOCK_SUBMENU=1 AURORA_SNI_MOCK_MENU='Show|Status|---|Quit Mock'
run_click_scene status 1440x900 "$DARK" "$OUT_DIR/frame-sni-submenu.png" 2 "$i0_cx,$i0_cy,right" "$status,scroll-up"
grep -q "about-to-show id=mock_0 parent=2" "$TMP/mock-mock_0.log" || fail "submenu was not requested"
if grep -q "item=2 event=clicked" "$TMP/mock-mock_0.log"; then fail "submenu parent activated"; fi
read -r cx cy cw ch < <(layout_rect "$TMP/shell-status.log" "tray.submenu.1")
(( cw == mw && cy + 5 == sy && (cx == mx+mw || cx+cw == mx) )) || fail "submenu anchor drift"
# Geometry alone is insufficient: a clipped overlay can still receive clicks.
for rect in "$mx $my" "$cx $cy"; do
    read -r px py <<<"$rect"
    bright=$(convert "$OUT_DIR/frame-sni-submenu.png" -crop "100x24+$((px+8))+$((py+7))" +repage -colorspace Gray -threshold 55% -format '%[fx:mean*w*h]' info:)
    awk -v n="$bright" 'BEGIN {exit !(n>10)}' || fail "missing menu text at $rect"
done
read -r bx by bw bh < <(layout_rect "$TMP/shell-status.log" "tray.submenu.1.row.2")
run_click_scene status-select 1440x900 "$DARK" "$TMP/status-select.png" 2 \
    "$i0_cx,$i0_cy,right" "$status" "$((bx+bw/2)),$((by+bh/2))"
grep -q "menu-event id=mock_0 item=23 event=clicked" "$TMP/mock-mock_0.log" || fail "status action not delivered"
unset AURORA_SNI_MOCK_SUBMENU AURORA_SNI_MOCK_MENU

# At 1280x800 the menu follows the same ribbon item, not a fixed desktop x.
run_live_scene small 1280x800 "$DARK" "$TMP/frame-small.png" 2
read -r ix iy iw ih < <(layout_rect "$TMP/shell-small.log" "ribbon.tray.item.0")
run_click_scene small-menu 1280x800 "$DARK" "$OUT_DIR/frame-sni-small-menu.png" 2 "$((ix+iw/2)),$((iy+ih/2)),right"
read -r smx smy smw smh < <(layout_rect "$TMP/shell-small-menu.log" "tray.menu")
(( smx == mx - 160 && smy == 36 && smw == 172 && smh == 103 )) ||
    fail "1280x800 tray menu geometry wrong: $smx $smy $smw $smh"
layout_rect "$TMP/shell-small-menu.log" "tray.menu.row.3" >/dev/null || fail "missing last menu row"

# 5) Right-click then click Quit Mock row → DBusMenu Event + mock exits + tray shrinks to 1.
quit_cx=$((qx + qw / 2))
quit_cy=$((qy + qh / 2))
run_click_scene quit 1440x900 "$DARK" "$TMP/frame-quit.png" 2 "$i0_cx,$i0_cy,right" "$quit_cx,$quit_cy"
grep -q "menu-event id=mock_0 item=4 event=clicked" "$TMP/mock-mock_0.log" ||
    fail "clicking Quit Mock did not reach DBusMenu Event()"
grep -q "exiting id=mock_0" "$TMP/mock-mock_0.log" ||
    fail "mock_0 did not exit after Quit Mock"
grep -q "SNI tray updated count=1 " "$TMP/shell-quit.log" ||
    fail "shell did not remove exited item from tray"

# 6) Overflow at 1440x900: 6 items → 4 inline + `+2`, click `+2` opens `.tray-overflow-menu` (2 rows).
run_live_scene overflow-probe 1440x900 "$DARK" "$TMP/frame-overflow-probe.png" 6
read -r ovx ovy ovw ovh < <(layout_rect "$TMP/shell-overflow-probe.log" "ribbon.tray.overflow")
layout_rect "$TMP/shell-overflow-probe.log" "ribbon.tray.item.3" >/dev/null ||
    fail "1440x900 overflow should show 4 inline items"
if layout_rect "$TMP/shell-overflow-probe.log" "ribbon.tray.item.4" >/dev/null 2>&1; then
    fail "1440x900 overflow exceeded 4 inline items"
fi
ov_cx=$((ovx + ovw / 2))
ov_cy=$((ovy + ovh / 2))
run_click_scene overflow 1440x900 "$DARK" "$OVERFLOW" 6 "$ov_cx,$ov_cy"
grep -q '"aurora-tray-overflow"' "$TMP/comp-overflow.log" ||
    fail "clicking +2 did not open aurora-tray-overflow"
read -r omx omy omw omh < <(layout_rect "$TMP/shell-overflow.log" "tray.overflow")
(( omw == 172 && omy == 36 )) || fail "overflow menu geometry wrong: $omx $omy $omw $omh"
layout_rect "$TMP/shell-overflow.log" "tray.overflow.row.0" >/dev/null ||
    fail "overflow menu missing row 0"
layout_rect "$TMP/shell-overflow.log" "tray.overflow.row.1" >/dev/null ||
    fail "overflow menu missing row 1"

# 7) Narrow output 800x600: 6 items → 2 inline + `+4`.
run_live_scene narrow 800x600 "$DARK" "$NARROW" 6
layout_rect "$TMP/shell-narrow.log" "ribbon.tray.item.1" >/dev/null ||
    fail "800x600 should show 2 inline items"
if layout_rect "$TMP/shell-narrow.log" "ribbon.tray.item.2" >/dev/null 2>&1; then
    fail "800x600 exceeded 2 inline items"
fi
layout_rect "$TMP/shell-narrow.log" "ribbon.tray.overflow" >/dev/null ||
    fail "800x600 missing overflow chip"

# 8) Light theme & reduced-transparency / reduced-motion + accent 1 captures.
run_live_scene light 1440x900 "$LIGHT_CFG" "$LIGHT" 2
run_live_scene opaque 1440x900 "$OPAQUE_CFG" "$OPAQUE" 2

echo "SNI test passed: $EMPTY (empty), $DEFAULT (2 items), $MENU (right-click menu)," \
    "$OVERFLOW (1440x900 +2), $NARROW (800x600 +4), $LIGHT (light), $OPAQUE (opaque)"
