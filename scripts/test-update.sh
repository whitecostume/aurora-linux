#!/usr/bin/env bash
# Unified update interface: the service exposes org.aurora.Update1, read-only
# queries work, every mutating call is authorization-gated, nothing is staged or
# rebooted when authorization fails, and an unsigned image cannot start an
# upgrade. A private systemd fixture provides transfer counts during download.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-updated

TMP="$(mktemp -d /tmp/aurora-update-test.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/state" "$TMP/denied-state"

cat >"$TMP/bootc" <<'FAKE'
#!/usr/bin/env bash
set -eu
state="${FAKE_STATE:?}"
case "${1:-} ${2:-}" in
    "status --json")
        if [[ -f "$state/staged" ]]; then
            staged_version="$(cat "$state/staged")"
            staged="{\"image\":{\"version\":\"$staged_version\"}}"
        else
            staged=null
        fi
        version=v1
        if [[ -f "$state/booted" ]]; then version="$(cat "$state/booted")"; fi
        printf '{"status":{"booted":{"image":{"version":"%s"}},"staged":%s}}\n' "$version" "$staged"
        ;;
    "upgrade --check")
        echo "Update available: v2"
        exit 0
        ;;
    "upgrade "*)
        gate_pid=
        if [[ -p "$state/download-gate" ]]; then
            # Model a downloader subprocess that keeps the bootc output
            # pipes open until Cancel stops the whole process group.
            (read -r -t 25 _ <>"$state/download-gate") &
            gate_pid=$!
        fi
        [[ "$2" == --progress-fd ]]
        printf '%s\n' '{"type":"ProgressBytes","task":"pulling","bytes":1250000000,"bytesTotal":3125000000,"bytesCached":7000000000}' >&"$3"
        printf 'bootc upgrade\n' >>"$state/update-calls"
        if [[ -n "$gate_pid" ]]; then
            wait "$gate_pid"
        fi
        for percent in 10 35 60 85; do
            echo "Downloading $percent%"
            sleep 0.12
        done
        echo "Staging 100%"
        echo "v2" >"$state/staged"
        ;;
    "rollback "*)
        echo "rollback" >"$state/rollback"
        echo "Rollback staged"
        ;;
    *)
        echo "unexpected bootc invocation: $*" >&2
        exit 2
        ;;
esac
FAKE
chmod +x "$TMP/bootc"

cat >"$TMP/reboot" <<'FAKE'
#!/usr/bin/env bash
echo "rebooted" >"${FAKE_STATE:?}/reboot"
FAKE
chmod +x "$TMP/reboot"

# Apply finalizes the staged deployment before rebooting; record it so the
# test proves the ordering instead of only the reboot.
cat >"$TMP/ostree" <<'FAKE'
#!/usr/bin/env bash
set -eu
echo "$*" >>"${FAKE_STATE:?}/ostree"
[[ "${1:-} ${2:-}" == "admin finalize-staged" ]] || {
    echo "unexpected ostree invocation: $*" >&2
    exit 2
}
FAKE
chmod +x "$TMP/ostree"
export PATH="$TMP:$PATH"

export AURORA_UPDATE_BUS=session
# A release image verifies the update with cosign against a pinned key. These
# tests exercise the D-Bus contract, not the release pipeline, so they use the
# debug-only bypass; phase 4 tests the verifier itself with fake cosigns.
export AURORA_SKIP_SIGNATURE=1
export AURORA_BOOTC="$TMP/bootc"
export AURORA_REBOOT="$TMP/reboot"
export FAKE_STATE="$TMP/state"
export AURORA_UPDATE_STATE="$TMP/state/status.json"

UPDATED="$CARGO_TARGET_DIR/debug/aurora-updated"
UPDATE="$CARGO_TARGET_DIR/debug/aurora-update"

wait_ready() {
    local tries=100
    while (( tries > 0 )); do
        if "$UPDATE" status >/dev/null 2>&1; then
            return 0
        fi
        tries=$((tries - 1))
        sleep 0.02
    done
    echo "update service did not appear" >&2
    return 1
}

# Phase 1: authorization denied. Start the service without the development
# bypass on a private session bus.
cat >"$TMP/denied.sh" <<'SCRIPT'
set -euo pipefail
unset AURORA_UPDATE_ALLOW_DEV
export AURORA_UPDATE_STATE="$DENIED_STATE/status.json"
"$UPDATED" >"$DENIED_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done
if "$UPDATE" status >/dev/null 2>&1; then
    :
