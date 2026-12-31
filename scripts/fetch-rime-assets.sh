#!/usr/bin/env bash
# Fetch and SHA-256 verify pinned rime-ice (雾凇拼音) and offline Octagram
# Chinese language model for image staging, with local cache reuse and
# an explicit `--fixture` mode for offline tests.
#
# Usage:
#   scripts/fetch-rime-assets.sh --dest <dir> [--cache <dir>] [--fixture]
set -euo pipefail

DEST=""
CACHE="${AURORA_RIME_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/aurora/rime-assets}"
FIXTURE=0

# Rime Ice 2026.06.30 and the upstream LTS Octagram asset. Pin the Git
# revision and release asset ID because tag names can be moved or reused.
RIME_ICE_REF="${AURORA_RIME_ICE_REF:-6810e8916d160498620a16fef2135956fecbd485}"
RIME_ICE_URL="${AURORA_RIME_ICE_URL:-https://codeload.github.com/iDvel/rime-ice/tar.gz/${RIME_ICE_REF}}"
RIME_ICE_SHA256="${AURORA_RIME_ICE_SHA256:-5e83281482af949fef9e34fb034432f874ec47d537a11f7210cce2965e35960c}"

GRAMMAR_URL="${AURORA_RIME_GRAMMAR_URL:-https://api.github.com/repos/amzxyz/rime-wanxiang-data/releases/assets/920606382}"
GRAMMAR_FALLBACK=""
# Shared runners can hit anonymous API limits. The public LTS link may
# move, so require the same digest and never bypass a configured mirror.
if [[ -z "${AURORA_RIME_GRAMMAR_URL:-}" ]]; then
    GRAMMAR_FALLBACK="https://github.com/amzxyz/rime-wanxiang-data/releases/download/LTS/wanxiang-lts-zh-hans.gram"
fi
GRAMMAR_SHA256="${AURORA_RIME_GRAMMAR_SHA256:-f524299e34277883f36068ec2cd036bac91d16656c39f66279c91408aa0a742b}"

while (( $# > 0 )); do
    case "$1" in
    --dest) DEST="${2:?--dest needs a path}"; shift 2 ;;
    --cache) CACHE="${2:?--cache needs a path}"; shift 2 ;;
    --fixture) FIXTURE=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

if [[ -z "$DEST" ]]; then
    echo "--dest is required" >&2
    exit 2
fi

mkdir -p "$DEST"

if (( FIXTURE )); then
    # Deterministic lightweight fixture so offline CI and dev tests can verify
    # staging, schema overlays, and LM detection without internet access.
    cat >"$DEST/rime_ice.schema.yaml" <<'EOF'
schema:
  schema_id: rime_ice
  name: 雾凇拼音
EOF
    cat >"$DEST/rime_ice.dict.yaml" <<'EOF'
---
name: rime_ice
version: "fixture"
sort: by_weight
...
极光	ji guang	1000
雾凇拼音	wu song pin yin	1000
EOF
    printf 'OCTAGRAM_FIXTURE_V1\n' >"$DEST/wanxiang-lts-zh-hans.gram"
    echo "staged deterministic rime-ice fixture into $DEST"
    exit 0
fi

mkdir -p "$CACHE"
work=$(mktemp -d "$CACHE/.rime-stage.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

download() {
    curl --fail --silent --show-error --location --retry 3 \
        --header 'Accept: application/octet-stream' --output "$1" "$2"
}

fetch() {
    local name="$1" url="$2" expected="$3" fallback="${4:-}" digest
    [[ "$expected" =~ ^[[:xdigit:]]{64}$ ]] || { echo "Invalid SHA-256 for $name" >&2; return 1; }
    local cached="$CACHE/${expected,,}-$name"
    if [[ ! -f "$cached" ]]; then
        if [[ "${AURORA_RIME_OFFLINE:-0}" == 1 ]]; then
            echo "Missing offline Rime asset: $cached" >&2
            return 1
        fi
        # Bash can clear errexit inside the command substitutions below.
        if ! download "$work/$name" "$url"; then
            if [[ -z "$fallback" ]]; then
                echo "Download failed for $name" >&2
                return 1
            fi
            echo "GitHub API download failed for $name, trying the public release URL" >&2
            download "$work/$name" "$fallback" || return 1
        fi
        digest=$(sha256sum <"$work/$name") || return 1
        [[ "${digest%% *}" == "${expected,,}" ]] || { echo "SHA-256 mismatch for $name" >&2; return 1; }
        mv -f -- "$work/$name" "$cached" || return 1
    fi
    digest=$(sha256sum <"$cached") || return 1
    [[ "${digest%% *}" == "${expected,,}" ]] || { echo "SHA-256 mismatch for $cached" >&2; return 1; }
    printf '%s\n' "$cached"
}

ice=$(fetch rime-ice.tar.gz "$RIME_ICE_URL" "$RIME_ICE_SHA256")
grammar=$(fetch wanxiang-lts-zh-hans.gram "$GRAMMAR_URL" "$GRAMMAR_SHA256" "$GRAMMAR_FALLBACK")
mkdir "$work/source"
tar -xzf "$ice" --strip-components=1 -C "$work/source"
test -s "$work/source/rime_ice.schema.yaml"
test -s "$work/source/rime_ice.dict.yaml"

# Keep platform-specific configs, screenshots and other repository files out
# of the runtime tree. Keep the license alongside the shipped source data.
cp -R -- "$work/source/"{cn_dicts,en_dicts,lua,opencc,LICENSE,default.yaml,custom_phrase.txt} \
    "$work/source/"*.schema.yaml "$work/source/"*.dict.yaml "$work/source/"symbols*.yaml "$DEST/"
cp -- "$grammar" "$DEST/wanxiang-lts-zh-hans.gram"

echo "staged verified rime-ice (${RIME_ICE_REF}) + wanxiang-lts-zh-hans.gram into $DEST"
