"""In-place Linux Chromium reference capture + geometry & CIEDE2000 comparison
for the full Skia + aurora-scene launcher (development-plan.md §4 / Stage 2.7)."""
import http.server
import json
import mimetypes
import os
from pathlib import Path
import socketserver
import subprocess
import sys
import threading
from urllib.parse import parse_qs, urlparse

import numpy as np


INJECT_HEAD = """<style id="aurora-ref-fonts">
@font-face { font-family: 'Inter'; src: url('/__fonts/InterVariable.ttf'); font-weight: 100 900; }
@font-face { font-family: 'Noto Sans SC'; src: url('/__fonts/NotoSansSC-VF.ttf'); font-weight: 100 900; }
@font-face { font-family: 'JetBrains Mono'; src: url('/__fonts/JetBrainsMono-Regular.ttf'); font-weight: 400; }
@font-face { font-family: 'JetBrains Mono'; src: url('/__fonts/JetBrainsMono-Bold.ttf'); font-weight: 700; }
body, .screen { font-family: 'Inter', 'Noto Sans SC', sans-serif !important; }
*, *::before, *::after { transition: none !important; animation: none !important; }
</style>"""

INJECT_BODY = """<script>
(async function() {
  try {
    if (document.fonts && document.fonts.ready) await document.fonts.ready;
    if (typeof openLauncher === 'function') openLauncher();
    // Keep the search field unfocused/empty or focused per query param; wait two frames for layout.
    await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
    const screen = document.querySelector('.screen');
    const sb = screen ? screen.getBoundingClientRect() : { left: 0, top: 0, width: 1440, height: 900 };
    const sx = (sb.width || 1440) / 1440;
    const sy = (sb.height || 900) / 900;
    const norm = el => {
      const r = el.getBoundingClientRect();
      return {
        left: +((r.left - sb.left) / sx).toFixed(2),
        top: +((r.top - sb.top) / sy).toFixed(2),
        right: +((r.right - sb.left) / sx).toFixed(2),
        bottom: +((r.bottom - sb.top) / sy).toFixed(2),
        width: +(r.width / sx).toFixed(2),
        height: +(r.height / sy).toFixed(2),
      };
    };
    const bounds = {};
    const one = (k, sel) => { const e = document.querySelector(sel); if (e) bounds[k] = norm(e); };
    one('launcher.orb', '.launch-head .orb');
    one('launcher.title', '.launch-head h2');
    one('launcher.esc', '.launch-head .esc');
    one('launcher.search', '.launch-search');
    one('launcher.footer', '.launch-foot');
    document.querySelectorAll('.launch-chips button').forEach((el, i) => {
      bounds['launcher.chip.' + i] = norm(el);
    });
    document.querySelectorAll('.recent-card').forEach((el, i) => {
      bounds['launcher.recent.' + i] = norm(el);
    });
    document.querySelectorAll('.app-tile').forEach((el, i) => {
      bounds['launcher.tile.' + i] = norm(el);
    });
    const mode = new URLSearchParams(location.search).get('theme') || 'dark';
    await fetch('/__bounds?theme=' + encodeURIComponent(mode), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(bounds),
    });
  } catch (e) {
    console.error('aurora-ref-error', e);
  }
})();
</script>"""


def start_server(design_dir: Path, fonts_dir: Path, collected: dict):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format, *args):
            pass

        def do_POST(self):
            parsed = urlparse(self.path)
            if parsed.path == "/__bounds":
                length = int(self.headers.get("Content-Length", "0"))
                payload = json.loads(self.rfile.read(length).decode("utf-8"))
                theme = parse_qs(parsed.query).get("theme", ["dark"])[0]
                collected[theme] = payload
                self.send_response(200)
                self.end_headers()
                return
            self.send_response(404)
            self.end_headers()

        def do_GET(self):
            parsed = urlparse(self.path)
            rel = parsed.path.lstrip("/")
            if rel.startswith("__fonts/"):
                target = (fonts_dir / rel[len("__fonts/"):]).resolve()
                if not str(target).startswith(str(fonts_dir.resolve())) or not target.is_file():
                    self.send_response(404)
                    self.end_headers()
                    return
                data = target.read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "font/ttf")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return

            target = (design_dir / rel).resolve()
            if not str(target).startswith(str(design_dir.resolve())) or not target.is_file():
                self.send_response(404)
                self.end_headers()
                return
            data = target.read_bytes()
            if rel == "prototype.html":
                text = data.decode("utf-8")
                text = text.replace("</head>", INJECT_HEAD + "\n</head>", 1)
                text = text.replace("</body>", INJECT_BODY + "\n</body>", 1)
                data = text.encode("utf-8")
                ctype = "text/html; charset=utf-8"
            else:
                ctype = mimetypes.guess_type(str(target))[0] or "application/octet-stream"
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    httpd = socketserver.TCPServer(("127.0.0.1", 0), Handler)
    port = httpd.server_address[1]
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    return httpd, port


