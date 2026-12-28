#!/usr/bin/env bash
# Run Aurora's D-Bus update path with real Cosign and OCI transfers.
# Bootc's deployment state is simulated so the test needs no bootable disk.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ ${1:-} != --inside ]]; then
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
    cargo build --quiet -p aurora-updated
    exec unshare --net --mount --propagation private -- bash "${BASH_SOURCE[0]}" --inside \
        "$(readlink /proc/self/ns/net)" "$(readlink /proc/self/ns/mnt)"
fi
if [[ $# != 3 || $2 == "$(readlink /proc/self/ns/net)" || $3 == "$(readlink /proc/self/ns/mnt)" ]]; then
    echo "The signed update fixture requires private network and mount namespaces" >&2
    exit 1
fi

cosign_path=${AURORA_SIGNED_TEST_COSIGN:-cosign}
registry_path=${AURORA_SIGNED_TEST_REGISTRY:-docker-registry}
for tool in "$cosign_path" "$registry_path" curl dbus-run-session ip jq mount python3 skopeo; do
    command -v "$tool" >/dev/null || { echo "Signed update test requires $tool" >&2; exit 1; }
done

export TEST_STATE
TEST_STATE="$(mktemp -d /tmp/aurora-signed-update.XXXXXX)"
registry_pid=
overlay_mounted=
cleanup() {
    local status=$?
    if ((status != 0)); then
        tail -n 35 "$TEST_STATE"/{service,calls,download,registry}.log 2>/dev/null || true
    fi
    if [[ -n "$registry_pid" ]]; then
        kill "$registry_pid" 2>/dev/null || true
        wait "$registry_pid" 2>/dev/null || true
    fi
    if [[ -n "$overlay_mounted" ]]; then
        umount /usr/share
    fi
    rm -rf -- "$TEST_STATE"
}
trap cleanup EXIT
umask 077

# This network namespace has only loopback. The registry and Cosign have
# nowhere to upload a signature or look up a real account.
ip link set dev lo up
export NO_PROXY=127.0.0.1 no_proxy=127.0.0.1
export COSIGN_PASSWORD=
export TUF_ROOT="$TEST_STATE/tuf" DOCKER_CONFIG="$TEST_STATE/docker"
mkdir "$DOCKER_CONFIG"
printf '{}\n' >"$DOCKER_CONFIG/config.json"
printf '{"auths":{}}\n' >"$TEST_STATE/registry-auth.json"
export REAL_COSIGN
REAL_COSIGN="$(realpath "$(command -v "$cosign_path")")"
export UPDATE="$CARGO_TARGET_DIR/debug/aurora-update"
export UPDATED="$CARGO_TARGET_DIR/debug/aurora-updated"
export RELEASE_REF=127.0.0.1:25443/aurora/update:beta
repository=${RELEASE_REF%:*}

cat >"$TEST_STATE/registry.yml" <<YAML
version: 0.1
log:
  level: error
http:
  addr: 127.0.0.1:25443
storage:
  filesystem:
    rootdirectory: $TEST_STATE/registry
YAML
env -u REGISTRY_AUTH_FILE "$registry_path" serve "$TEST_STATE/registry.yml" >"$TEST_STATE/registry.log" 2>&1 &
registry_pid=$!
export REGISTRY_AUTH_FILE="$TEST_STATE/registry-auth.json"
for _ in {1..60}; do
    curl -fsS --max-time 1 "http://${repository%%/*}/v2/" >/dev/null 2>&1 && break
    kill -0 "$registry_pid"
    sleep 0.1
done
curl -fsS --max-time 1 "http://${repository%%/*}/v2/" >/dev/null

mkdir -p "$TEST_STATE"/{signer,other,upper/aurora,work,runtime}
for directory in signer other; do
    (cd "$TEST_STATE/$directory" && "$REAL_COSIGN" generate-key-pair)
done
cat >"$TEST_STATE/signing-config.json" <<'JSON'
{"mediaType":"application/vnd.dev.sigstore.signingconfig.v0.2+json","rekorTlogConfig":{},"tsaConfig":{}}
JSON

# Deterministic, tiny OCI images keep the fixture independent of registries
# and container caches outside this namespace.
python3 - "$TEST_STATE" <<'PY'
import gzip
import hashlib
import io
import json
import pathlib
import sys
import tarfile

for name in ("first", "wrong-channel", "wrong-key", "next"):
    image = pathlib.Path(sys.argv[1]) / name
    blobs = image / "blobs" / "sha256"
    blobs.mkdir(parents=True)

    def write_blob(media_type, data):
        if isinstance(data, dict):
            data = json.dumps(data, separators=(",", ":")).encode()
        digest = hashlib.sha256(data).hexdigest()
        (blobs / digest).write_bytes(data)
        return {"mediaType": media_type, "digest": f"sha256:{digest}", "size": len(data)}

    payload = name.encode()
    tar_bytes = io.BytesIO()
    with tarfile.open(fileobj=tar_bytes, mode="w") as archive:
        entry = tarfile.TarInfo("payload")
        entry.size = len(payload)
        archive.addfile(entry, io.BytesIO(payload))
    raw = tar_bytes.getvalue()
    layer = write_blob("application/vnd.oci.image.layer.v1.tar+gzip", gzip.compress(raw, mtime=0))
    config = write_blob("application/vnd.oci.image.config.v1+json", {
        "architecture": "amd64", "os": "linux", "config": {},
        "rootfs": {"type": "layers", "diff_ids": ["sha256:" + hashlib.sha256(raw).hexdigest()]},
    })
    manifest = write_blob("application/vnd.oci.image.manifest.v1+json", {
        "schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": config, "layers": [layer],
    })
    manifest["annotations"] = {"org.opencontainers.image.ref.name": "fixture"}
    (image / "index.json").write_text(json.dumps({"schemaVersion": 2, "manifests": [manifest]}))
    (image / "oci-layout").write_text('{"imageLayoutVersion":"1.0.0"}')
    (image / "digest").write_text(manifest["digest"] + "\n")
    (image / "layer").write_text(layer["digest"] + "\n")
PY

publish() {
    local image=$1 tag=$2
    skopeo copy --quiet --preserve-digests --dest-tls-verify=false \
        "oci:$TEST_STATE/$image:fixture" "docker://$repository:$tag"
}
sign() {
    local image=$1 signer=$2 channel=$3
    "$REAL_COSIGN" sign --yes --allow-http-registry \
        --signing-config "$TEST_STATE/signing-config.json" --key "$TEST_STATE/$signer/cosign.key" \
        -a "org.aurora.update-channel=$channel" "$repository@$(cat "$TEST_STATE/$image/digest")"
}

publish first beta
sign first signer beta
publish wrong-channel wrong-channel
sign wrong-channel signer latest
publish wrong-key wrong-key
sign wrong-key other beta
publish next next
sign next signer beta

printf '%s\n' "$RELEASE_REF" >"$TEST_STATE/upper/aurora/update-ref"
export XDG_RUNTIME_DIR="$TEST_STATE/runtime"
export AURORA_UPDATE_BUS=session AURORA_UPDATE_ALLOW_DEV=1 AURORA_COSIGN_INSECURE=1
export AURORA_UPDATE_STATE="$TEST_STATE/status.json" AURORA_BOOTC="$TEST_STATE/bootc"
export AURORA_COSIGN="$TEST_STATE/cosign" AURORA_COSIGN_KEY="$TEST_STATE/signer/cosign.pub"
unset AURORA_SKIP_SIGNATURE AURORA_UPDATE_PARALLEL

cat >"$AURORA_COSIGN" <<'SCRIPT'
#!/usr/bin/env bash
set -euo pipefail
[[ $1 == verify ]]
printf 'verify %s\n' "${@: -1}" >>"$TEST_STATE/calls.log"
shift
# Temporary signatures remain private to this rehearsal. Cosign still
# authenticates the pinned key, channel annotation, and manifest digest.
exec "$REAL_COSIGN" verify --insecure-ignore-tlog "$@"
SCRIPT

cat >"$AURORA_BOOTC" <<'SCRIPT'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-} ${2:-}" == "upgrade --download-only" ]]; then
    [[ "${3:-}" == --progress-fd && -p "/proc/self/fd/$4" ]]
    printf '%s\n' '{"type":"ProgressSteps","task":"staging"}' >&"$4"
    set -- upgrade --download-only
fi
printf 'bootc %s\n' "$*" >>"$TEST_STATE/calls.log"
case "$*" in
    "status --json")
        digest=$(cat "$TEST_STATE/pending" 2>/dev/null) || digest=
        jq -cn --arg ref "$RELEASE_REF" --arg digest "$digest" '
            {spec:{image:{image:$ref,transport:"registry"}},
             status:{booted:{image:{version:"installed"}},
                     staged:(if $digest == "" then null else
                         {image:{version:"downloaded",imageDigest:$digest}} end)}}'
        ;;
    "upgrade --download-only")
        pull_ref=$RELEASE_REF
        if [[ -f "$TEST_STATE/pull-tag" ]]; then
            pull_ref="${RELEASE_REF%:*}:$(cat "$TEST_STATE/pull-tag")"
        fi
        cache=$(mktemp -d "$TEST_STATE/download.XXXXXX")
        restore_network=false
        cleanup() {
            if [[ "$restore_network" == true ]]; then
                ip link set dev lo up
            fi
            rm -rf -- "$cache"
        }
        trap cleanup EXIT
        if [[ -f "$TEST_STATE/disconnect" ]]; then
            ip link set dev lo down
            restore_network=true
        fi
        timeout 15s skopeo copy --preserve-digests --retry-times 0 --src-tls-verify=false \
            "docker://$pull_ref" "dir:$cache" 2>"$TEST_STATE/download.log" ||
            { cat "$TEST_STATE/download.log" >&2; exit 1; }
        read -r digest _ < <(sha256sum "$cache/manifest.json")
        printf 'sha256:%s\n' "$digest" >"$TEST_STATE/pending"
        ;;
    "upgrade --from-downloaded") cp "$TEST_STATE/pending" "$TEST_STATE/bootable" ;;
    *) echo "Unexpected bootc command: $*" >&2; exit 1 ;;
