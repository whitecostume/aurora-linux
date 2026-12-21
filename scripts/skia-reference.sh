#!/usr/bin/env bash
# Linux reference for the diagnostic text run only. No design files are staged.
set -euo pipefail
cd "$(dirname "$0")/.."
version=159.0.8154.112
sha=698e182d4e1144476a76e1453057a7cd8b4a5532270ff8813942df620b02a802
out="$PWD/out/reference/skia-probe-$version"
mkdir -p "$out"
archive="$out/chrome-headless-shell-linux64.zip"
tmp=$(mktemp -d /tmp/aurora-reference.XXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
verify() { printf '%s  %s\n' "$sha" "$1" | sha256sum -c -; }
if [[ ! -f $archive ]]; then
    curl --proto '=https' -fLsS --retry 3 -o "$tmp/shell.zip" \
        "https://storage.googleapis.com/chrome-for-testing-public/$version/linux64/chrome-headless-shell-linux64.zip"
    verify "$tmp/shell.zip"
    mv "$tmp/shell.zip" "$archive"
fi
verify "$archive"
unzip -q "$archive" -d "$tmp"
chrome="$tmp/chrome-headless-shell-linux64/chrome-headless-shell"
"$chrome" --version | tee "$out/version.txt"
bash scripts/install-assets.sh --destdir "$tmp" --only fonts
cd "$tmp/usr/share/fonts/aurora"
cat >probe.html <<'HTML'
<!doctype html><meta charset="utf-8"><style>
@font-face { font-family: LocalInter; src:url(InterVariable.ttf); font-weight:100 900 }
@font-face { font-family: LocalCJK; src:url(NotoSansSC-VF.ttf); font-weight:100 900 }
body { margin:0; background:#0c1216; color:#edf6f2; text-rendering:optimizeLegibility }
div { position:absolute; left:40px; top:40px; width:400px; height:60px;
 font:650 28px/40px LocalInter,LocalCJK; font-variant-numeric:tabular-nums;
 letter-spacing:.02em; white-space:pre }
</style><div>Aurora 0123  极光</div>
HTML
for scale in 120 150 180 240; do
    factor=$(awk -v s="$scale" 'BEGIN { print s/120 }')
    "$chrome" --user-data-dir="$tmp/profile" --disable-gpu --disable-lcd-text \
        --disable-background-networking --window-size=480,320 --force-device-scale-factor="$factor" \
        --virtual-time-budget=1500 --screenshot="$out/chrome-$scale.png" "file://$PWD/probe.html" \
        >"$out/chrome-$scale.log" 2>&1
done
# A monochrome text strip isolates the delivered .c-time font, padding
# and tabular figures from wallpaper and the compositor blur.
python3 - "$OLDPWD/out/skia-clock/metrics.json" <<'PY_CLOCK'
import html, json, sys
from pathlib import Path
rows = json.loads(Path(sys.argv[1]).read_text())
assert len(rows) == 18
fonts = Path("probe.html").read_text().split("body {")[0]
with Path("clock.html").open("w") as dest:
    print(fonts, """body{margin:0;background:black;color:white;font-family:LocalInter,LocalCJK;
      text-rendering:optimizeLegibility}
      .row{height:32px;display:flex;justify-content:flex-end;align-items:center;box-sizing:border-box;border-bottom:1px solid transparent}
      .c-time{height:22px;padding:0 7px;display:flex;align-items:center;font-variant-numeric:tabular-nums}
      </style>""", file=dest)
    for row in rows:
        size = row["font_size"]
        # Isolate text shaping from the width of the adjacent scaled AI label.
        right = 1440 - row["clock_right"]
        print(f'<div class="row" style="padding-right:{right}px"><span class="c-time" style="font-size:{size}px">'
              f'{html.escape(row["text"])}</span></div>', file=dest)
PY_CLOCK
"$chrome" --user-data-dir="$tmp/profile" --disable-gpu --disable-lcd-text \
    --disable-background-networking --window-size=1440,576 --force-device-scale-factor=1 \
    --virtual-time-budget=1500 --screenshot="$out/clock.png" "file://$PWD/clock.html" \
    >"$out/clock.log" 2>&1
cd - >/dev/null
python3 scripts/compare-skia.py "$out"