def load_rgb(path: Path, width: int = 1440, height: int = 900) -> np.ndarray:
    raw = subprocess.check_output([
        "convert", str(path), "-depth", "8", "rgb:-"
    ])
    arr = np.frombuffer(raw, dtype=np.uint8)
    return arr.reshape((height, width, 3))


def rgb_to_lab(rgb: np.ndarray) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    # sRGB [0..255] -> linear RGB -> CIE XYZ (D65) -> CIE L*a*b*
    s = rgb.astype(np.float64) / 255.0
    lin = np.where(s <= 0.04045, s / 12.92, ((s + 0.055) / 1.055) ** 2.4)
    r, g, b = lin[..., 0], lin[..., 1], lin[..., 2]
    x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047
    y = (0.2126729 * r + 0.7151522 * g + 0.0721750 * b) / 1.00000
    z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883
    eps = 216.0 / 24389.0
    kappa = 24389.0 / 27.0
    f = lambda t: np.where(t > eps, np.cbrt(t), (kappa * t + 16.0) / 116.0)
    fx, fy, fz = f(x), f(y), f(z)
    L = 116.0 * fy - 16.0
    a = 500.0 * (fx - fy)
    b_ch = 200.0 * (fy - fz)
    return L, a, b_ch


def ciede2000(rgb1: np.ndarray, rgb2: np.ndarray) -> np.ndarray:
    """Vectorized Sharma et al. (2005) CIEDE2000 color difference."""
    L1, a1, b1 = rgb_to_lab(rgb1)
    L2, a2, b2 = rgb_to_lab(rgb2)

    C1 = np.hypot(a1, b1)
    C2 = np.hypot(a2, b2)
    C_bar = 0.5 * (C1 + C2)
    C_bar7 = C_bar ** 7
    G = 0.5 * (1.0 - np.sqrt(C_bar7 / (C_bar7 + 25.0 ** 7)))

    a1p = (1.0 + G) * a1
    a2p = (1.0 + G) * a2
    C1p = np.hypot(a1p, b1)
    C2p = np.hypot(a2p, b2)

    h1p = np.degrees(np.arctan2(b1, a1p)) % 360.0
    h2p = np.degrees(np.arctan2(b2, a2p)) % 360.0
    h1p = np.where((C1p == 0.0), 0.0, h1p)
    h2p = np.where((C2p == 0.0), 0.0, h2p)

    dLp = L2 - L1
    dCp = C2p - C1p

    dhp_raw = h2p - h1p
    dhp = np.where(
        (C1p * C2p) == 0.0,
        0.0,
        np.where(
            np.abs(dhp_raw) <= 180.0,
            dhp_raw,
            np.where(dhp_raw > 180.0, dhp_raw - 360.0, dhp_raw + 360.0),
        ),
    )
    dHp = 2.0 * np.sqrt(C1p * C2p) * np.sin(np.radians(dhp * 0.5))

    Lp_bar = 0.5 * (L1 + L2)
    Cp_bar = 0.5 * (C1p + C2p)
    hp_sum = h1p + h2p
    hp_bar = np.where(
        (C1p * C2p) == 0.0,
        hp_sum,
        np.where(
            np.abs(h1p - h2p) <= 180.0,
            0.5 * hp_sum,
            np.where(hp_sum < 360.0, 0.5 * (hp_sum + 360.0), 0.5 * (hp_sum - 360.0)),
        ),
    )

    T = (
        1.0
        - 0.17 * np.cos(np.radians(hp_bar - 30.0))
        + 0.24 * np.cos(np.radians(2.0 * hp_bar))
        + 0.32 * np.cos(np.radians(3.0 * hp_bar + 6.0))
        - 0.20 * np.cos(np.radians(4.0 * hp_bar - 63.0))
    )
    d_theta = 30.0 * np.exp(-(((hp_bar - 275.0) / 25.0) ** 2))
    Cp_bar7 = Cp_bar ** 7
    RC = 2.0 * np.sqrt(Cp_bar7 / (Cp_bar7 + 25.0 ** 7))
    Lp_m50 = (Lp_bar - 50.0) ** 2
    SL = 1.0 + (0.015 * Lp_m50) / np.sqrt(20.0 + Lp_m50)
    SC = 1.0 + 0.045 * Cp_bar
    SH = 1.0 + 0.015 * Cp_bar * T
    RT = -np.sin(np.radians(2.0 * d_theta)) * RC

    tL = dLp / SL
    tC = dCp / SC
    tH = dHp / SH
    return np.sqrt(np.maximum(0.0, tL ** 2 + tC ** 2 + tH ** 2 + RT * tC * tH))


