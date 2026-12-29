#!/usr/bin/env bash
# Native Store reference scenes and Flatpak transactions over the real update service.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
if [[ "${AURORA_STORE_TEST_BUS:-}" != 1 ]]; then
    exec dbus-run-session -- env AURORA_STORE_TEST_BUS=1 "$ROOT/scripts/test-store.sh" "$@"
fi
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-store -p aurora-updated -p aurora-app-installer

OUT="$(realpath -m "${1:-out/store-v2}")"
mkdir -p "$OUT"
TMP="$(mktemp -d /tmp/aurora-store.XXXXXX)"
COMP= APP= TRANSACTIONS=
cleanup() {
    for pid in "$APP" "$COMP" "$TRANSACTIONS"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$TMP"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config" XDG_STATE_HOME="$TMP/state"
export XDG_DATA_HOME="$TMP/local-data"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$TMP/bin" "$TMP/meta" "$TMP/inventory"
export AURORA_STORE_URL="file://$TMP/catalog.json" AURORA_STORE_CACHE="$TMP/cache/index.json"
export AURORA_STORE_BUILTIN="$TMP/catalog.json" AURORA_STORE_APPSTREAM_BASE="file://$TMP/meta"
export AURORA_STORE_STATE_DUMP=1 AURORA_STORE_FIXTURE="$TMP"
export PATH="$TMP/bin:$PATH"

cat > "$TMP/catalog.json" <<'JSON'
{"featured":["org.gnome.Loupe"],"apps":[
  {"id":"org.gnome.Loupe","name":"Loupe","summary":"轻快、专注的图片查看器。","description":"查看本地图片，在图片之间快速切换，放大检视细节。","developer":"GNOME","categories":["Graphics"],"license":"GPL-3.0"},
  {"id":"org.mozilla.firefox","name":"Firefox","summary":"快速、注重隐私的网页浏览器。","developer":"Mozilla","categories":["Network"],"version":"146.0"},
  {"id":"org.gnome.TextEditor","name":"Text Editor","summary":"简单、易用的纯文本编辑器。","description":"编辑笔记、配置文件和其他纯文本。支持语法高亮以及查找与替换。","developer":"GNOME","version":"49.1","categories":["Productivity"],"license":"GPL-3.0"},
  {"id":"org.gnome.Showtime","name":"Showtime","summary":"专注看片的本地视频播放器。","categories":["Audio & Video"]},
  {"id":"org.gnome.Papers","name":"Papers","summary":"阅读和批注 PDF 文档。","categories":["Utility"]},
  {"id":"io.bassi.Amberol","name":"Amberol","summary":"轻松播放本地音乐。","categories":["Audio & Video"]}
]}
JSON
for theme in dark light; do
    convert "resources/assets/wallpapers/studio-$theme-2560x1600.png" -resize 624x390 "$TMP/$theme.png"
done
cat > "$TMP/meta/org.gnome.Loupe" <<JSON
{"releases":[{"version":"49.1","type":"stable"}],"screenshots":[
    {"caption":"深色界面","default":true,"sizes":[{"src":"file://$TMP/dark.png","width":"624"}]},
    {"caption":"浅色界面","sizes":[{"src":"file://$TMP/light.png","width":"624"}]}
]}
JSON
arch="$(uname -m)"
firefox="app/org.mozilla.firefox/$arch/stable"
editor="app/org.gnome.TextEditor/$arch/stable"
reset_inventory() {
    printf '%s\tFirefox\t145.0.2\tflathub\n' "$firefox" > "$TMP/inventory/user"
    printf 'app/io.bassi.Amberol/%s/stable\tAmberol\t2025.1\tflathub\n' "$arch" >> "$TMP/inventory/user"
    printf '%s\tText Editor\t49.0\tflathub\n' "$editor" > "$TMP/inventory/system"
    printf 'app/io.example.Outside/%s/stable\tOutside the catalogue\t1.0\tflathub\n' "$arch" >> "$TMP/inventory/system"
    printf '%s\n' "$firefox" > "$TMP/inventory/user-updates"
    printf '%s\n' "$editor" > "$TMP/inventory/system-updates"
}
reset_inventory

cat > "$TMP/bin/flatpak" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
base="$AURORA_STORE_FIXTURE"
printf '%s\n' "$*" >> "$base/flatpak.log"
scope="${1#--}"
shift
case "$1" in
    list)
        if [[ "$2" == --runtime ]]; then
            if [[ -f "$base/inventory/$scope-components" ]]; then cat "$base/inventory/$scope-components"; fi
        else
            cat "$base/inventory/$scope"
        fi
        ;;
    remote-ls)
        case "${!#}" in
            flathub) cat "$base/inventory/$scope-updates" ;;
            fedora) printf 'error: Unable to load summary from remote fedora\n' >&2; exit 1 ;;
            *) printf 'error: Unable to load summary from remote fedora\n' >&2; exit 1 ;;
        esac
        ;;
    remote-list)
        if [[ ! -e "$base/no-flathub" ]]; then printf 'flathub\n'; fi
        printf 'fedora\n'
        ;;
    remote-add)
        if [[ -e "$base/hold-remote-add" ]]; then
            sleep 120 &
            helper=$!
            printf '%s\n' "$$ $helper" > "$base/remote-add-pids"
            wait "$helper"
        fi
        if [[ -e "$base/no-flathub" ]]; then
            printf 'error: Flathub registration offline\n' >&2
            exit 1
        fi
        ;;
    install)
        ref="${!#}"
        if [[ -e "$base/hold-install" ]]; then
            printf '[####] 46%%\n'
            while [[ -e "$base/hold-install" ]]; do sleep .05; done
        fi
        if [[ -e "$base/install-fail" ]]; then printf 'error: Network unavailable\n' >&2; exit 1; fi
        printf '%s\tLoupe\t49.1\tflathub\n' "$ref" >> "$base/inventory/$scope"
        ;;
    uninstall)
        ref="${!#}"
        if [[ "$ref" == --unused ]]; then
            if [[ -e "$base/hold-unused" ]]; then
                printf '%s\n' "$$" > "$base/unused-pid"
                sleep 120
            fi
            exit 0
        fi
        while [[ -e "$base/hold-remove" ]]; do sleep .05; done
        awk -F '\t' -v ref="$ref" '$1 != ref && index($1, "app/" ref "/") != 1' \
            "$base/inventory/$scope" > "$base/inventory/remove.tmp"
        mv "$base/inventory/remove.tmp" "$base/inventory/$scope"
        ;;
    update)
        ref="${!#}"
        printf '[1/1] Updating… 46%%\n'
        if [[ -e "$base/update-slow" ]]; then sleep 1.6; fi
        if [[ -e "$base/update-fail" ]]; then rm "$base/update-fail"; exit 1; fi
        grep -Fqx -- "$ref" "$base/inventory/$scope-updates" || exit 2
        awk -v ref="$ref" '$0 != ref' "$base/inventory/$scope-updates" > "$base/inventory/update.tmp"
        mv "$base/inventory/update.tmp" "$base/inventory/$scope-updates"
        awk -F '\t' -v OFS='\t' -v ref="$ref" '$1 == ref { $3=($2=="Firefox" ? "146.0" : "49.1") } { print }' "$base/inventory/$scope" > "$base/inventory/version.tmp"
        mv "$base/inventory/version.tmp" "$base/inventory/$scope"
        ;;
    *) exit 2 ;;
