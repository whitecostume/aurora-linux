#!/usr/bin/env bash
# Check the installed boot wiring and the 1440x900 Plymouth scene.
# Set AURORA_BOOT_CAPTURE to a VM screenshot to verify the native renderer too.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-design.sh

TMP="$(mktemp -d /tmp/aurora-splash-test.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT
STAGING="$TMP/staging"
DEST="$TMP/root"
mkdir -p "$STAGING"

# Use the production installer with placeholders for the unchanged binaries and
# shared libraries.
while read -r path; do
    name="${path##*/}"
    printf '#!/bin/sh\nexit 0\n' >"$STAGING/$name"
    chmod 0755 "$STAGING/$name"
done < <(./image/install-aurora.sh --list | awk '/^  \/usr\/bin\// { print $1 }')
while read -r lib; do
    printf 'placeholder\n' >"$STAGING/$lib"
    chmod 0755 "$STAGING/$lib"
done < <(./image/install-aurora.sh --list-libraries)
./image/install-aurora.sh --from "$STAGING" --destdir "$DEST" >/dev/null

THEME="$DEST/usr/share/plymouth/themes/aurora"
grep -qx 'Theme=aurora' "$DEST/etc/plymouth/plymouthd.conf"
grep -qx 'ShowDelay=0' "$DEST/etc/plymouth/plymouthd.conf"
grep -qx 'ExecStart=-/usr/bin/plymouth quit --retain-splash' \
    "$DEST/usr/lib/systemd/system/plymouth-quit.service.d/aurora.conf"
for unit in aurora-session@ aurora-login@ aurora-installer; do
    grep -q '^After=.* plymouth-quit\.service' "$DEST/usr/lib/systemd/system/$unit.service"
    grep -qx 'StandardOutput=journal' "$DEST/usr/lib/systemd/system/$unit.service"
    grep -qx 'StandardError=journal' "$DEST/usr/lib/systemd/system/$unit.service"
done
grep -qx 'set timeout_style=hidden' \
    "$DEST/usr/lib/bootupd/grub2-static/configs.d/13_aurora_hidden_menu.cfg"
grep -qx 'set timeout_style=hidden' scripts/build-live-iso.sh
grep -q 'AURORA_LIVE_SERIAL_CONSOLE:-0' scripts/build-live-iso.sh
if grep -qE '^ *linux .*console=ttyS0' scripts/build-live-iso.sh; then
    echo "Live ISO unexpectedly pins the serial console" >&2
    exit 1
fi

for arg in rhgb quiet splash plymouth.ignore-serial-consoles loglevel=3 \
    rd.systemd.show_status=false systemd.show_status=false \
    vt.global_cursor_default=0; do
    grep -Fq "\"$arg\"" image/Containerfile
    for script in scripts/build-iso.sh scripts/build-live-iso.sh \
        scripts/build-virtualbox.sh; do
        grep -Fq " $arg\"" "$script" || grep -Fq " $arg " "$script" \
            || grep -Fq "\"$arg " "$script"
    done
done

reference=""
if delivery="$(design_dir)"; then
    reference="$delivery/screens/boot.png"
fi
python3 - "$THEME" "$TMP" "$reference" "${AURORA_BOOT_CAPTURE:-}" <<'PY'
import configparser
from pathlib import Path
import re
import subprocess
import sys

theme, scratch = map(Path, sys.argv[1:3])
reference, native_frame = sys.argv[3:5]
config = configparser.ConfigParser()
config.read(theme / "aurora.plymouth")
assert config["Plymouth Theme"]["ModuleName"] == "two-step"
style = config["two-step"]
assert style["ImageDir"] == "/usr/share/plymouth/themes/aurora"
assert style.getboolean("ScaleBackgroundImage")
assert config["boot-up"].getboolean("UseProgressBar")
assert config["boot-up"].getboolean("SuppressMessages")
assert not config["boot-up"].getboolean("UseEndAnimation")

