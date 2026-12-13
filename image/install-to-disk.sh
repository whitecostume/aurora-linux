#!/usr/bin/env bash
# Install Aurora onto a disk.
#
# This is the bootc install path: the running image is deployed onto a target
# block device, the installer's chosen account is created in the target's
# /etc, and the Aurora login screen is enabled. The setup wizard runs after
# the new user logs in.
#
#   install-to-disk.sh --target /dev/nvme0n1 --hostname aurora \
#       --account alice --password-file /run/aurora-password
#   install-to-disk.sh --root /tmp/root --hostname aurora --account alice \
#       --password-file /run/aurora-password
#
# The `--root` mode writes the same files into a directory instead of a disk.
# That is how the integration test checks the layout and the first-boot
# handoff without destroying hardware; `--target` additionally requires bootc
# and a real seat. Account creation uses `useradd --root`, so both modes need
# root when `--account` is given.
#
# Deliberately not included: partitioning. bootc's `install to-disk` owns the
# partition layout (GPT, ESP, /boot, the root filesystem), and duplicating it
# here would create a second, divergent implementation.
set -euo pipefail

TARGET=""
DISK_SEQUENCE=""
PARTITION_LAYOUT="full"
ROOT=""
HOSTNAME_VALUE=""
ACCOUNT=""
PASSWORD_FILE=""
DRY_RUN=0
FIRST_BOOT_PLAN=""
BOOTC="${AURORA_BOOTC:-bootc}"
# The live medium boots from a read-only root, so bootc needs the image payload
# and the target reference explicitly. A bare `bootc install to-disk` on a
# blank disk also needs a filesystem; the Containerfile/bib path provided it
# through bib, the live installer provides it here.
ROOTFS="${AURORA_ROOTFS:-xfs}"
SOURCE_IMGREF="${AURORA_SOURCE_IMGREF:-}"
TARGET_IMGREF="${AURORA_TARGET_IMGREF:-}"

usage() {
    sed -n '2,24p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

while (( $# > 0 )); do
    case "$1" in
    --target)
        TARGET="${2:?--target needs a device}"
        shift 2
        ;;
    --disk-sequence)
        DISK_SEQUENCE="${2:?--disk-sequence needs a value}"
        shift 2
        ;;
    --partition-layout)
        PARTITION_LAYOUT="${2:?--partition-layout needs full or reserved}"
        shift 2
        ;;
    --root)
        ROOT="${2:?--root needs a directory}"
        shift 2
        ;;
    --hostname)
        HOSTNAME_VALUE="${2:?--hostname needs a value}"
        shift 2
        ;;
    --account)
        ACCOUNT="${2:?--account needs a username}"
        shift 2
        ;;
    --password-file)
        PASSWORD_FILE="${2:?--password-file needs a file}"
        shift 2
        ;;
    --first-boot-plan)
        FIRST_BOOT_PLAN="${2:?--first-boot-plan needs a file}"
        shift 2
        ;;
    --dry-run)
        DRY_RUN=1
        shift
        ;;
    -h | --help)
        usage
        exit 0
        ;;
    *)
        echo "unknown argument: $1" >&2
        usage >&2
        exit 2
        ;;
    esac
done

if [[ -z "$TARGET" && -z "$ROOT" ]]; then
    echo "one of --target or --root is required" >&2
    exit 2
fi
if [[ -n "$TARGET" && -n "$ROOT" ]]; then
    echo "--target and --root are mutually exclusive" >&2
    exit 2
fi
if [[ -n "$ROOT" && -n "$DISK_SEQUENCE" ]]; then
    echo "--disk-sequence requires --target" >&2
    exit 2
fi
if [[ -n "$ROOT" && "$DRY_RUN" == 1 ]]; then
    echo "--dry-run requires --target" >&2
    exit 2
fi
BOOTC_ARGS=(install to-disk --wipe --filesystem "$ROOTFS")
case "$PARTITION_LAYOUT" in
    full) ;;
    reserved)
        if [[ -z "$TARGET" || "$ROOTFS" != xfs ]]; then
            echo "reserved layout requires a disk target and XFS" >&2
            exit 2
        fi
        BOOTC_ARGS+=(--root-size 32G)
        ;;
    *) echo "unknown partition layout: $PARTITION_LAYOUT" >&2; exit 2 ;;