esac
FAKE
chmod +x "$TMP/bin/flatpak"

export AURORA_UPDATE_BUS=session AURORA_UPDATE_ALLOW_DEV=1 AURORA_UPDATE_STATE="$TMP/state/update.json"
export AURORA_FLATPAK="$TMP/bin/flatpak"
# The service uses an absolute Flatpak executable. This read-only fixture
# lives in the current user's temporary directory for the whole test.
"$CARGO_TARGET_DIR/debug/aurora-updated" > "$TMP/service.log" 2>&1 &
SERVICE=$!
trap 'kill "$SERVICE" 2>/dev/null || true; wait "$SERVICE" 2>/dev/null || true; cleanup' EXIT
for _ in {1..50}; do
    if "$CARGO_TARGET_DIR/debug/aurora-update" status >/dev/null 2>&1; then break; fi
    sleep 0.1
done

fail() {
    echo "Store scene failed: $*" >&2
    tail -n 25 "$TMP/comp.log" "$TMP/app.log" "$TMP/service.log" "$TMP/transactions.log" "$TMP/flatpak.log" >&2
    exit 1
}
store_snapshot() {
    gdbus call --session --dest org.aurora.Store1 --object-path /org/aurora/Store1 \
        --method org.aurora.Store1.Snapshot 0 0
}
"$CARGO_TARGET_DIR/debug/aurora-store" --transactions > "$TMP/transactions.log" 2>&1 &
TRANSACTIONS=$!
for _ in {1..50}; do
    if store_snapshot >/dev/null 2>&1; then break; fi
    sleep .1
