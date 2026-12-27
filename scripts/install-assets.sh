#!/usr/bin/env bash
# Install the Studio design assets into an image root.
#
#   scripts/install-assets.sh --destdir <root>
#   scripts/install-assets.sh --destdir <root> --only icons
#
# This is the P0 asset step: the application icon theme and the 4K wallpapers.
# It is separate from image/install-aurora.sh because that script installs
# binaries and units, while this one only copies data — and because
# `just image-layout` runs the installer on the host, so the asset tree has to
# be checkable the same way.
#
# The source is resources/assets/, committed in this repository, so a release
# build depends on nothing outside it. `--source` overrides it; point that at
# the design repository to try a delivery before vendoring it.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(dirname "$HERE")"
# shellcheck source=lib-design.sh
source "$HERE/lib-design.sh"

DESTDIR=""
ONLY=""
ASSETS=""

usage() {
    sed -n '2,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

while (( $# > 0 )); do
    case "$1" in
    --destdir)
        DESTDIR="${2:?--destdir needs a directory}"
        shift 2
        ;;
    --only)
        ONLY="${2:?--only needs icons, wallpapers or fonts}"
        shift 2
        ;;
    --source)
        ASSETS="${2:?--source needs a directory}"
        shift 2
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

if [[ -z "$DESTDIR" ]]; then
    echo "--destdir is required" >&2
    exit 2
fi
if [[ -z "$ASSETS" ]]; then
    ASSETS="$(packaging_assets)"
fi
if ! is_asset_tree "$ASSETS"; then
    echo "not an asset tree (needs icons/png/apps and wallpapers): $ASSETS" >&2
    exit 1
fi
echo "reading packaging assets from $ASSETS" >&2

wanted() {
    [[ -z "$ONLY" || "$ONLY" == "$1" ]]
}

