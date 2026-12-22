#!/usr/bin/env bash
# Flatpak integration: appd launches `flatpak run` (no nested bwrap), applies
# the network decision, audits the app's ~/.var/app space and never inherits
# trusted Wayland capabilities.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-appd

TMP="$(mktemp -d /tmp/aurora-flatpak-test.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT

export HOME="$TMP/home"
export XDG_STATE_HOME="$TMP/state"
export XDG_CONFIG_HOME="$TMP/config"
export AURORA_APPD_NO_CGROUP=1
export AURORA_NETWORK_PROMPTS=0
mkdir -p "$HOME" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME"

cat >"$TMP/flatpak" <<'FAKE'
#!/usr/bin/env bash
printf '%s\n' "$@" >"$FAKE_ARGS"
env >"$FAKE_ENV"
exit 0
FAKE
chmod +x "$TMP/flatpak"
export AURORA_FLATPAK="$TMP/flatpak"
export FAKE_ARGS="$TMP/args"
export FAKE_ENV="$TMP/env"

"$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id org.example.Flatpak

if [[ ! -s "$FAKE_ARGS" ]]; then
    echo "Flatpak test failed: fake flatpak was not invoked" >&2
    exit 1
fi
if ! grep -qx "run" "$FAKE_ARGS" \
    || ! grep -qx -- "--unshare=network" "$FAKE_ARGS" \
    || ! grep -qx -- "--socket=wayland" "$FAKE_ARGS" \
    || ! grep -qx -- "--die-with-parent" "$FAKE_ARGS" \
    || ! grep -qx "org.example.Flatpak" "$FAKE_ARGS"; then
    echo "Flatpak test failed: unexpected flatpak arguments" >&2
    cat "$FAKE_ARGS" >&2
    exit 1
fi
if grep -q -- "--unshare-user" "$FAKE_ARGS"; then
    echo "Flatpak test failed: appd nested bwrap around flatpak" >&2
    exit 1
fi