esac
SCRIPT
chmod +x "$AURORA_COSIGN" "$AURORA_BOOTC"

export -f publish
export repository
cat >"$TEST_STATE/test" <<'SCRIPT'
set -euo pipefail
"$UPDATED" >"$TEST_STATE/service.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for _ in {1..100}; do
    "$UPDATE" status >/dev/null 2>&1 && break
    sleep 0.05
done
"$UPDATE" status >/dev/null

download() {
    "$UPDATE" --json download --timeout 30
}

reject_command() {
    if grep -Fq "$1" "$TEST_STATE/calls.log"; then
        echo "Unexpected command during a failed update: $1" >&2
        exit 1
    fi
}

refused_preflight() {
    local image=$1 output
    publish "$image" beta
    : >"$TEST_STATE/calls.log"
    if output=$(download 2>&1); then
        echo "Updater accepted $image: $output" >&2
        exit 1
    fi
    grep -Fq 'signature verification failed:' <<<"$output"
    reject_command "bootc upgrade"
    printf '%s signature rejected before download\n' "$image"
}

refused_preflight wrong-channel
refused_preflight wrong-key

first=$(cat "$TEST_STATE/first/digest")
next=$(cat "$TEST_STATE/next/digest")
publish first beta
: >"$TEST_STATE/calls.log"
output=$(download)
jq -e '.phase == "staged" and .staged == "downloaded"' <<<"$output" >/dev/null
[[ $(cat "$TEST_STATE/bootable") == "$first" ]]
grep -Fxq "verify $RELEASE_REF" "$TEST_STATE/calls.log"
grep -Fxq "verify $repository@$first" "$TEST_STATE/calls.log"
echo "Matching signed tag and immutable digest staged successfully"

