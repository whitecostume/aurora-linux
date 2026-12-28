#!/usr/bin/env bash
set -euo pipefail

mode="${1:?provide preflight, build or publish}"
version="${2:?provide the release tag}"
bash scripts/check-release.sh "$version"

source_repo="${GITHUB_REPOSITORY:?set GITHUB_REPOSITORY}"
bootc_repo="${BOOTC_REPO:?set BOOTC_REPO}"
iso_repo="${ISO_REPO:?set ISO_REPO}"
source_dir="$(git rev-parse --show-toplevel)"
source_commit="$(git rev-parse HEAD)"
mapfile -t variants < <(jq -r '(.variants // ["generic"])[]' "releases/$version.json")
track=latest
prerelease=()
if [[ "$version" == *-beta.* ]]; then
    track=beta
    prerelease=(--prerelease)
fi

scratch="$(mktemp -d "$RUNNER_TEMP/aurora-publish.XXXXXX")"
trap 'rm -rf -- "$scratch"' EXIT
umask 077

select_variant() {
    local variant="$1" suffix=""
    case "$variant" in
        generic) variant_title='Generic (Intel, AMD, and Nouveau)' ;;
        nvidia-580) variant_title='NVIDIA R580 (Pascal-based GTX 10 Series)'; suffix=-nvidia-580 ;;
        nvidia-open) variant_title='NVIDIA Open (Turing and newer)'; suffix=-nvidia-open ;;
        virtualbox) variant_title='VirtualBox appliance (Guest Additions included)'; suffix=-virtualbox ;;
        *) echo "Unknown image variant: $variant" >&2; return 2 ;;
    esac
    channel="$track$suffix"
    image_tag="$version$suffix"
    iso_tag="$iso_repo:$image_tag"
    # The ISO repository also holds the VirtualBox appliance, under a different
    # artifact type so a client cannot mistake one for the other.
    if [[ "$variant" == virtualbox ]]; then
        artifact_type=application/vnd.aurora.install.ova.v1
        media_type=application/x-virtualbox-ova
        iso_name="aurora-$image_tag-x86_64.ova"
        built_name=aurora-virtualbox.ova
        release_flag=--vbox
    else
        artifact_type=application/vnd.aurora.install.iso.v1
        media_type=application/x-iso9660-image
        iso_name="aurora-$image_tag-x86_64.iso"
        built_name=aurora-live.iso
        release_flag=--iso
    fi
}

registry_login() {
    export DOCKER_CONFIG="$scratch"
    export REGISTRY_AUTH_FILE="$scratch/config.json"
    printf '%s' "${PACKAGE_TOKEN:?set PACKAGE_TOKEN}" |
        oras login ghcr.io --registry-config "$REGISTRY_AUTH_FILE" \
        --username "${GITHUB_ACTOR:?set GITHUB_ACTOR}" --password-stdin
    unset PACKAGE_TOKEN
}

# A version is immutable. A retry may reuse an existing manifest, but a lost
# registry connection must never be treated as permission to overwrite it.
resolve_tag() {
    local reference="$1" result
    if result="$(oras resolve "$reference" 2>&1)"; then
        printf '%s\n' "$result"
    elif [[ "${result,,}" == *"not found"* || "${result,,}" == *"manifest unknown"* ]]; then
        return 0
    else
        printf '%s\n' "$result" >&2
        return 1
    fi
}