# The login entry point must select the same appd policy and never execute a
# desktop file directly. A fixture remote is not needed to assert the flags.
(
    export XDG_CONFIG_DIRS="$TMP/global" XDG_DATA_DIRS="$TMP/data"
    export XDG_CURRENT_DESKTOP=Aurora
    export XDG_DATA_HOME="$TMP/user-data" XDG_STATE_HOME="$TMP/startup-state"
    mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_CONFIG_DIRS/autostart" "$XDG_DATA_DIRS/applications"
    for id in org.example.Xdg org.example.Disabled org.example.OtherDesktop; do
        printf '[Desktop Entry]\nType=Application\nName=Startup\nExec=flatpak run %s\nX-Flatpak=%s\n' \
            "$id" "$id" >"$XDG_CONFIG_DIRS/autostart/$id.desktop"
    done
    printf 'NotShowIn=GNOME;Aurora;\n' >>"$XDG_CONFIG_DIRS/autostart/org.example.OtherDesktop.desktop"
    for id in org.example.Startup org.example.Manual; do
        printf '[Desktop Entry]\nType=Application\nName=Installed\nExec=flatpak run %s\nX-Flatpak=%s\n' \
            "$id" "$id" >"$XDG_DATA_DIRS/applications/$id.desktop"
    done
    printf '%s\n' '{"disabled_autostart":["org.example.Disabled"],"startup_apps":{"org.example.Startup":true,"org.example.Manual":false}}' \
        >"$XDG_CONFIG_HOME/aurora/settings.json"
    export AURORA_FLATPAK="$TMP/startup-flatpak"
    cat >"$AURORA_FLATPAK" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$@" >"$XDG_STATE_HOME/${!#}.args"
SH
    chmod +x "$AURORA_FLATPAK"
    "$CARGO_TARGET_DIR/debug/aurora-appd" autostart
    for id in org.example.Xdg org.example.Startup; do
        grep -Fxq run "$XDG_STATE_HOME/$id.args"
        grep -Fxq -- --unshare=network "$XDG_STATE_HOME/$id.args"
        grep -Fxq -- --die-with-parent "$XDG_STATE_HOME/$id.args"
    done
    test ! -e "$XDG_STATE_HOME/org.example.Disabled.args"
    test ! -e "$XDG_STATE_HOME/org.example.OtherDesktop.args"
    test ! -e "$XDG_STATE_HOME/org.example.Manual.args"
)

AUDIT="$XDG_STATE_HOME/aurora/audit/apps.log"
if [[ ! -s "$AUDIT" ]]; then
    echo "Flatpak test failed: no audit entry" >&2
    exit 1
fi
if ! grep -q '"program":"flatpak"' "$AUDIT" \
    || ! grep -q "/.var/app/org.example.Flatpak" "$AUDIT" \
    || ! grep -q '"tier":"user"' "$AUDIT"; then
    echo "Flatpak test failed: audit does not describe the Flatpak launch" >&2
    cat "$AUDIT" >&2
    exit 1
fi

# A user-selected network grant must reach Flatpak's own permission system.
cat >"$TMP/network.json" <<'JSON'
{"network": true}
JSON
"$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id org.example.Flatpak --policy "$TMP/network.json"
if ! grep -qx -- "--share=network" "$FAKE_ARGS" \
    || grep -qx -- "--unshare=network" "$FAKE_ARGS"; then
    echo "Flatpak test failed: policy did not switch the network mode" >&2
    cat "$FAKE_ARGS" >&2
    exit 1
fi

# The launcher and a D-Bus activated app may inherit different environments.
# Both should see the user's XWayland display without granting new X11 access.
(
    unset DISPLAY AURORA_XWAYLAND_DISPLAY_FILE
    export WAYLAND_DISPLAY=wayland-aurora-0 XDG_RUNTIME_DIR="$TMP/run"
    export AURORA_RUNTIME_DIR="$TMP/legacy"
    mkdir -m 700 "$XDG_RUNTIME_DIR" "$AURORA_RUNTIME_DIR"
    music() {
        "$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id com.qq.QQmusic
        ! grep -Eq '^--(no)?socket=(fallback-)?x11$|^--ozone-platform=' "$FAKE_ARGS" || exit 1
    }
    printf ':17' >"$XDG_RUNTIME_DIR/xwayland-display"
    printf ':35' >"$AURORA_RUNTIME_DIR/xwayland-display-$(id -u)"
    music
    grep -qx 'DISPLAY=:17' "$FAKE_ENV"
    printf ':42' >"$TMP/explicit"
    AURORA_XWAYLAND_DISPLAY_FILE="$TMP/explicit" music
    grep -qx 'DISPLAY=:42' "$FAKE_ENV"
    rm "$XDG_RUNTIME_DIR/xwayland-display"
    music
    grep -qx 'DISPLAY=:35' "$FAKE_ENV"
    printf ':+3' >"$AURORA_RUNTIME_DIR/xwayland-display-$(id -u)"
    music
    if grep -q '^DISPLAY=' "$FAKE_ENV"; then exit 1; fi
)

WAYLAND_DISPLAY=wayland-test "$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id com.visualstudio.code
if [[ "$(tail -3 "$FAKE_ARGS")" != $'com.visualstudio.code\n--wait\n--ozone-platform=wayland' ]]; then
    echo "Flatpak test failed: VS Code must wait for the Wayland window" >&2
    exit 1
fi
WAYLAND_DISPLAY=wayland-test "$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id com.visualstudio.code -- --ozone-platform=x11
if [[ "$(tail -3 "$FAKE_ARGS")" != $'com.visualstudio.code\n--wait\n--ozone-platform=x11' ]]; then
    echo "Flatpak test failed: VS Code ignored an explicit platform option" >&2
    exit 1
fi

# Pass the selected file through the Flatpak document portal as exactly one
# argument, even if its name contains whitespace or resembles an option.
relative_file='-demo 文档.docx'
touch "$TMP/$relative_file"
(
    cd "$TMP"
    "$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id org.example.Flatpak --file="./$relative_file"
)
grep -qx -- '--file-forwarding' "$FAKE_ARGS"
if [[ "$(tail -4 "$FAKE_ARGS")" != $'org.example.Flatpak\n@@\n'"$TMP/$relative_file"$'\n@@' ]]; then
    echo "Flatpak test failed: the selected file was not forwarded as one argument" >&2
    exit 1
fi
if "$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id org.example.Flatpak --file="$TMP/$relative_file" -- '@@'; then
    echo "Flatpak test failed: an application argument changed the forwarding markers" >&2
    exit 1
fi

# When a session bus is active, Flatpak launches route `DBUS_SESSION_BUS_ADDRESS`
# through `FlatpakBusGate` (`SniBusGate`) and add `--own-name=org.kde.*` so
# Electron/Qt Flatpaks can own `org.kde.StatusNotifierItem-<pid>-<seq>` while
# every other `org.kde.*` ownership request or method call is denied.
if command -v dbus-daemon >/dev/null 2>&1 && command -v dbus-send >/dev/null 2>&1; then
    cat >"$TMP/session.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$TMP/session.bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_type="method_call"/>
    <allow send_type="signal"/>
    <allow send_type="method_return"/>
    <allow send_type="error"/>
    <allow receive_type="method_call"/>
    <allow receive_type="signal"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
  </policy>
</busconfig>
EOF
    dbus-daemon --config-file="$TMP/session.conf" --nofork >"$TMP/dbus.log" 2>&1 &
    DBUS_PID=$!
    for _ in $(seq 1 50); do [[ -S "$TMP/session.bus" ]] && break; sleep 0.05; done
    [[ -S "$TMP/session.bus" ]] || { echo "Flatpak test failed: private dbus-daemon did not start" >&2; exit 1; }

    cat >"$TMP/flatpak-sni" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$@" >"$FAKE_ARGS"
printf '%s\n' "${DBUS_SESSION_BUS_ADDRESS:-}" >"$FAKE_BUS"
# 1) Valid SNI item name must succeed through SniBusGate.
out="$(dbus-send --session --print-reply \
    --dest=org.freedesktop.DBus /org/freedesktop/DBus \
    org.freedesktop.DBus.RequestName string:org.kde.StatusNotifierItem-42-1 uint32:0)"
grep -q "uint32 1" <<<"$out"
# 2) Arbitrary org.kde.* RequestName must be rejected with AccessDenied.
if err="$(dbus-send --session --print-reply \
    --dest=org.freedesktop.DBus /org/freedesktop/DBus \
    org.freedesktop.DBus.RequestName string:org.kde.kwalletd5 uint32:0 2>&1)"; then
    echo "expected AccessDenied for org.kde.kwalletd5 RequestName, got: $err" >&2
    exit 1
fi
grep -q "AccessDenied" <<<"$err"
# 3) Direct method call to non-SNI org.kde.* destination must be rejected.
if err2="$(dbus-send --session --print-reply \
    --dest=org.kde.kwalletd5 /modules/kwalletd5 \
    org.freedesktop.DBus.Peer.Ping 2>&1)"; then
    echo "expected AccessDenied for org.kde.kwalletd5 call, got: $err2" >&2
    exit 1
fi
grep -q "AccessDenied" <<<"$err2"
FAKE
    chmod +x "$TMP/flatpak-sni"
    (
        export AURORA_FLATPAK="$TMP/flatpak-sni"
        export FAKE_BUS="$TMP/fake-bus"
        export DBUS_SESSION_BUS_ADDRESS="unix:path=$TMP/session.bus"
        "$CARGO_TARGET_DIR/debug/aurora-appd" flatpak --id com.qq.QQ
    )
    kill "$DBUS_PID" 2>/dev/null || true
    wait "$DBUS_PID" 2>/dev/null || true

    grep -qx -- '--talk-name=org.kde.StatusNotifierWatcher' "$FAKE_ARGS"
    grep -qx -- '--own-name=org.kde.*' "$FAKE_ARGS"
    grep -q 'aurora-flatpak-bus-' "$TMP/fake-bus"
fi

echo "Flatpak test passed: run scope, network policy, app-space audit, SNI bus gate and document forwarding"