# Simulate a different manifest arriving after preflight. The service must
# leave it unbootable even though the tag it originally checked was signed.
printf '%s\n' wrong-channel >"$TEST_STATE/pull-tag"
: >"$TEST_STATE/calls.log"
output=$(download)
jq -e '.phase == "failed"' <<<"$output" >/dev/null
grep -Fxq "verify $repository@$(cat "$TEST_STATE/wrong-channel/digest")" "$TEST_STATE/calls.log"
reject_command "bootc upgrade --from-downloaded"
[[ $(cat "$TEST_STATE/bootable") == "$first" ]]
rm -f "$TEST_STATE/pull-tag"
echo "A different, wrongly annotated downloaded digest stayed unbootable"

publish next beta
: >"$TEST_STATE/disconnect"
: >"$TEST_STATE/calls.log"
output=$(download)
jq -e '.phase == "failed" and (.message | contains("running bootc upgrade"))' <<<"$output" >/dev/null
reject_command "bootc upgrade --from-downloaded"
[[ $(cat "$TEST_STATE/bootable") == "$first" ]]
rm -f "$TEST_STATE/disconnect"
echo "A network disconnect during download preserved the previous deployment"

layer=$(cat "$TEST_STATE/next/layer")
layer=${layer#sha256:}
blob="$TEST_STATE/registry/docker/registry/v2/blobs/sha256/${layer:0:2}/$layer/data"
mv -- "$blob" "$TEST_STATE/unavailable"
: >"$TEST_STATE/calls.log"
output=$(download)
jq -e '.phase == "failed" and (.message | contains("running bootc upgrade"))' <<<"$output" >/dev/null
grep -Fq "$layer" "$TEST_STATE/download.log"
reject_command "bootc upgrade --from-downloaded"
[[ $(cat "$TEST_STATE/bootable") == "$first" ]]
mv -- "$TEST_STATE/unavailable" "$blob"
output=$(download)
jq -e '.phase == "staged"' <<<"$output" >/dev/null
[[ $(cat "$TEST_STATE/bootable") == "$next" ]]
echo "A lost registry layer preserved the previous deployment and the retry staged the new digest"
SCRIPT

# Add the image's release reference to the private mount namespace only.
mount --types overlay overlay \
    --options "lowerdir=/usr/share,upperdir=$TEST_STATE/upper,workdir=$TEST_STATE/work" /usr/share
overlay_mounted=true
dbus-run-session -- bash "$TEST_STATE/test"
