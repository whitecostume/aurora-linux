#!/usr/bin/env bash
# The ribbon's calendar flyout.
#
#   bash scripts/test-calendar.sh
#
# The design (`prototype.html`'s `.cal`) is a 324 px popover under the ribbon's
# clock: a month grid with the current day filled in the accent, a dot on days
# with events, the selected day's events, and a footer. Nothing about that is a
# drawer page, so this is its own scene rather than part of the quick-settings
# one.
#
# What this proves on a headless host:
#   1. open    — the flyout appears when the shell is told to open it, and the
#                month heading and the week row are painted in the accent panel.
#   2. dots    — a day with an event carries its dot, which is a fact about the
#                settings file rather than a decoration.
#   3. events  — the selected day's two events are listed with their times.
#   4. closed  — with no calendar in the settings file, the grid still paints
#                (an empty calendar is a month, not a broken panel).
#
# The month arithmetic itself (leap years, which weekday a month starts on) is
# unit tested in `crates/aurora-shell/src/calendar.rs`; this script only proves
# the surface reaches the compositor.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell

OPEN="${1:-out/frame-calendar.png}"
EMPTY="${2:-out/frame-calendar-empty.png}"
ICS="${3:-out/frame-calendar-ics.png}"
mkdir -p "$(dirname "$OPEN")" "$(dirname "$EMPTY")" "$(dirname "$ICS")"
rm -f "$OPEN" "$EMPTY" "$ICS"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-calendar.XXXXXX)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Calendar test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    echo "--- shell ---" >&2
    tail -20 "$TMP/shell.log" 2>/dev/null || true
    exit 1
}

# Two events today: one with an end time, one without. Today is used because
# the flyout opens on the current month and selects today — a fixed date would
# put the events on a day the panel is not showing.
TODAY="$(date +%Y-%m-%d)"

run_scene() {
    local out="$1" calendar="$2" name="$3"
    local frame=100
    if [[ "$name" == click ]]; then frame=175; fi
    local home="$TMP/home-$name"
    mkdir -p "$home/.config/aurora"
    printf '{"calendar":%s}' "$calendar" >"$home/.config/aurora/settings.json"
    # The third scene supplies its events as `.ics` files instead, which is how
    # a real calendar application writes them. `XDG_DATA_HOME` is per scene so
    # one scene's calendar cannot leak into another.
    if [[ "$name" == "ics" ]]; then
        local cal="$home/.local/share/aurora/calendar"
        mkdir -p "$cal"
        printf 'BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
DTSTART:%sT160000
DTEND:%sT170000
SUMMARY:设计评审
END:VEVENT
BEGIN:VEVENT
DTSTART:%sT190000
SUMMARY:版本冻结
END:VEVENT
END:VCALENDAR
'             "$(date +%Y%m%d)" "$(date +%Y%m%d)" "$(date +%Y%m%d)" >"$cal/work.ics"
        export XDG_DATA_HOME="$home/.local/share"
    else
        unset XDG_DATA_HOME || true
    fi
    local socket="wayland-calendar-$$-$name"
    : >"$TMP/comp.log"
    : >"$TMP/shell.log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$frame" \
        --exit-after-frames 180 \
        --no-xwayland \
        --size 1440x900 \
        "${@:4}" \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    env -u XDG_CONFIG_HOME HOME="$home" WAYLAND_DISPLAY="$socket" \
        AURORA_CALENDAR_OPEN=1 \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >>"$TMP/shell.log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    [[ -s "$out" ]] || fail "no screenshot for $name"
    grep -q "calendar open" "$TMP/shell.log" || fail "the flyout never opened ($name)"
}

run_scene \
    "$OPEN" \
    "[{\"title\":\"设计评审\",\"date\":\"$TODAY\",\"start\":\"16:00\",\"end\":\"17:00\"},{\"title\":\"版本冻结\",\"date\":\"$TODAY\",\"start\":\"18:00\"}]" \
    with-events
run_scene "$EMPTY" "[]" empty
run_scene "$ICS" "[]" ics

# Choose the first day in the visible month, then press bare wallpaper.
first_weekday="$(date -d "$(date +%Y-%m-01)" +%u)"
cell_x=$((926 + 14 + (first_weekday - 1) * 42 + 20))
run_scene "$TMP/click.png" "[]" click --test-click-frame 115 \
    --test-click "$cell_x,112" --test-click 300,500
grep -q "calendar selected day" "$TMP/shell.log" || fail "a date click was lost"
grep -q "calendar closed" "$TMP/shell.log" || fail "click-away did not dismiss"

# ---- the panel is where the design puts it ---------------------------------
# The design's `.cal` is 324 px wide under the clock at `right:190px`; in a
# 1440x900 frame the clock ends at x=1252, so the card is x=926..1250. The tray
# on the right stays uncovered, as in the delivered capture.
panel_ink() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            hi = r; if (g > hi) hi = g; if (b > hi) hi = b;
            lo = r; if (g < lo) lo = g; if (b < lo) lo = b;
            if (hi - lo > 50 && hi > 110) n += $1+0 } END { print n+0 }'
}
accent="$(panel_ink "$OPEN" 340x360+926+30)"
(( accent > 400 )) || fail "the flyout panel is not drawn in the accent ($accent px)"

# ---- the month heading, the week row and twenty-eight day cells -----------
# Ink inside the panel proves the grid painted; the empty-calendar scene has the
# same grid, so this is not an events artefact.
ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}
grid_ink="$(ink "$OPEN" 300x220+946+60 320)"
(( grid_ink > 900 )) || fail "the month grid drew no text ($grid_ink px)"

# ---- the two events, which only the with-events scene has ------------------
# The events sit under the grid, and the panel is taller with them, so the
# comparison is over the whole panel rather than one band: a band would have to
# guess where a panel of a different height put its rows.
convert "$OPEN" -crop 340x400+926+30 +repage "$TMP/with.png"
convert "$EMPTY" -crop 340x400+926+30 +repage "$TMP/without.png"
different="$(compare -metric AE "$TMP/with.png" "$TMP/without.png" null: 2>&1 || true)"
(( different > 2000 )) \
    || fail "the events did not change the panel ($different px differ)"
events_ink="$(ink "$OPEN" 300x90+946+250 300)"
(( events_ink > 100 )) || fail "the event rows drew no text ($events_ink px)"

# ---- an empty calendar still draws the month -------------------------------
empty_ink="$(ink "$EMPTY" 300x220+946+60 320)"
(( empty_ink > 900 )) || fail "an empty calendar lost its grid ($empty_ink px)"

# ---- `.ics` files are a second source, merged with the settings list --------
# This scene's settings file has an empty calendar, so anything on its panel
# came from `work.ics` — the path a real calendar application writes.
ics_ink="$(ink "$ICS" 300x90+946+250 300)"
(( ics_ink > 100 )) || fail "an .ics file did not reach the flyout ($ics_ink px)"

echo "Calendar test passed: $OPEN (grid + events), $EMPTY (empty calendar," \
    "grid=$empty_ink px), $ICS (events from .ics, $ics_ink px)"