read_iso() {
    local config="$1" digest="$2" manifest
    [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || return 1
    manifest="$(oras manifest fetch --registry-config "$config" "$iso_repo@$digest")"
    jq -e --arg commit "$source_commit" --arg name "$iso_name" --arg channel "$channel" \
        --arg atype "$artifact_type" --arg mtype "$media_type" '
        .artifactType == $atype and
        .annotations["org.opencontainers.image.revision"] == $commit and
        .annotations["org.aurora.update-channel"] == $channel and
        (.annotations["org.aurora.bootc.digest"] | test("^sha256:[0-9a-f]{64}$")) and
        (.layers | length == 1) and
        (.layers[0] | .mediaType == $mtype and
            .annotations["org.opencontainers.image.title"] == $name and
            (.digest | test("^sha256:[0-9a-f]{64}$")) and .size > 0)
    ' <<< "$manifest" >/dev/null
    image_digest="$(jq -er '.annotations["org.aurora.bootc.digest"]' <<< "$manifest")"
    iso_sha="$(jq -er '.layers[0].digest | sub("^sha256:"; "")' <<< "$manifest")"
}

verify_release_image() {
    cosign verify --key "$source_dir/image/cosign.pub" \
        -a "org.aurora.update-channel=$channel" "$bootc_repo@$image_digest" >/dev/null
}

confirm_release_order() {
    local releases
    releases="$(gh api "repos/$source_repo/releases" --paginate --jq '.[] | [.tag_name, .draft] | @tsv')"
    python3 - "$version" "$releases" <<'PY'
import re
import sys


def parts(tag):
    match = re.fullmatch(r"v(\d+)\.(\d+)\.(\d+)(?:-beta\.(\d+))?", tag)
    if match:
        major, minor, patch, beta = match.groups()
        return (int(major), int(minor), int(patch)), None if beta is None else int(beta)
    return None


target = sys.argv[1]
base, beta = parts(target)
for line in sys.argv[2].splitlines():
    tag, draft = line.split("\t")
    if draft == "true":
        continue
    if tag == target:
        sys.exit(f"{target} is already published")
    previous = parts(tag)
    if previous is None:
        continue
    previous_base, previous_beta = previous
    if (beta is None and previous_beta is None and previous_base > base) or (
        beta is not None and previous_beta is not None and previous > (base, beta)
    ):
        sys.exit(f"{target} would move its update channel backward from {tag}")
PY
}

case "$mode" in
preflight)
    confirm_release_order
    ;;
build)
    variant="${3:-generic}"
    if ! jq -e --arg variant "$variant" '(.variants // ["generic"]) | index($variant) != null' \
        "releases/$version.json" >/dev/null; then
        echo "$variant is not selected for $version" >&2
        exit 2
    fi
    select_variant "$variant"
    registry_login
    iso_digest="$(resolve_tag "$iso_tag")"
    if [[ -n "$iso_digest" ]]; then
        read_iso "$REGISTRY_AUTH_FILE" "$iso_digest"
        verify_release_image
        echo "Reusing the verified ISO for $version"
        exit 0
    fi

    build_root="${AURORA_RELEASE_WORK_DIR:?prepare the release workspace first}"
    printf '%s\n' "${COSIGN_PRIVATE_KEY:?configure AURORA_COSIGN_PRIVATE_KEY}" > "$scratch/cosign.key"
    printf '%s' "${COSIGN_PASSPHRASE:?configure AURORA_COSIGN_PASSPHRASE}" > "$scratch/password"
    printf '%s\n' "${TRUST_SEED:?configure AURORA_TRUST_SEED}" > "$scratch/trust.seed"
    unset COSIGN_PRIVATE_KEY COSIGN_PASSPHRASE TRUST_SEED
    export AURORA_COSIGN_KEY="$scratch/cosign.key" AURORA_COSIGN_PASSWORD_FILE="$scratch/password"
    export AURORA_TRUST_SEED="$scratch/trust.seed" AURORA_REQUIRE_TRUST=1
    export AURORA_RELEASE_IMAGE="$bootc_repo:build-${GITHUB_RUN_ID:?}-${GITHUB_RUN_ATTEMPT:?}-$variant"
    export AURORA_IMAGE_VARIANT="$variant"
    export AURORA_RELEASE_VERSION="$version"
    if [[ "$variant" == virtualbox ]]; then
        export AURORA_VBOX_PASSWORD=aurora AURORA_VBOXMANAGE="$(command -v VBoxManage)"
    fi
    export CONTAINERS_STORAGE_CONF="$build_root/rootless-storage.conf"
    export AURORA_ISO_STORAGE_CONF="$build_root/rootful-storage.conf"
    export CARGO_TARGET_DIR="$build_root/cargo-target" TMPDIR="$build_root/tmp"
    export AURORA_LIVE_BUILD="$build_root/live" AURORA_ISO_DIR="$build_root/iso"
    # Verify both stores before building or pruning any images.
    rootless_graph="$(podman info --format '{{.Store.GraphRoot}}')"
    rootful_graph="$(sudo env "CONTAINERS_STORAGE_CONF=$AURORA_ISO_STORAGE_CONF" \
        podman info --format '{{.Store.GraphRoot}}')"
    if [[ "$rootless_graph" != "$build_root/rootless-graph" || "$rootful_graph" != "$build_root/rootful-graph" ]]; then
        echo "Podman did not select the isolated release stores in $build_root" >&2
        exit 1
    fi
    export AURORA_EPHEMERAL_RELEASE=1
    df -h -- "$build_root"
    bash "$source_dir/scripts/release.sh" --push "$release_flag" --channel "$track" --record "$scratch/record"
    image_digest="$(jq -er '.digest' "$scratch"/record/release-*.json)"
    expected_sha="$(jq -er '(.iso // .vbox).sha256' "$scratch"/record/release-*.json)"
    # Verify the variant's update-channel signature before assigning the
    # immutable ISO tag.
    verify_release_image
    mv "$AURORA_ISO_DIR/$built_name" "$AURORA_ISO_DIR/$iso_name"

    cd "$AURORA_ISO_DIR"
    oras push --artifact-type "$artifact_type" \
        --annotation "org.opencontainers.image.revision=$source_commit" \
        --annotation "org.aurora.bootc.digest=$image_digest" \
        --annotation "org.aurora.update-channel=$channel" \
        "$iso_tag" "$iso_name:$media_type"
    uploaded_image="$image_digest"
    read_iso "$REGISTRY_AUTH_FILE" "$(oras resolve "$iso_tag")"
    [[ "$image_digest" == "$uploaded_image" && "$iso_sha" == "$expected_sha" ]]
    rm -- "$iso_name"
    ;;