else
    echo "denied service did not start" >&2
    cat "$DENIED_STATE/service.log" >&2
    exit 1
fi
if "$UPDATE" apply >"$DENIED_STATE/apply.out" 2>&1; then
    echo "unauthorized apply unexpectedly succeeded" >&2
    cat "$DENIED_STATE/apply.out" >&2
    exit 1
fi
if ! grep -qi "AccessDenied\|not authorized\|system bus" "$DENIED_STATE/apply.out"; then
    echo "unauthorized apply failed without an authorization error" >&2
    cat "$DENIED_STATE/apply.out" >&2
    exit 1
fi
if [[ -e "$DENIED_STATE/reboot" ]]; then
    echo "unauthorized apply rebooted the machine" >&2
    exit 1
fi
if busctl --address="$DBUS_SESSION_BUS_ADDRESS" call org.aurora.Update1 /org/aurora/Update1 org.aurora.Update1 ApplyApp bs true app/org.example.App/x86_64/stable >"$DENIED_STATE/app.out" 2>&1; then
    echo "unauthorized application update unexpectedly succeeded" >&2
    exit 1
fi
grep -qi "access denied\|not authorized\|system bus" "$DENIED_STATE/app.out" || { cat "$DENIED_STATE/app.out" >&2; exit 1; }
if busctl --address="$DBUS_SESSION_BUS_ADDRESS" call org.aurora.Update1 /org/aurora/Update1 org.aurora.Update1 ApplyRuntime bs true runtime/org.example.Platform/x86_64/stable >"$DENIED_STATE/runtime.out" 2>&1; then
    echo "unauthorized runtime update unexpectedly succeeded" >&2
    exit 1
fi
grep -Eqi "access denied|not authorized|system bus" "$DENIED_STATE/runtime.out"
# A8: account administration moved to org.aurora.Accounts1 (aurora-accountsd).
if busctl --address="$DBUS_SESSION_BUS_ADDRESS" call org.aurora.Update1 /org/aurora/Update1 org.aurora.Update1 ListAccounts >"$DENIED_STATE/accounts.out" 2>&1; then
    echo "org.aurora.Update1 must not expose ListAccounts" >&2
    exit 1
fi
grep -qi "UnknownMethod\|Unknown method\|does not exist" "$DENIED_STATE/accounts.out" || { cat "$DENIED_STATE/accounts.out" >&2; exit 1; }
SCRIPT
DENIED_STATE="$TMP/denied-state" UPDATED="$UPDATED" UPDATE="$UPDATE" \
    dbus-run-session -- bash "$TMP/denied.sh"

# Phase 2: authorized end-to-end flow on a fresh private bus.
cat >"$TMP/authorized.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_UPDATE_ALLOW_DEV=1
"$UPDATED" >"$FAKE_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done

status=$("$UPDATE" status --json)
grep -q '"phase":"idle"' <<<"$status"

if busctl --address="$DBUS_SESSION_BUS_ADDRESS" call org.aurora.Update1 /org/aurora/Update1 org.aurora.Update1 ApplyApp bs true runtime/org.example.Platform/x86_64/stable >"$FAKE_STATE/app.out" 2>&1; then
    echo "a runtime ref was accepted by the application update API" >&2
    exit 1
fi
grep -q 'expected an application ref' "$FAKE_STATE/app.out" || { cat "$FAKE_STATE/app.out" >&2; exit 1; }

checked=$("$UPDATE" check --json)
grep -q '"update_available":true' <<<"$checked"

if busctl --address="$DBUS_SESSION_BUS_ADDRESS" call org.aurora.Update1 /org/aurora/Update1 org.aurora.Update1 ApplyRuntime bs true app/org.example.App/x86_64/stable >"$FAKE_STATE/runtime.out" 2>&1; then
    echo "an app ref was accepted by the runtime update API" >&2
    exit 1
fi
grep -q "expected a runtime ref" "$FAKE_STATE/runtime.out"
downloaded=$("$UPDATE" download --timeout 20 --json)
grep -q '"phase":"staged"' <<<"$downloaded"
grep -q '"staged":"v2"' <<<"$downloaded"
grep -q '"current":"v1"' <<<"$downloaded"

