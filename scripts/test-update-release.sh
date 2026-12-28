#!/usr/bin/env bash
# Exercise the signed release path through D-Bus with fake bootc and cosign.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! unshare --mount --propagation private -- true; then
    echo "The release update test needs permission to create a mount namespace." >&2
    exit 1
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-updated

TMP="$(mktemp -d /tmp/aurora-update-release.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/upper/aurora" "$TMP/work" "$TMP/runtime"
chmod 0700 "$TMP/runtime"

export TEST_STATE="$TMP"
export XDG_RUNTIME_DIR="$TMP/runtime"
export UPDATED="$CARGO_TARGET_DIR/debug/aurora-updated"
export UPDATE="$CARGO_TARGET_DIR/debug/aurora-update"
export RELEASE_REF=example.invalid/aurora:beta
export STAGED_DIGEST=sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
export STAGED_REF="example.invalid/aurora@$STAGED_DIGEST"
printf '%s\n' "$RELEASE_REF" >"$TMP/upper/aurora/update-ref"

export AURORA_UPDATE_BUS=session
export AURORA_UPDATE_ALLOW_DEV=1
export AURORA_UPDATE_PARALLEL=1
export AURORA_UPDATE_STATE="$TMP/status.json"
export AURORA_BOOTC="$TMP/bootc"
export AURORA_COSIGN="$TMP/cosign"
export AURORA_COSIGN_KEY="$TMP/cosign.pub"
unset AURORA_SKIP_SIGNATURE AURORA_COSIGN_INSECURE
printf 'test key\n' >"$AURORA_COSIGN_KEY"

cat >"$AURORA_BOOTC" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-} ${2:-}" == "upgrade --download-only" ]]; then
    [[ "${3:-}" == --progress-fd && -p "/proc/self/fd/$4" ]]
    printf '%s\n' '{"type":"ProgressSteps","task":"staging"}' >&"$4"
    set -- upgrade --download-only
fi
printf 'bootc %s\n' "$*" >>"$TEST_STATE/calls"
case "$*" in
    "status --json")
        staged=null
        if [[ -f "$TEST_STATE/deployment" ]]; then
            staged='{"image":{"version":"v2","imageDigest":"'"$STAGED_DIGEST"'"}}'
        fi
        printf '{"spec":{"image":{"image":"%s","transport":"registry"}},"status":{"booted":{"image":{"version":"v1"}},"staged":%s}}\n' \
            "$RELEASE_REF" "$staged"
        ;;
    "image cmd list --format {{.Repository}}:{{.Tag}} $RELEASE_REF")
        if [[ -f "$TEST_STATE/cache" ]]; then
            printf '%s\n' "$RELEASE_REF"
        fi
        ;;
    "image cmd pull $RELEASE_REF") touch "$TEST_STATE/cache" ;;
    "upgrade --download-only") touch "$TEST_STATE/deployment" ;;
    "upgrade --from-downloaded") touch "$TEST_STATE/bootable" ;;
    *) echo "unexpected bootc command: $*" >&2; exit 1 ;;
esac
FAKE
chmod +x "$AURORA_BOOTC"

cat >"$AURORA_COSIGN" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
[[ $# == 6 && "$1" == verify && "$2" == --key && "$3" == "$AURORA_COSIGN_KEY" ]]
[[ "$4" == -a && "$5" == org.aurora.update-channel=beta ]]
printf 'cosign %s\n' "$6" >>"$TEST_STATE/calls"
case "$6" in
    "$RELEASE_REF") [[ -e "$TEST_STATE/signed-tag" ]] ;;
    "$STAGED_REF") [[ -e "$TEST_STATE/signed-digest" ]] ;;
    *) echo "unexpected cosign image: $6" >&2; exit 1 ;;
esac || { echo "no matching signatures" >&2; exit 1; }
FAKE
chmod +x "$AURORA_COSIGN"

cat >"$TMP/test.sh" <<'SCRIPT'
set -euo pipefail
"$UPDATED" >"$TEST_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for _ in {1..100}; do
    "$UPDATE" status >/dev/null 2>&1 && break
    sleep 0.02
done

# The daemon reads the booted version once before it accepts D-Bus calls.
diff -u <(printf 'bootc status --json\n') "$TEST_STATE/calls"
: >"$TEST_STATE/calls"
# Refuse an unsigned tag before the first storage or download command.
if "$UPDATE" download --timeout 10 >"$TEST_STATE/denied" 2>&1; then
    echo "download accepted an unsigned tag" >&2
    exit 1
fi
grep -Fq 'no matching signatures' "$TEST_STATE/denied"
diff -u - "$TEST_STATE/calls" <<CALLS
bootc status --json
cosign $RELEASE_REF
CALLS

# A signed tag can move during download. The staged digest must have its
# own verified signature before bootc is allowed to enable the deployment.
touch "$TEST_STATE/signed-tag"
: >"$TEST_STATE/calls"
downloaded=$("$UPDATE" download --timeout 10 --json)
grep -Fq '"phase":"failed"' <<<"$downloaded"
grep -Fq 'no matching signatures' <<<"$downloaded"
[[ -e "$TEST_STATE/deployment" && ! -e "$TEST_STATE/bootable" ]]
diff -u - "$TEST_STATE/calls" <<CALLS
bootc status --json
cosign $RELEASE_REF
bootc image cmd list --format {{.Repository}}:{{.Tag}} $RELEASE_REF
bootc image cmd pull $RELEASE_REF
bootc upgrade --download-only
bootc status --json
cosign $STAGED_REF
CALLS

# Reuse the seeded reference and allow activation only after verifying the
# digest. The status query at the end publishes the staged version.
touch "$TEST_STATE/signed-digest"
: >"$TEST_STATE/calls"
downloaded=$("$UPDATE" download --timeout 10 --json)
grep -Fq '"phase":"staged"' <<<"$downloaded"
grep -Fq '"staged":"v2"' <<<"$downloaded"
[[ -e "$TEST_STATE/bootable" ]]
diff -u - "$TEST_STATE/calls" <<CALLS
bootc status --json
cosign $RELEASE_REF
bootc image cmd list --format {{.Repository}}:{{.Tag}} $RELEASE_REF
bootc upgrade --download-only
bootc status --json
cosign $STAGED_REF
bootc upgrade --from-downloaded
bootc status --json
CALLS
SCRIPT

# The overlay adds a fixture at the release path without touching the host
# copy, including on hosts that have no /usr/share/aurora directory.
unshare --mount --propagation private -- bash -c '
    set -e
    mount --types overlay overlay \
        --options "lowerdir=/usr/share,upperdir=$1/upper,workdir=$1/work" /usr/share
    exec dbus-run-session -- bash "$1/test.sh"
' _ "$TMP"

echo "Release update test passed with tag and staged digest verification, cold pull and cache reuse"
