#!/usr/bin/env bash
# Build Aurora's Flatpak font extension (D8).
#
# Flatpak applications see the *runtime's* fonts, not the host's: the sandbox
# mounts the runtime at /usr/share and nothing else. The standard way to add
# fonts is a runtime extension — a small runtime named
# `org.freedesktop.Platform.fonts.<Something>` whose `files/share/fonts`
# directory the runtime overlays onto its own font search path.
#
# This script builds that extension from the host's font packages, so Aurora's
# own families (Inter, JetBrains Mono, Noto Sans CJK, DejaVu) exist inside
# every Flatpak app without depending on what the upstream runtime ships.
#
#   sudo ./scripts/build-font-extension.sh                 # build the tree
#   ./scripts/build-font-extension.sh --export out/repo    # also make a repo
#   AURORA_FONT_BRANCH=24.08 ./scripts/build-font-extension.sh
#
# Requirements: fontconfig (`fc-scan`, `fc-list`) to copy only real fonts, and
# `flatpak` for `--export`. The build itself is offline: `flatpak build-export`
# only reads the directory it is given.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# The runtime the extension attaches to. Aurora's image is Fedora-based, and
# Flatpak apps use org.freedesktop.Platform; the branch must match what the
# installed apps run on.
BRANCH="${AURORA_FONT_BRANCH:-24.08}"
OUT="${AURORA_FONT_OUT:-$ROOT/out/flatpak-fonts}"
EXPORT=""
# `flatpak` requires a version component in an extension id, and the runtime's
# extension point is `org.freedesktop.Platform.fonts`.
EXT_ID="org.freedesktop.Platform.fonts.Aurora"

while [[ $# -gt 0 ]]; do
    case "$1" in
    --export)
        EXPORT="${2:?--export needs a repository directory}"
        shift 2
        ;;
    --out)
        OUT="${2:?--out needs a directory}"
        shift 2
        ;;
    --branch)
        BRANCH="${2:?--branch needs a runtime branch}"
        shift 2
        ;;
    -h | --help)
        sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
    *)
        echo "unknown argument: $1" >&2
        exit 2
        ;;
    esac
done

for tool in fc-scan; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "missing fontconfig tool: $tool (install fontconfig)" >&2
        exit 1
    }
done

# The families Aurora installs and therefore must exist in every sandbox. The
# names are matched against the font's family, not its file name.
FAMILIES=(Inter "JetBrains Mono" "Noto Sans CJK SC" "Noto Sans CJK JP" "DejaVu Sans" "DejaVu Sans Mono")
# Where the host keeps fonts. `AURORA_FONT_SOURCES` overrides it (tests point it
# at a fixture tree).
IFS=':' read -r -a SOURCES <<<"${AURORA_FONT_SOURCES:-/usr/share/fonts}"

echo "building $EXT_ID for org.freedesktop.Platform/x86_64/$BRANCH"
rm -rf "$OUT"
mkdir -p "$OUT/files/share/fonts" "$OUT/files/share/fontconfig"

# ---- collect the fonts ------------------------------------------------------
# Copying /usr/share/fonts wholesale would drag in every locale variant of
# every package; instead each family is resolved through fontconfig, which
# reports the file that actually provides it.
declare -A SEEN=()
copied=0
missing=()
for family in "${FAMILIES[@]}"; do
    mapfile -t files < <(
        fc-list "$family" file 2>/dev/null |
            sed 's/: *$//' |
            tr -d '"' |
            sort -u
    )
    if (( ${#files[@]} == 0 )); then
        missing+=("$family")
        continue
    fi
    for file in "${files[@]}"; do
        [[ -f "$file" ]] || continue
        # Only copy fonts that live under one of the declared sources, so a
        # development machine's personal fonts do not leak into the image.
        keep=0
        for source in "${SOURCES[@]}"; do
            [[ -n "$source" && "$file" == "$source"/* ]] && keep=1
        done
        (( keep )) || continue
        [[ -n "${SEEN[$file]:-}" ]] && continue
        SEEN[$file]=1
        # Keep the package's relative layout (`<pkg>/<file>`) so two packages
        # cannot silently overwrite each other, and strip the leading source.
        for source in "${SOURCES[@]}"; do
            [[ "$file" == "$source"/* ]] || continue
            relative="${file#"$source"/}"
            break
        done
        install -D -m 0644 "$file" "$OUT/files/share/fonts/aurora/$relative"
        copied=$((copied + 1))
    done
done

if (( copied == 0 )); then
    echo "no Aurora fonts found under ${SOURCES[*]}" >&2
    exit 1
fi
if (( ${#missing[@]} > 0 )); then
    # A missing family is a real gap, not a warning: Flatpak apps would fall
    # back to the runtime's fonts and look different from the desktop.
    echo "missing font families: ${missing[*]}" >&2
    echo "install them on the build host (rsms-inter-fonts, jetbrains-mono-fonts, google-noto-sans-cjk-fonts)" >&2
    exit 1
fi
echo "copied $copied font files"

# ---- metadata ---------------------------------------------------------------
cat >"$OUT/metadata" <<META
[Runtime]
name=$EXT_ID
runtime=org.freedesktop.Platform/x86_64/$BRANCH
sdk=org.freedesktop.Platform/x86_64/$BRANCH
META

# A fontconfig snippet inside the extension is not required — the runtime
# scans /usr/share/fonts recursively — but it lets the same directory be used
# by a host-side check (`FONTCONFIG_FILE`) and documents the layout.
cat >"$OUT/files/share/fontconfig/aurora-flatpak-fonts.conf" <<CONF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<!-- Aurora's Flatpak font extension. The runtime overlays this directory on
     /usr/share, so the <dir> below is the sandbox path, not the host path. -->
<fontconfig>
  <dir>/usr/share/fonts/aurora</dir>
  <cachedir>/var/cache/fontconfig</cachedir>
</fontconfig>
CONF

echo "extension tree: $OUT"

# ---- optional export --------------------------------------------------------
# `flatpak build-export` turns a build directory (one containing `files/` and
# `metadata`) into a local repository. It needs no network: it reads the tree
# and writes an OSTree repo.
if [[ -n "$EXPORT" ]]; then
    if ! command -v flatpak >/dev/null 2>&1; then
        echo "flatpak is not installed; the tree above is ready but not exported" >&2
        exit 1
    fi
    mkdir -p "$EXPORT"
    flatpak build-export "$EXPORT" "$OUT" "$BRANCH"
    echo "repository: $EXPORT"
    echo "install with: flatpak install --system --noninteractive $EXPORT $EXT_ID//$BRANCH"
fi