staged=$("$UPDATE" stage --json)
grep -q '"phase":"staged"' <<<"$staged"

applied=$("$UPDATE" apply --json)
grep -q '"phase":"rebooting"' <<<"$applied"
# `apply` returns as soon as it has spawned the reboot command; the fake
# reboot script may not have run yet, so poll briefly instead of racing.
for _ in $(seq 1 100); do [[ -f "$FAKE_STATE/reboot" ]] && break; sleep 0.02; done
[[ -f "$FAKE_STATE/reboot" ]]
grep -q "admin finalize-staged" "$FAKE_STATE/ostree" || {
    echo "Apply did not finalize the staged deployment before rebooting" >&2
    exit 1
}

restart_service() {
    kill "$pid"
    wait "$pid"
    "$UPDATED" >>"$FAKE_STATE/service.log" 2>&1 &
    pid=$!
    for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && return; sleep 0.02; done
    return 1
}

# Restarting the service alone cannot consume the pending deployment.
restart_service
grep -q '"phase":"rebooting"' <<<"$("$UPDATE" status --json)"
mv "$FAKE_STATE/staged" "$FAKE_STATE/booted"
restart_service
after=$("$UPDATE" status --json)
grep -q '"phase":"idle"' <<<"$after"
grep -q '"current":"v2"' <<<"$after"
grep -q '"staged":null' <<<"$after"
grep -q '"update_available":false' <<<"$after"

# A failed exec must release the operation slot for the next attempt.
mv "$AURORA_BOOTC" "$AURORA_BOOTC.off"
if "$UPDATE" rollback >"$FAKE_STATE/missing" 2>&1; then exit 1; fi
grep -q 'cannot run bootc rollback' "$FAKE_STATE/missing"
mv "$AURORA_BOOTC.off" "$AURORA_BOOTC"
rolled=$("$UPDATE" rollback --json)
grep -q '"phase":"rebooting"' <<<"$rolled"
for _ in $(seq 1 100); do [[ -f "$FAKE_STATE/rollback" ]] && break; sleep 0.02; done
[[ -f "$FAKE_STATE/rollback" ]]
echo v1 >"$FAKE_STATE/booted"
restart_service
after=$("$UPDATE" status --json)
grep -q '"phase":"idle"' <<<"$after"
grep -q '"current":"v1"' <<<"$after"
SCRIPT
FAKE_STATE="$TMP/state" UPDATED="$UPDATED" UPDATE="$UPDATE" \
    dbus-run-session -- bash "$TMP/authorized.sh"

# Phase 3: a single in-flight operation, transfer speed and cancellation.
mkdir -p "$TMP/cancel-state"
cat >"$TMP/mock-systemd.py" <<'PY'
from pathlib import Path
import sys

from gi.repository import Gio, GLib

state = Path(sys.argv[1])
interface = Gio.DBusNodeInfo.new_for_xml("""
<node>
  <interface name="org.freedesktop.systemd1.Service">
    <property name="IPIngressBytes" type="t" access="read"/>
  </interface>
</node>
""").interfaces[0]


def read_count(_connection, _sender, _path, _interface, _property):
    count = (state / "ingress-count").read_text()
    return GLib.Variant("t", int(count))


def ready(_connection, _name):
    (state / "meter-ready").touch()


bus = Gio.bus_get_sync(Gio.BusType.SESSION)
bus.register_object("/org/freedesktop/systemd1/unit/aurora_2dupdated_2eservice",
                    interface, None, read_count, None)
Gio.bus_own_name_on_connection(bus, "org.freedesktop.systemd1",
                               Gio.BusNameOwnerFlags.NONE, ready, None)
GLib.MainLoop().run()
PY

cat >"$TMP/cancel.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_UPDATE_ALLOW_DEV=1
export AURORA_UPDATE_STATE="$FAKE_STATE/cancel-status.json"
mkfifo "$FAKE_STATE/download-gate"
"$UPDATED" >"$FAKE_STATE/cancel-service.log" 2>&1 &
pid=$!
meter_pid=
cleanup() {
    timeout 2 "$UPDATE" cancel >/dev/null 2>&1 || true
    kill "$pid" ${meter_pid:+"$meter_pid"} 2>/dev/null || true
    wait "$pid" ${meter_pid:+"$meter_pid"} 2>/dev/null || true
}
trap cleanup EXIT

