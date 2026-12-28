#!/usr/bin/env bash
# Install Aurora's components into an image root.
#
# This is the single source of truth for where Aurora's files live. The
# Containerfile runs it at build time, and `just image-check` runs it against a
# temporary directory on the host, so the layout is verified without a
# container runtime.
#
#   install-aurora.sh --from <built-binaries-dir> --destdir <root> [--cosign-key <file>]
#   install-aurora.sh --list
#   install-aurora.sh --list-binaries   (Cargo targets only)
#   install-aurora.sh --list-libraries  (shared libraries staged alongside binaries)
#
# Every Aurora executable is installed as `/usr/bin/<name>`, resources keep
# their `resources/` subdirectory under `/usr/share/aurora/`, and the systemd,
# D-Bus and polkit files land where those systems look for them. `/usr` is
# read-only at runtime, so everything that can be regenerated at boot (the
# machine-id, the update status file) is created by units, not here.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(dirname "$HERE")"

FROM=""
DESTDIR=""
COSIGN_KEY=""
LIST_ONLY=0

usage() {
    sed -n '2,15p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

while (( $# > 0 )); do
    case "$1" in
    --from)
        FROM="${2:?--from needs a directory}"
        shift 2
        ;;
    --destdir)
        DESTDIR="${2:?--destdir needs a directory}"
        shift 2
        ;;
    --cosign-key)
        COSIGN_KEY="${2:?--cosign-key needs a file}"
        shift 2
        ;;
    --list-binaries)
        LIST_ONLY=2
        shift
        ;;
    --list-libraries)
        LIST_ONLY=3
        shift
        ;;
    --list)
        LIST_ONLY=1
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

# Every binary the desktop session starts. The compositor must be first: the
# shell and lock clients resolve their siblings relative to it.
BINARIES=(
    aurora-comp
    aurora-shell
    aurora-settings
    aurora-files
    aurora-term
    aurora-lock
    aurora-notify
    aurora-ime
    aurora-ime-panel
    aurora-picker
    aurora-portal
    aurora-screencast
    aurora-appd
    aurora-accountsd
    aurora-updated
    aurora-update
    aurora-firstrun
    aurora-installer
    aurora-power
    aurora-open
    aurora-appimage
    aurora-app-installer
    aurora-editor
    aurora-calendar
    aurora-flatpak
    aurora-net
    aurora-bt
    aurora-audio
    aurora-store
    aurora-polkit-agent
    aurora-ai
)

# Shared libraries built alongside Aurora's executables and installed under
# /usr/lib/aurora (resolved by `$ORIGIN/../lib/aurora` in release binaries).
LIBRARIES=(
    libaurora-skia.so.159
)

