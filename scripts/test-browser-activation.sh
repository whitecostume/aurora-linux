#!/usr/bin/env bash
# Exercise a real portal launch and the already-running browser's Wayland
# surface. Optionally put the browser probe inside an installed Flatpak.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=${CARGO_TARGET_DIR:-$PWD/target}/debug
runtime=$(realpath "${1:?Type 2 runtime}")
tmp=$(mktemp -d)
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export XDG_STATE_HOME="$tmp/state" WAYLAND_DISPLAY=wayland-browser AURORA_SESSION_FILE="$tmp/session"
export XDG_CURRENT_DESKTOP=Aurora XDG_DATA_DIRS="$tmp/share" XDG_DESKTOP_PORTAL_DIR="$tmp/portals"
export GSETTINGS_SCHEMA_DIR=/usr/share/glib-2.0/schemas
export AURORA_DEV_UNSIGNED=1 AURORA_APPD_NO_CGROUP=1
mkdir -p "$HOME" "$tmp/portals" "$tmp/share/applications" "$tmp/config/aurora/policies" "$tmp/app" "$tmp/probe"
mkdir -m700 "$tmp/run"
cleanup(){
    if (( $? )); then tail -n 8 "$tmp/"*.log >&2 || true; fi
    for mount in "$tmp/run/doc" "$tmp/run/aurora/doc"; do fusermount3 -uz "$mount" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
cp resources/portals/aurora.portal "$tmp/portals/"
cat >"$tmp/browser" <<'SH'
#!/bin/sh
set -eu
test "$1" = 'https://example.invalid/mail'
touch "$HOME/received"
if [ -e "$HOME/cold" ]; then
    exec "$HOME/../probe/browser" --app-id test.browser
fi
if [ -n "${XDG_ACTIVATION_TOKEN:-}" ]; then printf '%s' "$XDG_ACTIVATION_TOKEN" >"$HOME/../probe/token"; fi
SH
printf '#!/bin/sh\nexec xdg-open https://example.invalid/mail\n' > "$tmp/app/AppRun"
chmod +x "$tmp/app/AppRun" "$tmp/browser"
printf '[Desktop Entry]\nName=Test Browser\nType=Application\nExec=%s/browser %%u\nMimeType=x-scheme-handler/https;\n' "$tmp" >"$tmp/share/applications/browser.desktop"
printf '[Default Applications]\nx-scheme-handler/https=browser.desktop;\n' >"$tmp/config/mimeapps.list"
if [[ -n ${TEST_FLATPAK_ID:-} ]]; then
    echo 'StartupWMClass=test.browser' >> "$tmp/share/applications/browser.desktop"
fi
update-desktop-database "$tmp/share/applications"
echo '{"network":true}' >"$tmp/config/aurora/policies/mail.json"
mksquashfs "$tmp/app" "$tmp/fs" -noappend -processors 1 -no-progress -all-root >/dev/null
cat "$runtime" "$tmp/fs" >"$tmp/Mail.AppImage"
"$bin/aurora-appimage" install "$tmp/Mail.AppImage"
ln "$bin/aurora-test-client" "$tmp/probe/browser" 2>/dev/null || cp "$bin/aurora-test-client" "$tmp/probe/browser"
export tmp bin
dbus-run-session -- bash -eu <<'SH'
"$bin/aurora-comp" --backend headless --no-xwayland --socket "$WAYLAND_DISPLAY" --exit-after-ms 25000 >"$tmp/comp.log" 2>&1 &
comp=$!
trap 'kill "$comp" ${portal:-} ${front:-} ${browser:-} ${other:-} 2>/dev/null || true; wait || true' EXIT
sleep .35
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
portal=$!
gdbus wait --session --timeout 8 org.freedesktop.impl.portal.desktop.aurora
/usr/libexec/xdg-desktop-portal >"$tmp/front.log" 2>&1 &
front=$!
gdbus wait --session --timeout 8 org.freedesktop.portal.Desktop
if [[ -n ${COLD:-} ]]; then
    touch "$HOME/cold"
else
    cmd=("$tmp/probe/browser")
    if [[ -n ${TEST_FLATPAK_ID:-} ]]; then
        cmd=(flatpak run --user --unshare=network --socket=wayland --nosocket=x11 --filesystem="$tmp/probe:ro" --command="$tmp/probe/browser" "$TEST_FLATPAK_ID")
    fi
    "${cmd[@]}" --app-id test.browser --activation-file "$tmp/probe/token" >"$tmp/browser.log" 2>&1 &
    browser=$!
    for _ in {1..70}; do grep -q 'minimizing window' "$tmp/comp.log" && break; sleep .08; done
    grep -q 'minimizing window' "$tmp/comp.log"
fi
"$bin/aurora-test-client" --app-id "${SECOND_APP:-test.other}" >"$tmp/other.log" 2>&1 &
other=$!
sleep .8
snapshot(){
python3 - "$1" <<'PY'
import json,os,socket,sys
s=socket.socket(socket.AF_UNIX)
s.connect(os.environ["XDG_RUNTIME_DIR"]+"/aurora-control.sock")
f=s.makefile()
for req in [dict(kind="hello",min_version=2,max_version=2),dict(kind="snapshot")]:
    s.sendall((json.dumps(req)+"\n").encode())
    reply=json.loads(f.readline())
state=json.loads(reply["data"])
windows=state["windows"]
if os.getenv("COLD") and sys.argv[1]=="before":
    assert not any(w["app_id"]=="test.browser" for w in windows)
    print("cold start: no browser")
    raise SystemExit
w=min((w for w in windows if w["app_id"]=="test.browser"),key=lambda w:w["id"])
print(sys.argv[1],[(v["app_id"],v["active"],v["minimized"]) for v in windows])
if sys.argv[1]=="before" or os.getenv("SECOND_APP")=="test.browser":
    assert w["minimized"] and not w["active"] and windows[-1]["active"]
else:
    assert not w["minimized"] and w["active"] and windows[-1]["id"]==w["id"]
PY
}
snapshot before
if [[ -n ${TEST_FLATPAK_ID:-} ]]; then
    timeout 9 flatpak run --user --unshare=network --socket=wayland --nosocket=x11 --command=xdg-open "$TEST_FLATPAK_ID" https://example.invalid/mail
else
    timeout 9 "$bin/aurora-appd" app-image --id mail
fi
sleep .6
test -e "$HOME/received"
snapshot after
if [[ -z ${COLD:-} && ${SECOND_APP:-} != test.browser ]]; then
    grep -q 'restoring window' "$tmp/comp.log"
fi
SH