set_count() {
    printf '%s' "$1" >"$FAKE_STATE/ingress-next"
    mv "$FAKE_STATE/ingress-next" "$FAKE_STATE/ingress-count"
}

wait_for_speed() {
    local predicate="$1" snapshot
    for _ in {1..50}; do
        snapshot=$("$UPDATE" status --json)
        if jq -e ".phase == \"downloading\" and ($predicate)" <<<"$snapshot" >/dev/null; then
            return 0
        fi
        sleep 0.1
    done
    echo "download speed test timed out waiting for $predicate" >&2
    printf '%s\n' "$snapshot" >&2
    cat "$FAKE_STATE/cancel-service.log" "$FAKE_STATE/systemd.log" >&2
    return 1
}

positive_speed='(.download_bytes_per_second | type) == "number" and .download_bytes_per_second > 0'
zero_speed='.download_bytes_per_second == 0'

if command -v jq >/dev/null && /usr/bin/python3 -c 'from gi.repository import Gio, GLib' 2>/dev/null; then
    set_count 10000
    /usr/bin/python3 "$MOCK_SYSTEMD" "$FAKE_STATE" >"$FAKE_STATE/systemd.log" 2>&1 &
    meter_pid=$!
    for _ in {1..100}; do
        [[ -e "$FAKE_STATE/meter-ready" ]] && break
        sleep 0.02
    done
    if [[ ! -e "$FAKE_STATE/meter-ready" ]]; then
        cat "$FAKE_STATE/systemd.log" >&2
        exit 1
    fi
else
    echo "Skipping transfer speed fixture: jq or Python GIO is unavailable" >&2
fi
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done

"$UPDATE" download --timeout 20 --json >"$FAKE_STATE/download.out" 2>&1 &
download_pid=$!
for _ in $(seq 1 100); do
    [[ -s "$FAKE_STATE/update-calls" ]] && break
    sleep 0.02
done
diff -u <(printf 'bootc upgrade\n') "$FAKE_STATE/update-calls"
status=$("$UPDATE" status --json)
grep -q '"phase":"downloading"' <<<"$status"
for _ in {1..100}; do
    status=$("$UPDATE" status --json)
    jq -e '.download.bytes == 1250000000 and .download.total == 3125000000 and .progress == 0.4' <<<"$status" >/dev/null && break
    sleep 0.02
done
jq -e '.download.stage == "pulling" and .progress == 0.4' <<<"$status" >/dev/null
# A second mutating operation must be refused while the first is running.
if gdbus call --session --timeout 5 --dest org.aurora.Update1 \
    --object-path /org/aurora/Update1 \
    --method org.aurora.Update1.Download \
    >"$FAKE_STATE/second.out" 2>&1; then
    echo "second download unexpectedly succeeded" >&2
    cat "$FAKE_STATE/second.out" >&2
    exit 1
fi
if ! grep -qi "another update operation" "$FAKE_STATE/second.out"; then
    echo "second download was not rejected as busy" >&2
    cat "$FAKE_STATE/second.out" >&2
    exit 1
fi
diff -u <(printf 'bootc upgrade\n') "$FAKE_STATE/update-calls"
if [[ -n "$meter_pid" ]]; then
    # An unchanged count yields a zero rate, which also proves the baseline
    # is available before advancing the counter.
    wait_for_speed "$zero_speed"
    set_count 3146728
    wait_for_speed "$positive_speed"
    jq -e '.download_bytes_per_second == null' "$AURORA_UPDATE_STATE" >/dev/null
    wait_for_speed "$zero_speed"
fi
"$UPDATE" cancel >/dev/null
if ! wait "$download_pid"; then
    cat "$FAKE_STATE/download.out" >&2
    exit 1
fi
grep -q '"phase":"idle"' "$FAKE_STATE/download.out"
grep -q '"message":"Update cancelled"' "$FAKE_STATE/download.out"
[[ ! -f "$FAKE_STATE/staged" ]]
if [[ -n "$meter_pid" ]]; then
    jq -e '.download_bytes_per_second == null' "$FAKE_STATE/download.out" >/dev/null
fi

