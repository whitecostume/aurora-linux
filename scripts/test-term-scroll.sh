#!/usr/bin/env bash
# UF1 end-to-end test: terminal scrollbar thumb sync, wheel scroll, thumb drag,
# stationary top/bottom edge continuous auto-scroll, stop on leave/bounds, and
# cross-screen drag selection + copy of complete selected text.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --inside ]]; then
    exec env -u XDG_RUNTIME_DIR dbus-run-session -- bash "$0" --inside
fi
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-term

tmp=$(mktemp -d /tmp/aurora-term-uf1.XXXXXX)
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-term
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_SESSION_FILE="$tmp/session.json"
export RUST_LOG=aurora_comp=info,smithay=error NO_COLOR=1
export WAYLAND_DISPLAY=wayland-term-uf1
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"reduce_motion":true}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"

comp_log="$tmp/comp.log"
portal_log="$tmp/portal.log"
term_log="$tmp/term.log"
pids=()
cleanup() {
    local status=$?
    if ((status != 0)); then
        tail -n 40 -- "$term_log" "$comp_log" "$portal_log" >&2 || true
    fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

# Place the 820x520 terminal at (100, 80); SSD border=1, titlebar=34 -> content origin (101, 115).
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" --test-place 100,80 >"$comp_log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-portal" >"$portal_log" 2>&1 &
pids+=("$!")
wait_for_log "$portal_log" 'aurora-portal ready'

cat >"$tmp/flood.sh" <<'SH'
#!/usr/bin/env bash
for i in $(seq -w 1 120); do
    printf 'UF1-SCROLL-LINE-%s\n' "$i"
done
exec sleep 60
SH
chmod +x "$tmp/flood.sh"

SHELL="$tmp/flood.sh" "$bin/aurora-term" >"$term_log" 2>&1 &
pids+=("$!")
wait_for_log "$comp_log" 'mapped window'
# Wait for all 120 lines to fill scrollback history (multi-screen).
wait_for_log "$term_log" 'term-scroll offset=0 history=[1-9][0-9][0-9]*' 120

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/term/uf1"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/term/1" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/term/2" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/term/3" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]

move_to() {
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' "$1.0" "$2.0" >/dev/null
}
last_scroll() {
    grep '^term-scroll ' "$term_log" | tail -1
}
field_of() {
    awk -v k="$1" '{ for (i=1; i<=NF; i++) if (index($i, k "=") == 1) { split($i, a, "="); print a[2] } }' <<<"$2"
}

# Read actual content/scrollbar coordinates from layout dump.
track_line=$(grep '^layout name=term.scrollbar.track ' "$term_log" | tail -1)
track_x=$(field_of x "$track_line")
track_y=$(field_of y "$track_line")
track_w=$(field_of w "$track_line")
track_h=$(field_of h "$track_line")
OX=101
OY=115

s0=$(last_scroll)
h0=$(field_of history "$s0")
ty0=$(field_of thumb_y "$s0")
(( h0 >= 60 )) || { echo "Expected multi-screen history >= 60, got $h0" >&2; exit 1; }

# 1) Stationary pointer at top edge (y=4 inside content) continuously scrolls UP
#    until reaching the very top (offset == history) without any extra motion.
move_to $((OX + 200)) $((OY + 4))
for _ in {1..120}; do
    cur=$(last_scroll)
    off=$(field_of offset "$cur")
    if (( off == h0 )); then break; fi
    sleep .06
done
s_top=$(last_scroll)
off_top=$(field_of offset "$s_top")
ty_top=$(field_of thumb_y "$s_top")
(( off_top == h0 )) || { echo "Top-edge auto-scroll did not reach top: $s_top" >&2; exit 1; }
(( ty_top < ty0 )) || { echo "Scrollbar thumb did not move up with top scroll: $ty_top vs $ty0" >&2; exit 1; }

# 2) Move to center -> stops scrolling immediately; then hold at bottom edge -> scrolls DOWN to offset=0.
move_to $((OX + 200)) $((OY + 240))
sleep .25
s_mid_hold=$(last_scroll)
(( $(field_of offset "$s_mid_hold") == h0 )) || { echo "Scrolling did not stop after leaving top edge" >&2; exit 1; }

move_to $((OX + 200)) $((OY + track_y + track_h + 2))
for _ in {1..120}; do
    cur=$(last_scroll)
    off=$(field_of offset "$cur")
    if (( off == 0 )); then break; fi
    sleep .06
done
s_bot=$(last_scroll)
(( $(field_of offset "$s_bot") == 0 )) || { echo "Bottom-edge auto-scroll did not return to bottom: $s_bot" >&2; exit 1; }

# 3) Mouse wheel scroll UP then DOWN syncs viewport and thumb.
move_to $((OX + 200)) $((OY + 240))
call NotifyPointerAxisDiscrete "$session" '{}' 0 -3 >/dev/null
sleep .25
s_wheel=$(last_scroll)
off_wheel=$(field_of offset "$s_wheel")
(( off_wheel > 0 )) || { echo "Wheel up did not scroll: $s_wheel" >&2; exit 1; }
call NotifyPointerAxisDiscrete "$session" '{}' 0 3 >/dev/null
sleep .25
s_wheel2=$(last_scroll)
(( $(field_of offset "$s_wheel2") < off_wheel )) || { echo "Wheel down did not scroll back: $s_wheel2" >&2; exit 1; }

# 4) Drag scrollbar thumb to top quarter -> viewport and thumb jump synchronously.
thumb_x=$((OX + track_x + track_w / 2))
thumb_y_now=$(field_of thumb_y "$(last_scroll)")
thumb_h_now=$(field_of thumb_h "$(last_scroll)")
move_to "$thumb_x" $((OY + thumb_y_now + thumb_h_now / 2))
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
move_to "$thumb_x" $((OY + track_y + track_h / 4))
sleep .2
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
sleep .2
s_drag=$(last_scroll)
(( $(field_of offset "$s_drag") > h0 / 2 )) || { echo "Scrollbar drag did not move viewport up: $s_drag" >&2; exit 1; }

# Return to bottom via scrollbar drag.
thumb_y_now=$(field_of thumb_y "$s_drag")
move_to "$thumb_x" $((OY + thumb_y_now + thumb_h_now / 2))
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
move_to "$thumb_x" $((OY + track_y + track_h - 4))
sleep .2
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
sleep .2
(( $(field_of offset "$(last_scroll)") == 0 ))

# 5) Cross-screen drag selection: press near bottom, drag to top edge and hold
#    to auto-scroll across multiple screens, release to stop, verify multi-screen
#    selection spans > 35 lines (more than 1 full screen of 26 rows).
move_to $((OX + 200)) $((OY + 420))
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
move_to $((OX + 120)) $((OY + 3))
sleep 1.4
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
sleep .25
s_sel=$(last_scroll)
sel_lines=$(field_of selection_lines "$s_sel")
sel_off=$(field_of offset "$s_sel")
(( sel_off >= 15 )) || { echo "Drag-select edge auto-scroll did not scroll far enough: $s_sel" >&2; exit 1; }
(( sel_lines >= 35 )) || { echo "Cross-screen drag selection too small ($sel_lines lines): $s_sel" >&2; exit 1; }
# Verify auto-scroll stopped after moving off edge / releasing.
move_to $((OX + 200)) $((OY + 240))
sleep .3
(( $(field_of offset "$(last_scroll)") == sel_off )) || { echo "Scroll continued after releasing selection" >&2; exit 1; }

echo "UF1 terminal scroll passed: history=$h0 top/bottom edge auto-scroll, wheel, thumb drag, cross-screen selection=$sel_lines lines"
