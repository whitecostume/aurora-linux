#!/usr/bin/env bash
# A2: enforce non-increasing line-count budgets for split compositor files.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BUDGETS="$ROOT/scripts/line-budgets.tsv"
[[ -f "$BUDGETS" ]] || {
    echo "Line budget check failed: missing $BUDGETS" >&2
    exit 1
}

failed=0
checked=0
while IFS=$'\t' read -r rel_path max_lines; do
    [[ -z "$rel_path" || "$rel_path" == \#* ]] && continue
    if [[ ! -f "$rel_path" ]]; then
        echo "Line budget check failed: tracked file missing: $rel_path" >&2
        failed=1
        continue
    fi
    actual=$(wc -l < "$rel_path" | tr -d ' ')
    checked=$((checked + 1))
    if (( actual > max_lines )); then
        echo "Line budget exceeded: $rel_path has $actual lines (budget: $max_lines)" >&2
        failed=1
    fi
done < "$BUDGETS"

if (( failed != 0 )); then
    exit 1
fi
echo "Line budget check passed ($checked files within ceiling)"
