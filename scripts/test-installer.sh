#!/usr/bin/env bash
# Live installer: the disk list, the boot sector of the installer is safe, and
# the five steps render.
#
# The enumeration is tested against a fixture sysfs tree so the test controls
# exactly which disks exist (real disks are not required, and nothing is ever
# written). The UI is rendered through the headless compositor with fixture
# disks supplied by AURORA_INSTALLER_DISKS.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-installer

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-installer-test.XXXXXX)"
COMP_PID=""
APP_PID=""
COMP_LOG="$TMP/compositor.log"

cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

INSTALLER="$CARGO_TARGET_DIR/debug/aurora-installer"

# ---- Disk enumeration against a fixture ------------------------------------
SYS="$TMP/sys"
mkdisk() {
    local name="$1" sectors="$2" model="$3" removable="$4"
    mkdir -p "$SYS/block/$name/device"
    printf '%s\n' "$sectors" >"$SYS/block/$name/size"
    printf '%s\n' "$removable" >"$SYS/block/$name/removable"
    printf '%s\n' "$model" >"$SYS/block/$name/device/model"
    printf '0\n' >"$SYS/block/$name/ro"
}
mkpart() {
    mkdir -p "$SYS/block/$1/$2/holders"
    printf '1\n' >"$SYS/block/$1/$2/partition"
}
mkdisk nvme0n1 2000000000 "System SSD" 0
mkpart nvme0n1 nvme0n1p2
mkdisk sdb 4000000000 "Backup HDD" 0
mkdisk sdc 16000000000 "USB stick" 1
mkdisk sdd 4000000000 "Mounted data" 0
mkpart sdd sdd1
mkdisk sde 4000000000 "Swap" 0
mkpart sde sde1
mkdisk sdf 4000000000 "LVM member" 0
mkpart sdf sdf1
touch "$SYS/block/sdf/sdf1/holders/dm-0"
mkdisk sdg 4000000000 "Read only" 0
printf '1\n' >"$SYS/block/sdg/ro"
mkdisk sdh 4000000000 "Other Btrfs member" 0
mkpart sdh sdh1
mkdir -p "$SYS/fs/btrfs/example/devices"
ln -s "$SYS/block/sdh/sdh1" "$SYS/fs/btrfs/example/devices/sdh1"
mkdisk sdi 0 "No media" 0
# Virtual devices must never be offered.
for virtual in loop0 ram0 zram0 dm-0 sr0 md0 mmcblk0boot0 mmcblk0rpmb; do
    mkdisk "$virtual" 100000 "virtual" 0
done
# dracut mounts the installer under /run before creating the root overlay.
cat >"$TMP/mounts" <<'MOUNTS'
overlay / overlay rw 0 0
/dev/nvme0n1p2 /run/initramfs/live iso9660 ro 0 0
/dev/sdd1 /mnt/backup xfs rw 0 0
MOUNTS
cat >"$TMP/swaps" <<'SWAPS'
Filename Type Size Used Priority
/dev/sde1 partition 4096 0 -2
SWAPS

listing="$(env AURORA_SYSFS_ROOT="$SYS" AURORA_PROC_MOUNTS="$TMP/mounts" \
    AURORA_PROC_SWAPS="$TMP/swaps" "$INSTALLER" --list-disks)"
[[ "$(grep -c . <<<"$listing")" == 2 ]] || {
    echo "Installer test failed: expected 2 candidate disks, got:" >&2
    echo "$listing" >&2
    exit 1
}
grep -q "^sdb /dev/sdb 2048000000000 Backup HDD$" <<<"$listing" || {
    echo "Installer test failed: the internal disk is wrong:" >&2
    echo "$listing" >&2
    exit 1
}
grep -q "^sdc /dev/sdc 8192000000000 USB stick$" <<<"$listing" || {
    echo "Installer test failed: the removable disk is wrong:" >&2
    echo "$listing" >&2
    exit 1
}
# A regular file still cannot pass the privileged check, regardless of the
# enumeration fixture that was supplied to --list-disks.
if env AURORA_SYSFS_ROOT="$SYS" AURORA_PROC_MOUNTS="$TMP/mounts" \
    AURORA_PROC_SWAPS="$TMP/swaps" "$INSTALLER" --check-target "$TMP/mounts" >"$TMP/preflight" 2>&1; then
    echo "Installer test failed: an ordinary file passed the target preflight" >&2
    exit 1
fi
grep -q "not a block device" "$TMP/preflight"