def identify(filename):
    width, height, channels = subprocess.check_output(
        ["identify", "-format", "%w %h %[channels]", theme / filename], text=True
    ).split()
    return int(width), int(height), channels

width, height = 1440, 900
brand_width, brand_height, channels = identify("watermark.png")
assert (brand_width, brand_height) == (160, 136) and channels.endswith("a")
assert identify("background.png")[:2] == (2560, 1600)
brand_x = int((width - brand_width) * style.getfloat("WatermarkHorizontalAlignment"))
brand_y = int((height - brand_height) * style.getfloat("WatermarkVerticalAlignment"))
bar_width = style.getint("ProgressBarWidth")
bar_height = style.getint("ProgressBarHeight")
bar_x = int((width - bar_width) * style.getfloat("ProgressBarHorizontalAlignment"))
bar_y = int((height - bar_height) * style.getfloat("ProgressBarVerticalAlignment"))
assert (brand_x, brand_y) == (640, 382)
assert (bar_x, bar_y, bar_width, bar_height) == (660, 574, 120, 3)
track = "#" + style["ProgressBarBackgroundColor"][2:]
fill = "#" + style["ProgressBarForegroundColor"][2:]
assert (track.upper(), fill.upper()) == ("#334155", "#7FF0BE")

# Use Plymouth's anchor calculations and the design baseline's 40% progress.
scene = scratch / "boot.png"
subprocess.run(
    [
        "convert", theme / "background.png", "-filter", "triangle", "-resize", "1440x900!",
        theme / "watermark.png", "-geometry", f"+{brand_x}+{brand_y}", "-composite",
        "-fill", track, "-draw",
        f"rectangle {bar_x},{bar_y} {bar_x + bar_width - 1},{bar_y + bar_height - 1}",
        "-fill", fill, "-draw",
        f"rectangle {bar_x},{bar_y} {bar_x + bar_width * 2 // 5 - 1},{bar_y + bar_height - 1}",
        scene,
    ],
    check=True,
)
def check_similarity(actual, expected, tolerance):
    result = subprocess.run(
        ["compare", "-metric", "RMSE", expected, actual, "null:"],
        text=True, capture_output=True,
    )
    assert result.returncode in (0, 1), result.stderr
    error = re.search(r"\(([0-9.e+-]+)\)", result.stderr)
    assert error and float(error[1]) < tolerance, result.stderr

if reference:
    # The browser and ImageMagick use different wallpaper resamplers.
    check_similarity(scene, reference, 0.004)

if native_frame:
    native_frame = str(Path(native_frame).resolve())
    assert identify(native_frame)[:2] == (width, height)
    bar_geometry = f"{bar_width}x{bar_height}+{bar_x}+{bar_y}"
    pixels = subprocess.check_output([
        "convert", native_frame, "-crop", bar_geometry, "-depth", "8", "rgb:-",
    ])
    track_pixel, fill_pixel = (bytes.fromhex(color[1:]) for color in (track, fill))
    row = [pixels[i:i + 3] for i in range(0, bar_width * 3, 3)]
    fill_width = row.count(fill_pixel)
    assert row == [fill_pixel] * fill_width + [track_pixel] * (bar_width - fill_width)
    assert pixels == b"".join(row) * bar_height

    # Compare at the captured progress so elapsed boot time has no effect.
    geometry = f"{brand_width}x{brand_height}+{brand_x}+{brand_y}"
    check_similarity(f"{native_frame}[{geometry}]", f"{scene}[{geometry}]", 0.01)
    adjusted = scratch / "native-progress.png"
    subprocess.run([
        "convert", scene, native_frame + f"[{bar_geometry}]", "+repage",
        "-geometry", f"+{bar_x}+{bar_y}", "-composite", adjusted,
    ], check=True)
    check_similarity(native_frame, adjusted, 0.01)
PY

echo "Boot splash test passed: 1440x900 scene, quiet boot and DRM handoff"