done
store_snapshot >/dev/null || fail 'transaction service missing'

wait_for_queue() {
    local filter=$1
    for _ in {1..100}; do
        if store_snapshot | grep -Eq -- "$filter"; then return; fi
        sleep .1
    done
    fail "queue snapshot did not match: $filter"
}

expect() { grep -Eq -- "$1" "$TMP/app.log" || fail "missing state: $1"; }
appearance() {
    python3 -c 'import json,sys; print(json.dumps({"text_size": 100, "hide_dock_on_maximize": False, "hide_topbar_on_maximize": False} | json.loads(sys.argv[1])))' "$1" \
        > "$XDG_CONFIG_HOME/aurora/settings.json"
}

render() {
    local scene="$1" click="$2" geometry="$3"
    shift 3
    local socket="wayland-store-$scene" frame="$OUT/$scene.png" size="1208x752" crop="1120x720"
    if [[ "$geometry" == narrow ]]; then size=888x632; crop=800x600; fi
    local options=()
    if [[ -n "$click" ]]; then
        local point
        for point in $click; do options+=(--test-click "$point"); done
    fi
    rm -f "$frame"
    AURORA_SESSION_FILE="$TMP/session-$scene" "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless --socket "$socket" --size "$size" --test-maximize \
        --test-click-frame "${CLICK_FRAME:-62}" --screenshot-frame "${CAPTURE_FRAME:-110}" --exit-after-frames "${END_FRAME:-130}" \
        --no-xwayland --screenshot "$frame" "${options[@]}" > "$TMP/comp.log" 2>&1 &
    COMP=$!
    wait_for_socket "$socket" || fail 'compositor socket missing'
    local launch=()
    if [[ "$scene" == runtime-* ]]; then launch+=(--updates); fi
    env WAYLAND_DISPLAY="$socket" "$@" "$CARGO_TARGET_DIR/debug/aurora-store" "${launch[@]}" > "$TMP/app.log" 2>&1 &
    APP=$!
    wait "$COMP" || fail 'headless compositor exited with an error'
    COMP=
    if [[ "${CLOSE_WINDOW:-0}" == 1 ]]; then
        if kill -0 "$APP" 2>/dev/null; then fail 'titlebar close did not exit the store'; fi
        wait "$APP" || fail 'store exited abnormally after closing the window'
    else
        kill "$APP" 2>/dev/null || true
        wait "$APP" 2>/dev/null || true
    fi
    APP=
    [[ -s "$frame" ]] || fail "missing $frame"
    convert "$frame" -crop "$crop+88+32" +repage "$frame"
    [[ "$(identify -format '%wx%h' "$frame")" == "$crop" ]] || fail "incorrect screenshot size"
}

appearance '{"language":"zh-CN"}'
render discover-dark '' reference
expect 'window=1118x684 page=Explore sidebar=192 toolbar=80 .*hero=862x228 .*grid_y=390 card_h=72 columns=2 rows=3'
cp "$TMP/catalog.json" "$TMP/catalog-original.json"
python3 - "$TMP/catalog.json" <<'PY'
import json
import sys
from pathlib import Path

