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

echo "Flatpak test passed: run scope, network policy, app-space audit and document forwarding"
