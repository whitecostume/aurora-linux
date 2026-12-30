#!/usr/bin/env bash
# Use a verified Type 2 runtime as in test-appimage-runtime.sh. Only test
# handlers and synthetic files are present in the isolated desktop database.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=${CARGO_TARGET_DIR:-$PWD/target}/debug
tmp=$(mktemp -d)
export HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/config" XDG_CONFIG_DIRS="$tmp/etc"
export XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export XDG_DATA_DIRS="$tmp/share" XDG_CURRENT_DESKTOP=Aurora XDG_DESKTOP_PORTAL_DIR="$tmp/portals"
export GSETTINGS_SCHEMA_DIR=/usr/share/glib-2.0/schemas AURORA_APPD_NO_CGROUP=1 AURORA_DEV_UNSIGNED=1
export WAYLAND_DISPLAY=wayland-appimage-test AURORA_SESSION_FILE="$tmp/session"
unset AURORA_NETWORK_PROMPTS
mkdir -p "$HOME/Downloads" "$HOME/Pictures" "$tmp/portals" "$tmp/etc" "$tmp/config" "$tmp/share/applications" "$tmp/payload" "$tmp/bin"
mkdir -m 700 "$tmp/run"
export bin tmp
cleanup(){
    if (( $? )); then tail -n 20 "$tmp/"*.log >&2 || true; fi
    for mount in "$tmp/run/doc" "$tmp/run/aurora/doc"; do fusermount3 -uz "$mount" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
cat >"$tmp/browser" <<'SH'
#!/bin/sh
printf '%s\n' "$@" >> "$HOME/links"
printf '%s' "${XDG_ACTIVATION_TOKEN:?missing activation token}" >"$HOME/token"
SH
chmod +x "$tmp/browser"
cat >"$tmp/share/applications/test-browser.desktop" <<EOF
[Desktop Entry]
Name=Test Browser
Type=Application
Exec=$tmp/browser %u
MimeType=x-scheme-handler/http;x-scheme-handler/https;text/html;
EOF
cat >"$tmp/config/mimeapps.list" <<'EOF'
[Default Applications]
x-scheme-handler/https=test-browser.desktop;
x-scheme-handler/http=test-browser.desktop;
EOF
update-desktop-database "$tmp/share/applications"
mkdir -p "$tmp/config/aurora/policies"
echo '{"network":true}' > "$tmp/config/aurora/policies/desktoptest.json"
cp resources/portals/aurora.portal "$tmp/portals/"
ln -s "$bin/aurora-appd" "$tmp/bin/aurora-appd"
cp "$bin/aurora-portal" "$tmp/bin/"
printf '{"language":"zh-CN","reduce_motion":true}' >"$tmp/config/aurora/settings.json"
echo sample >"$HOME/Downloads/report 1.txt"
echo private >"$HOME/Downloads/secret"
cat >"$tmp/bin/aurora-picker" <<'SH'
#!/bin/sh
set -eu
test "$1" = --start && test "$2" = "$HOME" && test "$3" = --out
test -d "$2/Pictures" && test -d "$2/Downloads"
echo picker >>"$tmp/calls"
if [ "$(wc -l < "$tmp/calls")" = 1 ]; then exec "$bin/aurora-picker" "$@"; fi
printf '%s' "$HOME/Downloads/report 1.txt" >"$4"
SH
cat >"$tmp/payload/AppRun" <<'PY'
#!/usr/bin/python3
import os
from gi.repository import Gio,GLib
from pathlib import Path
assert os.getenv("GTK_USE_PORTAL")=="1"
assert not Path.home().joinpath("Downloads").exists()
bus=Gio.bus_get_sync(Gio.BusType.SESSION,None)
dest="org.freedesktop.portal.Desktop"
path="/org/freedesktop/portal/desktop"
iface="org.freedesktop.portal.FileChooser"
def call(i,m,args):
    return bus.call_sync(dest,path,i,m,args,None,Gio.DBusCallFlags.NONE,5000,None).unpack()
if Path("/app/home/offline").exists():
    try:
        call("org.freedesktop.portal.OpenURI","OpenURI",GLib.Variant("(ssa{sv})",("","https://offline.example.invalid/",{})))
    except GLib.Error as e:
        assert "AccessDenied" in str(e),e
    else:
        raise AssertionError("offline launch opened a web link")
    print("offline web access denied",flush=True)
    raise SystemExit(0)
version=call("org.freedesktop.DBus.Properties","Get",GLib.Variant("(ss)",(iface,"version")))[0]
print("chooser version",version,flush=True)
loop=GLib.MainLoop()
response=[]
def result(conn,sender,path,iface,member,params):
    response.append(params.unpack())
    loop.quit()
bus.signal_subscribe(None,"org.freedesktop.portal.Request","Response",None,None,0,result)
print(call(iface,"OpenFile",GLib.Variant("(ssa{sv})",("","Upload",{"handle_token":GLib.Variant("s","upload"),"multiple":GLib.Variant("b",True)}))),flush=True)
GLib.timeout_add_seconds(6,loop.quit)
loop.run()
print(response,flush=True)
code,options=response[0]
assert code==0
uri,=options["uris"]
assert uri=="file:///app/home/portal/report%201.txt",uri
selected=Path(Gio.File.new_for_uri(uri).get_path())
assert selected.read_text().strip()=="sample"
assert not selected.with_name("secret").exists()
try:
    with selected.open("r+b"):
        raise AssertionError("opening a document granted write access")
except PermissionError:
    pass
# GTK 3 native dialogs must reach the same backend instead of showing
# a second file browser rooted in /app/home.
import ctypes as ct
gtk=ct.CDLL("libgtk-3.so.0")
gtk.gtk_init(None,None)
gtk.gtk_file_chooser_native_new.restype=ct.c_void_p
dialog=ct.c_void_p(gtk.gtk_file_chooser_native_new(b"Upload",None,0,None,None))
assert gtk.gtk_native_dialog_run(dialog)==-3
gtk.gtk_file_chooser_get_filename.restype=ct.c_char_p
assert Path(os.fsdecode(gtk.gtk_file_chooser_get_filename(dialog))).read_text().strip()=="sample"
gtk.gtk_native_dialog_destroy(dialog)
print("GTK native chooser passed",flush=True)
import subprocess
subprocess.run(["xdg-open","https://web.example.invalid/mail?a=1&b=two%20words#inbox"],check=True)
print("web link handed off",flush=True)
for url in ("file:///etc/passwd","javascript:alert(1)"):
    try:
        call("org.freedesktop.portal.OpenURI","OpenURI",GLib.Variant("(ssa{sv})",("",url,{})))
    except GLib.Error as e:
        assert "AccessDenied" in str(e),e
    else:
        raise AssertionError("non-web scheme allowed")

PY
chmod +x "$tmp/payload/AppRun" "$tmp/bin/aurora-picker"
mksquashfs "$tmp/payload" "$tmp/fs" -noappend -processors 1 -no-progress -all-root >/dev/null
cat "${1:?supply a Type 2 runtime}" "$tmp/fs" >"$tmp/DesktopTest.AppImage"
"$bin/aurora-appimage" install "$tmp/DesktopTest.AppImage"
dbus-run-session -- bash -eu <<'SH'
"$bin/aurora-comp" --backend headless --size 1440x900 --no-xwayland --socket "$WAYLAND_DISPLAY" --test-place 96,96 --exit-after-frames 520 --test-click-frame 112 --test-click 160,300 --test-click 350,274 --test-click 666,577 >"$tmp/comp.log" 2>&1 &
comp=$!
trap 'kill "$comp" ${portal:-} ${front:-} 2>/dev/null || true; wait || true' EXIT
sleep .4
"$tmp/bin/aurora-portal" >"$tmp/backend.log" 2>&1 &
portal=$!
gdbus wait --session --timeout 10 org.freedesktop.impl.portal.desktop.aurora
/usr/libexec/xdg-desktop-portal --verbose >"$tmp/front.log" 2>&1 &
front=$!
gdbus wait --session --timeout 10 org.freedesktop.portal.Desktop
timeout 15 "$bin/aurora-appd" app-image --id desktoptest >"$tmp/client.log" 2>&1
cat "$tmp/client.log"
touch "$XDG_DATA_HOME/aurora/apps/desktoptest/home/offline"
echo '{"network":false}' >"$tmp/config/aurora/policies/desktoptest.json"
timeout 8 "$bin/aurora-appd" app-image --id desktoptest >"$tmp/offline.log" 2>&1
grep -q 'offline web access denied' "$tmp/offline.log"
[[ $(grep -cx picker "$tmp/calls") == 2 ]]
for _ in {1..30}; do [[ ! -s "$HOME/links" ]] || break; sleep .05; done
[[ $(cat "$HOME/links") == 'https://web.example.invalid/mail?a=1&b=two%20words#inbox' ]]
test -s "$HOME/token"
echo 'AppImage OpenFile, GTK, web handoff and offline restrictions passed'
SH
