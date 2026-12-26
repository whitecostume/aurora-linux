#!/usr/bin/env bash
# Fetch and SHA-256 verify pinned rime-ice (雾凇拼音) and offline Octagram
# Chinese language model for image staging, with local cache reuse and
# deterministic `--fixture` fallback for offline development / CI checks.
#
# Usage:
#   scripts/fetch-rime-assets.sh --dest <dir> [--cache <dir>] [--fixture]
set -euo pipefail

DEST=""
CACHE="${AURORA_RIME_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/aurora/rime-assets}"
FIXTURE=0

# Pinned upstream revisions (override with AURORA_RIME_ICE_URL / SHA256 for
# air-gapped mirrors; SHA-256 is always verified when non-empty).
RIME_ICE_REF="${AURORA_RIME_ICE_REF:-2025.03.05}"
RIME_ICE_URL="${AURORA_RIME_ICE_URL:-https://github.com/iDvel/rime-ice/archive/refs/tags/${RIME_ICE_REF}.tar.gz}"
RIME_ICE_SHA256="${AURORA_RIME_ICE_SHA256:-}"

GRAMMAR_URL="${AURORA_RIME_GRAMMAR_URL:-https://github.com/amzxyz/RIME-LMDG/releases/download/LTS/wanxiang-lts-zh-hans.gram}"
GRAMMAR_SHA256="${AURORA_RIME_GRAMMAR_SHA256:-}"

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

mkdir -p "$DEST" "$CACHE"

if (( FIXTURE )) || [[ "${AURORA_RIME_OFFLINE:-0}" == 1 && ! -f "$CACHE/rime-ice.tar.gz" ]]; then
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

verify_sha256() {
    local file="$1" expected="$2"
    if [[ -n "$expected" ]]; then
        echo "${expected}  ${file}" | sha256sum -c - >/dev/null
    fi
}

if [[ ! -f "$CACHE/rime-ice-${RIME_ICE_REF}.tar.gz" ]]; then
    curl -fsSL -o "$CACHE/rime-ice-${RIME_ICE_REF}.tar.gz.tmp" "$RIME_ICE_URL"
    verify_sha256 "$CACHE/rime-ice-${RIME_ICE_REF}.tar.gz.tmp" "$RIME_ICE_SHA256"
    mv "$CACHE/rime-ice-${RIME_ICE_REF}.tar.gz.tmp" "$CACHE/rime-ice-${RIME_ICE_REF}.tar.gz"
fi
verify_sha256 "$CACHE/rime-ice-${RIME_ICE_REF}.tar.gz" "$RIME_ICE_SHA256"

tar -xzf "$CACHE/rime-ice-${RIME_ICE_REF}.tar.gz" --strip-components=1 -C "$DEST"

if [[ ! -f "$CACHE/wanxiang-lts-zh-hans.gram" ]]; then
    curl -fsSL -o "$CACHE/wanxiang-lts-zh-hans.gram.tmp" "$GRAMMAR_URL"
    verify_sha256 "$CACHE/wanxiang-lts-zh-hans.gram.tmp" "$GRAMMAR_SHA256"
    mv "$CACHE/wanxiang-lts-zh-hans.gram.tmp" "$CACHE/wanxiang-lts-zh-hans.gram"
fi
verify_sha256 "$CACHE/wanxiang-lts-zh-hans.gram" "$GRAMMAR_SHA256"
install -m 0644 "$CACHE/wanxiang-lts-zh-hans.gram" "$DEST/wanxiang-lts-zh-hans.gram"

echo "staged verified rime-ice (${RIME_ICE_REF}) + wanxiang-lts-zh-hans.gram into $DEST"