# Resources, as (source relative to the repository, destination under the root).
# Most live under resources/; the installer scripts live under image/.
RESOURCES=(
    "resources/systemd/aurora-accountsd.service:/usr/lib/systemd/system/aurora-accountsd.service"
    "resources/systemd/aurora-updated.service:/usr/lib/systemd/system/aurora-updated.service"
    "resources/systemd/aurora-session@.service:/usr/lib/systemd/system/aurora-session@.service"
    "resources/systemd/aurora-login@.service:/usr/lib/systemd/system/aurora-login@.service"
    "resources/systemd/aurora-installer.service:/usr/lib/systemd/system/aurora-installer.service"
    "resources/systemd/aurora-flatpak-fonts.service:/usr/lib/systemd/system/aurora-flatpak-fonts.service"
    "resources/systemd/aurora-flatpak-preinstall.service:/usr/lib/systemd/system/aurora-flatpak-preinstall.service"
    "resources/systemd/bootloader-update.service.d/efi-only.conf:/usr/lib/systemd/system/bootloader-update.service.d/efi-only.conf"
    "resources/pam/aurora:/etc/pam.d/aurora"
    "resources/dbus/org.aurora.Accounts1.conf:/usr/share/dbus-1/system.d/org.aurora.Accounts1.conf"
    "resources/dbus/org.aurora.Update1.conf:/usr/share/dbus-1/system.d/org.aurora.Update1.conf"
    "resources/polkit/org.aurora.update.policy:/usr/share/polkit-1/actions/org.aurora.update.policy"
    "resources/polkit/org.aurora.accounts.policy:/usr/share/polkit-1/actions/org.aurora.accounts.policy"
    "resources/portals/aurora.portal:/usr/share/xdg-desktop-portal/portals/aurora.portal"
    "resources/portals/aurora-portals.conf:/usr/share/xdg-desktop-portal/aurora-portals.conf"
    "resources/systemd/user/aurora-session.target:/usr/lib/systemd/user/aurora-session.target"
    "resources/systemd/user/aurora-shell.service:/usr/lib/systemd/user/aurora-shell.service"
    "resources/systemd/user/aurora-autostart.service:/usr/lib/systemd/user/aurora-autostart.service"
    "resources/systemd/user/aurora-ime-failed.service:/usr/lib/systemd/user/aurora-ime-failed.service"
    "resources/systemd/user/aurora-ime.service:/usr/lib/systemd/user/aurora-ime.service"
    "resources/systemd/user/aurora-polkit-agent.service:/usr/lib/systemd/user/aurora-polkit-agent.service"
    "resources/systemd/user/aurora-store-transactions.service:/usr/lib/systemd/user/aurora-store-transactions.service"
    "resources/systemd/user/aurora-ai.service:/usr/lib/systemd/user/aurora-ai.service"
    "resources/systemd/user/aurora-vboxclient.service:/usr/lib/systemd/user/aurora-vboxclient.service"
    "resources/systemd/user/aurora-sound-session.service:/usr/lib/systemd/user/aurora-sound-session.service"
    "resources/dbus/org.freedesktop.impl.portal.desktop.aurora.service:/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.aurora.service"
    "resources/dbus/org.freedesktop.FileManager1.service:/usr/share/dbus-1/services/org.freedesktop.FileManager1.service"
    "resources/aurora-session.sh:/usr/bin/aurora-session"
    "resources/aurora-greeter.sh:/usr/bin/aurora-greeter"
    "resources/aurora-flatpak-fonts.sh:/usr/bin/aurora-flatpak-fonts"
    "resources/aurora-flatpak-preinstall.sh:/usr/bin/aurora-flatpak-preinstall"
    "image/install-to-disk.sh:/usr/bin/aurora-install"
    "resources/plymouth/aurora.plymouth:/usr/share/plymouth/themes/aurora/aurora.plymouth"
    "resources/plymouth/watermark.png:/usr/share/plymouth/themes/aurora/watermark.png"
    "resources/assets/wallpapers/studio-dark-2560x1600.png:/usr/share/plymouth/themes/aurora/background.png"
    "resources/grub/13_aurora_hidden_menu.cfg:/usr/lib/bootupd/grub2-static/configs.d/13_aurora_hidden_menu.cfg"
    "resources/applications/aurora-appimage-install.desktop:/usr/share/applications/aurora-appimage-install.desktop"
    "resources/applications/aurora-editor.desktop:/usr/share/applications/aurora-editor.desktop"
    "resources/applications/org.aurora.Calendar.desktop:/usr/share/applications/org.aurora.Calendar.desktop"
    "resources/applications/aurora-files.desktop:/usr/share/applications/aurora-files.desktop"
    "resources/applications/aurora-flatpak-install.desktop:/usr/share/applications/aurora-flatpak-install.desktop"
    "resources/applications/aurora-font-install.desktop:/usr/share/applications/aurora-font-install.desktop"
    "resources/applications/aurora-settings.desktop:/usr/share/applications/aurora-settings.desktop"
    "resources/applications/aurora-store.desktop:/usr/share/applications/aurora-store.desktop"
    "resources/applications/aurora-term.desktop:/usr/share/applications/aurora-term.desktop"
    "resources/applications/aurora-mimeapps.list:/etc/xdg/aurora-mimeapps.list"
    "resources/mime/aurora-appimage.xml:/usr/share/mime/packages/aurora-appimage.xml"
    "resources/ime/rime/default.custom.yaml:/usr/share/aurora/ime/rime/default.custom.yaml"
    "resources/ime/rime/rime_ice.custom.yaml:/usr/share/aurora/ime/rime/rime_ice.custom.yaml"
    "resources/ime/rime/double_pinyin_flypy.custom.yaml:/usr/share/aurora/ime/rime/double_pinyin_flypy.custom.yaml"
    "resources/ime/rime/double_pinyin.custom.yaml:/usr/share/aurora/ime/rime/double_pinyin.custom.yaml"
    "resources/ime/rime/double_pinyin_mspy.custom.yaml:/usr/share/aurora/ime/rime/double_pinyin_mspy.custom.yaml"
    "resources/ime/rime/double_pinyin_abc.custom.yaml:/usr/share/aurora/ime/rime/double_pinyin_abc.custom.yaml"
    # The catalogue the store falls back to when neither the network nor a
    # cache answers (a fresh install whose default URL is unreachable). The
    # same file is published at store/index.json in the repository.
    "store/index.json:/usr/share/aurora/store/index.json"
    # Flathub's descriptor with its GPG key, read when the store registers the
    # remote for the user installation and when first boot adds the system one.
    "resources/flatpak/flathub.flatpakrepo:/usr/share/aurora/flathub.flatpakrepo"
    "resources/network-resolv.conf:/usr/share/aurora/network-resolv.conf"
)

