"""Compare the composited xdg-toplevel at each negotiated scale."""
import json
from pathlib import Path
import subprocess
import sys

out = Path("out/skia-present")
reference = Path(sys.argv[1]) if len(sys.argv) > 1 else None


def pixels(path, box):
    x, y, width, height = [round(v * scale) for v in box]
    return subprocess.check_output([
        "convert", str(path), "-crop", f"{width}x{height}+{x}+{y}",
        "+repage", "-depth", "8", "rgb:-",
    ])


def delta(left, right):
    if len(left) != len(right):
        raise ValueError("unequal image sizes")
    diffs = [abs(a - b) for a, b in zip(left, right)]
    return {"max_channel": max(diffs), "mean_channel": sum(diffs) / len(diffs),
            "changed_pixels": sum(any(diffs[i:i+3]) for i in range(0, len(diffs), 3))}


def ink(data):
    width = round(400 * scale)
    coords = [i for i, v in enumerate(data[::3]) if v > 125]
    if len(coords) < 500 * scale**2:
        raise ValueError("missing glyphs")
    xs = [i % width for i in coords]
    return [min(xs), min(coords) // width, max(xs) + 1, max(coords) // width + 1]


results = []
baseline_layout = None
regressions = []
for units in (120, 150, 180, 240):
    scale = units / 120
    labels = []
    for mode in ("shm", "egl"):
        shot = out / f"{mode}-{units}.png"
        layout = json.loads(shot.with_suffix(".json").read_text())
        if [node["id"] for node in layout] != [0, 1, 2]:
            raise ValueError(f"missing nodes in {shot}")
        if baseline_layout is None:
            baseline_layout = layout
        elif layout != baseline_layout:
            raise ValueError(f"logical layout changed in {shot}")
        panel = bytes(layout[0]["color"][:3])
        accent = bytes(layout[2]["color"][:3])
        # Include the first eight tile positions to detect stale submissions.
        strip = pixels(shot, (280, 360, 352, 64))
        expected = (panel * round(288 * scale) + accent * round(64 * scale)) * round(64 * scale)
        if strip != expected:
            raise ValueError(f"wrong tile or leaked pixels in {shot}")
        labels.append(pixels(shot, (280, 240, 400, 60)))
    stats = delta(*labels)
    if stats["max_channel"] > 4:
        raise ValueError(f"raster/EGL text mismatch at {units}: {stats}")
    row = {"scale_120": units, "ink_bounds": ink(labels[0]), "raster_vs_egl": stats}
    if reference:
        chrome = pixels(reference / f"chrome-{units}.png", (40, 40, 400, 60))
        row.update(chrome_ink_bounds=ink(chrome), raster_vs_chrome=delta(labels[0], chrome))
        # The mixed-script baseline must stay aligned. Allow a single pixel
        # of horizontal rounding at either edge of this particular run.
        edges = [abs(a - b) for a, b in zip(row["ink_bounds"], row["chrome_ink_bounds"])]
        if edges[1] or edges[3] or max(edges) > 1:
            regressions.append(units)
    results.append(row)
    print(row)
((reference or out) / "comparison.json").write_text(json.dumps(results, indent=2) + "\n")
if regressions:
    raise ValueError(f"Chromium text bounds regressed at scales (120ths): {regressions}")


if reference:
    clock = Path("out/skia-clock")
    rows = json.loads((clock / "metrics.json").read_text())

    def strip(path):
        # Compare white text over black at the shell's actual logical x/y.
        return subprocess.check_output([
            "convert", str(path), "-background", "black", "-alpha", "remove",
            "-crop", "200x576+1060+0", "+repage", "-depth", "8", "rgb:-",
        ])

    def bounds(data):
        coords = [i for i, v in enumerate(data[::3]) if v > 100]
        if not coords:
            raise ValueError("empty clock row")
        xs = [i % 200 + 1060 for i in coords]
        return [min(xs), min(coords) // 200, max(xs) + 1, max(coords) // 200 + 1]

    step = 200 * 32 * 3
    chrome = strip(reference / "clock.png")
    for mode in ("current", "skia"):
        data = strip(clock / f"{mode}.png")
        if len(data) != len(chrome) or len(data) != len(rows) * step:
            raise ValueError("clock strip size mismatch")
        for i, row in enumerate(rows):
            region = slice(i * step, (i + 1) * step)
            row["chrome_bounds"] = bounds(chrome[region])
            row[f"{mode}_bounds"] = bounds(data[region])
            row[f"{mode}_vs_chrome"] = delta(data[region], chrome[region])
    (clock / "comparison.json").write_text(json.dumps(rows, indent=2, ensure_ascii=False) + "\n")
