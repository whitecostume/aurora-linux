#!/usr/bin/env bash
# Exercise the disk install script with a block-node fixture and fake bootc,
# mount and labeling commands. No real block device is read or written.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if (( EUID != 0 )); then
    exec sudo -n -- bash "$0" "$@"
fi
INSTALL_TEST="$(mktemp -d /tmp/aurora-installer-finalize.XXXXXX)"
trap 'rm -rf -- "$INSTALL_TEST"' EXIT
export INSTALL_TEST
export AURORA_BOOTC="$INSTALL_TEST/bin/bootc"
export PATH="$INSTALL_TEST/bin:$PATH"
unset AURORA_SOURCE_IMGREF AURORA_TARGET_IMGREF
mkdir -p "$INSTALL_TEST/bin" "$INSTALL_TEST/mounts"
if "$ROOT/image/install-to-disk.sh" --root "$INSTALL_TEST/dry-root" --dry-run \
    >"$INSTALL_TEST/log" 2>&1; then
    echo "The installer accepted a directory target for a bootc dry run" >&2
    exit 1
fi
grep -q -- '--dry-run requires --target' "$INSTALL_TEST/log"
[[ ! -e "$INSTALL_TEST/dry-root" ]]
mknod "$INSTALL_TEST/disk" b 240 250
printf '{"theme":"dark"}\n' >"$INSTALL_TEST/plan.json"
export AURORA_ROOTFS=btrfs

cat >"$INSTALL_TEST/bin/fixture-command" <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
case "${0##*/}" in
aurora-installer)
    if [[ "$SCENARIO" == reserved ]]; then
        [[ "$*" == "--check-target $INSTALL_TEST/disk 9 reserved" ]]
    else
        [[ "$*" == "--check-target $INSTALL_TEST/disk 9" ]]
    fi
    [[ "$SCENARIO" != swapped-disk ]] || { echo "selected disk changed" >&2; exit 1; }
    printf '%s\n' "$INSTALL_TEST/disk"
    ;;
bootc)
    base="install to-disk --wipe --filesystem $AURORA_ROOTFS"
    if [[ "$SCENARIO" == reserved ]]; then
        base+=" --root-size 32G"
    fi
    [[ "$*" == "$base $INSTALL_TEST/disk" ]]
    touch "$INSTALL_TEST/bootc-called"
    ;;
lsblk)
    [[ "$*" == "-rno PATH,TYPE,FSTYPE,PARTTYPE $INSTALL_TEST/disk" ]]
    printf '%s part %s 4f68bce3-e8cd-4db1-96e7-fbcaf984b709\n' "$INSTALL_TEST/root" "$AURORA_ROOTFS"
    if [[ "$SCENARIO" == duplicate-root ]]; then
        printf '%s part btrfs 4f68bce3-e8cd-4db1-96e7-fbcaf984b709\n' "$INSTALL_TEST/other"
    fi
    ;;
mktemp)
    [[ "$*" == '-d /run/aurora-target.XXXXXX' ]]
    command -p mktemp -d "$INSTALL_TEST/mounts/target.XXXXXX"
    ;;
mount)
    case "$*" in
    "-o subvol=root $INSTALL_TEST/root "*)
        [[ "$AURORA_ROOTFS" == btrfs ]] || exit 1
        target="$4"
        ;;
    "$INSTALL_TEST/root "*)
        [[ "$AURORA_ROOTFS" == xfs ]] || exit 1
        target="$2"
        ;;
    '-o remount,rw '*) [[ -f "$3/.mock-mount" ]]; exit;;
    '--bind '*) rmdir "$3"; ln -s "$2" "$3"; exit;;
    *) echo "unexpected root mount: $*" >&2; exit 1;;
    esac
    [[ "$target" == "$INSTALL_TEST/mounts/target."* ]]
    deployment="$target/ostree/deploy/aurora/deploy/first.0"
    mkdir -p "$deployment/etc/selinux/targeted/contexts/files" "$deployment/var" \
        "$target/ostree/deploy/aurora/var"
    touch "$deployment/etc/passwd" "$deployment/etc/selinux/targeted/contexts/files/file_contexts" \
        "$target/.mock-mount"
    ;;
