#!/usr/bin/env bash
# Exercise the release downloader without network access or a real model.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export tmp
unset AURORA_RIME_GRAMMAR_URL AURORA_RIME_OFFLINE
mkdir "$tmp/cache" "$tmp/ice"
bash scripts/fetch-rime-assets.sh --fixture --dest "$tmp/ice"
model=wanxiang-lts-zh-hans.gram
touch "$tmp/ice/"{cn_dicts,en_dicts,lua,opencc,LICENSE,default.yaml,custom_phrase.txt,symbols.yaml}
tar -czf "$tmp/ice.tar.gz" -C "$tmp" ice
read -r AURORA_RIME_ICE_SHA256 _ < <(sha256sum "$tmp/ice.tar.gz")
read -r AURORA_RIME_GRAMMAR_SHA256 _ < <(sha256sum "$tmp/ice/$model")
export AURORA_RIME_ICE_SHA256 AURORA_RIME_GRAMMAR_SHA256
mv "$tmp/ice.tar.gz" "$tmp/cache/$AURORA_RIME_ICE_SHA256-rime-ice.tar.gz"

curl() {
    echo "${!#}" >>"$tmp/requests"
    case "${!#}" in
        https://github.com/amzxyz/rime-wanxiang-data/releases/download/LTS/wanxiang-lts-zh-hans.gram)
            cp "$tmp/ice/wanxiang-lts-zh-hans.gram" "${@: -2:1}" ;;
        *) return 22 ;;
    esac
}
export -f curl
fetch=(bash scripts/fetch-rime-assets.sh --dest "$tmp/data" --cache "$tmp/cache")
"${fetch[@]}"
cmp "$tmp/ice/$model" "$tmp/data/$model"
[[ $(wc -l <"$tmp/requests") == 2 ]]
rm "$tmp/cache/$AURORA_RIME_GRAMMAR_SHA256-$model"

echo corrupt >"$tmp/ice/$model"
if "${fetch[@]}" 2>"$tmp/error"; then exit 1; fi
grep -q "SHA-256 mismatch for $model" "$tmp/error"
[[ ! -e "$tmp/cache/$AURORA_RIME_GRAMMAR_SHA256-$model" ]]

> "$tmp/requests"
if AURORA_RIME_GRAMMAR_URL=https://mirror.invalid/model "${fetch[@]}" 2>"$tmp/error"; then exit 1; fi
[[ $(cat "$tmp/requests") == https://mirror.invalid/model ]]
grep -q "Download failed for $model" "$tmp/error"
if grep -Eq 'SHA-256 mismatch|No such file' "$tmp/error"; then exit 1; fi