if [[ -n "$meter_pid" ]]; then
    "$UPDATE" download --timeout 20 --json >"$FAKE_STATE/retry.out" 2>&1 &
    retry_pid=$!
    wait_for_speed "$zero_speed"
    set_count 6292456
    wait_for_speed "$positive_speed"
    timeout 5 bash -c 'printf "done\n" >"$1"' _ "$FAKE_STATE/download-gate"
    wait "$retry_pid"
    retried=$(cat "$FAKE_STATE/retry.out")
    jq -e '.download_bytes_per_second == null' <<<"$retried" >/dev/null
    jq -e '.download_bytes_per_second == null' "$AURORA_UPDATE_STATE" >/dev/null
    echo "Download speed tracked transfer, stalled and cleared on cancel and success"
else
    rm "$FAKE_STATE/download-gate"
    retried=$("$UPDATE" download --timeout 20 --json)
fi
grep -q '"phase":"staged"' <<<"$retried"
grep -q '"staged":"v2"' <<<"$retried"
diff -u <(printf 'bootc upgrade\nbootc upgrade\n') "$FAKE_STATE/update-calls"
SCRIPT
FAKE_STATE="$TMP/cancel-state" UPDATED="$UPDATED" UPDATE="$UPDATE" MOCK_SYSTEMD="$TMP/mock-systemd.py" \
    dbus-run-session -- bash "$TMP/cancel.sh"

# Phase 4: signature gating. Without the debug bypass, an unsigned image must
# be refused *before* bootc runs, and a signed one must proceed.
cat >"$TMP/signature.sh" <<'SCRIPT'
set -euo pipefail
unset AURORA_SKIP_SIGNATURE
export AURORA_COSIGN="$SIGN_DIR/cosign"
export AURORA_COSIGN_KEY="$SIGN_DIR/cosign.pub"
export AURORA_IMAGE_REF="example.invalid/aurora:test"
export AURORA_UPDATE_ALLOW_DEV=1
export AURORA_UPDATE_STATE="$FAKE_STATE/status.json"
mkdir -p "$FAKE_STATE" "$SIGN_DIR"
printf 'test key\n' >"$SIGN_DIR/cosign.pub"

# Record the verification in the same log as the bootc upgrade to check
# which backend calls occur and their order.
cat >"$SIGN_DIR/cosign" <<'FAKE'
#!/usr/bin/env bash
set -eu
printf 'cosign %s\n' "${1:?}" >>"${FAKE_STATE:?}/update-calls"
if [[ ! -f "$FAKE_STATE/signature-valid" ]]; then
    echo "no matching signatures" >&2
    exit 1
fi
FAKE
chmod +x "$SIGN_DIR/cosign"
"$UPDATED" >"$FAKE_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done
if "$UPDATE" download --timeout 5 >"$FAKE_STATE/denied.out" 2>&1; then
    echo "an unsigned image was downloaded" >&2
    cat "$FAKE_STATE/denied.out" >&2
    exit 1
fi
if ! grep -qi "signature verification failed" "$FAKE_STATE/denied.out"; then
    echo "the download failed for a reason other than the signature" >&2
    cat "$FAKE_STATE/denied.out" >&2
    exit 1
fi
diff -u <(printf 'cosign verify\n') "$FAKE_STATE/update-calls"
[[ ! -f "$FAKE_STATE/staged" ]]
status=$("$UPDATE" status --json)
grep -q '"phase":"failed"' <<<"$status"
grep -qi 'signature verification failed' <<<"$status"

# Then: cosign accepts it and the normal flow completes.
touch "$FAKE_STATE/signature-valid"
downloaded=$("$UPDATE" download --timeout 20 --json)
grep -q '"phase":"staged"' <<<"$downloaded"
diff -u <(printf 'cosign verify\ncosign verify\nbootc upgrade\n') "$FAKE_STATE/update-calls"
SCRIPT
SIGN_DIR="$TMP/sign" FAKE_STATE="$TMP/sign-state" \
    UPDATED="$UPDATED" UPDATE="$UPDATE" \
    dbus-run-session -- bash "$TMP/signature.sh"

# Phase 5: Flatpak orchestration. The service counts pending refs across the
# system and user installations, applies them in place (no reboot), and a
# non-root development instance only touches the user installation.
mkdir -p "$TMP/flatpak" "$TMP/apps-state"
cat >"$TMP/flatpak/flatpak" <<'FAKE'
#!/usr/bin/env bash
set -eu
printf '%s\n' "$*" >>"${FAKE_FLATPAK_LOG:?}"
install=system
case "${1:-}" in
    --user) install=user; shift ;;
    --system) shift ;;
