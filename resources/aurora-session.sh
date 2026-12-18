#!/bin/sh
# Start the Aurora desktop session.
#
# greetd runs this after PAM authenticates a user. Existing installations
# may still start it through the systemd template and show the boot lock.
set -eu

PATH="/usr/bin:/usr/sbin:/usr/local/bin"
export PATH
SESSION_UID=$(id -u)
AUTHENTICATED=0
case "$#:${1:-}" in
    0:) ;;
    1:--authenticated)
        AUTHENTICATED=1
        ;;
    *)
        echo "usage: aurora-session [--authenticated]" >&2
        exit 2
        ;;
esac

if [ "$AUTHENTICATED" = 1 ]; then
    RUNTIME_DIR="/run/user/$SESSION_UID"
    if [ "$SESSION_UID" = 0 ] || [ "${XDG_RUNTIME_DIR:-}" != "$RUNTIME_DIR" ] ||
        [ ! -d "$RUNTIME_DIR" ] || [ "${XDG_SEAT:-}" != seat0 ] ||
        [ "$(loginctl show-session self --property=Service --value)" != greetd ]; then
        echo "Aurora requires an authenticated local greetd session" >&2
        exit 1
    fi
    # The Wayland sockets and the systemd user manager are shared by a UID.
    # Refuse a second graphical session before touching either one.
    umask 077
    exec 9>"$RUNTIME_DIR/aurora-session.lock"
    if ! flock -n 9; then
        echo "Aurora is already running for this account" >&2
        exit 1
    fi
    export AURORA_MULTI_USER=1 LIBSEAT_BACKEND=logind
    unset GREETD_SOCK
else
    RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
    mkdir -p "$RUNTIME_DIR"
    chmod 700 "$RUNTIME_DIR"
fi
export XDG_RUNTIME_DIR="$RUNTIME_DIR"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"

# The shell, lock client and IME are started by the compositor-adjacent units
# and resolve their sockets from XDG_RUNTIME_DIR, so the variable must survive
# into them.
export XDG_SESSION_TYPE=wayland
export XDG_CURRENT_DESKTOP=Aurora
export XDG_SESSION_DESKTOP=aurora
export AURORA_NETWORK_PROMPTS=1
# Settings and the startup service must resolve this login's configuration
# and installed applications identically, even when the user manager lingers.
export XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
export XDG_CONFIG_DIRS="${XDG_CONFIG_DIRS:-/etc/xdg}"
export XDG_DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
export XDG_DATA_DIRS="$XDG_DATA_HOME/flatpak/exports/share:/var/lib/flatpak/exports/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
# The compositor's default socket name; clients and the portal activation
# environment use it.
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-aurora-0}"
# The interface language and the session locale. The settings file is the
# interface choice; the wizard's input.json holds the locale, which may be a
# regional variant (en_GB) the interface does not translate. LANGUAGE follows
# the interface so new applications come up in it, while LANG keeps the
# chosen locale for dates and collation.
SETTINGS="${XDG_CONFIG_HOME:-$HOME/.config}/aurora/settings.json"
INPUT="${XDG_CONFIG_HOME:-$HOME/.config}/aurora/input.json"
UI_CODE=zh-CN
if [ -f "$SETTINGS" ]; then
    saved=$(sed -n 's/.*"language"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$SETTINGS" | head -n 1)
    [ -n "$saved" ] && UI_CODE="$saved"
fi
LOCALE=""
if [ -f "$INPUT" ]; then
    LOCALE=$(sed -n 's/.*"language"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$INPUT" | head -n 1)
fi
case "$UI_CODE" in
zh-CN) LANGUAGE_LIST="zh_CN:zh"; DEFAULT_LOCALE=zh_CN.UTF-8 ;;
en) LANGUAGE_LIST="en:en_US"; DEFAULT_LOCALE=en_US.UTF-8 ;;
ja) LANGUAGE_LIST="ja:ja_JP"; DEFAULT_LOCALE=ja_JP.UTF-8 ;;
it) LANGUAGE_LIST="it:it_IT"; DEFAULT_LOCALE=it_IT.UTF-8 ;;
de) LANGUAGE_LIST="de:de_DE"; DEFAULT_LOCALE=de_DE.UTF-8 ;;
fr) LANGUAGE_LIST="fr:fr_FR"; DEFAULT_LOCALE=fr_FR.UTF-8 ;;
es) LANGUAGE_LIST="es:es_ES"; DEFAULT_LOCALE=es_ES.UTF-8 ;;
ru) LANGUAGE_LIST="ru:ru_RU"; DEFAULT_LOCALE=ru_RU.UTF-8 ;;
pt-BR) LANGUAGE_LIST="pt_BR:pt"; DEFAULT_LOCALE=pt_BR.UTF-8 ;;
*) LANGUAGE_LIST="zh_CN:zh"; DEFAULT_LOCALE=zh_CN.UTF-8 ;;
esac
[ -z "$LOCALE" ] && LOCALE="$DEFAULT_LOCALE"
export LANG="$LOCALE"
export LANGUAGE="$LANGUAGE_LIST"