mountpoint)
    [[ "$1" == -q ]]
    [[ -L "$2" || -f "$2/.mock-mount" ]]
    ;;
umount)
    [[ "$1" == "$INSTALL_TEST/mounts/target."* ]]
    if [[ -L "$1" ]]; then
        rm "$1"
    else
        find "$1" -mindepth 1 -delete
    fi
    ;;
setfiles)
    [[ "$#" == 5 && "$1" == -r ]]
    [[ "$3" == "$2/etc/selinux/targeted/contexts/files/file_contexts" ]]
    [[ "$4" == "$2/etc" && "$5" == "$2/var/lib/aurora" ]]
    [[ "$(cat "$4/hostname")" == aurora-recovery-test ]]
    cmp "$5/install-plan.json" "$INSTALL_TEST/plan.json"
    grow="$4/systemd/system/bootc-generic-growpart.service"
    if [[ "$SCENARIO" == reserved ]]; then
        [[ "$(readlink "$grow")" == /dev/null ]]
    else
        [[ ! -L "$grow" ]]
    fi
    touch "$INSTALL_TEST/setfiles-called"
    [[ "$SCENARIO" != label-failure ]]
    ;;
*) exit 1;;
esac
MOCK
chmod +x "$INSTALL_TEST/bin/fixture-command"
for cmd in aurora-installer bootc lsblk mktemp mount mountpoint umount setfiles; do
    ln -s fixture-command "$INSTALL_TEST/bin/$cmd"
done

install=("$ROOT/image/install-to-disk.sh" --target "$INSTALL_TEST/disk" --disk-sequence 9
    --hostname aurora-recovery-test --first-boot-plan "$INSTALL_TEST/plan.json")
printf 'fixture-password' >"$INSTALL_TEST/password"
chmod 0600 "$INSTALL_TEST/password"
if SCENARIO=success "${install[@]}" --account 'Invalid User' \
    --password-file "$INSTALL_TEST/password" >"$INSTALL_TEST/log" 2>&1; then
    echo "The installer did not reject an invalid account before writing the disk" >&2
    exit 1
fi
grep -q 'invalid account name' "$INSTALL_TEST/log"
[[ ! -e "$INSTALL_TEST/bootc-called" ]]

if SCENARIO=swapped-disk "${install[@]}" >"$INSTALL_TEST/log" 2>&1; then
    echo "The installer accepted a changed disk" >&2
    exit 1
fi
grep -q 'selected disk changed' "$INSTALL_TEST/log"
[[ ! -e "$INSTALL_TEST/bootc-called" ]]

if SCENARIO=duplicate-root "${install[@]}" >"$INSTALL_TEST/log" 2>&1; then
    echo "The installer accepted an ambiguous root partition" >&2
    exit 1
fi
grep -q 'found 2' "$INSTALL_TEST/log"
[[ ! -e "$INSTALL_TEST/setfiles-called" ]]

if SCENARIO=label-failure "${install[@]}" >"$INSTALL_TEST/log" 2>&1; then
    echo "The installer reported success after SELinux labeling failed" >&2
    exit 1
fi
[[ -e "$INSTALL_TEST/setfiles-called" && -z "$(ls -A "$INSTALL_TEST/mounts")" ]]
rm "$INSTALL_TEST/setfiles-called"

SCENARIO=success "${install[@]}"
[[ -e "$INSTALL_TEST/setfiles-called" && -z "$(ls -A "$INSTALL_TEST/mounts")" ]]
rm "$INSTALL_TEST/setfiles-called"

SCENARIO=success AURORA_ROOTFS=xfs "${install[@]}"
[[ -e "$INSTALL_TEST/setfiles-called" && -z "$(ls -A "$INSTALL_TEST/mounts")" ]]
rm "$INSTALL_TEST/setfiles-called"
SCENARIO=reserved AURORA_ROOTFS=xfs "${install[@]}" --partition-layout reserved
[[ -e "$INSTALL_TEST/setfiles-called" && -z "$(ls -A "$INSTALL_TEST/mounts")" ]]
echo "Installer finalization passed: replaced disk blocked, unique root required, XFS and Btrfs located, reserved space delegated, labels checked"
