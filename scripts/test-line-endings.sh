#!/usr/bin/env bash
# Fail if a workspace text file uses CRLF.
#
# This is the gate behind scripts/normalize-line-endings.sh. It catches a
# committed CRLF blob (index), a checkout that a Windows tool rewrote after
# Git checked it out, and an untracked file before it is added. Binary assets
# and the OFL licence texts (kept byte-for-byte as shipped) are excluded
# exactly as in the normalizer.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

skipped() {
    case "$1" in
    resources/assets/fonts/OFL-*.txt | *.png | *.jpg | *.jpeg | *.ico | \
        *.woff2 | *.ttf | *.mp4 | *.ogg | *.wav | *.webp | *.gif | *.zip | *.iso | *.qcow2 | *.vdi)
        return 0
        ;;
    esac
    return 1
}

bad=()
while IFS= read -r file; do
    [[ -f "$file" ]] || continue
    skipped "$file" && continue
    LC_ALL=C grep -qU $'\r' "$file" 2>/dev/null || continue
    if od -An -tx1 "$file" 2>/dev/null | grep -qE '(^| )00( |$)'; then
        continue
    fi
    bad+=("$file")
done < <(git ls-files --cached --others --exclude-standard)

# A committed CRLF blob does not show up in the working tree once the
# normalizer has fixed it, so check the index too.
index_crlf="$(git ls-files --eol | awk '$1 == "i/crlf" && $3 !~ /-text|binary/ { print }')"

if (( ${#bad[@]} > 0 )) || [[ -n "$index_crlf" ]]; then
    echo "CRLF found in tracked text files:" >&2
    ((${#bad[@]} > 0)) && printf '  %s\n' "${bad[@]}" >&2
    [[ -n "$index_crlf" ]] && printf '  index: %s\n' "$index_crlf" >&2
    echo "run scripts/normalize-line-endings.sh and stage the result" >&2
    exit 1
fi

echo "line endings OK: workspace text files use LF"
