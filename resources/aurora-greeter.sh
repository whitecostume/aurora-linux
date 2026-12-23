#!/usr/bin/env bash
# Start a DRM compositor dedicated to the login screen on this VT.
set -euo pipefail

uid=$(id -u)
if [[ "$uid" == 0 || "$(id -un)" != greetd || "${XDG_SEAT:-}" != seat0 ||
      ! "${XDG_VTNR:-}" =~ ^[1-5]$ || -z "${GREETD_SOCK:-}" || ! -S "$GREETD_SOCK" ||
      "${XDG_RUNTIME_DIR:-}" != "/run/user/$uid" ]]; then
    echo "Aurora greeter requires the local greetd PAM session" >&2
    exit 1
fi

# Greeters share the system account but need distinct compositor sockets.
# The session ID remains in the PAM environment for logind and libseat.
umask 077
greeter_runtime=$(mktemp -d "$XDG_RUNTIME_DIR/aurora-greeter-$XDG_VTNR.XXXXXX")
export XDG_RUNTIME_DIR="$greeter_runtime"
export LIBSEAT_BACKEND=logind WAYLAND_DISPLAY=wayland-aurora-0
export XDG_SESSION_TYPE=wayland
export XDG_CONFIG_HOME=/etc
unset DBUS_SESSION_BUS_ADDRESS AURORA_XWAYLAND_DISPLAY_FILE

children=()
cleanup() {
    if (( ${#children[@]} > 0 )); then
        kill -TERM "${children[@]}" 2>/dev/null || true
        wait "${children[@]}" 2>/dev/null || true
    fi
    rm -rf -- "$greeter_runtime"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

# Follow VBoxDRMClient before login as well as in aurora-session.
drm_args=()
if vm=$(systemd-detect-virt --vm 2>/dev/null) && [[ "$vm" != oracle ]]; then
    drm_args=(--drm-mode 1280x800)
fi

ready_fifo="$greeter_runtime/compositor-ready"
mkfifo -m 600 "$ready_fifo"
(AURORA_READY_FD=3 exec /usr/bin/aurora-comp --backend drm --no-xwayland "${drm_args[@]}" 3>"$ready_fifo") &
children+=("$!")
ready_line=""
read -r ready_line <"$ready_fifo" || true
rm -f "$ready_fifo"
[[ "$ready_line" == "READY=1" && -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || exit 1
/usr/bin/aurora-lock --greeter &
children+=("$!")
wait -n "${children[@]}"