esac
case "${1:-}" in
    remote-ls)
        if [[ "$install" == user ]]; then
            if [[ -e "$FAKE_FLATPAK_LOG.fail-user" ]]; then
                printf 'error: user remote unavailable\n' >&2
                exit 1
            fi
            # Exceed the capacity of a Linux pipe while writing refs.
            printf 'app/org.example.App%d/x86_64/stable\n' {1..3000}
        else
            printf 'runtime/org.example.Platform/x86_64/stable\n'
        fi
        ;;
    update)
        sleep "${FAKE_FLATPAK_SLEEP:-0.1}"
        ;;
    *)
        echo "unexpected flatpak invocation: $*" >&2
        exit 2
        ;;
esac
FAKE
chmod +x "$TMP/flatpak/flatpak"

cat >"$TMP/apps.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_UPDATE_ALLOW_DEV=1
export AURORA_UPDATE_STATE="$APPS_STATE/status.json"
export AURORA_FLATPAK="$APPS_DIR/flatpak"
export FAKE_FLATPAK_LOG="$APPS_DIR/log"
: >"$FAKE_FLATPAK_LOG"
"$UPDATED" >"$APPS_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done

checked=$("$UPDATE" check --json)
grep -q '"flatpak_updates":3001' <<<"$checked"
grep -q '"flatpak_runtime_updates":1' <<<"$checked"
grep -q '"flatpak_check_failed":false' <<<"$checked"

touch "$FAKE_FLATPAK_LOG.fail-user"
checked=$("$UPDATE" check --json)
grep -q '"update_available":true' <<<"$checked"
grep -q '"flatpak_updates":1' <<<"$checked"
grep -q '"flatpak_check_failed":true' <<<"$checked"
grep -q '"flatpak_message":"user: error: user remote unavailable"' <<<"$checked"

apps=$("$UPDATE" apps --timeout 20 --json)
grep -q '"phase":"idle"' <<<"$apps"
grep -q '"flatpak_check_failed":false' <<<"$apps"
grep -q '"apps_message":"Applications updated"' <<<"$apps"
grep -q -- "--user update -y --noninteractive" "$FAKE_FLATPAK_LOG"
if [[ "$(id -u)" == 0 ]]; then
    grep -q '"flatpak_updates":0' <<<"$apps"
    grep -q -- "--system update -y --noninteractive" "$FAKE_FLATPAK_LOG"
else
    # A non-root development instance updates only the user installation, so
    # the 1 pending system ref remains counted until root applies it.
    grep -q '"flatpak_updates":1' <<<"$apps"
    if grep -q -- "--system update" "$FAKE_FLATPAK_LOG"; then
        echo "a non-root service updated the system installation" >&2
        exit 1
    fi
fi
SCRIPT
APPS_DIR="$TMP/flatpak" APPS_STATE="$TMP/apps-state" \
    UPDATED="$UPDATED" UPDATE="$UPDATE" \
    dbus-run-session -- bash "$TMP/apps.sh"

# Phase 6: cancel an in-flight Flatpak update. The worker reports a
# cancellation, not a failure, and leaves the count for the next check.
cat >"$TMP/apps-cancel.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_UPDATE_ALLOW_DEV=1
export AURORA_UPDATE_STATE="$APPS_STATE/status.json"
export AURORA_FLATPAK="$APPS_DIR/flatpak"
export FAKE_FLATPAK_LOG="$APPS_DIR/cancel-log"
export FAKE_FLATPAK_SLEEP=10
: >"$FAKE_FLATPAK_LOG"
"$UPDATED" >"$APPS_STATE/cancel-service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done

"$UPDATE" apps --timeout 20 >"$APPS_STATE/cancel-apps.out" 2>&1 &
apps_pid=$!
for _ in $(seq 1 100); do
    "$UPDATE" status --json 2>/dev/null | grep -q '"apps_phase":"applying"' && break
    sleep 0.02
done
"$UPDATE" cancel >/dev/null
wait "$apps_pid" || true
status=$("$UPDATE" status --json)
grep -q '"phase":"idle"' <<<"$status"
grep -q '"apps_message":"Application update cancelled"' <<<"$status"
SCRIPT
APPS_DIR="$TMP/flatpak" APPS_STATE="$TMP/apps-state" \
    UPDATED="$UPDATED" UPDATE="$UPDATE" \
    dbus-run-session -- bash "$TMP/apps-cancel.sh"