install_icons() {
    local theme="$DESTDIR/usr/share/icons/Aurora"
    local size name source

    # The theme tree is built here rather than by the delivery's own
    # `icons/install-theme.sh`. That script is a hand-off convenience: it
    # arrives with CRLF line endings from the design machine, so running it
    # inside a Linux build fails on the shebang, and it does not know about the
    # system/UI icon set. Keeping the layout in this file means one place owns
    # the tree, and the test can assert exactly what lands on disk.
    #
    # `Icon=` name -> design icon. This list mirrors icons/mapping.md; a
    # first-party desktop file that points at a legacy name must still resolve
    # to the new artwork.
    local aliases=(
        "system-file-manager:files"
        "utilities-terminal:terminal"
        "accessories-text-editor:editor"
        "system-software-install:store"
        "preferences-system:settings"
        "aurora-ai:ai"
        "user-trash:trash"
        "user-trash-full:trash-full"
        "application-x-executable:app-installer"
        "aurora-installer:installer"
        "applets-screenshooter:screenshot"
    )

    for size in 16 24 32 48 64 128 256 512; do
        install -d "$theme/${size}x${size}/apps"
        for source in "$ASSETS/icons/png/apps"/*-"$size".png; do
            [[ -e "$source" ]] || continue
            name="$(basename "$source" "-${size}.png")"
            install -m 0644 "$source" "$theme/${size}x${size}/apps/$name.png"
        done
        # Aliases are copies, not symlinks: an icon-theme cache resolves
        # symlinks, but a directory copied out of the image does not.
        for entry in "${aliases[@]}"; do
            local alias="${entry%%:*}" target="${entry##*:}"
            if [[ -f "$ASSETS/icons/png/apps/$target-$size.png" ]]; then
                install -m 0644 "$ASSETS/icons/png/apps/$target-$size.png" \
                    "$theme/${size}x${size}/apps/$alias.png"
            fi
        done
    done

    # No `scalable/` directory: nothing in the image decodes SVG. The shell
    # loads icons through `image::open` (PNG only), and `find_icon` tries every
    # raster size before `scalable`, so for the Aurora theme the SVG fallback is
    # unreachable. The delivery keeps the SVG sources; the image ships the
    # rasters alone.
    #
    # System/UI icons are pre-rendered in dark and light sets because the
    # source SVGs use currentColor and the shell loads PNGs. They live under
    # `status` because they are not application icons.
    for size in 16 24 32 48; do
        install -d "$theme/${size}x${size}/status"
        for source in "$ASSETS/icons/png/system/dark"/*-"$size".png; do
            name="$(basename "$source" "-${size}.png")"
            # Unqualified name resolves to the dark set; the compositor asks
            # for the themed variant explicitly when it needs the light one.
            install -m 0644 "$source" "$theme/${size}x${size}/status/$name.png"
            install -m 0644 "$source" \
                "$theme/${size}x${size}/status/aurora-dark-$name.png"
        done
        for source in "$ASSETS/icons/png/system/light"/*-"$size".png; do
            name="$(basename "$source" "-${size}.png")"
            install -m 0644 "$source" \
                "$theme/${size}x${size}/status/aurora-light-$name.png"
        done
    done

    cat >"$theme/index.theme" <<'INDEX'
[Icon Theme]
Name=Aurora
Comment=Aurora Studio application icons
Inherits=hicolor

Directories=16x16/apps,24x24/apps,32x32/apps,48x48/apps,64x64/apps,128x128/apps,256x256/apps,512x512/apps,16x16/status,24x24/status,32x32/status,48x48/status

[16x16/apps]
Size=16
Type=Fixed
Context=Applications

[24x24/apps]
Size=24
Type=Fixed
Context=Applications

[32x32/apps]
Size=32
Type=Fixed
Context=Applications

[48x48/apps]
Size=48
Type=Fixed
Context=Applications

[64x64/apps]
Size=64
Type=Fixed
Context=Applications

[128x128/apps]
Size=128
Type=Fixed
Context=Applications

[256x256/apps]
Size=256
Type=Fixed
Context=Applications

[512x512/apps]
Size=512
Type=Fixed
Context=Applications

[16x16/status]
Size=16
Type=Fixed
Context=Status

[24x24/status]
Size=24
Type=Fixed
Context=Status

[32x32/status]
Size=32
Type=Fixed
Context=Status

[48x48/status]
Size=48
Type=Fixed
Context=Status
INDEX

    # Deliberately no `gtk-update-icon-cache` here. It is a build-time
    # optimisation, it misbehaves on a non-Linux host with a stub on PATH, and
    # the image's own build step runs it after COPY.
}

install_wallpapers() {
    local dir="$DESTDIR/usr/share/backgrounds/aurora"
    install -d "$dir"
    local source
    # Only the PNG exports are installed: the SVG sources are design
    # material, and the compositor decodes PNG.
    for source in "$ASSETS"/wallpapers/*.png; do
        install -m 0644 "$source" "$dir/"
    done
}

install_fonts() {
    # The delivery pins Inter 4.001 (WOFF2), Noto Sans SC 2.004 (TTF) and
    # JetBrains Mono 2.305 (WOFF2). the packaged Skia loader cannot decode WOFF2, so the
    # image converts the WOFF2 sources at build time and installs the resulting
    # TTFs. The family names are still `Inter`, `Noto Sans SC` and
    # `JetBrains Mono`; `aurora-text` loads the explicit paths under
    # `/usr/share/fonts/aurora`, so a distro package cannot win by accident.
    local dir="$DESTDIR/usr/share/fonts/aurora"
    install -d "$dir"
    install -m 0644 "$ASSETS/fonts/NotoSansSC-VF.ttf" "$dir/"

    if ! command -v woff2_decompress >/dev/null 2>&1; then
        echo "woff2_decompress is required to install the design fonts (woff2-tools)" >&2
        return 1
    fi

    local work
    work="$(mktemp -d /tmp/aurora-fonts.XXXXXX)"
    local name
    for name in InterVariable JetBrainsMono-Regular JetBrainsMono-Bold; do
        cp "$ASSETS/fonts/$name.woff2" "$work/"
        woff2_decompress "$work/$name.woff2" >/dev/null
        install -m 0644 "$work/$name.ttf" "$dir/"
    done

    # The variable source's family name is "Inter Variable"; the design and
    # every TextStyle use "Inter". Rename the name-table records so the font manager
    # finds the delivery's file under the family the UI asks for. This needs
    # fontTools (python3-fonttools in the image).
    if ! python3 -c 'import fontTools' >/dev/null 2>&1; then
        echo "python3-fonttools is required to name the Inter family" >&2
        rm -rf "$work"
        return 1
    fi
    python3 - "$dir/InterVariable.ttf" <<'PY'
import sys
from fontTools.ttLib import TTFont

path = sys.argv[1]
font = TTFont(path)
changed = False
for record in font["name"].names:
    try:
        value = record.toUnicode()
    except Exception:
        continue
    if "Inter Variable" in value:
        record.string = value.replace("Inter Variable", "Inter").encode(
            record.getEncoding() or "utf-16-be"
        )
        changed = True
if changed:
    font.save(path)
PY
    rm -rf "$work"
}

check_fonts() {
    local dir="$DESTDIR/usr/share/fonts/aurora"
    local file
    for file in InterVariable.ttf NotoSansSC-VF.ttf JetBrainsMono-Regular.ttf \
        JetBrainsMono-Bold.ttf; do
        [[ -s "$dir/$file" ]] || {
            echo "missing installed font: $dir/$file" >&2
            return 1
        }
    done
    if command -v fc-scan >/dev/null 2>&1; then
        # `fc-scan` reads the files directly, so this is valid for a DESTDIR
        # tree and does not depend on the host's fontconfig cache.
        local family
        for family in "Inter" "Noto Sans SC" "JetBrains Mono"; do
            if ! fc-scan --format='%{family}
' "$dir"/*.ttf 2>/dev/null | grep -q "$family"; then
                echo "the installed font files do not expose family: $family" >&2
                return 1
            fi
        done
    fi
}

install_icons
install_wallpapers
if wanted fonts; then
    install_fonts
    check_fonts
fi

echo "installed design assets into $DESTDIR"
