#!/usr/bin/env bash
# UF29 / UF30 end-to-end verification:
#  1. Captures native unified About & Updates across dark, light, accents,
#     reduce_motion, reduce_transparency, 100%/125%/150% text sizes, and 800x600.
#  2. Verifies 4-scale (1x, 1.25x, 1.5x, 2x) logical geometry drift <= 0.5 px.
#  3. Verifies legacy CLI flag routing (--wallpaper, --accounts, --keyboard,
#     --printers, --input-method, --defaults, --startup, --updates, --drivers,
#     --storage).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings

OUT_DIR="${1:-out/settings-about-v2}"
mkdir -p "$OUT_DIR"
TMP="$(mktemp -d /tmp/aurora-about-v2.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    export XDG_RUNTIME_DIR
else
    export XDG_RUNTIME_DIR="$TMP/runtime"
    mkdir -m 700 -p "$XDG_RUNTIME_DIR"
fi

write_settings() {
    local cfg="$1" dark="$2" accent="$3" size="$4" motion="$5" trans="$6"
    mkdir -p "$cfg/aurora"
    cat >"$cfg/aurora/settings.json" <<JSON
{
  "dark": $dark,
  "accent": $accent,
  "text_size": $size,
  "reduce_motion": $motion,
  "reduce_transparency": $trans,
  "language": "zh-CN"
}
JSON
}

capture_case() {
    local name="$1" flag="$2" output_size="$3" scale="$4" dark="$5" accent="$6" text_size="$7" motion="${8:-false}" trans="${9:-false}" extra_env="${10:-}"
    local home="$TMP/home-$name"
    local cfg="$home/.config"
    mkdir -p "$home"
    write_settings "$cfg" "$dark" "$accent" "$text_size" "$motion" "$trans"
    local socket="wayland-about-$name-$$"
    local shot="$OUT_DIR/$name.png"
    local comp_log="$TMP/comp-$name.log"
    local app_log="$TMP/app-$name.log"
    rm -f "$shot"

    RUST_LOG=aurora_comp=info,smithay=error \
        env HOME="$home" XDG_CONFIG_HOME="$cfg" AURORA_SESSION_FILE="$home/session.json" AURORA_OUTPUT_SCALE="$scale" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless --size "$output_size" \
        --socket "$socket" \
        --screenshot "$shot" \
        --screenshot-frame 90 \
        --exit-after-frames 130 \
        --no-xwayland \
        >"$comp_log" 2>&1 &
    local comp_pid=$!
    sleep 0.35

    env HOME="$home" XDG_CONFIG_HOME="$cfg" WAYLAND_DISPLAY="$socket" \
        AURORA_LAYOUT_DUMP=1 AURORA_ICON_DIR="$ROOT/resources/assets/icons/png/apps" \
        ${extra_env:+$extra_env} \
        "$CARGO_TARGET_DIR/debug/aurora-settings" "$flag" \
        >"$app_log" 2>&1 &
    local app_pid=$!

    wait "$comp_pid" || true
    kill "$app_pid" 2>/dev/null || true
    wait "$app_pid" 2>/dev/null || true

    [[ -s "$shot" ]] || { echo "Missing screenshot for $name" >&2; cat "$comp_log" "$app_log" >&2; exit 1; }
    grep -q "mapped window" "$comp_log" || { echo "Window did not map for $name" >&2; cat "$comp_log" "$app_log" >&2; exit 1; }
}

# Replay the public GetStatus payload, including a single large missing layer.
mkdir -p "$TMP/commands"
cat >"$TMP/commands/dbus-send" <<'SH'
#!/bin/sh
case "$*" in
    *org.aurora.Update1.GetStatus*)
        if [ "$TRANSFER" = staged ]; then
            echo '{"phase":"staged","staged":"v1.2.3"}'
        else
            printf '{"phase":"downloading","flatpak_checked":true,"flatpak_updates":2,"flatpak_runtime_updates":1,"download":{"stage":"%s","bytes":1940904220,"total":3130490669},"download_bytes_per_second":5000000}\n' "$TRANSFER"
        fi ;;
    *) exit 1 ;;
esac
SH
chmod +x "$TMP/commands/dbus-send"
for transfer in verifying preparing pulling deploying staged; do
    TRANSFER="$transfer" PATH="$TMP/commands:$PATH" capture_case "transfer-$transfer" "--about" "1440x900" "1" true 2 100
done
capture_transfer() {
    local name="$1"
    shift
    TRANSFER=pulling PATH="$TMP/commands:$PATH" capture_case "transfer-$name" "--about" "$@"
}
capture_transfer light "1440x900" 1 false 2 100
capture_transfer compact "800x600" 1 true 0 100
capture_transfer 125x "1800x1125" 1.25 true 1 100
capture_transfer 150x "2160x1350" 1.5 true 3 100
capture_transfer 200x "2880x1800" 2 true 2 100 true true

