#!/usr/bin/env bash
# RemoteDesktop portal: session creation, device selection, consent, keyboard
# and pointer injection through the compositor's control socket, and the
# portal-only gate that keeps ordinary clients from injecting input.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-picker \
    -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-remote-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-remote-desktop.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-remote-home.XXXXXX)"
SOCKET="wayland-remote-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
PORTAL_LOG="$(mktemp)"
DENY_LOG="$(mktemp)"
CONSENT_LOG="$(mktemp)"
XDP_LOG="$(mktemp)"
FRONT_LOG="$(mktemp)"
PORTAL_DIR=""
COMP_PID=""
CLIENT_PID=""
PORTAL_PID=""

cleanup() {
    [[ -n "$PORTAL_PID" ]] && kill "$PORTAL_PID" 2>/dev/null || true
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
    [[ -n "$PORTAL_DIR" ]] && rm -rf "$PORTAL_DIR"
    rm -f "$COMP_LOG" "$CLIENT_LOG" "$PORTAL_LOG" "$DENY_LOG" \
        "$CONSENT_LOG" "$XDP_LOG" "$FRONT_LOG"
}
trap cleanup EXIT

SERVICE="org.freedesktop.impl.portal.desktop.aurora"
OBJECT="/org/freedesktop/portal/desktop"
HANDLE="/org/freedesktop/portal/desktop/request/remote/1"
HANDLE2="/org/freedesktop/portal/desktop/request/remote/2"
HANDLE3="/org/freedesktop/portal/desktop/request/remote/3"
SESSION="/org/freedesktop/portal/desktop/session/remote/1"

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --exit-after-frames 1800 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" timeout 30s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1 &
CLIENT_PID=$!
sleep 0.8

cat >"$HOME_DIR/session.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_PORTAL_AUTO_APPROVE=1
"$PORTAL" >"$PORTAL_LOG" 2>&1 &
portal_pid=$!
trap 'kill "$portal_pid" 2>/dev/null || true; wait "$portal_pid" 2>/dev/null || true' EXIT

for _ in $(seq 1 200); do
    gdbus introspect --session --dest "$SERVICE" --object-path "$OBJECT" \
        >/dev/null 2>&1 && break
    sleep 0.02
done
if ! gdbus introspect --session --dest "$SERVICE" --object-path "$OBJECT" \
    >/dev/null 2>&1; then
    echo "RemoteDesktop test failed: portal did not appear" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi

call() {
    gdbus call --session --dest "$SERVICE" --object-path "$OBJECT" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" "${@:2}"
}

created=$(call CreateSession "$HANDLE" "$SESSION" "org.aurora.TestClient" "{}")
if [[ "$created" != *"uint32 0"* ]]; then
    echo "RemoteDesktop test failed: CreateSession -> $created" >&2
    exit 1
fi
selected=$(call SelectDevices "$HANDLE2" "$SESSION" "org.aurora.TestClient" \
    "{'types': <uint32 3>}")
if [[ "$selected" != *"uint32 0"* ]]; then
    echo "RemoteDesktop test failed: SelectDevices -> $selected" >&2
    exit 1
fi
started=$(call Start "$HANDLE3" "$SESSION" "org.aurora.TestClient" "" "{}")
if [[ "$started" != *"uint32 0"* ]] \
    || [[ "$started" != *"devices"*"uint32 3"* ]] \
    || [[ "$started" != *"clipboard_enabled"*"false"* ]]; then
    echo "RemoteDesktop test failed: Start -> $started" >&2
    exit 1
fi

call NotifyKeyboardKeycode "$SESSION" "{}" 28 1 >/dev/null
call NotifyKeyboardKeycode "$SESSION" "{}" 28 0 >/dev/null
call NotifyPointerMotion "$SESSION" "{}" 30.0 20.0 >/dev/null
call NotifyPointerButton "$SESSION" "{}" 272 1 >/dev/null
call NotifyPointerButton "$SESSION" "{}" 272 0 >/dev/null
call NotifyPointerAxis "$SESSION" "{}" 0.0 15.0 >/dev/null

