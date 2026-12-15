#!/usr/bin/env bash
set -euo pipefail

version="${1:?provide the release tag}"
if [[ ! "$version" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-beta\.(0|[1-9][0-9]*))?$ ]]; then
    echo "Expected a tag such as v1.2.3 or v1.2.3-beta.1: $version" >&2
    exit 2
fi
if ! jq -e '
    (.notes | type == "string" and length > 0) and
    (if has("variants") then (.variants |
        type == "array" and length > 0 and length == (unique | length) and
        all(.[]; . == "generic" or . == "nvidia-580" or . == "nvidia-open" or . == "virtualbox"))
     else true end)
' "releases/$version.json" >/dev/null; then
    echo "Provide release notes and valid variants in releases/$version.json" >&2
    exit 2
fi