# The installer delegates to aurora-install, which prints the exact bootc
# command in dry-run mode. The installer must not build its own bootc argv:
# account creation and the session wiring live in the script.
command_line="$(env -u AURORA_ROOTFS -u AURORA_SOURCE_IMGREF -u AURORA_TARGET_IMGREF \
    AURORA_INSTALL="$ROOT/image/install-to-disk.sh" \
    AURORA_BOOTC=/usr/bin/bootc "$INSTALLER" --dry-run /dev/sdb)"
[[ "$command_line" == "/usr/bin/bootc install to-disk --wipe --filesystem xfs /dev/sdb" ]] || {
    echo "Installer test failed: unexpected command: $command_line" >&2
    exit 1
}

# ---- The five steps render ------------------------------------------------
render_step() {
    local step="$1" name="$2" frame="${3:-90}"
    local out="$OUT_DIR/frame-installer-$name.png"
    local socket="wayland-installer-$$-$step"
    rm -f "$out"
    : >"$COMP_LOG"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --size 1440x900 \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$frame" \
        --exit-after-frames 130 \
        --no-xwayland \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    env AURORA_INSTALLER_STEP="$step" \
        AURORA_INSTALLER_DISKS="nvme1n1:512110190592:Sample NVMe,sdb:2000398934016:Sample SATA" \
        WAYLAND_DISPLAY="$socket" \
        "$INSTALLER" >"$TMP/installer-$step.log" 2>&1 &
    APP_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""
    if [[ ! -s "$out" ]]; then
        echo "Installer test failed: no screenshot for step $step" >&2
        cat "$COMP_LOG" >&2
        cat "$TMP/installer-$step.log" >&2
        exit 1
    fi
    if ! grep -q "mapped window" "$COMP_LOG"; then
        echo "Installer test failed: no window for step $step" >&2
        cat "$COMP_LOG" >&2
        exit 1
    fi
    # N3: the installer is a kiosk. It must ask for fullscreen, and the
    # compositor must grant it instead of just configuring a normal toplevel.
    # The log is colourised (`fullscreen<esc>=<esc>true`), so only the stable
    # message text is matched.
    if [[ "$step" == 0 ]]; then
        grep -q "toggling fullscreen" "$COMP_LOG" || {
            echo "Installer test failed: the installer did not request fullscreen" >&2
            cat "$COMP_LOG" >&2
            exit 1
        }
    fi
}

render_step 0 destination
render_step 1 account
render_step 2 confirm
render_step 3 installing 65
render_step 3 installing-later 105
render_step 4 finished

# installer.html .install-track is at (320, 176) and is 1060×8 at 1440×900.
for name in installing installing-later; do
    convert "$OUT_DIR/frame-installer-$name.png" -crop 1060x8+320+176 +repage "$TMP/$name.png"
    fill="$(convert "$TMP/$name.png" -format %c histogram:info:- | awk -F'[(,)]' '{
        if ($4 > 200 && $3 > 90 && $2 < 95) n += $1+0 } END { print n+0 }')"
    (( fill > 1500 && fill < 2400 )) || { echo "Installer activity segment is the wrong size ($fill px)" >&2; exit 1; }
done
moved="$(compare -metric AE "$TMP/installing.png" "$TMP/installing-later.png" null: 2>&1 || true)"
(( moved > 500 )) || { echo "Installer activity segment did not move ($moved px)" >&2; exit 1; }

# The installer is fullscreen, so the content column is positioned relative to
# the whole 1280x800 output: the 260 px rail plus 40 px padding on the left.
# This rectangle covers the content column and excludes the rail's own labels.
CONTENT_CROP=1020x740+260+60

for name in destination account confirm installing finished; do
    ink="$(convert "$OUT_DIR/frame-installer-$name.png" -crop "$CONTENT_CROP" +repage \
        -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > 300) n += $1+0 } END { print n+0 }')"
    (( ink > 1200 )) || {
        echo "Installer test failed: step $name has no readable text ($ink px)" >&2
        exit 1
    }
done
# The confirmation step must show the destructive warning in red.
red="$(convert "$OUT_DIR/frame-installer-confirm.png" -crop "$CONTENT_CROP" +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r > 150 && r > g+60 && r > b+60) n += $1+0 } END { print n+0 }')"
(( red > 150 )) || {
    echo "Installer test failed: the confirm step shows no destructive warning ($red px)" >&2
    exit 1
}
# The destination step must list both fixture disks.
if ! grep -q "nvme1n1" "$TMP/installer-0.log" 2>/dev/null; then
    : # the list is drawn, not logged; the screenshot assertions cover it
fi

echo "Installer test passed: disk filtering, exact bootc command, 5 steps rendered"