if (( LIST_ONLY == 2 )); then
    printf '%s\n' "${BINARIES[@]}"
    exit 0
fi

if (( LIST_ONLY == 3 )); then
    printf '%s\n' "${LIBRARIES[@]}"
    exit 0
fi

if (( LIST_ONLY )); then
    echo "binaries:"
    printf '  /usr/bin/%s\n' "${BINARIES[@]}"
    echo "libraries:"
    printf '  /usr/lib/aurora/%s\n' "${LIBRARIES[@]}"
    echo "resources:"
    for entry in "${RESOURCES[@]}"; do
        printf '  %s\n' "${entry##*:}"
    done
    exit 0
fi

if [[ -z "$FROM" || -z "$DESTDIR" ]]; then
    echo "both --from and --destdir are required" >&2
    exit 2
fi
if [[ ! -d "$FROM" ]]; then
    echo "source directory does not exist: $FROM" >&2
    exit 1
fi

install -d "$DESTDIR/usr/bin" \
    "$DESTDIR/usr/lib/aurora" \
    "$DESTDIR/usr/lib/systemd/system" \
    "$DESTDIR/usr/share/aurora" \
    "$DESTDIR/usr/share/dbus-1/system.d" \
    "$DESTDIR/usr/share/polkit-1/actions" \
    "$DESTDIR/usr/share/xdg-desktop-portal/portals" \
    "$DESTDIR/var/lib/aurora"

missing=0
for binary in "${BINARIES[@]}"; do
    if [[ -x "$FROM/$binary" ]]; then
        # 0755: every session component is world-executable, and world-writable
        # files in /usr would defeat the image's integrity guarantee.
        install -m 0755 "$FROM/$binary" "$DESTDIR/usr/bin/$binary"
    else
        echo "missing binary: $FROM/$binary" >&2
        missing=1
    fi
done
for library in "${LIBRARIES[@]}"; do
    if [[ -s "$FROM/$library" ]]; then
        install -m 0755 "$FROM/$library" "$DESTDIR/usr/lib/aurora/$library"
    else
        echo "missing shared library: $FROM/$library" >&2
        missing=1
    fi
done
if (( missing )); then
    exit 1
fi
if [[ -s "$FROM/LICENSE_SKIA" ]]; then
    install -D -m 0644 "$FROM/LICENSE_SKIA" "$DESTDIR/usr/share/licenses/aurora/LICENSE_SKIA"
fi
ln -sfn aurora-appd "$DESTDIR/usr/bin/aurora-flatpak-network-bwrap"

for entry in "${RESOURCES[@]}"; do
    source="${entry%%:*}"
    destination="${entry##*:}"
    if [[ ! -e "$HERE/../$source" ]]; then
        echo "missing resource: $source" >&2
        exit 1
    fi
    install -D -m 0644 "$HERE/../$source" "$DESTDIR/${destination#/}"
    # A Windows checkout can carry CRLF. A shell script whose shebang ends in
    # `\r`, or a unit whose ExecStart does, is unexecutable even though the
    # file mode is 0755. Normalise every text resource in the image; only the
    # PNG assets are binary.
    case "$destination" in
    *.png) ;;
    *) sed -i 's/\r$//' "$DESTDIR/${destination#/}" ;;
    esac
done
# The session launcher and the installer are scripts.
chmod 0755 "$DESTDIR/usr/bin/aurora-session" "$DESTDIR/usr/bin/aurora-install" \
    "$DESTDIR/usr/bin/aurora-greeter" \
    "$DESTDIR/usr/bin/aurora-flatpak-fonts" \
    "$DESTDIR/usr/bin/aurora-flatpak-preinstall"

# Generate 9-language Name[xx]/Comment[xx] entries for all .desktop files and
# <message xml:lang="xx"> entries for both polkit policies from i18n/*/desktop.ftl.
python3 "$HERE/../scripts/localize-image-metadata.py" \
    --i18n "$HERE/../i18n" \
    --destdir "$DESTDIR"

# UF38: install the three open-source XDG Sound Themes (aurora, aurora-minimal,
# aurora-silent) directly from resources/assets/sounds/ into /usr/share/sounds/.
SOUNDS_SRC="$HERE/../resources/assets/sounds"
if [[ ! -f "$SOUNDS_SRC/aurora/index.theme" ]]; then
    echo "missing Aurora sound themes under $SOUNDS_SRC" >&2
    exit 1
