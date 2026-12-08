#!/bin/sh
# Install Aurora's Flatpak font extension on first boot (D8).
#
# The image ships the extension tree (built at image build time from the same
# font packages the desktop uses). Flatpak can only consume a repository, so
# this runs `flatpak build-export` into a small local repo and installs the
# extension for the system installation, which is the one every user's apps
# resolve against.
#
# Idempotent: the exported commit is content-addressed, so re-running only
# updates the repo, and `flatpak install` is a no-op when the ref is already
# there. Safe to run when Flatpak is absent or when no platform runtime is
# installed yet — it does nothing and exits 0, because a machine that has not
# installed any Flatpak app does not need the extension.
set -eu

TREE="${AURORA_FONT_TREE:-/usr/share/aurora/flatpak-fonts}"
REPO="${AURORA_FONT_REPO:-/var/lib/aurora/flatpak-fonts-repo}"
BRANCH="${AURORA_FONT_BRANCH:-24.08}"
EXT_ID="org.freedesktop.Platform.fonts.Aurora"

log() {
    echo "aurora-flatpak-fonts: $*"
}

if [ ! -d "$TREE/files/share/fonts" ] || [ ! -f "$TREE/metadata" ]; then
    log "no extension tree at $TREE; nothing to install"
    exit 0
fi
if ! command -v flatpak >/dev/null 2>&1; then
    log "flatpak is not installed; skipping"
    exit 0
fi

# Only bother when a platform runtime that declares the font extension point is
# present. `flatpak list` prints runtimes as well as apps.
installed_refs="$(flatpak list --system --runtime --columns=ref)"
if ! printf '%s\n' "$installed_refs" | grep -q '^org\.freedesktop\.Platform/'; then
    log "no org.freedesktop.Platform runtime installed yet; skipping"
    exit 0
fi

mkdir -p "$REPO"
# Runtime exports default to usr/ even though Aurora ships a files/ tree.
if ! flatpak build-export --files=files "$REPO" "$TREE" "$BRANCH" >/dev/null; then
    log "could not export the extension tree"
    exit 1
fi

if printf '%s\n' "$installed_refs" | awk -F / -v id="$EXT_ID" -v branch="$BRANCH" \
    '$1 == id && $3 == branch { found = 1 } END { exit !found }'; then
    log "extension already installed"
    exit 0
fi

if flatpak install --system --noninteractive "$REPO" "$EXT_ID//$BRANCH" >/dev/null; then
    log "installed $EXT_ID//$BRANCH"
else
    log "flatpak refused to install $EXT_ID//$BRANCH"
    exit 1
fi
