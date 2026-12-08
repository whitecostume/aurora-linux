#!/bin/sh
# Prepare Aurora's default Flatpaks at image build, or repair older installs.
#
# The image carries a local Flatpak repository at
# /usr/share/aurora/flatpak-repo. Flatpak can sideload the signed commits from
# it while keeping Flathub as the app origin for updates. If the repository
# is missing or incomplete, get the missing apps from Flathub.
set -eu

REPO="${AURORA_FLATPAK_REPO:-/usr/share/aurora/flatpak-repo}"
FLATHUB_REPO="${AURORA_FLATHUB_REPO:-/usr/share/aurora/flathub.flatpakrepo}"
STATE="${AURORA_FLATPAK_STATE:-/var/lib/aurora}"

APPS="
org.chromium.Chromium
org.gnome.Loupe
org.gnome.Showtime
org.gnome.Decibels
"

log() {
    echo "aurora-flatpak-preinstall: $*"
}

if ! command -v flatpak >/dev/null 2>&1; then
    if [ "${1:-}" = --check ] || [ "${AURORA_FLATPAK_OFFLINE_ONLY:-0}" = 1 ]; then
        log "flatpak is required to verify the image deployments"
        exit 1
    fi
    log "flatpak is not installed; skipping"
    exit 0
fi

if [ "${1:-}" = --check ]; then
    for app in $APPS; do
        if [ "$(flatpak info --system --show-origin "$app")" != flathub ] ||
            [ ! -f "/var/lib/flatpak/exports/share/applications/$app.desktop" ]; then
            log "missing deployment or desktop entry for $app"
            exit 1
        fi
    done
    exit 0
fi

# Older Aurora deployments seeded this exact system app from Flathub. Keep
# user installations and app data, and let an administrator reinstall it later.
editor_migration="$STATE/flatpak-default-editor-removed"
if [ "${AURORA_FLATPAK_OFFLINE_ONLY:-0}" != 1 ] && [ ! -e "$editor_migration" ]; then
    arch="$(flatpak --default-arch)"
    if [ -n "$arch" ]; then
        ref="app/org.gnome.TextEditor/$arch/stable"
        origin="$(flatpak info --system --show-origin "$ref" 2>/dev/null || true)"
        if [ "$origin" = flathub ]; then
            flatpak uninstall --system --noninteractive -y "$ref"
            log "removed the previous default Text Editor"
        fi
        mkdir -p "$STATE"
        touch "$editor_migration"
    fi
fi

register_flathub() {
    if flatpak remote-list --system --columns=name | grep -qx flathub; then
        return 0
    fi
    if [ ! -f "$FLATHUB_REPO" ]; then
        FLATHUB_REPO="https://dl.flathub.org/repo/flathub.flatpakrepo"
    fi
    if flatpak remote-add --system --if-not-exists flathub "$FLATHUB_REPO"; then
        log "added the Flathub remote"
    else
        log "could not add the Flathub remote"
        return 1
    fi
}

# `--system` puts the apps where every user of the machine sees them. The
# per-user installation would tie them to whichever account booted first.
missing_apps() {
    installed="$(flatpak list --system --app --columns=application)"
    for app in $APPS; do
        if ! printf '%s\n' "$installed" | grep -qxF "$app"; then
            printf '%s\n' "$app"
        fi
    done
}
missing="$(missing_apps)"
if [ -z "$missing" ]; then
    log "all default apps are installed"
    exit 0
fi

register_flathub
if [ -d "$REPO/repo" ]; then
    # shellcheck disable=SC2086
    if flatpak remote-modify --system --collection-id=org.flathub.Stable flathub &&
        flatpak install --system --noninteractive -y --sideload-repo="$REPO/repo" flathub $missing; then
        exit 0
    fi
    if [ "${AURORA_FLATPAK_OFFLINE_ONLY:-0}" = 1 ]; then
        log "could not preinstall the default applications from $REPO"
        exit 1
    fi
    log "some default apps could not be installed from the local repository; trying Flathub"
    missing="$(missing_apps)"
else
    if [ "${AURORA_FLATPAK_OFFLINE_ONLY:-0}" = 1 ]; then
        log "no local repository at $REPO"
        exit 1
    fi
    log "no local repository at $REPO; trying Flathub"
fi

if [ -n "$missing" ]; then
    # shellcheck disable=SC2086
    flatpak install --system --noninteractive -y flathub $missing
fi