fi
for theme in aurora aurora-minimal aurora-silent; do
    install -d "$DESTDIR/usr/share/sounds/$theme"
    install -m 0644 "$SOUNDS_SRC/$theme/index.theme" \
        "$DESTDIR/usr/share/sounds/$theme/index.theme"
    sed -i 's/\r$//' "$DESTDIR/usr/share/sounds/$theme/index.theme"
    if [[ -d "$SOUNDS_SRC/$theme/stereo" ]]; then
        install -d "$DESTDIR/usr/share/sounds/$theme/stereo"
        for ogg in "$SOUNDS_SRC/$theme/stereo"/*.ogg; do
            [[ -e "$ogg" ]] || continue
            install -m 0644 "$ogg" \
                "$DESTDIR/usr/share/sounds/$theme/stereo/$(basename "$ogg")"
        done
    fi
done

# The installer enables this service on its target. Live media use the
# installer service and existing installations may still use the old entry.
install -d "$DESTDIR/etc/greetd"
for vt in 1 2 3 4 5; do
    switch=false
    if [[ "$vt" == 1 ]]; then
        switch=true
    fi
    cat >"$DESTDIR/etc/greetd/aurora-tty$vt.toml" <<EOF
[terminal]
vt = $vt
switch = $switch

[general]
source_profile = false

[default_session]
command = "/usr/bin/systemd-cat --identifier=aurora-greeter /usr/bin/aurora-greeter"
user = "greetd"
EOF
done
#
# tty1 belongs to the compositor. A getty on the same VT becomes the active
# logind session and revokes the compositor's DRM seat; the first live VM boot
# showed the installer "deactivated successfully" exactly when getty@tty1
# started. Mask it in the image (serial and other VTs still work).
install -d "$DESTDIR/etc/systemd/system"
ln -sfn /dev/null "$DESTDIR/etc/systemd/system/getty@tty1.service"

# Start drawing as soon as a framebuffer is available. The Fedora Plymouth
# daemon inherits its simpledrm policy from plymouthd.defaults.
install -d "$DESTDIR/etc/plymouth"
cat >"$DESTDIR/etc/plymouth/plymouthd.conf" <<'PLYMOUTH'
[Daemon]
Theme=aurora
ShowDelay=0
PLYMOUTH

# Leave the final frame on the VT as Plymouth releases DRM. The session and
# live installer both order their compositor start after this unit.
install -d "$DESTDIR/usr/lib/systemd/system/plymouth-quit.service.d"
cat >"$DESTDIR/usr/lib/systemd/system/plymouth-quit.service.d/aurora.conf" <<'UNIT'
[Service]
ExecStart=
ExecStart=-/usr/bin/plymouth quit --retain-splash
UNIT

# The update status file lives on the writable /var side of a bootc image.
install -d -m 0755 "$DESTDIR/var/lib/aurora"

# X1/X2: the administrator policy drop-in and the trusted-binary manifests
# live outside the image directory. The directories exist so a release build
# (or an administrator) can drop signed files in without creating them; they
# must stay root-owned and not group/world writable.
install -d -m 0755 "$DESTDIR/etc/aurora/policies" "$DESTDIR/usr/lib/aurora/trust"

# N7: the local Flatpak repository is a directory tree, so it is copied here
# rather than listed as individual files in RESOURCES.
FLATPAK_REPO="$HERE/../image/flatpak-repo"
if [[ -d "$FLATPAK_REPO/repo" ]]; then
    install -d "$DESTDIR/usr/share/aurora"
    cp -a "$FLATPAK_REPO" "$DESTDIR/usr/share/aurora/flatpak-repo"
    chmod -R go-w "$DESTDIR/usr/share/aurora/flatpak-repo"
    echo "included the local Flatpak repository ($(du -sh "$FLATPAK_REPO" | cut -f1))"
elif [[ -d "$FLATPAK_REPO" ]]; then
    echo "note: $FLATPAK_REPO has no repo/" >&2
fi

# The cosign public key is what makes an update trustworthy: aurora-updated
# refuses to stage an image it cannot verify. Without it the installer still
# succeeds (a development image has no release key), but the update service
# reports the missing key instead of silently trusting the registry.
if [[ -n "$COSIGN_KEY" ]]; then
    install -D -m 0644 "$COSIGN_KEY" "$DESTDIR/usr/share/aurora/cosign.pub"
    echo "pinned release key from $COSIGN_KEY"
else
    echo "note: no --cosign-key given; updates will refuse until /usr/share/aurora/cosign.pub exists" >&2
fi

echo "aurora installed into $DESTDIR"
