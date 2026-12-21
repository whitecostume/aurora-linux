#!/usr/bin/env bash
# Fail if non-test Rust code outside i18n/ introduces a new hard-coded CJK
# literal or compares `language()` with a concrete `Language::*` variant.
# Existing legacy occurrences live in scripts/i18n-hardcoding-baseline.tsv
# until L3 drains them to zero.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

exec python3 "$ROOT/scripts/check-i18n-hardcoding.py" \
    --root "$ROOT" \
    --baseline "$ROOT/scripts/i18n-hardcoding-baseline.tsv" \
    "$@"