gdbus call --session --dest "$SERVICE" --object-path "$SESSION" \
    --method org.freedesktop.impl.portal.Session.Close >/dev/null
# A closed session must ignore further input; the compositor log is the
# authority for whether anything was injected.
call NotifyKeyboardKeycode "$SESSION" "{}" 28 1 >/dev/null
SCRIPT

if ! env PORTAL="$CARGO_TARGET_DIR/debug/aurora-portal" \
    SERVICE="$SERVICE" OBJECT="$OBJECT" HANDLE="$HANDLE" HANDLE2="$HANDLE2" \
    HANDLE3="$HANDLE3" SESSION="$SESSION" PORTAL_LOG="$PORTAL_LOG" \
    WAYLAND_DISPLAY="$SOCKET" \
    dbus-run-session -- bash "$HOME_DIR/session.sh"; then
    echo "RemoteDesktop test failed: bus session failed" >&2
    cat "$PORTAL_LOG" >&2
    tail -20 "$COMP_LOG" >&2
    exit 1
fi

CLEAN_COMP=$(sed "s/$(printf '\033')\[[0-9;]*m//g" "$COMP_LOG")
if ! grep -q "injecting remote key" <<<"$CLEAN_COMP"; then
    echo "RemoteDesktop test failed: no key injection reached the compositor" >&2
    cat "$PORTAL_LOG" >&2
    grep -i "input\|key" <<<"$CLEAN_COMP" >&2 || true
    exit 1
fi
if grep -q "remote .* failed" "$PORTAL_LOG"; then
    echo "RemoteDesktop test failed: the portal reported a control failure" >&2
    cat "$PORTAL_LOG" >&2
    exit 1
fi
# Two key events (press + release) before Close; the post-close call must not
# add a third line.
KEYS=$(grep -c "injecting remote key" <<<"$CLEAN_COMP")
if [[ "$KEYS" -ne 2 ]]; then
    echo "RemoteDesktop test failed: expected 2 injected keys, saw $KEYS" >&2
    grep -i "injecting remote key" <<<"$CLEAN_COMP" >&2
    exit 1
fi

# An ordinary client must not be able to inject input.
set +e
XDG_RUNTIME_DIR="$RUNTIME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --inject-key \
    >"$DENY_LOG" 2>&1
DENY_STATUS=$?
set -e
if [[ "$DENY_STATUS" -ne 0 ]] || ! grep -q "input=rejected" "$DENY_LOG"; then
    echo "RemoteDesktop test failed: an ordinary client injected input" >&2
    cat "$DENY_LOG" >&2
    exit 1
fi
CLEAN_COMP=$(sed "s/$(printf '\033')\[[0-9;]*m//g" "$COMP_LOG")
if ! grep -q "refusing input injection from an untrusted control client" \
    <<<"$CLEAN_COMP"; then
    echo "RemoteDesktop test failed: the compositor logged no input refusal" >&2
    exit 1
fi

# Full frontend path: xdg-desktop-portal selects aurora.portal for
# RemoteDesktop, creates the session through our backend, starts it, and
# forwards key events. The Python helper holds one bus connection (so the
# session is not tied to an exiting gdbus process).
if python3 -c "import dbus, gi" >/dev/null 2>&1 \
    && [[ -x /usr/libexec/xdg-desktop-portal ]]; then
    PORTAL_DIR="$(mktemp -d /tmp/aurora-remote-portals.XXXXXX)"
    cp "$ROOT/resources/portals/aurora.portal" "$PORTAL_DIR/"
    cat >"$HOME_DIR/frontend.sh" <<'SCRIPT'
