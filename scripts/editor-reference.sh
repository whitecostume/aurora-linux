#!/usr/bin/env bash
# Explicit design sync. Normal builds and CI do not read the external checkout.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-design.sh
design=$(design_dir) || { design_dir_hint; exit 1; }
reference="editor-components-$(git -C "$design" rev-parse --short HEAD)"
source scripts/lib-studio-reference.sh
python3 scripts/studio-metrics.py "$design" "$@"
if [[ ${1:-} != --write ]]; then
    export AURORA_TEST_FONT_DIR="$fonts_dir" AURORA_EDITOR_REFERENCE="$out"
    cargo test -p aurora-editor full_size_status_captions_fit_their_painted_line
    cargo test -p aurora-editor studio_client_at_reference_size
fi
python3 -B scripts/compare-editor.py "$design" "$fonts_dir" "$chrome" "$out" "$@"
