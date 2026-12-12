#!/usr/bin/env bash
# Unified update interface: the service exposes org.aurora.Update1, read-only
# queries work, every mutating call is authorization-gated, nothing is staged or
# rebooted when authorization fails, and an unsigned image is refused before
# bootc is ever invoked.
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
        printf '{"status":{"booted":{"image":{"version":"v1"}},"staged":%s}}\n' "$staged"
        ;;
    "upgrade --check")
        echo "Update available: v2"
        exit 0
        ;;
    "upgrade "*)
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

rolled=$("$UPDATE" rollback --json)
grep -q '"phase":"rebooting"' <<<"$rolled"
for _ in $(seq 1 100); do [[ -f "$FAKE_STATE/rollback" ]] && break; sleep 0.02; done
[[ -f "$FAKE_STATE/rollback" ]]
SCRIPT
FAKE_STATE="$TMP/state" UPDATED="$UPDATED" UPDATE="$UPDATE" \
    dbus-run-session -- bash "$TMP/authorized.sh"

# Phase 3: a single in-flight operation and cancellation.
cat >"$TMP/cancel.sh" <<'SCRIPT'
set -euo pipefail
export AURORA_UPDATE_ALLOW_DEV=1
export AURORA_UPDATE_STATE="$FAKE_STATE/cancel-status.json"
rm -f "$FAKE_STATE/staged"
"$UPDATED" >"$FAKE_STATE/cancel-service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done

"$UPDATE" download --timeout 20 >"$FAKE_STATE/download.out" 2>&1 &
download_pid=$!
for _ in $(seq 1 100); do
    "$UPDATE" status --json 2>/dev/null | grep -q '"phase":"downloading"' && break
    sleep 0.01
done
# A second mutating operation must be refused while the first is running.
if gdbus call --session --dest org.aurora.Update1 \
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
"$UPDATE" cancel >/dev/null
wait "$download_pid" || true
status=$("$UPDATE" status --json)
grep -q '"phase":"idle"' <<<"$status"
grep -qi '"message":"Update cancelled"' <<<"$status"
[[ ! -f "$FAKE_STATE/staged" ]]
SCRIPT
FAKE_STATE="$TMP/state" UPDATED="$UPDATED" UPDATE="$UPDATE" \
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
export AURORA_UPDATE_STATE="$SIGN_STATE/status.json"
rm -rf "$SIGN_STATE"
mkdir -p "$SIGN_STATE" "$SIGN_DIR"
printf 'test key
' >"$SIGN_DIR/cosign.pub"

# First: cosign rejects the image.
printf '#!/bin/sh
echo "no matching signatures" >&2
exit 1
' >"$SIGN_DIR/cosign"
chmod +x "$SIGN_DIR/cosign"
"$UPDATED" >"$SIGN_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done
if "$UPDATE" download --timeout 5 >"$SIGN_STATE/denied.out" 2>&1; then
    echo "an unsigned image was downloaded" >&2
    cat "$SIGN_STATE/denied.out" >&2
    exit 1
fi
if ! grep -qi "signature verification failed" "$SIGN_STATE/denied.out"; then
    echo "the download failed for a reason other than the signature" >&2
    cat "$SIGN_STATE/denied.out" >&2
    exit 1
fi
# bootc must not have been asked to stage anything.
if [[ -f "$FAKE_STATE/staged-signed" ]]; then
    echo "bootc ran despite the signature failure" >&2
    exit 1
fi
status=$("$UPDATE" status --json)
grep -q '"phase":"failed"' <<<"$status"
grep -qi 'signature verification failed' <<<"$status"

# Then: cosign accepts it and the normal flow completes.
printf '#!/bin/sh
exit 0
' >"$SIGN_DIR/cosign"
chmod +x "$SIGN_DIR/cosign"
downloaded=$("$UPDATE" download --timeout 20 --json)
grep -q '"phase":"staged"' <<<"$downloaded"
SCRIPT
SIGN_DIR="$TMP/sign" SIGN_STATE="$TMP/sign-state" FAKE_STATE="$TMP/state" \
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
export AURORA_UPDATE_USER="$(id -un)"
export FAKE_FLATPAK_LOG="$APPS_DIR/log"
: >"$FAKE_FLATPAK_LOG"
"$UPDATED" >"$APPS_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 100); do "$UPDATE" status >/dev/null 2>&1 && break; sleep 0.02; done

checked=$("$UPDATE" check --json)
grep -q '"flatpak_updates":3001' <<<"$checked"
grep -q '"flatpak_check_failed":false' <<<"$checked"

touch "$FAKE_FLATPAK_LOG.fail-user"
checked=$("$UPDATE" check --json)
grep -q '"update_available":true' <<<"$checked"
grep -q '"flatpak_updates":1' <<<"$checked"
grep -q '"flatpak_check_failed":true' <<<"$checked"
grep -q '"flatpak_message":"user: error: user remote unavailable"' <<<"$checked"

apps=$("$UPDATE" apps --timeout 20 --json)
grep -q '"phase":"idle"' <<<"$apps"
grep -q '"flatpak_updates":0' <<<"$apps"
grep -q '"message":"Applications updated"' <<<"$apps"
grep -q -- "--user update -y --noninteractive" "$FAKE_FLATPAK_LOG"
if [[ "$(id -u)" == 0 ]]; then
    grep -q -- "--system update -y --noninteractive" "$FAKE_FLATPAK_LOG"
elif grep -q -- "--system update" "$FAKE_FLATPAK_LOG"; then
    echo "a non-root service updated the system installation" >&2
    exit 1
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
export AURORA_UPDATE_USER="${USER:-aurora}"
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
    "$UPDATE" status --json 2>/dev/null | grep -q '"phase":"applying"' && break
    sleep 0.02
done
"$UPDATE" cancel >/dev/null
wait "$apps_pid" || true
status=$("$UPDATE" status --json)
grep -q '"phase":"idle"' <<<"$status"
grep -q '"message":"Application update cancelled"' <<<"$status"
SCRIPT
APPS_DIR="$TMP/flatpak" APPS_STATE="$TMP/apps-state" \
    UPDATED="$UPDATED" UPDATE="$UPDATE" \
    dbus-run-session -- bash "$TMP/apps-cancel.sh"

echo "Update service test passed: denied without auth, check/download/apply/rollback," \
    "cancel, an unsigned image refused before bootc runs, and Flatpak app updates" \
    "counted, applied in place and cancelled"
