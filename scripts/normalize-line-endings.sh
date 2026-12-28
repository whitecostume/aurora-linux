#!/usr/bin/env bash
# Normalize CRLF in workspace text files (tracked and untracked).
#
# `.gitattributes` asks for LF, but a Windows editor (or a tool copying a file
# back through DrvFs) can rewrite a checked-out file with CRLF without Git
# noticing. That is fatal for installed shell scripts: a shebang of
# `#!/bin/sh\r` makes systemd fail with 203/EXEC, and a unit's ExecStart with
# CRLF does not resolve. Image builds therefore normalize the working tree
# before staging resources instead of trusting the checkout.
#
# Binary files and the OFL licence texts are skipped; the licence bytes are
# compared against the design delivery by scripts/test-design-assets.sh and
# are deliberately kept as shipped.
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

normalized=0
while IFS= read -r file; do
    [[ -f "$file" ]] || continue
    skipped "$file" && continue
    # Only a file that actually contains CR needs the binary test. `grep -I`
    # can classify a UTF-8 file with CRLF as binary, and a NUL inside a grep
    # pattern behaves as an empty pattern; od is unambiguous and dependency-free.
    LC_ALL=C grep -qU $'\r' "$file" 2>/dev/null || continue
    if od -An -tx1 "$file" 2>/dev/null | grep -qE '(^| )00( |$)'; then
        continue
    fi
    sed -i 's/\r$//' "$file"
    echo "normalized $file"
    normalized=$((normalized + 1))
done < <(git ls-files --cached --others --exclude-standard)

if (( normalized > 0 )); then
    echo "normalized $normalized text file(s) to LF"
else
    echo "line endings already LF"
fi
