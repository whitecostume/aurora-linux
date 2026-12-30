#!/usr/bin/env bash
# Run with an unpacked GNOME 50 Platform runtime (its files/ directory).
# Reproduce the GTK 3 chooser abort without a QQ account or personal files.
set -euo pipefail
cd "$(dirname "$0")/.."
runtime=$(realpath "${1:?Supply the GNOME Platform files directory}")
bin=${CARGO_TARGET_DIR:-$PWD/target}/debug
source scripts/lib-wait.sh
tmp=$(mktemp -d)
export XDG_RUNTIME_DIR="$tmp" WAYLAND_DISPLAY=wayland-glycin
export XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data" AURORA_SESSION_FILE="$tmp/session"
"$bin/aurora-comp" --no-xwayland --backend headless --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" --exit-after-ms 30000 >"$tmp/comp.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true; rm -rf "$tmp"' EXIT
wait_for_socket "$WAYLAND_DISPLAY"

cat >"$tmp/chooser.py" <<'PY'
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, Gtk, GLib

dialog = Gtk.FileChooserDialog(title="AppImage test", action=Gtk.FileChooserAction.OPEN)
dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
dialog.show_all()
assert dialog.get_mapped()
for icon in ["scalable/status/image-missing.svg", "16x16/places/folder-documents.png"]:
    pixbuf = GdkPixbuf.Pixbuf.new_from_file("/usr/share/icons/Adwaita/" + icon)
    assert pixbuf.get_width() > 0
GLib.timeout_add(300, lambda: dialog.response(Gtk.ResponseType.CANCEL))
assert dialog.run() == Gtk.ResponseType.CANCEL
dialog.destroy()
print("GTK chooser opened and cancelled, SVG and PNG decoded")
PY

# Match appd's read-only runtime, helper and syscall filter. Do not use
# flatpak run: /.flatpak-info would switch Glycin to flatpak-spawn.
timeout 15 bwrap --unshare-all --die-with-parent --ro-bind "$runtime" /usr \
    --symlink usr/lib64 /lib64 --symlink usr/lib /lib --symlink usr/bin /bin \
    --ro-bind "$runtime/etc/fonts" /etc/fonts --proc /proc --dev /dev --tmpfs /tmp \
    --ro-bind "$tmp/$WAYLAND_DISPLAY" /run/app/wayland-0 \
    --ro-bind "$bin/aurora-appd" /run/aurora-exec \
    --symlink /run/aurora-exec /run/aurora-tools/bwrap \
    --ro-bind "$tmp/chooser.py" /chooser.py --clearenv --setenv HOME /tmp \
    --setenv PATH /run/aurora-tools:/usr/bin --setenv XDG_RUNTIME_DIR /run/app \
    --setenv WAYLAND_DISPLAY wayland-0 --setenv GDK_BACKEND wayland \
    --setenv GSETTINGS_BACKEND memory --setenv NO_AT_BRIDGE 1 \
    /run/aurora-exec seccomp-exec -- python3 /chooser.py