# Phase 7: two authenticated caller UIDs on an isolated bus. This needs
# runuser, but creates no accounts and runs only the fake update backends.
if [[ "$(id -u)" == 0 ]]; then
    chmod 0755 "$TMP"
    install -d -m 0755 "$TMP/multi"
    install -d -o nobody -m 0700 "$TMP/multi/user"
    cat >"$TMP/multi/bus.conf" <<BUS
<busconfig>
  <type>session</type>
  <listen>unix:path=$TMP/multi/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="root"/>
    <allow user="nobody"/>
    <allow own="*"/>
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
  </policy>
</busconfig>
BUS
    cat >"$TMP/multi/flatpak" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
    "--system remote-ls") echo "runtime/org.example.Platform/x86_64/stable" ;;
    "--user remote-ls")
        if [[ "$EUID" == 0 ]]; then
            echo "root-only remote diagnostic" >&2
            exit 1
        fi
        [[ "$EUID" == "$(id -u nobody)" ]]
        printf 'app/org.example.App%d/x86_64/stable\n' {1..2}
        ;;
    "--system update") [[ "$EUID" == 0 ]] ;;
    "--user update")
        [[ "$EUID" == "$(id -u nobody)" ]]
        [[ ! -v FLATPAK_USER_DIR ]]
        touch "${0%/*}/user/updated"
        ;;
    *) exit 2 ;;
esac
FAKE
    chmod +x "$TMP/multi/flatpak"
    (
        address="unix:path=$TMP/multi/bus"
        dbus-daemon --config-file="$TMP/multi/bus.conf" --nofork &
        bus_pid=$!
        trap 'kill "${pid:-$bus_pid}" "$bus_pid" 2>/dev/null || true' EXIT
        for _ in $(seq 1 100); do [[ -S "$TMP/multi/bus" ]] && break; sleep 0.02; done
        export DBUS_SESSION_BUS_ADDRESS="$address"
        export AURORA_UPDATE_ALLOW_DEV=1
        export AURORA_UPDATE_STATE="$TMP/multi/state/status.json"
        export AURORA_FLATPAK="$TMP/multi/flatpak"
        export FLATPAK_USER_DIR="$TMP/multi/service-installation"
        "$UPDATED" >"$TMP/multi/service.log" 2>&1 &
        pid=$!
        wait_ready

        as_nobody() {
            runuser --user nobody -- busctl --address="$address" --json=short call \
                org.aurora.Update1 /org/aurora/Update1 org.aurora.Update1 "$@" |
                python3 -c 'import json, sys; print(json.load(sys.stdin)["data"][0])'
        }

        checked=$("$UPDATE" check --json)
        grep -q 'root-only remote diagnostic' <<<"$checked"
        before=$(as_nobody GetStatus)
        grep -q '"flatpak_updates":1' <<<"$before"
        grep -q '"flatpak_check_failed":false' <<<"$before"

        checked=$(as_nobody Check)
        grep -q '"flatpak_updates":3' <<<"$checked"
        root_status=$("$UPDATE" status --json)
        grep -q '"flatpak_updates":1' <<<"$root_status"
        grep -q 'root-only remote diagnostic' <<<"$root_status"
        if grep -q 'root-only remote diagnostic' "$AURORA_UPDATE_STATE"; then
            echo "a private Flatpak diagnostic was persisted in the shared status" >&2
            exit 1
        fi

        as_nobody ApplyApps >/dev/null
        for _ in $(seq 1 100); do
            applied=$(as_nobody GetStatus)
            grep -q '"apps_phase":"applying"' <<<"$applied" || break
            sleep 0.02
        done
        grep -q '"apps_message":"Applications updated"' <<<"$applied"
        grep -q '"flatpak_updates":0' <<<"$applied"
        [[ -f "$TMP/multi/user/updated" ]]
        root_status=$("$UPDATE" status --json)
        grep -q 'root-only remote diagnostic' <<<"$root_status"
    )
    echo "Flatpak caller isolation passed for two UIDs on a private bus"
fi

echo "Update service test passed: denied without auth, check/download/apply/rollback," \
    "overlapping download refused, cancel and retry, signature checked before download," \
    "and Flatpak app updates counted, applied in place and cancelled"