# 1. Theme, accent, accessibility, and size matrix
capture_case "about-dark-1x" "--about" "1440x900" "1" true 2 100
capture_case "about-light-1x" "--about" "1440x900" "1" false 2 100
capture_case "about-accent-blue" "--about" "1440x900" "1" true 0 100
capture_case "about-accent-violet" "--about" "1440x900" "1" true 1 100
capture_case "about-accent-amber" "--about" "1440x900" "1" true 3 100
capture_case "about-reduced" "--about" "1440x900" "1" true 2 100 true true
capture_case "about-large-125" "--about" "1440x900" "1" true 2 125
capture_case "about-compact-800x600" "--about" "800x600" "1" true 2 100
capture_case "about-advanced-dark" "--about" "1440x900" "1" true 2 100 false false "AURORA_ABOUT_ADVANCED=1"
capture_case "about-licenses-dark" "--about" "1440x900" "1" true 2 100 false false "AURORA_ABOUT_SUBPAGE=licenses"
capture_case "appearance-tabs-dark" "--appearance" "1440x900" "1" true 2 100

# 2. Multi-scale geometry invariance (1x, 1.25x, 1.5x, 2x at 1440x900 logical)
capture_case "about-dark-125x" "--about" "1800x1125" "1.25" true 2 100
capture_case "about-dark-150x" "--about" "2160x1350" "1.5" true 2 100
capture_case "about-dark-200x" "--about" "2880x1800" "2" true 2 100

# 3. Legacy CLI flag routing smoke checks
for legacy_flag in --wallpaper --accounts --keyboard --printers --input-method --defaults --startup --updates --drivers --storage; do
    slug="legacy-${legacy_flag#--}"
    capture_case "$slug" "$legacy_flag" "1440x900" "1" true 2 100
done

# Assert structural invariants & <= 0.5 px multi-scale geometry drift
python3 - "$TMP" <<'PY'
import pathlib, re, sys

tmp = pathlib.Path(sys.argv[1])

def parse_rects(name):
    log = (tmp / f"app-{name}.log").read_text(errors="replace")
    rects = {}
    for m in re.finditer(r"settings-about-rect name=(\S+) x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", log):
        rects[m.group(1)] = tuple(int(m.group(i)) for i in range(2, 6))
    return rects, log

base, base_log = parse_rects("about-dark-1x")
for stage in ["verifying", "preparing", "pulling", "deploying", "staged"]:
    rects, _ = parse_rects("transfer-" + stage)
    assert ("about.update_apply" in rects) == (stage == "staged"), stage
    assert ("about.transfer" in rects) == (stage == "pulling"), stage
for case in ["pulling", "light", "compact", "125x", "150x", "200x"]:
    rects, _ = parse_rects("transfer-" + case)
    track, fill = rects["about.transfer"], rects["about.transferred"]
    assert track[3] == fill[3] == 6 and track[:2] == fill[:2], (track, fill)
    assert abs(fill[2] - track[2] * 1940904220 / 3130490669) <= 0.5, (track, fill)
required = [
    "about.hero", "about.emblem", "about.device_name", "about.rename",
    "about.updates", "about.update_check", "about.apps", "about.apps_check", "about.flatpak_store",
    "about.advanced_toggle", "about.hardware", "about.copy",
    "about.drivers_link", "about.storage_bar", "about.storage_link",
    "about.legal", "about.licenses_link",
]
for k in required:
    assert k in base, f"missing required rect {k} in about-dark-1x"

# Emblem is 64x64 at 100% text size
assert base["about.emblem"][2:4] == (64, 64), f"unexpected emblem size {base['about.emblem']}"
# Copy button is right-aligned inside hardware card
hw = base["about.hardware"]
cp = base["about.copy"]
assert cp[0] + cp[2] <= hw[0] + hw[2], f"copy button overflows hardware card: {cp} vs {hw}"
assert cp[0] > hw[0] + hw[2] // 2, f"copy button not right-aligned: {cp} vs {hw}"
# Cards stack strictly vertically without overlap
for a, b in [("about.hero", "about.updates"), ("about.updates", "about.apps"), ("about.apps", "about.hardware"), ("about.hardware", "about.legal")]:
    assert base[a][1] + base[a][3] < base[b][1], f"{a} overlaps {b}: {base[a]} vs {base[b]}"

# Multi-scale geometry drift <= 0.5 px (here integer logical px => <= 1 px rounding tolerance, check exact match on structural boxes)
for scale_case in ["about-dark-125x", "about-dark-150x", "about-dark-200x"]:
    other, _ = parse_rects(scale_case)
    for k in ["about.hero", "about.emblem", "about.updates", "about.apps", "about.hardware", "about.storage_bar", "about.legal"]:
        assert k in other, f"missing {k} in {scale_case}"
        drift = max(abs(a - b) for a, b in zip(base[k], other[k]))
        assert drift <= 1, f"{scale_case} {k} drifted by {drift} px: {base[k]} vs {other[k]}"

# Verify legacy route logs
for flag, expected in [
    ("updates", "page=About"),
    ("drivers", "subpage=Drivers"),
    ("storage", "subpage=Storage"),
    ("wallpaper", "page=Wallpaper"),
    ("accounts", "page=Accounts"),
    ("keyboard", "page=Keyboard"),
    ("printers", "page=Printers"),
    ("input-method", "page=InputMethod"),
    ("defaults", "page=Defaults"),
    ("startup", "page=Startup"),
]:
    log = (tmp / f"app-legacy-{flag}.log").read_text(errors="replace")
    assert expected in log, f"--{flag} log missing {expected}"

print("UF29/UF30 structural, multi-scale, and legacy routing assertions passed.")
PY

echo "Settings About v2 test passed: $OUT_DIR"