path = Path(sys.argv[1])
catalog = json.loads(path.read_text())
catalog["apps"].extend(
    {"id": f"org.example.Scroll{i}", "name": f"Scroll fixture {i}", "categories": ["Utility"]}
    for i in range(20)
)
path.write_text(json.dumps(catalog))
PY
render discover-wheel '800,480,scroll' reference
expect 'page=Explore sidebar=192 toolbar=80 .*rows=13 .*scroll=[1-9]'
mv "$TMP/catalog-original.json" "$TMP/catalog.json"
render discover-offline '' reference AURORA_STORE_URL="file://$TMP/missing.json"
expect 'state=grid .*apps=26 source=cache'
render discover-builtin '' reference AURORA_STORE_URL="file://$TMP/missing.json" AURORA_STORE_CACHE="$TMP/no-cache/index.json"
expect 'state=grid .*apps=6 source=builtin'
render category-dark '1055,433' reference AURORA_STORE_CATEGORY=Graphics
expect 'state=grid .*card_h=72 columns=2 rows=1 visible=1 apps=1'
render search-dark '' reference AURORA_STORE_SEARCH=Showtime
expect 'state=grid .*visible=1 apps=1'
cat > "$TMP/bin/curl" <<'FAKE'
#!/usr/bin/env bash
case "${!#}" in
    https://flathub.org/api/v2/collection/popular)
        echo '{"hits":[{"app_id":"org.gnome.Loupe","name":"Loupe"}]}' ;;
    'https://flathub.org/api/v2/search?locale=zh-CN')
        [[ "$*" == *'"query":"QQ音乐"'* ]] || exit 22
        echo '{"hits":[{"app_id":"com.qq.QQmusic","name":"QQ Music"}]}' ;;
    *) exec /usr/bin/curl "$@" ;;
esac
FAKE
chmod +x "$TMP/bin/curl"
render search-flathub '400,245' reference AURORA_STORE_URL='' AURORA_STORE_SEARCH=QQ音乐 \
    AURORA_STORE_CACHE="$TMP/cache/online.json"
expect 'state=grid .*visible=1 apps=1'
expect 'state=detail id=com.qq.QQmusic'
rm "$TMP/bin/curl"
render empty-search '' reference AURORA_STORE_SEARCH=missing
expect 'state=empty'
render detail-with-screenshots-dark '' reference AURORA_STORE_SELECT=org.gnome.Loupe
expect 'toolbar=58 .*gallery_y=232 tile=356x200.25 .*shots=2 about_y=452.25'
CLICK_FRAME=100 CAPTURE_FRAME=160 END_FRAME=185 \
    render screenshot-viewer-dark '440,424 1018,700' reference AURORA_STORE_SELECT=org.gnome.Loupe
expect 'shots=2 .*viewer=1'
expect 'shots=2 .*viewer=2'
render detail-without-screenshots-dark '' reference AURORA_STORE_SELECT=org.gnome.TextEditor
expect 'state=detail id=org.gnome.TextEditor shots=0 about_y=198 installed=true'
render installed-dark '' reference AURORA_STORE_VIEW=installed
expect 'page=Installed sidebar=192 toolbar=80 state=installed list_y=144 row_h=66 rows=4'
mkdir -p "$TMP/local-data/aurora/appimages"
cat >"$TMP/local-data/aurora/appimages/Legacy Notes.json" <<'EOF'
{"name":"Legacy Notes","version":"1.2"}
EOF
touch "$TMP/local-data/aurora/appimages/Legacy Notes.AppImage"
render installed-appimage-dark '' reference AURORA_STORE_VIEW=installed \
    XDG_DATA_HOME="$TMP/local-data"
expect 'state=installed list_y=144 row_h=66 rows=5 .*removable=appimage/Legacy Notes'
render installed-appimage-confirm-dark '1080,243' reference AURORA_STORE_VIEW=installed \
    AURORA_STORE_SEARCH='Legacy Notes' XDG_DATA_HOME="$TMP/local-data"
expect 'confirm-remove=legacy-notes'
render installed-appimage-removed-dark '1080,243 803,426' reference AURORA_STORE_VIEW=installed \
    AURORA_STORE_SEARCH='Legacy Notes'
[[ ! -e "$TMP/local-data/aurora/appimages/Legacy Notes.AppImage" ]] || fail "confirmed AppImage removal did not run"
render installed-system-dark '458,150' reference AURORA_STORE_VIEW=installed AURORA_STORE_SEARCH=Outside
expect 'state=installed .*rows=1'
render updates-dark '' reference AURORA_STORE_VIEW=updates
expect 'page=Updates sidebar=192 toolbar=80 state=updates list_y=150 row_h=66 rows=2 pending=2 active=0 failed=0'

