#!/usr/bin/env bash
# Updates tab: the settings app renders the live org.aurora.Update1 status and
# its action buttons. A fake bootc + a private session bus give the tab a real
# service to talk to, so this covers settings -> D-Bus -> service, not just the
# drawing code.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings -p aurora-updated

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-settings-updates.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

TMP="$(mktemp -d /tmp/aurora-updates-tab.XXXXXX)"
HOME_DIR="$TMP/home"
mkdir -p "$HOME_DIR" "$TMP/state"

cat >"$TMP/bootc" <<'FAKE'
#!/usr/bin/env bash
set -eu
case "${1:-} ${2:-}" in
    "status --json")
        printf '{"status":{"booted":{"image":{"version":"v0.0.5-beta.11"}},"staged":null}}\n'
        ;;
    "upgrade --check")
        if [[ -f "$0.fail" ]]; then echo offline >&2; exit 2; fi
        echo "Update available for: docker://ghcr.io/whitecostume/aurora:beta"
        echo "  Version: v0.0.5-beta.12"
        exit 0
        ;;
    *) exit 0 ;;
esac
FAKE
chmod +x "$TMP/bootc"

cat >"$TMP/flatpak" <<'FAKE'
#!/bin/sh
if [ "$1" = --system ]; then
    printf 'app/org.example.App/x86_64/stable\n'
else
    printf 'error: user remote unavailable\n' >&2
    exit 1
fi
FAKE
chmod +x "$TMP/flatpak"

export AURORA_UPDATE_BUS=session
export AURORA_BOOTC="$TMP/bootc"
export AURORA_FLATPAK="$TMP/flatpak"
export AURORA_UPDATE_STATE="$TMP/state/status.json"
export AURORA_SKIP_SIGNATURE=1
export AURORA_UPDATE_ALLOW_DEV=1

COMP_PID=""
APP_PID=""
SERVICE_PID=""
COMP_LOG="$(mktemp)"

cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    [[ -n "$SERVICE_PID" ]] && kill "$SERVICE_PID" 2>/dev/null || true
    rm -f "$COMP_LOG"
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# One private bus hosts the update service and is what the settings app talks
# to; run the whole scene inside it.
SOCKET="wayland-updates-$$-$RANDOM"
cat >"$TMP/scene.sh" <<'SCENE'
set -euo pipefail
"$CARGO_TARGET_DIR/debug/aurora-updated" >"$TMP/service.log" 2>&1 &
SERVICE_PID=$!
echo "$SERVICE_PID" >"$TMP/service.pid"
for _ in $(seq 1 200); do
    if dbus-send --session --print-reply --dest=org.aurora.Update1 \
        /org/aurora/Update1 org.aurora.Update1.GetStatus >/dev/null 2>&1; then
        break
    fi
    sleep 0.02
done
probe() {
    dbus-send --session --print-reply=literal --dest=org.aurora.Update1 \
        /org/aurora/Update1 "org.aurora.Update1.$1"
}
status=$(probe CheckSystem)
grep -q '"update_available":true' <<<"$status"
grep -q '"available":"v0.0.5-beta.12"' <<<"$status"
grep -q '"flatpak_checked":false' <<<"$status"
touch "$TMP/bootc.fail"
status=$(probe CheckApps)
grep -q '"phase":"idle"' <<<"$status"
grep -q '"update_available":true' <<<"$status"
grep -q '"flatpak_checked":true' <<<"$status"
grep -q '"flatpak_updates":1' <<<"$status"
grep -q '"flatpak_check_failed":true' <<<"$status"
if probe CheckSystem >/dev/null 2>&1; then exit 1; fi
status=$(probe CheckApps)
grep -q '"phase":"failed"' <<<"$status"
grep -q '"flatpak_updates":1' <<<"$status"
rm "$TMP/bootc.fail"
status=$(probe CheckSystem)
grep -q '"phase":"idle"' <<<"$status"
grep -q '"flatpak_check_failed":true' <<<"$status"
SCENE

export TMP CARGO_TARGET_DIR HOME_DIR COMP_LOG
bus_pid=""
dbus-run-session -- bash -c "
    set -euo pipefail
    bash '$TMP/scene.sh'
    RUST_LOG='aurora_comp=info,smithay=error' \
        env HOME='$HOME_DIR' XDG_CONFIG_HOME='$HOME_DIR/.config' \
        '$CARGO_TARGET_DIR/debug/aurora-comp' \
        --backend headless --size 1440x900 \
        --socket '$SOCKET' \
        --screenshot '$OUT' \
        --screenshot-frame 150 \
        --exit-after-frames 260 \
        --no-xwayland \
        >'$COMP_LOG' 2>&1 &
    comp=\$!
    sleep 0.6
    env HOME='$HOME_DIR' XDG_CONFIG_HOME='$HOME_DIR/.config' WAYLAND_DISPLAY='$SOCKET' AURORA_LAYOUT_DUMP=1 \
        '$CARGO_TARGET_DIR/debug/aurora-settings' --updates >'$TMP/settings.log' 2>&1 &
    app=\$!
    wait \$comp || true
    kill \$app 2>/dev/null || true
    kill \$(cat '$TMP/service.pid') 2>/dev/null || true
"

if [[ ! -s "$OUT" ]]; then
    echo "Updates tab test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$TMP/settings.log" 2>/dev/null >&2
    exit 1
fi
if ! grep -q "mapped window" "$COMP_LOG"; then
    echo "Updates tab test failed: the settings window never mapped" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# Check that the tab renders the update status returned by the fake bootc.
ink="$(convert "$OUT" -crop 800x530+350+125 +repage -format %c histogram:info:- \
    | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0; if (r+g+b > 300) n += $1+0 }
        END { print n+0 }')"
(( ink > 2000 )) || {
    echo "Updates tab test failed: no readable text in the tab ($ink px)" >&2
    exit 1
}
grep -q 'settings-updates .* available=true' "$TMP/settings.log" || {
    echo "Updates tab test failed: Settings did not render the available update" >&2
    cat "$TMP/settings.log" >&2
    exit 1
}
grep -q 'page=About width=1118 height=684 nav=224 scale=1.25' "$TMP/settings.log" || {
    echo "Updates tab test failed: --updates did not route to unified About & Updates page" >&2
    cat "$TMP/settings.log" >&2
    exit 1
}
grep -q 'settings-about-rect name=about.update_download ' "$TMP/settings.log" || {
    echo "Updates tab test failed: Download action missing from unified About & Updates card" >&2
    cat "$TMP/settings.log" >&2
    exit 1
}

echo "Updates tab test passed: $OUT (ink=$ink)"
