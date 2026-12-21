#!/usr/bin/env bash
# Fail if any of the nine Fluent catalogues under i18n/ is incomplete, has
# mismatched variables, missing CLDR plural categories, syntax errors or
# unexpected keys.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo run --quiet --locked -p aurora-i18n-build --bin aurora-i18n-check -- "$ROOT/i18n"
