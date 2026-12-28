#!/bin/sh
# Install Aurora's Flatpak font extension on first boot (D8).
#
# The image ships the extension tree (built at image build time from the same
# font packages the desktop uses). Flatpak can only consume a repository, so
# this runs `flatpak build-export` into a small local repo and installs the
# extension for the system installation, which is the one every user's apps
# resolve against.
#
# An export creates a new commit even for identical files. Compare the
# payload before exporting and reconcile the installed commit separately.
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

# Keep the packaged extension up to date on machines using the platform.
# Applications can also read the system fonts through /run/host/fonts.
installed_refs="$(flatpak list --system --runtime --columns=ref)"
if ! printf '%s\n' "$installed_refs" | grep -q '^org\.freedesktop\.Platform/'; then
    log "no org.freedesktop.Platform runtime installed yet; skipping"
    exit 0
fi

mkdir -p "$REPO"
arch=$(uname -m)
ref="runtime/$EXT_ID/$arch/$BRANCH"
installed=
if printf '%s\n' "$installed_refs" | grep -Fxq "$EXT_ID/$arch/$BRANCH"; then
    # Never update a third party remote as root just because its ID matches.
    origin=$(flatpak info --system --show-origin "$ref")
    if ! flatpak remotes --system --columns=name,url | awk -F '\t' -v name="$origin" -v url="file://$REPO" '
        $1 == name && ($2 == url || $2 == url "/") { found = 1 } END { exit !found }'; then
        log "not managed by the local font repository; leaving $ref alone"
        exit 0
    fi
    installed=$(flatpak info --system --show-commit "$ref")
fi

head_file="$REPO/refs/heads/$ref"
head_commit=
payload=
if [ -s "$head_file" ]; then
    head_commit=$(cat "$head_file")
    if [ "$installed" = "$head_commit" ]; then
        payload=$(flatpak info --system --show-location "$ref")
    else
        # Existing machines may have a newer local commit than their install.
        # Compare against the export first so a failed update is retryable.
        scratch=$(mktemp -d)
        trap 'rm -rf -- "$scratch"' EXIT
        ostree --repo="$REPO" checkout --user-mode "$head_commit" "$scratch/export"
        payload="$scratch/export"
    fi
fi

# Flatpak adds .ref at deploy time and normalizes file permissions on export.
# Compare file names and bytes, including metadata and fontconfig, not mtimes.
if [ -z "$payload" ] || ! cmp -s "$TREE/metadata" "$payload/metadata" ||
    ! diff -qr --exclude=.ref "$TREE/files" "$payload/files" >/dev/null; then
    flatpak build-export --files=files "$REPO" "$TREE" "$BRANCH" >/dev/null
    head_commit=$(cat "$head_file")
fi
if [ -z "$installed" ]; then
    flatpak install --system --noninteractive "$REPO" "$EXT_ID//$BRANCH" >/dev/null
elif [ "$installed" != "$head_commit" ]; then
    flatpak update --system --runtime --no-deps --no-related --noninteractive -y -- "$ref"
else
    log "font payload unchanged"
    exit 0
fi

# A masked ref can leave the old commit installed even with a successful exit.
if [ "$(flatpak info --system --show-commit "$ref")" != "$head_commit" ]; then
    log "the local font commit was not installed"
    exit 1
fi
log "synchronized $ref"