touch "$TMP/update-slow"
export CAPTURE_FRAME=48 END_FRAME=130
render update-progress-dark '' reference AURORA_STORE_VIEW=updates AURORA_STORE_UPDATE=org.mozilla.firefox
expect "ref=$firefox percent=46"
grep -Fxq -- "--user update -y --noninteractive --app -- $firefox" "$TMP/flatpak.log" || fail 'single update did not target the exact user ref'
grep -Fxq -- "$editor" "$TMP/inventory/system-updates" || fail 'single update mutated a system app'
for _ in {1..60}; do [[ -s "$TMP/inventory/user-updates" ]] || break; sleep 0.1; done
[[ ! -s "$TMP/inventory/user-updates" ]] || fail 'user update did not complete'
unset CAPTURE_FRAME END_FRAME
rm "$TMP/update-slow"

touch "$TMP/update-fail"
CAPTURE_FRAME=45 render update-failure-dark '' reference AURORA_STORE_VIEW=updates AURORA_STORE_UPDATE=org.gnome.TextEditor
expect 'state=updates .*rows=1 pending=1 active=0 failed=1'
render updates-current-dark '1155,187' reference AURORA_STORE_VIEW=updates
expect 'state=updates .*rows=0 pending=0 active=0 failed=0'
grep -Fxq -- "--system update -y --noninteractive --app -- $editor" "$TMP/flatpak.log" || fail 'all updates did not target the remaining system ref'

runtime="runtime/org.freedesktop.Platform/$arch/25.08"
printf '%s\tflathub\n' "${runtime#runtime/}" >"$TMP/inventory/system-components"
printf '%s\n' "$runtime" >"$TMP/inventory/system-updates"
render runtime-only '' reference
expect 'page=Updates .*rows=0 pending=1 .*runtime_rows=1'
render runtime-applied '' reference AURORA_STORE_UPDATE=org.freedesktop.Platform
expect 'page=Updates .*rows=0 pending=0'
grep -Fxq -- "--system update -y --noninteractive --runtime -- $runtime" "$TMP/flatpak.log" || fail 'runtime did not use its exact ref'
rm "$TMP/inventory/system-components"
render install-dark '' reference AURORA_STORE_SELECT=org.gnome.Loupe AURORA_STORE_INSTALL=org.gnome.Loupe
expect 'id=org.gnome.Loupe shots=2 .*installed=true'
grep -Fxq -- "--user install -y --noninteractive --or-update flathub app/org.gnome.Loupe/$arch/stable" "$TMP/flatpak.log" || fail 'install did not use the current account'
CAPTURE_FRAME=165 END_FRAME=195 \
    render remove-dark '1058,185 803,426' reference AURORA_STORE_SELECT=org.gnome.Loupe
expect 'id=org.gnome.Loupe shots=2 .*installed=false'
grep -Fxq -- "--user uninstall -y --noninteractive app/org.gnome.Loupe/$arch/stable" "$TMP/flatpak.log" || fail 'removal did not target the selected ref'
grep -Fxq -- '--user uninstall -y --noninteractive --unused' "$TMP/flatpak.log" || fail 'removal did not prune unused runtimes'
touch "$TMP/install-fail"
render install-failure-dark '' reference AURORA_STORE_SELECT=org.gnome.Loupe AURORA_STORE_INSTALL=org.gnome.Loupe \
    AURORA_STORE_RETRY_ON_FAILURE=1
loupe_log="$XDG_STATE_HOME/aurora/store-logs/org.gnome.Loupe"
papers_log="$XDG_STATE_HOME/aurora/store-logs/org.gnome.Papers"
grep -q 'Network unavailable' "$loupe_log" || fail 'install failure is missing from the log'
grep -F -c -- "--user install -y --noninteractive --or-update flathub app/org.gnome.Loupe/$arch/stable" "$TMP/flatpak.log" | grep -qx 3 || fail 'install retry did not run exactly once'
rm "$TMP/install-fail"
touch "$TMP/hold-install"
CLOSE_WINDOW=1 render queue-before-close '1190,49' reference \
    AURORA_STORE_VIEW=queue AURORA_STORE_INSTALL=org.gnome.Loupe
