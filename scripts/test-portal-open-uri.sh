#!/usr/bin/env bash
# Exercise the host portal with a private desktop database. No installed
# handler should see a test file, even if the defaults are broken.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build -q -p aurora-portal
tmp=$(mktemp -d /tmp/aurora-open-uri.XXXXXX)
cleanup() {
    # Bus-activated document portals can outlive dbus-run-session briefly.
    for mount in "$tmp/run/doc" "$tmp/run/aurora/doc"; do
        fusermount3 -uz "$mount" 2>/dev/null || true
    done
    rm -rf -- "$tmp"
}
trap cleanup EXIT
export HOME="$tmp" XDG_CONFIG_HOME="$tmp/config" XDG_CONFIG_DIRS="$tmp/etc"
export XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data" XDG_CURRENT_DESKTOP=Aurora
export XDG_DATA_DIRS="$tmp/exports:$tmp/share" XDG_DESKTOP_PORTAL_DIR="$tmp/portals"
export LC_ALL=C.UTF-8 GSETTINGS_SCHEMA_DIR=/usr/share/glib-2.0/schemas
apps="$tmp/share/applications"
exports="$tmp/exports/applications"
mkdir -p "$apps" "$exports" "$tmp/share/mime/packages" "$tmp/portals" "$tmp/etc" "$tmp/config"
mkdir -m 700 "$tmp/run"
cp resources/portals/aurora.portal "$tmp/portals/"
cp resources/applications/aurora-mimeapps.list "$tmp/etc/"
cp /usr/share/mime/packages/freedesktop.org.xml resources/mime/aurora-appimage.xml "$tmp/share/mime/packages/"
update-mime-database "$tmp/share/mime"
cp "$CARGO_TARGET_DIR/debug/aurora-portal" "$tmp/"
cat >"$tmp/record" <<'EOF'
#!/bin/sh
printf '%s\t%s\n' "$1" "$2" >>"$HOME/launches"
EOF
cat >"$tmp/aurora-files" <<'EOF'
#!/bin/sh
[ "$1" = --choose-app ] || exit 1
printf '%s\n' "$@" >"$HOME/choices"
cat "$HOME/reply"
EOF
chmod +x "$tmp/record" "$tmp/aurora-files"
for id in aurora-editor aurora-appimage-install aurora-flatpak-install; do
    sed "s|^Exec=.*|Exec=$tmp/record $id %f|" "resources/applications/$id.desktop" >"$apps/$id.desktop"
done
handler() {
    printf '[Desktop Entry]\nName=%s\nType=Application\nExec=%s/record %s %%f\nMimeType=%s;\n' \
        "$1" "$tmp" "$1" "$2" >"$exports/$1.desktop"
}
handler org.gnome.Loupe image/png
handler org.gnome.Showtime video/mp4
handler org.gnome.Decibels audio/mpeg
handler org.chromium.Chromium application/pdf
update-desktop-database "$apps"
update-desktop-database "$exports"

dbus-run-session -- bash -eu <<'EOF' || { cat "$tmp/"*.log >&2; exit 1; }
"$HOME/aurora-portal" >"$HOME/backend.log" 2>&1 &
backend=$!
trap 'kill "$backend" ${frontend:-} 2>/dev/null || true; wait || true' EXIT
gdbus wait --session --timeout 10 org.freedesktop.impl.portal.desktop.aurora
timeout 15 python3 scripts/portal-open-uri.py chooser
/usr/libexec/xdg-desktop-portal >"$HOME/frontend.log" 2>&1 &
frontend=$!
gdbus wait --session --timeout 15 org.freedesktop.portal.Desktop
timeout 30 python3 scripts/portal-open-uri.py open
EOF