publish)
    confirm_release_order
    if [[ "$(gh api "repos/$source_repo/commits/refs/tags/$version" --jq .sha)" != "$source_commit" ]]; then
        echo "$version no longer points to $source_commit" >&2
        exit 1
    fi
    registry_login
    printf '{}\n' > "$scratch/anonymous.json"

    jq -er .notes "releases/$version.json" > "$scratch/release.md"
    cat >> "$scratch/release.md" <<EOF

## Download and Verify

Install [ORAS](https://oras.land/docs/installation/) and choose the ISO that matches your GPU. Put the ISO and the attached \`SHA256SUMS.txt\` in the same directory.

- Source commit \`$source_commit\`
EOF
    image_digests=()
    for variant in "${variants[@]}"; do
        select_variant "$variant"
        iso_digest="$(oras resolve "$iso_tag")"
        read_iso "$scratch/anonymous.json" "$iso_digest"
        # Both packages must be available to anonymous clients before the
        # download links or update tags are published.
        oras manifest fetch --registry-config "$scratch/anonymous.json" \
            "$bootc_repo@$image_digest" >/dev/null
        verify_release_image

        version_digest="$(resolve_tag "$bootc_repo:$image_tag")"
        if [[ -n "$version_digest" && "$version_digest" != "$image_digest" ]]; then
            echo "$bootc_repo:$image_tag already points at a different manifest" >&2
            exit 1
        fi
        image_digests+=("$image_digest")
        printf '%s  %s\n' "$iso_sha" "$iso_name" >> "$scratch/SHA256SUMS.txt"
        cat >> "$scratch/release.md" <<EOF

### $variant_title

\`\`\`bash
oras pull $iso_repo@$iso_digest
sha256sum --ignore-missing -c SHA256SUMS.txt
\`\`\`

- ISO SHA-256 \`$iso_sha\`
- bootc image \`$bootc_repo@$image_digest\`
- Update channel for installed systems \`$bootc_repo:$channel\`
EOF
        if [[ "$variant" == virtualbox ]]; then
            printf '%s\n' "- Import the OVA in VirtualBox 7 or newer. Sign in as \`aurora\` with the password \`aurora\` and change it at once with \`passwd\`. Keep the graphics controller on VMSVGA." >> "$scratch/release.md"
        elif [[ "$variant" != generic ]]; then
            printf '%s\n' '- Disable Secure Boot before installation.' >> "$scratch/release.md"
        fi
    done

    draft_flags=(--draft --verify-tag --title "Aurora $version" "${prerelease[@]}")
    if gh release view "$version" --repo "$source_repo" >/dev/null 2>&1; then
        [[ "$(gh release view "$version" --repo "$source_repo" --json isDraft --jq .isDraft)" == true ]]
        gh release edit "$version" --repo "$source_repo" --notes-file "$scratch/release.md" "${draft_flags[@]}"
        gh release upload "$version" "$scratch/SHA256SUMS.txt" --repo "$source_repo" --clobber
    else
        gh release create "$version" "$scratch/SHA256SUMS.txt" --repo "$source_repo" \
            --notes-file "$scratch/release.md" "${draft_flags[@]}"
    fi
    for index in "${!variants[@]}"; do
        select_variant "${variants[index]}"
        oras tag "$bootc_repo@${image_digests[index]}" "$image_tag" "$channel"
    done
    latest=false
    if [[ "$track" == latest ]]; then latest=true; fi
    gh release edit "$version" --repo "$source_repo" --draft=false --latest="$latest"
    ;;
*)
    echo "Unknown step: $mode" >&2
    exit 2
    ;;
esac