wait_for_queue '"percent":46'
render queue-reopened '' reference
expect 'page=Queue sidebar=192 toolbar=80 state=queue active=1 waiting=0 rows=1 list_y=104 row_h=66'
wait_for_queue '"percent":46'
rm "$TMP/hold-install"
wait_for_queue '"jobs":\[\],"queued":\[\]'
grep -Fq "app/org.gnome.Loupe/$arch/stable" "$TMP/inventory/user" || fail 'background install did not deploy'
grep -F -c -- "--user install -y --noninteractive --or-update flathub app/org.gnome.Loupe/$arch/stable" "$TMP/flatpak.log" | grep -qx 4 || fail 'reopening restarted the install'
reset_inventory

# A first-run registration failure must reach the same detail error and retry
# action as a download failure. Simulate coming back online before the click.
touch "$TMP/no-flathub"
render install-registration-failure-dark '' reference AURORA_STORE_SELECT=org.gnome.Loupe \
    AURORA_STORE_INSTALL=org.gnome.Loupe
expect 'install_failed=true .*state=detail id=org.gnome.Loupe'
wait_for_queue '"failures":\{.*"org.gnome.Loupe":\{.*"line":"error: Flathub registration offline"'
grep -Fq 'Flathub registration offline' "$loupe_log" || fail 'registration failure is missing from the log'
rm "$TMP/no-flathub"
render install-registration-retry-dark '1154,185' reference AURORA_STORE_SELECT=org.gnome.Loupe
expect 'state=detail id=org.gnome.Loupe .*installed=true'
reset_inventory

touch "$TMP/install-fail"
render install-parallel-failure-dark '' reference AURORA_STORE_VIEW=queue \
    AURORA_STORE_INSTALL=org.gnome.Loupe,org.gnome.Papers
wait_for_queue '"jobs":\[\],"queued":\[\]'
for log in "$loupe_log" "$papers_log"; do
    [[ "$(stat -c %a "$log")" == 600 ]] || fail 'install log is not private'
    grep -Fq "app/${log##*/}/$arch/stable" "$log" || fail 'the log did not capture its app'
    grep -Fq 'Network unavailable' "$log" || fail 'parallel install error is missing'
done
rm "$TMP/install-fail"
cat > "$TMP/bin/log-recorder" <<'RECORDER'
#!/bin/bash
printf '%s\n' "$1" > "$AURORA_STORE_FIXTURE/opened-log"
RECORDER
chmod +x "$TMP/bin/log-recorder"
render install-parallel-log-dark '1058,185' reference AURORA_STORE_SELECT=org.gnome.Papers \
    AURORA_STORE_EDITOR="$TMP/bin/log-recorder"
[[ "$(cat "$TMP/opened-log")" == "$papers_log" ]] || fail 'the detail opened another app’s log'

cancel_transaction() {
    gdbus call --session --dest org.aurora.Store1 --object-path /org/aurora/Store1 \
        --method org.aurora.Store1.Cancel "$1" >/dev/null
}

touch "$TMP/no-flathub" "$TMP/hold-remote-add"
render queue-registration-active-dark '' reference AURORA_STORE_VIEW=queue \
    AURORA_STORE_INSTALL=org.gnome.Loupe
[[ -s "$TMP/remote-add-pids" ]] || fail 'remote registration did not start'
read -r remote_add helper < "$TMP/remote-add-pids"
render queue-registration-waiting-dark '' reference AURORA_STORE_VIEW=queue \
    AURORA_STORE_INSTALL=org.gnome.Papers
wait_for_queue '"jobs":\[\{"kind":"Install","id":"org.gnome.Loupe".*"id":"org.gnome.Papers"'
cancel_transaction org.gnome.Papers
wait_for_queue '"jobs":\[\{"kind":"Install","id":"org.gnome.Loupe".*"queued":\[\].*"Cancelled":"Papers"'
cancel_transaction org.gnome.Loupe
wait_for_queue '"jobs":\[\],"queued":\[\].*"Cancelled":"Loupe"'
[[ ! -e "/proc/$remote_add" ]] || fail 'the cancelled remote registration was not reaped'
if [[ -r "/proc/$helper/status" ]]; then
    grep -Eq '^State:\s+Z' "/proc/$helper/status" || fail 'remote registration helper still running'
fi
rm "$TMP/no-flathub" "$TMP/hold-remote-add"

