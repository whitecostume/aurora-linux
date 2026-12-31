#!/usr/bin/env bash
# Image layout: the install script that runs inside the bootc Containerfile must
# place every component where the session, systemd and the D-Bus/polkit
# configuration expect it.
#
# This runs the real `image/install-aurora.sh` against a temporary root with the
# host-built binaries, so a broken path or a missing binary fails here instead of
# at image build time (or worse, at first boot).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

bash scripts/test-rime-assets.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

source "$ROOT/scripts/lib-design.sh"
source "$ROOT/scripts/lib-skia.sh"
aurora_skia_env "$ROOT"

# Build the components the image ships. `--list` is checked first so a missing
# entry in the install script is reported without waiting for a build.
echo "=== image manifest ==="
./image/install-aurora.sh --list

mapfile -t names < <(./image/install-aurora.sh --list-binaries)
mapfile -t libs < <(./image/install-aurora.sh --list-libraries)
mapfile -t binaries < <(./image/install-aurora.sh --list | awk '/^  \/usr\/bin\// { print $1 }')
mapfile -t lib_paths < <(./image/install-aurora.sh --list | awk '/^  \/usr\/lib\/aurora\// { print $1 }')
(( ${#binaries[@]} >= 13 )) || {
    echo "Image test failed: the manifest lists only ${#binaries[@]} binaries" >&2
    exit 1
}
(( ${#libs[@]} >= 1 )) || {
    echo "Image test failed: the manifest lists no shared libraries" >&2
    exit 1
}

# The Aurora binaries. Some names are [[bin]] targets inside another package
# (`aurora-update` lives in aurora-updated), so build by binary name instead of
# guessing a package per file.
build_args=()
for name in "${names[@]}"; do
    build_args+=("--bin" "$name")
done
cargo build --quiet --workspace "${build_args[@]}"

ROOT_DIR="$(mktemp -d /tmp/aurora-image-root.XXXXXX)"
cleanup() {
    rm -rf "$ROOT_DIR"
    return 0
}
trap cleanup EXIT

# Stage the built binaries and shared libraries under one directory, as `just image` does.
STAGING="$ROOT_DIR/staging"
mkdir -p "$STAGING"
for name in "${names[@]}"; do
    cp "$CARGO_TARGET_DIR/debug/$name" "$STAGING/$name"
done
for lib in "${libs[@]}"; do
    cp "$AURORA_SKIA_SHARED_DIR/$lib" "$STAGING/$lib"
done
cp "$AURORA_SKIA_SHARED_DIR/LICENSE_SKIA" "$STAGING/LICENSE_SKIA"

DEST="$ROOT_DIR/root"
./image/install-aurora.sh --from "$STAGING" --destdir "$DEST" >/dev/null
# P0: the design assets are a second installer, run by the same Containerfile
# step. It reads the delivery from the design repository; on a machine without
# it the asset step is skipped and reported, not failed — the rest of the
# image layout is still worth verifying there.
if ! DESIGN="$(design_dir)"; then
    echo "note: skipping the design asset install; the delivery is not present" >&2
elif ! ./scripts/install-assets.sh --destdir "$DEST" >/dev/null 2>&1; then
    echo "Image test failed: install-assets.sh did not install the design assets" >&2
    echo "design delivery: $DESIGN" >&2
    exit 1
fi

# 1) Every entry (binary or script) is installed and executable at its listed
#    path. This used to hardcode `aurora-session` for the script case, which
#    silently passed for every script added later.
for path in "${binaries[@]}"; do
    [[ -x "$DEST$path" ]] || {
        echo "Image test failed: $path is missing or not executable" >&2
        exit 1
    }
done
for path in "${lib_paths[@]}"; do
    [[ -s "$DEST$path" ]] || {
        echo "Image test failed: shared library $path is missing or empty" >&2
        exit 1
    }
done
[[ -s "$DEST/usr/share/licenses/aurora/LICENSE_SKIA" ]] || {
    echo "Image test failed: LICENSE_SKIA is missing" >&2
    exit 1
}
skia_soname="$(bash "$ROOT/scripts/skia.sh" soname)"
aurora_check_skia_clients "$DEST/usr/bin" "$skia_soname" debug
if ldd -r "$DEST/usr/lib/aurora/$skia_soname" 2>&1 | grep -E 'undefined symbol|not found'; then
    echo "Image test failed: $skia_soname has unresolved runtime dependencies" >&2
    exit 1
fi
for name in "${names[@]}"; do
    deps=$(LD_LIBRARY_PATH="$DEST/usr/lib/aurora" ldd -r "$DEST/usr/bin/$name" 2>&1) || {
        echo "$name: $deps" >&2
        exit 1
    }
    if grep -Eq 'undefined symbol|not found' <<<"$deps"; then
        echo "$name: $deps" >&2
        exit 1
    fi
done
grep -q 'mesa-libGL' image/Containerfile
grep -qF "AURORA_SKIA_RPATH='\$ORIGIN/../lib/aurora'" scripts/build-image.sh
[[ "$(readlink "$DEST/usr/bin/aurora-flatpak-network-bwrap")" == aurora-appd ]]
grep -qx 'nameserver 10.0.2.3' "$DEST/usr/share/aurora/network-resolv.conf"
cmp resources/mime/aurora-appimage.xml "$DEST/usr/share/mime/packages/aurora-appimage.xml"
grep -qx 'Exec=/usr/bin/aurora-app-installer %f' "$DEST/usr/share/applications/aurora-appimage-install.desktop"
grep -qx 'Exec=/usr/bin/aurora-app-installer %f' "$DEST/usr/share/applications/aurora-flatpak-install.desktop"
grep -qx 'Exec=/usr/bin/aurora-picker --install-font %f' "$DEST/usr/share/applications/aurora-font-install.desktop"
grep -qx 'Exec=/usr/bin/aurora-calendar' "$DEST/usr/share/applications/org.aurora.Calendar.desktop"
grep -qx 'MimeType=application/vnd.flatpak.ref;application/vnd.flatpak;' \
    "$DEST/usr/share/applications/aurora-flatpak-install.desktop"
grep -q 'flatpak-libs' image/Containerfile
grep -q 'cups cups-client cups-pk-helper' image/Containerfile
grep -q 'cups.socket' image/Containerfile
grep -q 'squashfs-tools' image/Containerfile

# 2) No installed file is group/world writable: /usr is the integrity root.
if find "$DEST/usr" -type f -perm /022 -print -quit | grep -q .; then
    echo "Image test failed: a file in /usr is group/world writable" >&2
    find "$DEST/usr" -type f -perm /022 | head >&2
    exit 1
fi

# 2b) ADR-0005 L3: all 9 desktop entries and both polkit policies carry all 9
#     languages generated from i18n/<lang>/desktop.ftl at image install time.
python3 - "$DEST" <<'PY'
import pathlib, sys
import xml.etree.ElementTree as ET

dest = pathlib.Path(sys.argv[1])
localized = ["zh_CN", "ja", "it", "de", "fr", "es", "ru", "pt_BR"]

desktops = sorted((dest / "usr/share/applications").glob("*.desktop"))
assert len(desktops) == 9, f"expected 9 .desktop files, found {len(desktops)}"
for df in desktops:
    lines = df.read_text(encoding="utf-8").splitlines()
    keys = {line.split("=", 1)[0]: line.split("=", 1)[1] for line in lines if "=" in line and not line.startswith("#")}
    for field in ("Name", "Comment"):
        assert keys.get(field), f"{df.name} missing {field}="
        for lang in localized:
            k = f"{field}[{lang}]"
            assert keys.get(k), f"{df.name} missing {k}="

expected_polkit = {
    "org.aurora.accounts.policy": 10,
    "org.aurora.update.policy": 1,
}
xml_lang_attr = "{http://www.w3.org/XML/1998/namespace}lang"
for name, expected_actions in expected_polkit.items():
    pf = dest / "usr/share/polkit-1/actions" / name
    tree = ET.parse(pf)
    actions = tree.findall(".//action")
    assert len(actions) == expected_actions, f"{name}: expected {expected_actions} actions, found {len(actions)}"
    for action in actions:
        aid = action.attrib["id"]
        msgs = action.findall("message")
        langs = {}
        for m in msgs:
            lang = m.attrib.get(xml_lang_attr, "en")
            assert (m.text or "").strip(), f"{name} {aid} empty message for {lang}"
            langs[lang] = m.text.strip()
        for req in ["en"] + localized:
            assert req in langs, f"{name} {aid} missing xml:lang={req}"
PY

# 3) systemd, D-Bus and polkit pick up their files from the standard paths.
for path in \
    "$DEST/usr/lib/systemd/system/aurora-accountsd.service" \
    "$DEST/usr/lib/systemd/system/aurora-updated.service" \
    "$DEST/usr/lib/systemd/system/aurora-session@.service" \
    "$DEST/usr/lib/systemd/system/aurora-login@.service" \
    "$DEST/usr/lib/systemd/user/aurora-session.target" \
    "$DEST/usr/lib/systemd/user/aurora-shell.service" \
    "$DEST/usr/lib/systemd/user/aurora-autostart.service" \
    "$DEST/usr/lib/systemd/user/aurora-ime-failed.service" \
    "$DEST/usr/lib/systemd/user/aurora-ime.service" \
    "$DEST/usr/lib/systemd/user/aurora-polkit-agent.service" \
    "$DEST/usr/lib/systemd/user/aurora-store-transactions.service" \
    "$DEST/usr/lib/systemd/user/aurora-ai.service" \
    "$DEST/usr/lib/systemd/user/aurora-vboxclient.service" \
    "$DEST/usr/lib/systemd/user/aurora-sound-session.service" \
    "$DEST/etc/pam.d/aurora" \
    "$DEST/etc/xdg/aurora-mimeapps.list" \
    "$DEST/usr/share/dbus-1/services/org.freedesktop.FileManager1.service" \
    "$DEST/usr/share/dbus-1/system.d/org.aurora.Accounts1.conf" \
    "$DEST/usr/share/dbus-1/system.d/org.aurora.Update1.conf" \
    "$DEST/usr/share/polkit-1/actions/org.aurora.update.policy" \
    "$DEST/usr/share/polkit-1/actions/org.aurora.accounts.policy" \
    "$DEST/usr/share/xdg-desktop-portal/portals/aurora.portal"; do
    [[ -f "$path" ]] || {
        echo "Image test failed: missing $path" >&2
        exit 1
    }
done

# The admin policy drop-in and the trusted-binary manifests must exist as
# directories, root-owned and not group/world writable.
for path in "$DEST/etc/aurora/policies" "$DEST/usr/lib/aurora/trust"; do
    [[ -d "$path" ]] || {
        echo "Image test failed: missing directory $path" >&2
        exit 1
    }
    mode="$(stat -c '%a' "$path")"
    if (( (8#$mode & 8#022) != 0 )); then
        echo "Image test failed: $path is group/world writable ($mode)" >&2
        exit 1
    fi
done

# 4) Existing installations still start their legacy per-user session.
if grep -q '^User=aurora' "$DEST/usr/lib/systemd/system/aurora-session@.service"; then
    echo "Image test failed: the session unit hardcodes the account name" >&2
    exit 1
fi
grep -q '^User=%i' "$DEST/usr/lib/systemd/system/aurora-session@.service" || {
    echo "Image test failed: the session template does not run as %i" >&2
    exit 1
}
grep -q '^PAMName=aurora' "$DEST/usr/lib/systemd/system/aurora-session@.service" || {
    echo "Image test failed: the session unit does not use the aurora PAM service" >&2
    exit 1
}
# Applications are OOM-killed before the session: app scopes get +500, the
# compositor service -900.
grep -qx 'OOMScoreAdjust=-900' "$DEST/usr/lib/systemd/system/aurora-login@.service" || {
    echo "Image test failed: greetd compositor lacks OOM protection" >&2
    exit 1
}
grep -q '^OOMScoreAdjust=-900' "$DEST/usr/lib/systemd/system/aurora-session@.service" || {
    echo "Image test failed: the session unit does not protect the compositor from the OOM killer" >&2
    exit 1
}
# The sandboxed IME follows the user session target and runs through appd (no
# app scope, so the compositor trusts it).
for setting in StartLimitBurst=3 StartLimitIntervalSec=30 RestartMode=direct OnFailure=aurora-ime-failed.service; do
    grep -Fxq "$setting" "$DEST/usr/lib/systemd/user/aurora-ime.service"
done
grep -Fxq 'ExecStart=/usr/bin/aurora-notify --ime-failed' "$DEST/usr/lib/systemd/user/aurora-ime-failed.service"
grep -q '^Wants=aurora-ime.service' \
    "$DEST/usr/lib/systemd/user/aurora-session.target" || {
    echo "Image test failed: the session target does not start the input method" >&2
    exit 1
}
grep -q '^ExecStart=/usr/bin/aurora-appd ime' \
    "$DEST/usr/lib/systemd/user/aurora-ime.service" || {
    echo "Image test failed: the IME unit does not run through aurora-appd" >&2
    exit 1
}
# The PolicyKit agent follows the session and must keep the setuid helper
# usable, so NoNewPrivileges stays off for this unit.
grep -q '^Wants=aurora-polkit-agent.service' \
    "$DEST/usr/lib/systemd/user/aurora-session.target" || {
    echo "Image test failed: the session target does not start the polkit agent" >&2
    exit 1
}
grep -q '^ExecStart=/usr/bin/aurora-polkit-agent' \
    "$DEST/usr/lib/systemd/user/aurora-polkit-agent.service" || {
    echo "Image test failed: the polkit agent unit has the wrong command" >&2
    exit 1
}
grep -q '^NoNewPrivileges=no' \
    "$DEST/usr/lib/systemd/user/aurora-polkit-agent.service" || {
    echo "Image test failed: the polkit agent cannot run its setuid helper" >&2
    exit 1
}
# The VirtualBox clipboard bridge follows the session but must stay inert on
# every other machine, and must run outside an app space (a direct ExecStart,
# never aurora-appd) or the compositor withholds data-control.
vboxclient_unit="$DEST/usr/lib/systemd/user/aurora-vboxclient.service"
grep -q '^Wants=aurora-vboxclient.service' \
    "$DEST/usr/lib/systemd/user/aurora-session.target" || {
    echo "Image test failed: the session target does not start the VirtualBox clipboard bridge" >&2
    exit 1
}
for line in 'ConditionVirtualization=oracle' 'ConditionPathExists=/usr/bin/VBoxClient' \
    'ConditionPathExists=/dev/vboxuser' \
    'ExecStart=/usr/bin/VBoxClient --clipboard --foreground --session-type=wayland'; do
    grep -qx "$line" "$vboxclient_unit" || {
        echo "Image test failed: aurora-vboxclient.service lacks '$line'" >&2
        exit 1
    }
done
# VB6: the VirtualBox variant disables ALSA tsched on the emulated HDA output
# so PipeWire does not stall with hw_ptr stuck at 0; the generic image must not
# carry this override.
vbox_wp_conf="$DEST/usr/share/wireplumber/wireplumber.conf.d/51-aurora-virtualbox-hda.conf"
if [[ -e "$vbox_wp_conf" ]]; then
    echo "Image test failed: generic image must not ship VirtualBox WirePlumber override" >&2
    exit 1
fi
grep -q '51-aurora-virtualbox-hda.conf' "$ROOT/image/install-virtualbox.sh" &&
    grep -q 'api.alsa.disable-tsched = true' "$ROOT/image/install-virtualbox.sh" || {
    echo "Image test failed: install-virtualbox.sh lacks the VB6 WirePlumber disable-tsched rule" >&2
    exit 1
}
vbox_sleep_conf="$DEST/usr/lib/systemd/sleep.conf.d/51-aurora-virtualbox-no-suspend.conf"
if [[ -e "$vbox_sleep_conf" ]]; then
    echo "Image test failed: generic image must not ship VirtualBox sleep.conf override" >&2
    exit 1
fi
grep -q '51-aurora-virtualbox-no-suspend.conf' "$ROOT/image/install-virtualbox.sh" &&
    grep -q 'AllowSuspend=no' "$ROOT/image/install-virtualbox.sh" || {
    echo "Image test failed: install-virtualbox.sh lacks the VirtualBox AllowSuspend=no rule" >&2
    exit 1
}
# A7: Both session startup paths share the same systemd user unit graph
# (`aurora-session.target` -> `aurora-shell.service`, etc.) with no legacy
# system-side `aurora-shell@.service` and no `sleep` polling loops.
[[ ! -e "$DEST/usr/lib/systemd/system/aurora-shell@.service" ]] || {
    echo "Image test failed: legacy aurora-shell@.service must be removed" >&2
    exit 1
}
grep -q '^Requires=aurora-shell.service' \
    "$DEST/usr/lib/systemd/user/aurora-session.target" || {
    echo "Image test failed: aurora-session.target does not require aurora-shell.service" >&2
    exit 1
}
grep -q '^Wants=aurora-ai.service' \
    "$DEST/usr/lib/systemd/user/aurora-session.target" || {
    echo "Image test failed: aurora-session.target does not want aurora-ai.service" >&2
    exit 1
}
grep -q '^Before=aurora-session.target' \
    "$DEST/usr/lib/systemd/user/aurora-shell.service" || {
    echo "Image test failed: aurora-shell.service is not ordered before aurora-session.target" >&2
    exit 1
}
grep -q '^ConditionEnvironment=!AURORA_SAFE_MODE=1' \
    "$DEST/usr/lib/systemd/user/aurora-autostart.service" || {
    echo "Image test failed: aurora-autostart.service lacks safe-mode condition" >&2
    exit 1
}
grep -q 'aurora-lock --boot' "$DEST/usr/bin/aurora-session" || {
    echo "Image test failed: the session launcher never shows the boot lock" >&2
    exit 1
}
grep -q 'AURORA_READY_FD=3' "$DEST/usr/bin/aurora-session" || {
    echo "Image test failed: aurora-session does not use deterministic ready fd" >&2
    exit 1
}
grep -q 'AURORA_READY_FD=3' "$DEST/usr/bin/aurora-greeter" || {
    echo "Image test failed: aurora-greeter does not use deterministic ready fd" >&2
    exit 1
}
if grep -Eq '(^|[[:space:];])sleep[[:space:]]' "$DEST/usr/bin/aurora-session" "$DEST/usr/bin/aurora-greeter"; then
    echo "Image test failed: session launchers must not poll with sleep" >&2
    exit 1
fi
grep -q '^RuntimeDirectory=aurora' \
    "$DEST/usr/lib/systemd/system/aurora-session@.service" || {
    echo "Image test failed: the session does not create /run/aurora" >&2
    exit 1
}
grep -q '^Environment=AURORA_RUNTIME_DIR=/run/aurora' \
    "$DEST/usr/lib/systemd/system/aurora-session@.service" || {
    echo "Image test failed: the session unit does not point at /run/aurora" >&2
    exit 1
}
if grep -q '^Environment=XDG_RUNTIME_DIR=/run/user/%U' \
    "$DEST/usr/lib/systemd/system/aurora-session@.service"; then
    echo "Image test failed: %U in a template unit resolves to /run/user/0" >&2
    exit 1
fi
grep -q 'aurora-firstrun 9>&- &' "$DEST/usr/bin/aurora-session" || {
    echo "Image test failed: the session launcher never starts the first-run wizard" >&2
    exit 1
}
grep -q 'pam_systemd.so' "$DEST/etc/pam.d/aurora" || {
    echo "Image test failed: /etc/pam.d/aurora does not register a logind session" >&2
    exit 1
}
# The compositor owns tty1; a getty there becomes the active logind session
# and revokes the DRM seat.
[[ "$(readlink "$DEST/etc/systemd/system/getty@tty1.service")" == "/dev/null" ]] || {
    echo "Image test failed: getty@tty1 is not masked" >&2
    exit 1
}
if [[ -e "$DEST/usr/lib/systemd/system/graphical.target.wants/aurora-session.service" ]]; then
    echo "Image test failed: the image enables a session for a user it does not have" >&2
    exit 1
fi

# New installations enable the per-VT greetd template. Its account can
# present the chooser but cannot launch an authenticated desktop on its own.
grep -qE '^[[:space:]]+greetd[[:space:]]+\\$' image/Containerfile
login_unit="$DEST/usr/lib/systemd/system/aurora-login@.service"
grep -qx 'ExecStart=/usr/bin/greetd --config /etc/greetd/aurora-%i.toml' "$login_unit"
grep -qx 'UMask=0077' "$login_unit"
grep -qx 'Restart=always' "$login_unit"
grep -qx 'Conflicts=getty@%i.service aurora-installer.service' "$login_unit"
[[ ! -L "$DEST/etc/systemd/system/graphical.target.wants/aurora-login@tty1.service" ]]
for vt in 1 2 3 4 5; do
    config="$DEST/etc/greetd/aurora-tty$vt.toml"
    grep -qx "vt = $vt" "$config"
    switch=false
    if [[ "$vt" == 1 ]]; then switch=true; fi
    grep -qx "switch = $switch" "$config"
    grep -qx 'source_profile = false' "$config"
    grep -qx 'command = "/usr/bin/systemd-cat --identifier=aurora-greeter /usr/bin/aurora-greeter"' "$config"
    grep -qx 'user = "greetd"' "$config"
    if grep -q 'initial_session' "$config"; then
        echo "Image test failed: tty$vt can start a session before PAM authentication" >&2
        exit 1
    fi
done
grep -qx 'NoNewPrivileges=yes' "$DEST/usr/lib/systemd/user/aurora-shell.service"
sh -n "$DEST/usr/bin/aurora-session"
bash -n "$DEST/usr/bin/aurora-greeter"
if "$DEST/usr/bin/aurora-session" --authenticated >"$ROOT_DIR/unprivileged-session.log" 2>&1; then
    echo "Image test failed: the desktop started without a greetd PAM session" >&2
    exit 1
fi
grep -q 'requires an authenticated local greetd session' "$ROOT_DIR/unprivileged-session.log"

# 5) Privileged system state is split between two hardened root services:
#    aurora-updated (org.aurora.Update1) and aurora-accountsd (org.aurora.Accounts1).
python3 - "$DEST/usr/share/polkit-1/actions/org.aurora.accounts.policy" <<'PY'
import sys
import xml.etree.ElementTree as ET
actions = ET.parse(sys.argv[1]).findall("action")
expected = set("password profile create edit reset role disable delete terminate migrate".split())
assert len(actions) == len(expected)
for action in actions:
    key = action.attrib["id"].removeprefix("org.aurora.accounts.")
    expected.remove(key)
    defaults = action.find("defaults")
    assert defaults.findtext("allow_any") == defaults.findtext("allow_inactive") == "no"
    auth = "auth_self" if key in {"password", "profile"} else "auth_admin"
    assert defaults.findtext("allow_active") == auth
PY

for setting in 'Type=dbus' 'BusName=org.aurora.Update1' 'NoNewPrivileges=yes' \
    'ProtectKernelModules=yes' 'ProtectKernelLogs=yes' 'ProtectClock=yes' 'ProtectHostname=yes' \
    'LockPersonality=yes' 'SystemCallArchitectures=native' \
    'ReadOnlyPaths=/root -/run/user /etc'; do
    grep -Fxq "$setting" "$DEST/usr/lib/systemd/system/aurora-updated.service" || {
        echo "Image test failed: aurora-updated.service lacks $setting" >&2
        exit 1
    }
done
if grep -Eq '^User=' "$DEST/usr/lib/systemd/system/aurora-updated.service"; then
    echo "Image test failed: aurora-updated needs implicit root for runuser on Fedora 44" >&2
    exit 1
fi
if grep -Eq '^ReadOnlyPaths=.*/etc/(g?shadow)([[:space:]]|$)' "$DEST/usr/lib/systemd/system/aurora-updated.service"; then
    echo "Image test failed: SELinux blocks individual shadow mounts in aurora-updated.service" >&2
    exit 1
fi
for setting in 'User=root' 'Type=dbus' 'BusName=org.aurora.Accounts1' 'NoNewPrivileges=yes' \
    'PrivateNetwork=yes' 'PrivateDevices=yes' 'ProtectSystem=strict' 'ProtectKernelTunables=yes' \
    'ProtectKernelModules=yes' 'ProtectControlGroups=yes' 'RestrictNamespaces=yes' \
    'MemoryDenyWriteExecute=yes' 'LockPersonality=yes' 'SystemCallArchitectures=native'; do
    grep -Fxq "$setting" "$DEST/usr/lib/systemd/system/aurora-accountsd.service" || {
        echo "Image test failed: aurora-accountsd.service lacks $setting" >&2
        exit 1
    }
done
grep -q '^CapabilityBoundingSet=' "$DEST/usr/lib/systemd/system/aurora-accountsd.service" || {
    echo "Image test failed: aurora-accountsd.service lacks CapabilityBoundingSet" >&2
    exit 1
}
grep -qF 'aurora-accountsd.service' image/Containerfile || {
    echo "Image test failed: Containerfile does not enable aurora-accountsd.service" >&2
    exit 1
}
if grep -q '^User=root' "$DEST/usr/lib/systemd/system/aurora-session@.service"; then
    echo "Image test failed: the compositor runs as root" >&2
    exit 1
fi

# 6) A missing binary or shared library is a hard failure, not a silently smaller image.
INCOMPLETE="$ROOT_DIR/incomplete"
mkdir -p "$INCOMPLETE"
cp "$STAGING"/aurora-comp "$INCOMPLETE/"
if ./image/install-aurora.sh --from "$INCOMPLETE" --destdir "$ROOT_DIR/partial" \
    >/dev/null 2>&1; then
    echo "Image test failed: installing with missing binaries succeeded" >&2
    exit 1
fi
MISSING_LIB="$ROOT_DIR/missing-lib"
mkdir -p "$MISSING_LIB"
for name in "${names[@]}"; do
    cp "$STAGING/$name" "$MISSING_LIB/$name"
done
if ./image/install-aurora.sh --from "$MISSING_LIB" --destdir "$ROOT_DIR/partial-lib" \
    >/dev/null 2>&1; then
    echo "Image test failed: installing without $skia_soname succeeded" >&2
    exit 1
fi

# 7) The Containerfile must reference paths that exist and run the install
#    script the test just exercised. This catches a renamed script or a wrong
#    staging directory without needing a container runtime.
for reference in \
    "COPY image/aurora /usr/lib/aurora/staging" \
    "COPY image/install-aurora.sh /usr/lib/aurora/install-aurora.sh" \
    "/usr/lib/aurora/install-aurora.sh --from /usr/lib/aurora/staging" \
    "COPY resources/assets /usr/lib/aurora/resources/assets" \
    "COPY scripts/install-assets.sh /usr/lib/aurora/install-assets.sh" \
    "COPY scripts/lib-design.sh /usr/lib/aurora/lib-design.sh" \
    "/usr/lib/aurora/install-assets.sh --destdir /"; do
    grep -qF "$reference" image/Containerfile || {
        echo "Image test failed: Containerfile is missing: $reference" >&2
        exit 1
    }
done
# The image must enable exactly the units the install script provides.
for unit in aurora-accountsd.service aurora-updated.service aurora-session@.service aurora-installer.service aurora-flatpak-fonts.service; do
    [[ -f "resources/systemd/$unit" ]] || {
        echo "Image test failed: resources/systemd/$unit does not exist" >&2
        exit 1
    }
done

# D8: the Flatpak font extension ships as a tree plus a first-boot installer
# and its unit; the image build has to produce the tree.
[[ -x "$DEST/usr/bin/aurora-flatpak-fonts" ]] || {
    echo "Image test failed: the Flatpak font installer is missing or not executable" >&2
    exit 1
}
[[ -f "$DEST/usr/lib/systemd/system/aurora-flatpak-fonts.service" ]] || {
    echo "Image test failed: the Flatpak font unit is missing" >&2
    exit 1
}
grep -qF "COPY image/aurora-flatpak-fonts /usr/share/aurora/flatpak-fonts" image/Containerfile || {
    echo "Image test failed: the Containerfile does not ship the font extension" >&2
    exit 1
}
grep -qF "build-font-extension.sh" scripts/build-image.sh || {
    echo "Image test failed: the image build does not build the font extension" >&2
    exit 1
}

# N7: the local Flatpak repository, its installer and its unit. An image built
# without a repository must still install (the preinstall unit is conditional).
# The installer's presence and mode are already covered by check 1 above.
[[ -f "$DEST/usr/lib/systemd/system/aurora-flatpak-preinstall.service" ]] || {
    echo "Image test failed: the Flatpak preinstall unit is missing" >&2
    exit 1
}
grep -qF "source=image/flatpak-repo,target=/run/aurora-flatpak-build,ro" image/Containerfile &&
    grep -qF "AURORA_FLATPAK_OFFLINE_ONLY=1" image/Containerfile || {
    echo "Image test failed: the Containerfile does not install from the build-time repository" >&2
    exit 1
}
grep -qF "build-local-flatpak-repo.sh" scripts/build-image.sh || {
    echo "Image test failed: the image build does not build the local repository" >&2
    exit 1
}
grep -qF "systemctl enable aurora-updated.service" image/Containerfile || {
    echo "Image test failed: the Containerfile does not enable the update service" >&2
    exit 1
}
# A bootc image must not ship a machine-id or a root password hash.
grep -qF "rm -f /etc/machine-id" image/Containerfile || {
    echo "Image test failed: the Containerfile does not clear /etc/machine-id" >&2
    exit 1
}
if grep -qE "^(USER root|RUN .*chpasswd)" image/Containerfile; then
    echo "Image test failed: the Containerfile sets up a root account" >&2
    exit 1
fi
# The signature key path the update service verifies against must be documented
# in the image build, since a missing key disables all updates.
grep -q "cosign" image/Containerfile || {
    echo "Image test failed: the Containerfile does not mention cosign" >&2
    exit 1
}
# cosign writes its .sigstore trusted-root cache under $HOME; ProtectHome makes
# /root read-only, so the unit must hand it a writable service cache instead.
grep -q '^CacheDirectory=aurora' resources/systemd/aurora-updated.service || {
    echo "Image test failed: the update service has no cache directory for cosign" >&2
    exit 1
}
grep -q '^Environment=HOME=/var/cache/aurora' \
    resources/systemd/aurora-updated.service || {
    echo "Image test failed: the update service does not set HOME for cosign" >&2
    exit 1
}

# 9) The live medium: the installer session must be installed, and it must be
#    mutually exclusive with the desktop session so only one runs per boot.
grep -q '^Conflicts=aurora-session.service aurora-session@.service' \
    resources/systemd/aurora-installer.service || {
    echo "Image test failed: the installer unit does not conflict with the session" >&2
    exit 1
}
grep -q 'spawn-installer' resources/systemd/aurora-installer.service || {
    echo "Image test failed: the installer unit does not start the installer UI" >&2
    exit 1
}
# The live compositor runs as root but still needs a logind session (DRM seat)
# and a writable runtime directory for the Wayland/install sockets.
grep -q '^PAMName=aurora' resources/systemd/aurora-installer.service || {
    echo "Image test failed: the installer unit has no PAM session" >&2
    exit 1
}
grep -q '^Environment=XDG_RUNTIME_DIR=' resources/systemd/aurora-installer.service || {
    echo "Image test failed: the installer unit has no runtime directory" >&2
    exit 1
}
grep -q '^RuntimeDirectory=aurora-installer' resources/systemd/aurora-installer.service || {
    echo "Image test failed: the installer runtime directory is not created" >&2
    exit 1
}
grep -q '^User=root' resources/systemd/aurora-installer.service || {
    echo "Image test failed: the installer unit does not run as root" >&2
    exit 1
}
grep -qF "resources/systemd/aurora-installer.service:/usr/lib/systemd/system/aurora-installer.service"     image/install-aurora.sh || {
    echo "Image test failed: the install script does not ship the installer unit" >&2
    exit 1
}
# `--spawn-installer` has to exist on the compositor side too.
grep -q "spawn_installer: bool" crates/aurora-comp/src/main.rs || {
    echo "Image test failed: the compositor has no --spawn-installer flag" >&2
    exit 1
}
# The live ISO must enable the installer: the image itself enables no session,
# so without this customization the medium boots into nothing.
grep -qF 'graphical.target.wants/aurora-installer.service' scripts/build-live-iso.sh || {
    echo "Image test failed: build-live-iso.sh does not enable the installer" >&2
    exit 1
}

# 8) The installer and the wizard must be reachable from the installed system:
#    the session launcher starts the wizard, and the installer ships for
#    install-to-disk on a live image.
for script in aurora-session aurora-install; do
    [[ -x "$DEST/usr/bin/$script" ]] || {
        echo "Image test failed: /usr/bin/$script is missing" >&2
        exit 1
    }
done
# The wizard runs after the boot lock, gated on the marker the wizard writes
# when it finishes. The launcher starts it directly now (the compositor's
# --spawn-firstrun mode predates the boot lock).
grep -q "aurora-firstrun" resources/aurora-session.sh || {
    echo "Image test failed: the session launcher never starts the wizard" >&2
    exit 1
}
grep -q "firstrun.json" resources/aurora-session.sh || {
    echo "Image test failed: the launcher does not gate the wizard on its marker" >&2
    exit 1
}

# 10) Account creation: the installer writes the account into the target,
#     enables greetd and masks the installer in the installed root.
#     `useradd --root` needs root; sudo is used when the test is not run as root.
DRY="$("$ROOT/image/install-to-disk.sh" --target /dev/sdb --dry-run)"
[[ "$DRY" == "bootc install to-disk --wipe --filesystem xfs /dev/sdb" ]] || {
    echo "Image test failed: the installer dry-run changed: $DRY" >&2
    exit 1
}

ACCOUNT_ROOT="$ROOT_DIR/account-root"
mkdir -p "$ACCOUNT_ROOT"/etc/skel "$ACCOUNT_ROOT"/home "$ACCOUNT_ROOT"/bin
chmod 0755 "$ACCOUNT_ROOT/etc/skel"
printf 'root:x:0:0:root:/root:/bin/bash\n' >"$ACCOUNT_ROOT/etc/passwd"
printf 'root:*:19000:0:99999:7:::\n' >"$ACCOUNT_ROOT/etc/shadow"
chmod 600 "$ACCOUNT_ROOT/etc/shadow"
printf 'root:x:0:\nwheel:x:10:\nvideo:x:39:\nrender:x:107:\ninput:x:104:\n' \
    >"$ACCOUNT_ROOT/etc/group"
printf '#!/bin/sh\n' >"$ACCOUNT_ROOT/bin/bash"
chmod 0755 "$ACCOUNT_ROOT/bin/bash"
printf '# test skeleton\n' >"$ACCOUNT_ROOT/etc/skel/.bashrc"
PASSWORD="$ROOT_DIR/password"
printf '%s' 'correct horse battery' >"$PASSWORD"
chmod 600 "$PASSWORD"

if [[ "$(id -u)" -eq 0 ]]; then
    as_root=()
elif sudo -n true 2>/dev/null; then
    as_root=(sudo -n)
else
    echo "note: account creation test skipped (needs root)"
    as_root=()
fi

if (( ${#as_root[@]} > 0 )) || [[ "$(id -u)" -eq 0 ]]; then
    if ! "${as_root[@]}" "$ROOT/image/install-to-disk.sh" --root "$ACCOUNT_ROOT" \
        --account alice --password-file "$PASSWORD" \
        >"$ROOT_DIR/account.log" 2>&1; then
        echo "Image test failed: account creation failed" >&2
        cat "$ROOT_DIR/account.log" >&2
        exit 1
    fi
    grep -q '^alice:x:[0-9]*:[0-9]*:.*:/home/alice:/bin/bash$' \
        "$ACCOUNT_ROOT/etc/passwd" || {
        echo "Image test failed: alice is missing from /etc/passwd" >&2
        cat "$ACCOUNT_ROOT/etc/passwd" >&2
        exit 1
    }
    grep -q '^alice:\$6\$' "$ACCOUNT_ROOT/etc/shadow" || {
        echo "Image test failed: alice has no hashed password" >&2
        exit 1
    }
    grep -q '^wheel:.*alice' "$ACCOUNT_ROOT/etc/group"
    for group in video render input seat; do
        if grep -q "^${group}:.*alice" "$ACCOUNT_ROOT/etc/group"; then
            echo "Image test failed: alice has persistent access to $group devices" >&2
            exit 1
        fi
    done
    [[ -d "$ACCOUNT_ROOT/home/alice" ]] || {
        echo "Image test failed: alice has no home directory" >&2
        exit 1
    }
    [[ $(stat -c %a "$ACCOUNT_ROOT/home/alice") == 700 ]] || {
        echo "Image test failed: alice's home inherited the public skeleton permissions" >&2
        exit 1
    }
    "${as_root[@]}" test -f "$ACCOUNT_ROOT/home/alice/.bashrc"
    units="$ACCOUNT_ROOT/etc/systemd/system"
    expected=/usr/lib/systemd/system/aurora-login@.service
    [[ "$(readlink "$units/graphical.target.wants/aurora-login@tty1.service")" == "$expected" ]] || {
        echo "Image test failed: the login screen is not enabled on tty1" >&2
        exit 1
    }
    for vt in 2 3 4 5; do
        [[ "$(readlink "$units/autovt@tty$vt.service")" == "$expected" ]] || {
            echo "Image test failed: tty$vt does not start a greeter on demand" >&2
            exit 1
        }
    done
    [[ ! -L "$units/autovt@tty6.service" ]]
    [[ ! -L "$units/graphical.target.wants/aurora-session@alice.service" ]]
    [[ "$(readlink "$ACCOUNT_ROOT/etc/systemd/system/aurora-installer.service")" == "/dev/null" ]] || {
        echo "Image test failed: the installer is not masked in the installed root" >&2
        exit 1
    }

    # Invalid account names and weak passwords must be refused before any write.
    if "${as_root[@]}" "$ROOT/image/install-to-disk.sh" --root "$ACCOUNT_ROOT" \
        --account root --password-file "$PASSWORD" >/dev/null 2>&1; then
        echo "Image test failed: account root was accepted" >&2
        exit 1
    fi
    printf 'short' >"$ROOT_DIR/short-password"
    chmod 600 "$ROOT_DIR/short-password"
    if "${as_root[@]}" "$ROOT/image/install-to-disk.sh" --root "$ACCOUNT_ROOT" \
        --account bob --password-file "$ROOT_DIR/short-password" >/dev/null 2>&1; then
        echo "Image test failed: a short password was accepted" >&2
        exit 1
    fi
    chmod 644 "$PASSWORD"
    if "${as_root[@]}" "$ROOT/image/install-to-disk.sh" --root "$ACCOUNT_ROOT" \
        --account bob --password-file "$PASSWORD" >/dev/null 2>&1; then
        echo "Image test failed: a world-readable password file was accepted" >&2
        exit 1
    fi
    chmod 600 "$PASSWORD"
    # The staged root belongs to the test user again, so cleanup can remove it.
    "${as_root[@]}" chown -R "$(id -u):$(id -g)" "$ACCOUNT_ROOT" 2>/dev/null || true
fi

# UF38: all three open-source XDG Sound Themes (aurora, aurora-minimal,
# aurora-silent) must be packaged with valid Ogg Vorbis files and read-only
# permissions under /usr/share/sounds/.
for theme in aurora aurora-minimal aurora-silent; do
    [[ -s "$DEST/usr/share/sounds/$theme/index.theme" ]] || {
        echo "Image test failed: missing /usr/share/sounds/$theme/index.theme" >&2
        exit 1
    }
done
for theme in aurora aurora-minimal; do
    for cue in desktop-login desktop-logout screen-lock screen-unlock \
        button-pressed button-toggle-on button-toggle-off tab-switch \
        menu-popup menu-popdown audio-volume-change dialog-error \
        message-new-instant dialog-warning ai-approval \
        trash-move trash-empty camera-shutter \
        device-added device-removed power-plug battery-low window-slide; do
        ogg="$DEST/usr/share/sounds/$theme/stereo/$cue.ogg"
        [[ -s "$ogg" ]] || {
            echo "Image test failed: missing sound asset $ogg" >&2
            exit 1
        }
        [[ "$(head -c 4 "$ogg")" == "OggS" ]] || {
            echo "Image test failed: invalid Ogg header in $ogg" >&2
            exit 1
        }
    done
done
grep -q '^Wants=aurora-sound-session.service' \
    "$DEST/usr/lib/systemd/user/aurora-session.target" || {
    echo "Image test failed: the session target does not include the sound hook" >&2
    exit 1
}
grep -q '^ExecStop=-/usr/bin/aurora-audio play desktop-logout --timeout-ms 1200' \
    "$DEST/usr/lib/systemd/user/aurora-sound-session.service" || {
    echo "Image test failed: aurora-sound-session.service lacks bounded shutdown sound" >&2
    exit 1
}

echo "Image test passed: $((${#binaries[@]})) components staged," \
    "session templates + PAM, account creation, /usr not writable"