def write_heatmap(de: np.ndarray, dest: Path) -> None:
    # Map ΔE2000 [0..25] to a dark-blue -> cyan -> yellow -> red heatmap.
    t = np.clip(de / 25.0, 0.0, 1.0)
    r = np.clip(2.0 * t - 0.5, 0.0, 1.0)
    g = np.clip(1.5 - np.abs(2.0 * t - 1.0) * 1.5, 0.0, 1.0) * np.where(t > 0.02, 1.0, 0.0)
    b = np.clip(1.0 - 2.0 * t, 0.0, 1.0) * np.where(t > 0.02, 1.0, 0.15)
    img = (np.stack([r, g, b], axis=-1) * 255.0).round().astype(np.uint8)
    h, w, _ = img.shape
    subprocess.run(
        ["convert", "-size", f"{w}x{h}", "-depth", "8", "rgb:-", str(dest)],
        input=img.tobytes(),
        check=True,
    )


def load_scene_bounds(path: Path) -> dict:
    items = json.loads(path.read_text())
    out = {}
    for item in items:
        sem = item.get("semantics")
        if sem and sem.get("label"):
            b = item["bounds"]
            out[sem["label"]] = {
                "left": b["left"],
                "top": b["top"],
                "right": b["right"],
                "bottom": b["bottom"],
                "width": b["right"] - b["left"],
                "height": b["bottom"] - b["top"],
            }
    return out


def main() -> None:
    design_dir, fonts_dir, chrome, out_dir, skia_dir = map(Path, sys.argv[1:6])
    collected: dict = {}
    httpd, port = start_server(design_dir, fonts_dir, collected)
    report = {}
    try:
        for mode in ("dark", "light"):
            shot = out_dir / f"chrome-launcher-{mode}.png"
            log = out_dir / f"chrome-launcher-{mode}.log"
            profile = out_dir / f".profile-{mode}"
            url = f"http://127.0.0.1:{port}/prototype.html?present=1&clean=1&theme={mode}&scene=palette"
            with log.open("w") as fp:
                subprocess.run(
                    [
                        str(chrome),
                        f"--user-data-dir={profile}",
                        "--disable-gpu",
                        "--disable-lcd-text",
                        "--disable-background-networking",
                        "--window-size=1440,900",
                        "--force-device-scale-factor=1",
                        "--virtual-time-budget=2500",
                        f"--screenshot={shot}",
                        url,
                    ],
                    stdout=fp,
                    stderr=subprocess.STDOUT,
                    check=True,
                )
            subprocess.run(["rm", "-rf", str(profile)], check=False)
            dom = collected.get(mode, {})
            (out_dir / f"chrome-launcher-{mode}-dom.json").write_text(
                json.dumps(dom, indent=2, ensure_ascii=False) + "\n"
            )
            scene = load_scene_bounds(skia_dir / f"{mode}-scene.json")
            geom = {}
            max_err = 0.0
            within_half_px = []
            outside_half_px = []
            for key in sorted(set(dom) & set(scene)):
                d, s = dom[key], scene[key]
                diff = {
                    "dx": round(s["left"] - d["left"], 2),
                    "dy": round(s["top"] - d["top"], 2),
                    "dw": round(s["width"] - d["width"], 2),
                    "dh": round(s["height"] - d["height"], 2),
                }
                err = max(abs(v) for v in diff.values())
                max_err = max(max_err, err)
                (within_half_px if err <= 0.5 else outside_half_px).append(key)
                geom[key] = {"chrome": d, "skia": s, "diff": diff, "max_abs": round(err, 2)}

            chrome_rgb = load_rgb(shot)
            skia_rgb = load_rgb(skia_dir / f"{mode}.png")
            de = ciede2000(skia_rgb, chrome_rgb)
            write_heatmap(de, out_dir / f"heatmap-{mode}.png")

            regions = {}
            crops = {
                "full": (0, 0, 1440, 900),
                "header": (200, 86, 1240, 124),
                "search": (200, 140, 780, 194),
                "chips": (200, 208, 500, 238),
                "recent": (200, 260, 1240, 345),
                "grid": (200, 360, 1240, 650),
            }
            for rname, (x0, y0, x1, y1) in crops.items():
                patch = de[y0:y1, x0:x1]
                regions[rname] = {
                    "mean_de2000": round(float(np.mean(patch)), 3),
                    "p95_de2000": round(float(np.percentile(patch, 95)), 3),
                    "p99_de2000": round(float(np.percentile(patch, 99)), 3),
                }

            report[mode] = {
                "matched_nodes": len(geom),
                "within_0_5px": len(within_half_px),
                "outside_0_5px": outside_half_px,
                "max_geom_err_px": round(max_err, 2),
                "color_de2000": regions,
                "geometry": geom,
            }
            print(
                f"[{mode}] matched={len(geom)} within_0.5px={len(within_half_px)} "
                f"outside={outside_half_px} full_de2000_mean={regions['full']['mean_de2000']} "
                f"p99={regions['full']['p99_de2000']} search_mean={regions['search']['mean_de2000']}"
            )
            if outside_half_px:
                raise SystemExit(
                    f"launcher geometry fidelity regression ({mode}): {len(within_half_px)}/{len(geom)} within 0.5px, outside={outside_half_px}"
                )
    finally:
        httpd.shutdown()

    (out_dir / "comparison.json").write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n"
    )


if __name__ == "__main__":
    main()
