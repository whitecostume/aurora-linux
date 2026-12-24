#!/bin/sh
# Start the Aurora desktop session.
#
# greetd runs this with `--authenticated` after PAM authenticates a user.
# Existing installations may still start it through `aurora-session@.service`
# and show the boot lock first. Once authenticated, both paths start the exact
# same systemd user unit graph (`aurora-session.target`) with zero sleep
# polling.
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

# The shell, lock client and IME are started by the user session units and
# resolve their sockets from XDG_RUNTIME_DIR, so the variable must survive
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
# The portal needs both exported Flatpak handlers and the system MIME database,
# even when a login profile supplies only a custom data directory.
for dir in /var/lib/flatpak/exports/share "$XDG_DATA_HOME/flatpak/exports/share"; do
    case ":${XDG_DATA_DIRS:-}:" in
        *:"$dir":*) ;;
        *) XDG_DATA_DIRS="$dir${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}" ;;
    esac
done
for dir in /usr/local/share /usr/share; do
    case ":$XDG_DATA_DIRS:" in
        *:"$dir":*) ;;
        *) XDG_DATA_DIRS="$XDG_DATA_DIRS:$dir" ;;
    esac
done
export XDG_DATA_DIRS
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

# Hand the session environment to the user manager and start the unified user
# unit graph (`aurora-session.target` -> `graphical-session.target`,
# `aurora-shell.service`, `aurora-ime.service`, `aurora-polkit-agent.service`,
# `aurora-ai.service`, `aurora-store-transactions.service`,
# `aurora-vboxclient.service`). Both startup paths call this function only
# after the compositor has signaled readiness and authentication has succeeded.
start_session_units() {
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
    if [ "$environment_failed" = 1 ] || [ "${SESSION_STOPPING:-0}" = 1 ]; then
        return 1
    fi
    if ! systemctl --user start aurora-session.target; then
        return 1
    fi
    if [ "${SESSION_STOPPING:-0}" = 1 ]; then
        return 1
    fi
    # Second transaction: xdg-desktop-portal's Requisite=graphical-session.target
    # is satisfied only after aurora-session.target above has activated it.
    # Queue non-blocking so a slow portal backend never stalls the desktop.
    systemctl --user --no-block start xdg-desktop-portal.service xdg-document-portal.service ||
        echo "Aurora could not queue portal services" >&2
    if [ "${SESSION_STOPPING:-0}" = 0 ] && [ "$AURORA_SAFE_MODE" = 0 ]; then
        systemctl --user --no-block start aurora-autostart.service ||
            echo "Aurora could not queue login applications" >&2
    fi
    return 0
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

# Use a private FIFO for deterministic compositor readiness notification via
# AURORA_READY_FD (zero polling): the compositor writes `READY=1` after binding
# its Wayland, shell, notify and control sockets, or closing the fd on early
# exit immediately unblocks the reader with EOF.
if [ "$AUTHENTICATED" = 1 ]; then
    READY_FIFO="$RUNTIME_DIR/aurora-comp-ready.$$"
else
    READY_DIR="${AURORA_RUNTIME_DIR:-/run/aurora}"
    mkdir -p "$READY_DIR"
    READY_FIFO="$READY_DIR/aurora-comp-ready-$(id -u).$$"
fi
rm -f "$READY_FIFO"
mkfifo -m 600 "$READY_FIFO"

# Smithay creates a filesystem X11 socket with no abstract listener. Mode
# 0700 keeps other UIDs off the display while apps in this session can connect.
(umask 077; AURORA_READY_FD=3 exec /usr/bin/aurora-comp --backend drm $DRM_ARGS 3>"$READY_FIFO") 9>&- &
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

READY_LINE=""
read -r READY_LINE <"$READY_FIFO" || true
rm -f "$READY_FIFO"
if [ "$READY_LINE" != "READY=1" ] || [ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]; then
    forward_term
    wait "$COMPOSITOR_PID" 2>/dev/null || true
    exit 1
fi

# Legacy per-user template path: authenticate through the boot lock before
# starting any desktop shell or user session unit. Stop any stale shell from a
# prior crashed compositor so no panel can ever appear over the lock screen.
if [ "$AUTHENTICATED" = 0 ] && [ "${AURORA_SKIP_BOOT_LOCK:-0}" != 1 ] &&
    command -v aurora-lock >/dev/null 2>&1; then
    systemctl --user stop aurora-shell.service 2>/dev/null || true
    if ! aurora-lock --boot; then
        echo "boot lock failed; the desktop stays locked" >&2
        forward_term
        wait "$COMPOSITOR_PID" 2>/dev/null || true
        exit 1
    fi
fi

# Both paths bring up the exact same user session unit graph once unlocked.
SESSION_STARTED=1
if ! start_session_units || [ "${SESSION_STOPPING:-0}" = 1 ] ||
    ! kill -0 "$COMPOSITOR_PID" 2>/dev/null; then
    echo "Aurora could not start the user session services" >&2
    forward_term
    wait "$COMPOSITOR_PID" 2>/dev/null || true
    systemctl --user stop aurora-session.target 2>/dev/null || true
    exit 1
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
rm -f "$AURORA_XWAYLAND_DISPLAY_FILE"
# A deliberate desktop stop ends its user session target and transactions. On a
# legacy system-unit crash restart, stop only the shell so background store
# transactions survive while the next boot lock stays unobstructed.
if [ "$AUTHENTICATED" = 1 ] || [ "${SESSION_STOPPING:-0}" = 1 ] ||
    [ "$COMPOSITOR_STATUS" -eq 0 ]; then
    systemctl --user stop aurora-session.target 2>/dev/null || true
else
    systemctl --user stop aurora-shell.service 2>/dev/null || true
fi
if [ "${SESSION_STOPPING:-0}" = 1 ] || [ "$COMPOSITOR_STATUS" -eq 0 ]; then
    aurora-appd session-clean || echo "Could not clear the session failure counter" >&2
fi
exit "$COMPOSITOR_STATUS"