set -euo pipefail
export XDG_DESKTOP_PORTAL_DIR="$PORTAL_DIR"
export XDG_CURRENT_DESKTOP=Aurora
export AURORA_PORTAL_AUTO_APPROVE=1
"$PORTAL" >"$PORTAL_LOG" 2>&1 &
portal_pid=$!
trap 'kill "$portal_pid" 2>/dev/null || true' EXIT
gdbus wait --session --timeout 10 org.freedesktop.impl.portal.desktop.aurora
/usr/libexec/xdg-desktop-portal >"$XDP_LOG" 2>&1 &
xdp_pid=$!
trap 'kill "$portal_pid" "$xdp_pid" 2>/dev/null || true' EXIT
# Introspection before name ownership would auto-start a second frontend
# without the fixture's portal directory and desktop environment.
gdbus wait --session --timeout 10 org.freedesktop.portal.Desktop
python3 "$HELPER" >"$FRONT_LOG" 2>&1
SCRIPT
    if ! env PORTAL="$CARGO_TARGET_DIR/debug/aurora-portal" \
        XDP_LOG="$XDP_LOG" PORTAL_LOG="$PORTAL_LOG" \
        PORTAL_DIR="$PORTAL_DIR" FRONT_LOG="$FRONT_LOG" \
        HELPER="$ROOT/scripts/portal-remote-desktop.py" \
        WAYLAND_DISPLAY="$SOCKET" \
        dbus-run-session -- bash "$HOME_DIR/frontend.sh"; then
        echo "RemoteDesktop test failed: the frontend path failed" >&2
        cat "$FRONT_LOG" "$XDP_LOG" "$PORTAL_LOG" >&2
        exit 1
    fi
    if ! grep -q "^devices 3$" "$FRONT_LOG"; then
        echo "RemoteDesktop test failed: frontend Start returned no devices" >&2
        cat "$FRONT_LOG" >&2
        exit 1
    fi
    if ! grep -q "^clipboard True$" "$FRONT_LOG"; then
        echo "RemoteDesktop test failed: frontend Start did not enable the clipboard" >&2
        cat "$FRONT_LOG" >&2
        exit 1
    fi
    CLEAN_COMP=$(sed "s/$(printf '\033')\[[0-9;]*m//g" "$COMP_LOG")
    KEYS=$(grep -c "injecting remote key" <<<"$CLEAN_COMP")
    if [[ "$KEYS" -ne 4 ]]; then
        echo "RemoteDesktop test failed: frontend keys did not reach the compositor (saw $KEYS)" >&2
        grep -i "injecting remote key" <<<"$CLEAN_COMP" >&2
        exit 1
    fi
else
    echo "RemoteDesktop test: skipping the xdg-desktop-portal frontend phase"
fi

# Consent card: click Allow, then Deny, and check the picker exit statuses.
run_consent() {
    local click="$1"
    local expected="$2"
    local log="$3"
    local socket="wayland-consent-$$-$RANDOM"
    local comp_pid picker_status
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --exit-after-frames 150 \
        --test-click "$click" \
        >"$log" 2>&1 &
    comp_pid=$!
    sleep 0.4
    set +e
    WAYLAND_DISPLAY="$socket" timeout 6s \
        "$CARGO_TARGET_DIR/debug/aurora-picker" \
        --confirm-remote --app org.example.Remote >/dev/null 2>&1
    picker_status=$?
    set -e
    wait "$comp_pid" 2>/dev/null || true
    if [[ "$picker_status" -ne "$expected" ]]; then
        echo "RemoteDesktop test failed: consent $click gave $picker_status," \
            "expected $expected" >&2
        cat "$log" >&2
        return 1
    fi
}

run_consent "199,607" 0 "$CONSENT_LOG"
run_consent "368,607" 1 "$CONSENT_LOG"

# Artifact: capture the card itself for visual review.
compositor_out() {
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "wayland-consent-shot-$$" \
        --screenshot "$OUT" \
        --screenshot-frame 100 \
        --exit-after-frames 200 \
        >"$CONSENT_LOG" 2>&1 &
    local comp_pid=$!
    sleep 0.4
    WAYLAND_DISPLAY="wayland-consent-shot-$$" timeout 3s \
        "$CARGO_TARGET_DIR/debug/aurora-picker" \
        --confirm-remote --app org.example.Remote >/dev/null 2>&1 || true
    wait "$comp_pid" 2>/dev/null || true
}
compositor_out
if [[ ! -s "$OUT" ]]; then
    echo "RemoteDesktop test failed: no consent screenshot" >&2
    cat "$CONSENT_LOG" >&2
    exit 1
fi

echo "RemoteDesktop test passed: $OUT (session, devices, input injection,"
echo "portal-only gate and consent allow/deny)"