touch "$TMP/hold-unused"
render queue-unused-active-dark '' reference AURORA_STORE_VIEW=queue \
    AURORA_STORE_REMOVE=org.mozilla.firefox
[[ -s "$TMP/unused-pid" ]] || fail 'unused runtime cleanup did not start'
unused_pid="$(cat "$TMP/unused-pid")"
cancel_transaction org.mozilla.firefox
wait_for_queue '"jobs":\[\],"queued":\[\].*"Removed":"Firefox"'
[[ ! -e "/proc/$unused_pid" ]] || fail 'the cancelled cleanup was not reaped'
! grep -Fq "$firefox" "$TMP/inventory/user" || fail 'app removal was reported before it completed'
rm "$TMP/hold-unused"
reset_inventory

touch "$TMP/hold-install" "$TMP/hold-remove"
render queue-remove-waiting-dark '' reference AURORA_STORE_VIEW=queue \
    AURORA_STORE_INSTALL=org.gnome.Loupe AURORA_STORE_REMOVE=org.mozilla.firefox
expect 'page=Queue sidebar=192 toolbar=80 state=queue active=1 waiting=1 rows=2 list_y=104 row_h=66'
wait_for_queue '"queued":\[\{"kind":"Remove"'
rm "$TMP/hold-install"
wait_for_queue '"jobs":\[\{"kind":"Remove"'
render queue-remove-active-dark '' reference
expect 'page=Queue sidebar=192 toolbar=80 state=queue active=1 waiting=0 rows=1 list_y=104 row_h=66'
rm "$TMP/hold-remove"
wait_for_queue '"jobs":\[\],"queued":\[\]'
reset_inventory

touch "$TMP/hold-install"
render queue-dark '140,250 1143,350' reference \
    AURORA_STORE_INSTALL=org.gnome.Loupe,org.gnome.Papers,org.gnome.Showtime
expect 'page=Queue sidebar=192 toolbar=80 state=queue active=2 waiting=1 rows=3 list_y=104 row_h=66'
expect 'page=Queue sidebar=192 toolbar=80 state=queue active=2 waiting=0 rows=2'
rm "$TMP/hold-install"
wait_for_queue '"jobs":\[\],"queued":\[\]'
reset_inventory

appearance '{"dark":false,"language":"zh-CN"}'
render discover-light '' reference
render detail-with-screenshots-light '' reference AURORA_STORE_SELECT=org.gnome.Loupe
render detail-without-screenshots-light '' reference AURORA_STORE_SELECT=org.gnome.TextEditor
render installed-light '' reference AURORA_STORE_VIEW=installed
render detail-800x600 '' narrow AURORA_STORE_SELECT=org.gnome.Loupe
expect 'window=798x564 page=Explore sidebar=154 toolbar=58 .*shots=2'

for accent in 0 1 2 3; do
    appearance "{\"accent\":$accent,\"reduce_motion\":true,\"reduce_transparency\":true,\"language\":\"zh-CN\"}"
    render "updates-accent-$accent" '' reference AURORA_STORE_VIEW=updates
    expect 'page=Updates .*rows=2 pending=2 active=0 failed=0'
    touch "$TMP/hold-install"
    render "queue-accent-$accent" '140,250' reference AURORA_STORE_INSTALL=org.gnome.Loupe,org.gnome.Papers,org.gnome.Showtime
    expect 'page=Queue sidebar=192 toolbar=80 state=queue active=2 waiting=1 rows=3 list_y=104 row_h=66'
    rm "$TMP/hold-install"
    wait_for_queue '"jobs":\[\],"queued":\[\]'
    reset_inventory
done
appearance '{"dark":false,"language":"zh-CN"}'
render updates-light '' reference AURORA_STORE_VIEW=updates
expect 'state=updates .*rows=2 pending=2 active=0 failed=0'
touch "$TMP/hold-install"
render queue-light '140,250' reference AURORA_STORE_INSTALL=org.gnome.Loupe,org.gnome.Papers,org.gnome.Showtime
expect 'page=Queue sidebar=192 toolbar=80 state=queue active=2 waiting=1 rows=3 list_y=104 row_h=66'
rm "$TMP/hold-install"
wait_for_queue '"jobs":\[\],"queued":\[\]'
echo "Store scenes passed ($OUT)"