esac
if [[ -n "$SOURCE_IMGREF" ]]; then
    BOOTC_ARGS+=(--source-imgref "$SOURCE_IMGREF")
fi
if [[ -n "$TARGET_IMGREF" ]]; then
    BOOTC_ARGS+=(--target-imgref "$TARGET_IMGREF")
fi

valid_hostname() {
    local value="$1"
    [[ ${#value} -ge 1 && ${#value} -le 63 ]] || return 1
    [[ "$value" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?$ ]]
}

valid_account() {
    local value="$1"
    [[ "$value" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || return 1
    # useradd would accept these, but they either already exist or are
    # reserved by the base system.
    case "$value" in
    root | daemon | bin | sys | sync | nobody | systemd-*) return 1 ;;
    esac
}

valid_password() {
    local value="$1"
    [[ ${#value} -ge 8 && ${#value} -le 128 ]] || return 1
    # chpasswd/useradd take user:password records; a colon or newline would
    # corrupt the record. Control characters make no sense in a password.
    [[ "$value" != *:* && "$value" != *$'\n'* && "$value" != *$'\r'* ]]
}

if [[ -n "$HOSTNAME_VALUE" ]] && ! valid_hostname "$HOSTNAME_VALUE"; then
    echo "invalid hostname: $HOSTNAME_VALUE" >&2
    exit 1
fi
if [[ -n "$ACCOUNT" ]] && ! valid_account "$ACCOUNT"; then
    echo "invalid account name: $ACCOUNT" >&2
    exit 1
fi
if [[ -n "$FIRST_BOOT_PLAN" && ! -f "$FIRST_BOOT_PLAN" ]]; then
    echo "first-boot plan does not exist: $FIRST_BOOT_PLAN" >&2
    exit 1
fi

PASSWORD=""
if [[ -n "$ACCOUNT" ]]; then
    if [[ -z "$PASSWORD_FILE" ]]; then
        echo "--account needs --password-file" >&2
        exit 1
    fi
    if [[ ! -f "$PASSWORD_FILE" ]]; then
        echo "password file does not exist: $PASSWORD_FILE" >&2
        exit 1
    fi
    # The password must not be readable by other users on the live medium.
    mode="$(stat -c '%a' "$PASSWORD_FILE")"
    if [[ "$mode" != "600" && "$mode" != "400" ]]; then
        echo "password file must be mode 0600 or 0400 (is $mode): $PASSWORD_FILE" >&2
        exit 1
    fi
    PASSWORD="$(cat "$PASSWORD_FILE")"
    if ! valid_password "$PASSWORD"; then
        echo "password must be 8-128 characters with no ':' or newline" >&2
        exit 1
    fi
elif [[ -n "$PASSWORD_FILE" ]]; then
    echo "--password-file is only valid with --account" >&2
    exit 1
fi

# Create the initial account and enable the login screen in the installed
# root. The installer is only used by the live medium.
create_account() {
    local root="$1"
    local group hash
    if [[ ! -f "$root/etc/passwd" || ! -f "$root/etc/shadow" || ! -f "$root/etc/group" ]]; then
        echo "the target root has no /etc/passwd, /etc/shadow or /etc/group: $root" >&2
        return 1
    fi
    if grep -q "^${ACCOUNT}:" "$root/etc/passwd"; then
        echo "account already exists in $root: $ACCOUNT" >&2
        return 1
    fi
    command -v useradd >/dev/null 2>&1 || {
        echo "useradd is not installed" >&2
        return 1
    }
    command -v openssl >/dev/null 2>&1 || {
        echo "openssl is not installed (needed to hash the password)" >&2
        return 1
    }
    hash="$(printf '%s' "$PASSWORD" | openssl passwd -6 -stdin)"
    if [[ -z "$hash" ]]; then
        echo "failed to hash the account password" >&2
        return 1
    fi

    # The first user can administer the installation. logind grants device
    # access to the active session. Persistent input and seat group access
    # would also let a background account read input during another login.
    local group_args=()
    if grep -q '^wheel:' "$root/etc/group"; then
        group_args=(--groups wheel)
    fi

    # Create the home explicitly, in the persistent /var the caller passes in.
    # `useradd --root --create-home` did not create it on a bootc deployment:
    # the passwd home is /var/home/<user>, and the deployment's /var is a mount
    # point placeholder, so the directory never reached the stateroot. Resolve
    # the uid/gid numerically because the account exists only in the target's
    # /etc, not in the live NSS.
    useradd --root "$root" --no-create-home --shell /bin/bash -U \
        --password "$hash" "${group_args[@]}" "$ACCOUNT"

    # Where the home directory lives. A bootc deployment exposes /home as a
    # symlink to /var/home, so the directory must be created inside the
    # stateroot's /var. Any other root (a --root fixture, a non-bootc layout)
    # keeps /home at the root itself; writing to an unlinked $root/var/home
    # there would leave the account without a home.
    local home_var="${2:-}"
    if [[ -z "$home_var" ]]; then
        if [[ -L "$root/home" ]]; then
            home_var="$root/var"
        else
            home_var="$root"
        fi
    fi
    local uid gid
    uid="$(awk -F: -v user="$ACCOUNT" '$1 == user { print $3 }' "$root/etc/passwd")"
    gid="$(awk -F: -v user="$ACCOUNT" '$1 == user { print $4 }' "$root/etc/passwd")"
    if [[ -z "$uid" || -z "$gid" ]]; then
        echo "cannot read the uid/gid of $ACCOUNT from $root/etc/passwd" >&2
        return 1
    fi
    local home_dir="$home_var/home/$ACCOUNT"
    install -d -m 0700 -o "$uid" -g "$gid" "$home_dir"
    if [[ -d "$root/etc/skel" ]]; then
        cp -a "$root/etc/skel/." "$home_dir/"
        # Copying skel/. also replaces the destination directory's mode.
        # Fedora's skeleton is public, but the new user's home is private.
        chmod 0700 "$home_dir"
        chown -R "$uid:$gid" "$home_dir"
    fi
    echo "created home directory $home_dir"

    install -d "$root/etc/systemd/system/graphical.target.wants"
    # Remove an installer link left by a live-image customization and mask the
    # unit, so the installed system cannot boot back into the installer.
    rm -f "$root/etc/systemd/system/graphical.target.wants/aurora-installer.service"
    ln -sfn /dev/null "$root/etc/systemd/system/aurora-installer.service"
    local login_unit=/usr/lib/systemd/system/aurora-login@.service
    ln -sfn "$login_unit" \
        "$root/etc/systemd/system/graphical.target.wants/aurora-login@tty1.service"
    # logind starts the corresponding autovt unit when a spare VT becomes
    # active. Keep tty6 available for recovery through the default getty.
    local vt
    for vt in 2 3 4 5; do
        ln -sfn "$login_unit" "$root/etc/systemd/system/autovt@tty$vt.service"
    done
    echo "created account $ACCOUNT and enabled the Aurora login screen"
}

# bootc uses the Discoverable Partitions Specification root GUID on both
# architectures it supports. We mount the root after install to create the
# account; live /var is not part of the deployed image.
find_root_partition() {
    local disk="$1" path type fstype parttype listing
    local -a candidates=()
    listing="$(lsblk -rno PATH,TYPE,FSTYPE,PARTTYPE "$disk")" || return 1
    while read -r path type fstype parttype; do
        [[ "$type" == "part" ]] || continue
        case "${fstype,,}" in
        btrfs | xfs | ext4) ;;
        *) continue ;;
        esac
        case "${parttype,,}" in
        4f68bce3-e8cd-4db1-96e7-fbcaf984b709 | b921b045-1df0-41c3-af44-4c6f280d3fae)
            candidates+=("$path")
            ;;
        esac
    done <<<"$listing"
    if (( ${#candidates[@]} != 1 )); then
        echo "expected one bootc root partition on $disk; found ${#candidates[@]}" >&2
        return 1
    fi
    printf '%s\n' "${candidates[0]}"
}

TARGET_ROOT=""
TARGET_VAR=""
TARGET_BIND=""

locate_target_root() {
    local mnt="$1" deploy deployment_count=0
    TARGET_ROOT=""
    TARGET_VAR=""
    if [[ -f "$mnt/etc/passwd" ]]; then
        TARGET_ROOT="$mnt"
        TARGET_VAR="$mnt/var"
        return 0
    fi
    for deploy in "$mnt"/ostree/deploy/*/deploy/*.0; do
        [[ -f "$deploy/etc/passwd" ]] || continue
        TARGET_ROOT="$deploy"
        TARGET_VAR="${deploy%/deploy/*}/var"
        (( deployment_count += 1 ))
    done
    (( deployment_count == 1 )) && [[ -d "$TARGET_VAR" ]]
}

# The deployment's var/ is a mount point. Bind the stateroot's persistent
# /var onto it so account files and SELinux contexts resolve as they do at boot.
mount_target_root() {
    local part="$1" mnt="$2"
    if ! { mount -o subvol=root "$part" "$mnt" 2>/dev/null && locate_target_root "$mnt"; }; then
        if mountpoint -q "$mnt"; then
            umount "$mnt" || return 1
        fi
        mount "$part" "$mnt" || return 1
        locate_target_root "$mnt" || return 1
    fi
    # bootc finalizes the target read-only, including the Btrfs root subvolume.
    mount -o remount,rw "$mnt" || return 1
    if [[ "$TARGET_ROOT" != "$mnt" ]]; then
        mount --bind "$TARGET_VAR" "$TARGET_ROOT/var" || return 1
        TARGET_BIND="$TARGET_ROOT/var"
    fi
}

# Apply the target's SELinux policy to the files the installer created.
#
# The live environment runs SELinux in permissive mode, not disabled: the
# security.selinux xattr handler only exists when SELinux initialized, so a
# `selinux=0` live boot cannot label the target at all. useradd and `install`
# still run outside the policy's transitions, so setfiles matches the touched
# trees against the target's own file_contexts. The deployment root itself is
# immutable, so only /etc and the persistent /var subtrees are passed.
# Failures are loud: an unlabeled /etc/passwd makes dbus-broker unable to read
# NSS, which takes down the system bus and every service behind it.
label_target() {
    local root="$1" setfiles label_path
    local contexts="$root/etc/selinux/targeted/contexts/files/file_contexts"
    local -a labels=("$root/etc")
    setfiles="$(command -v setfiles 2>/dev/null || true)"
    [[ -n "$setfiles" ]] || setfiles=/usr/sbin/setfiles
    if [[ ! -x "$setfiles" || ! -f "$contexts" ]]; then
        echo "setfiles or the target SELinux file_contexts is missing" >&2
        return 1
    fi
    for label_path in "$root/var/home" "$root/var/lib/aurora"; do
        if [[ -e "$label_path" ]]; then
            labels+=("$label_path")
        fi
    done
    "$setfiles" -r "$root" "$contexts" "${labels[@]}"
}

MOUNT_POINT=""
cleanup() {
    if [[ -n "$TARGET_BIND" ]] && mountpoint -q "$TARGET_BIND"; then
        umount "$TARGET_BIND" 2>/dev/null || true
    fi
    if [[ -n "$MOUNT_POINT" ]] && mountpoint -q "$MOUNT_POINT"; then
        umount "$MOUNT_POINT" 2>/dev/null || true
    fi
    [[ -n "$MOUNT_POINT" ]] && rmdir "$MOUNT_POINT" 2>/dev/null || true
    return 0
}
trap cleanup EXIT

# ---- directory install -----------------------------------------------------
if [[ -n "$ROOT" ]]; then
    mkdir -p "$ROOT/etc" "$ROOT/var/lib/aurora"
    if [[ -n "$HOSTNAME_VALUE" ]]; then
        printf '%s\n' "$HOSTNAME_VALUE" >"$ROOT/etc/hostname"
        echo "wrote $ROOT/etc/hostname"
    fi
    # The wizard's plan, when the installer already knows the answers. It is
    # read on first boot so the wizard opens on the last step.
    if [[ -n "$FIRST_BOOT_PLAN" ]]; then
        install -m 0644 "$FIRST_BOOT_PLAN" "$ROOT/var/lib/aurora/install-plan.json"
        echo "staged the first-boot plan"
    fi
    if [[ -n "$ACCOUNT" ]]; then
        if [[ "$(id -u)" != "0" ]]; then
            echo "--account needs root: useradd writes the target's /etc" >&2
            exit 1
        fi
        create_account "$ROOT"
    fi
    # Mark that setup is still required. The marker lives in the user's home,
    # which does not exist yet, so the session launcher sees it missing and
    # starts the wizard.
    rm -f "$ROOT/var/lib/aurora/firstrun.json"
    echo "first boot will run the setup wizard"
    echo "installed into $ROOT (dry run layout)"
    exit 0
fi

# ---- disk install ----------------------------------------------------------
# `--dry-run` is a pure command printer: it must work on a machine with no
# disks and no bootc (the installer's test runs exactly this way).
if [[ "$DRY_RUN" == 1 ]]; then
    echo "$BOOTC ${BOOTC_ARGS[*]} $TARGET"
    exit 0
fi
if [[ ! -b "$TARGET" ]]; then
    echo "not a block device: $TARGET" >&2
    exit 1
fi
if [[ "$(id -u)" != "0" ]]; then
    echo "installing to $TARGET needs root" >&2
    exit 1
fi
if ! command -v "$BOOTC" >/dev/null 2>&1; then
    echo "$BOOTC is not installed; this script only works from a bootc image" >&2
    exit 1
fi
# Run the same safety check as the disk list immediately before --wipe. The
# graph and the disk identity can change while the confirmation page is open.
check_target=(--check-target "$TARGET")
if [[ "$PARTITION_LAYOUT" == reserved ]]; then
    check_target+=("${DISK_SEQUENCE:--}" reserved)
elif [[ -n "$DISK_SEQUENCE" ]]; then
    check_target+=("$DISK_SEQUENCE")
fi
TARGET="$(aurora-installer "${check_target[@]}")"

echo "installing the running image onto $TARGET"
echo 'aurora-install-stage: image'
# `--wipe` is required because bootc refuses to touch a disk that already has
# other filesystems. It is why this script asks for --target explicitly.
"$BOOTC" "${BOOTC_ARGS[@]}" "$TARGET"

echo 'aurora-install-stage: finalize'
if [[ "$PARTITION_LAYOUT" == reserved || -n "$ACCOUNT" || -n "$FIRST_BOOT_PLAN" || -n "$HOSTNAME_VALUE" ]]; then
    ROOT_PARTITION="$(find_root_partition "$TARGET")"
    MOUNT_POINT="$(mktemp -d /run/aurora-target.XXXXXX)"
    if ! mount_target_root "$ROOT_PARTITION" "$MOUNT_POINT"; then
        echo "could not find the installed root on $ROOT_PARTITION; run lsblk and report the layout" >&2
        exit 1
    fi
    if [[ "$PARTITION_LAYOUT" == reserved ]]; then
        # Fedora bootc grows VM roots on boot, consuming the free space
        # explicitly requested in the installer. Keep the mask across updates.
        install -d -m 0755 "$TARGET_ROOT/etc/systemd/system"
        ln -sfnT /dev/null "$TARGET_ROOT/etc/systemd/system/bootc-generic-growpart.service"
    fi
    if [[ -n "$HOSTNAME_VALUE" ]]; then
        printf '%s\n' "$HOSTNAME_VALUE" >"$TARGET_ROOT/etc/hostname"
    fi
    if [[ -n "$FIRST_BOOT_PLAN" ]]; then
        install -D -m 0644 "$FIRST_BOOT_PLAN" "$TARGET_VAR/lib/aurora/install-plan.json"
    fi
    if [[ -n "$ACCOUNT" ]]; then
        # /home is a symlink to var/home in the deployment; create the parent
        # in the stateroot var before useradd follows it.
        install -d -m 0755 "$TARGET_VAR/home"
        create_account "$TARGET_ROOT" "$TARGET_VAR"
    fi
    label_target "$TARGET_ROOT"
    if [[ -n "$TARGET_BIND" ]] && mountpoint -q "$TARGET_BIND"; then
        umount "$TARGET_BIND"
        TARGET_BIND=""
    fi
    umount "$MOUNT_POINT"
    rmdir "$MOUNT_POINT" 2>/dev/null || true
    MOUNT_POINT=""
fi

if [[ -n "$HOSTNAME_VALUE" ]]; then
    echo "wrote the hostname to the target"
fi
echo "install finished; remove the installer media and boot from $TARGET"