# Files and the file chooser share these XDG locations. Create them for
# existing accounts as well as accounts made by the installer.
if command -v xdg-user-dirs-update >/dev/null 2>&1; then
    xdg-user-dirs-update || echo "could not initialise XDG user directories" >&2
fi

# systemd's user manager reads environment.d at startup; writing the file
# covers the next login, and the import below covers the current one. New
# applications started by the user manager then inherit the same language.
ENV_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/environment.d"
mkdir -p "$ENV_DIR"
printf 'LANG=%s\nLANGUAGE=%s\n' "$LANG" "$LANGUAGE" \
    >"$ENV_DIR/50-aurora-locale.conf"

# Hand the session environment to the user manager and start the portal
# target once the compositor socket exists. `graphical-session.target` refuses
# manual starts, and xdg-desktop-portal requires it (Requisite=), so a unit
# that Wants= it is the only way to bring the frontend up. Running this in the
# background on the legacy boot-lock path keeps it off the compositor's
# startup path. The greetd path already waited for the socket below.
start_portals() {
    i=0
    while [ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] && [ "$i" -lt 100 ]; do
        i=$((i + 1))
        sleep 0.1
    done
    environment_failed=0
    if command -v dbus-update-activation-environment >/dev/null 2>&1; then
        dbus-update-activation-environment --systemd \
            WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_DESKTOP XDG_SESSION_TYPE XDG_RUNTIME_DIR \
            XDG_CONFIG_HOME XDG_CONFIG_DIRS XDG_DATA_HOME XDG_DATA_DIRS \
            LANG LANGUAGE AURORA_SAFE_MODE AURORA_NETWORK_PROMPTS ${XDG_SESSION_ID:+XDG_SESSION_ID} \
            AURORA_XWAYLAND_DISPLAY_FILE || environment_failed=1
    else
        systemctl --user import-environment \
            WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_DESKTOP XDG_SESSION_TYPE XDG_RUNTIME_DIR \
            XDG_CONFIG_HOME XDG_CONFIG_DIRS XDG_DATA_HOME XDG_DATA_DIRS \
            LANG LANGUAGE AURORA_SAFE_MODE AURORA_NETWORK_PROMPTS ${XDG_SESSION_ID:+XDG_SESSION_ID} \
            AURORA_XWAYLAND_DISPLAY_FILE || environment_failed=1
    fi
    if [ "$AUTHENTICATED" = 1 ] &&
        { [ "$environment_failed" = 1 ] || [ "${SESSION_STOPPING:-0}" = 1 ]; }; then
        return 1
    fi
    if ! systemctl --user start aurora-session.target && [ "$AUTHENTICATED" = 1 ]; then
        return 1
    fi
    if [ "${SESSION_STOPPING:-0}" = 1 ]; then return 1; fi
    # Second transaction: the frontend's Requisite=graphical-session.target is
    # satisfied only after the target above has started.
    # A Type=dbus frontend waits for GTK, PipeWire and other backends. Queue
    # it before the shell, then let D-Bus hold any early client calls until
    # the name is acquired. Never hold the desktop behind a backend timeout.
    systemctl --user --no-block start xdg-desktop-portal.service xdg-document-portal.service ||
        echo "Aurora could not queue portal services" >&2
}
# VBoxDRMClient updates the preferred mode when the host window changes.
# Keep software rendering costs down on other hypervisors.
DRM_ARGS=""
if VM=$(systemd-detect-virt --vm 2>/dev/null) && [ "$VM" != oracle ]; then
    DRM_ARGS="--drm-mode 1280x800"
fi

# The keyboard chosen in the wizard. The compositor reads XKB_DEFAULT_* from
# its environment when it creates the seat's keymap.
if [ -f "$INPUT" ]; then
    layout=$(sed -n 's/.*"keyboard"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$INPUT")
    if [ -n "$layout" ]; then
        export XKB_DEFAULT_LAYOUT="$layout"
    fi
fi

# The X11 display number is allocated by XWayland. Discard the previous
# session's ready marker before this compositor can publish its own.
if [ "$AUTHENTICATED" = 1 ]; then
    AURORA_XWAYLAND_DISPLAY_FILE="$RUNTIME_DIR/xwayland-display"
else
    AURORA_XWAYLAND_DISPLAY_FILE="${AURORA_RUNTIME_DIR:-/run/aurora}/xwayland-display-$(id -u)"
fi
export AURORA_XWAYLAND_DISPLAY_FILE
rm -f "$AURORA_XWAYLAND_DISPLAY_FILE"

# Mark entry before starting the compositor so even SIGKILL leaves evidence.
# A damaged settings file must never make recovery login impossible.
AURORA_SAFE_MODE=$(aurora-appd session-begin) || AURORA_SAFE_MODE=1
export AURORA_SAFE_MODE
if [ "$AURORA_SAFE_MODE" = 1 ]; then
    echo "Aurora safe mode: skipping login applications" >&2
fi

if [ "$AUTHENTICATED" = 0 ] && command -v systemctl >/dev/null 2>&1; then
    start_portals &
fi

# Smithay creates a filesystem X11 socket with no abstract listener. Mode
# 0700 keeps other UIDs off the display while apps in this session can connect.
(umask 077; exec /usr/bin/aurora-comp --backend drm $DRM_ARGS) 9>&- &
COMPOSITOR_PID=$!
COMPOSITOR_STATUS=0
SESSION_STARTED=0
SESSION_STOPPING=0

forward_term() {
    if [ "${SESSION_STOPPING:-0}" = 1 ]; then return; fi
    SESSION_STOPPING=1
    # Queue teardown before Wayland goes away. A blocking stop here would
    # hold the VT while user services wait for their Wayland clients.
    if [ "${SESSION_STARTED:-0}" = 1 ]; then
        systemctl --user --no-block stop aurora-session.target 2>/dev/null || true
    fi
    kill -TERM "$COMPOSITOR_PID" 2>/dev/null || true
}
trap forward_term TERM INT HUP

i=0
while [ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ] && [ "$i" -lt 300 ]; do
    kill -0 "$COMPOSITOR_PID" 2>/dev/null || exit 1
    i=$((i + 1))
    sleep 0.1
done
if [ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]; then
    forward_term
    wait "$COMPOSITOR_PID" 2>/dev/null || true
    exit 1
fi

# The shell is a systemd unit (`aurora-shell@%i.service`) so it keeps its
# sandboxing and restart policy, but it must not appear before the lock screen.
# Its ExecStartPre waits for this marker, which is written only after PAM
# accepted the password. Remove any marker left by a previous compositor run
# first, so a crash while unlocked does not start the new shell un-locked.
#
# This lives outside XDG_RUNTIME_DIR on purpose. The session is a system
# service (`init_t`), and SELinux denies it creating a regular file in the
# user's runtime dir (`user_tmp_t`), which killed the compositor at exactly the
# moment the lock screen was unlocked. `RuntimeDirectory=aurora` in the unit
# creates a var_run_t directory both services may use.
if [ "$AUTHENTICATED" = 0 ]; then
    UNLOCK_DIR="${AURORA_RUNTIME_DIR:-/run/aurora}"
    UNLOCK_MARKER="$UNLOCK_DIR/aurora-unlocked-$(id -u)"
    mkdir -p "$UNLOCK_DIR"
    rm -f "$UNLOCK_MARKER"
fi

# N1: the machine boots into the lock screen. The desktop is not started until
# PAM authenticates the account; a lock client that dies without a successful
# unlock means the session is handed back to systemd, which restarts the unit
# and locks again. Set AURORA_SKIP_BOOT_LOCK=1 for a kiosk-style session that
# must come up without a password (development and recovery only).
if [ "$AUTHENTICATED" = 0 ] && [ "${AURORA_SKIP_BOOT_LOCK:-0}" != 1 ] &&
    command -v aurora-lock >/dev/null 2>&1; then
    if ! aurora-lock --boot; then
        echo "boot lock failed; the desktop stays locked" >&2
        forward_term
        wait "$COMPOSITOR_PID" 2>/dev/null || true
        exit 1
    fi
fi
# The compositor publishes DISPLAY asynchronously and appd reads the marker
# on each launch. The Wayland shell has no X11 dependency. The legacy
# system service still waits for its original display marker.
if [ "$AUTHENTICATED" = 1 ]; then
    SESSION_STARTED=1
    if ! start_portals || [ "${SESSION_STOPPING:-0}" = 1 ] ||
        ! kill -0 "$COMPOSITOR_PID" 2>/dev/null ||
        ! systemctl --user start aurora-shell.service; then
        echo "Aurora could not start the user session services" >&2
        forward_term
        wait "$COMPOSITOR_PID" 2>/dev/null || true
        systemctl --user stop aurora-session.target 2>/dev/null || true
        exit 1
    fi
    if [ "$SESSION_STOPPING" = 0 ] && [ "$AURORA_SAFE_MODE" = 0 ]; then
        systemctl --user --no-block start aurora-autostart.service ||
            echo "Aurora could not queue login applications" >&2
    fi
else
    i=0
    while [ ! -s "$AURORA_XWAYLAND_DISPLAY_FILE" ] && [ "$i" -lt 30 ]; do
        i=$((i + 1))
        sleep 0.1
    done
    if ! : >"$UNLOCK_MARKER"; then
        echo "cannot write unlock marker $UNLOCK_MARKER" >&2
        forward_term
        wait "$COMPOSITOR_PID" 2>/dev/null || true
        exit 1
    fi
fi

# First login on a fresh install: run the setup wizard after the unlock, so
# the wizard is the first thing an authenticated user sees. The marker is
# written by the wizard when it finishes; a user who closes it keeps the
# marker absent and is offered it again next time.
FIRSTRUN_MARKER="${XDG_CONFIG_HOME:-$HOME/.config}/aurora/firstrun.json"
FIRSTRUN_PID=
if [ "${SESSION_STOPPING:-0}" != 1 ] && [ ! -f "$FIRSTRUN_MARKER" ] &&
    command -v aurora-firstrun >/dev/null 2>&1; then
    aurora-firstrun 9>&- &
    FIRSTRUN_PID=$!
fi

wait "$COMPOSITOR_PID" || COMPOSITOR_STATUS=$?
# The wizard runs in the session's process tree, outside the user services.
# Reap it even if the compositor crashed while the wizard was busy.
if [ -n "$FIRSTRUN_PID" ]; then
    kill -TERM "$FIRSTRUN_PID" 2>/dev/null || true
fi
# greetd sends the desktop's stderr to the VT. Leave a bounded diagnostic
# without forwarding window titles, client output or account details.
if [ "${SESSION_STOPPING:-0}" != 1 ] && [ "$COMPOSITOR_STATUS" -ne 0 ]; then
    first_run=0
    if [ -n "$FIRSTRUN_PID" ]; then first_run=1; fi
    marker=absent
    if [ -f "$FIRSTRUN_MARKER" ]; then marker=present; fi
    logger -t aurora-session -p user.err -- \
        "compositor exited status=$COMPOSITOR_STATUS first_run=$first_run marker=$marker" || true
fi
if [ "${SESSION_STOPPING:-0}" = 1 ]; then
    # An interrupted wait returns before the child exits. Hold the session
    # lock until the compositor has released its DRM devices and sockets.
    trap '' TERM INT HUP
    wait "$COMPOSITOR_PID" 2>/dev/null || true
fi
if [ -n "$FIRSTRUN_PID" ]; then
    wait "$FIRSTRUN_PID" 2>/dev/null || true
fi
if [ "$AUTHENTICATED" = 0 ]; then
    rm -f "$UNLOCK_MARKER"
fi
rm -f "$AURORA_XWAYLAND_DISPLAY_FILE"
# A deliberate desktop stop ends its transactions. Leave them running if the
# compositor failed and the system unit will immediately restart it.
if [ "$AUTHENTICATED" = 1 ] || [ "${SESSION_STOPPING:-0}" = 1 ] ||
    [ "$COMPOSITOR_STATUS" -eq 0 ]; then
    systemctl --user stop aurora-session.target 2>/dev/null || true
fi
if [ "${SESSION_STOPPING:-0}" = 1 ] || [ "$COMPOSITOR_STATUS" -eq 0 ]; then
    aurora-appd session-clean || echo "Could not clear the session failure counter" >&2
fi
exit "$COMPOSITOR_STATUS"
