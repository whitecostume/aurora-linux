#!/usr/bin/env python3
"""Stage 2.7 Component Gallery + Settings/States Linux Chromium reference
fidelity comparator (`development-plan.md` §4 / Round 4)."""
from __future__ import annotations

import http.server
import json
import mimetypes
from pathlib import Path
import socketserver
import subprocess
import sys
import threading
from urllib.parse import parse_qs, urlparse

import numpy as np


LOGICAL_W = 720
LOGICAL_H = 540
SCALES = [120, 150, 180, 240]


def phys_dim(logical: int, scale_120: int) -> int:
    return max(1, (logical * scale_120 + 60) // 120)


def gallery_html(tokens: dict, mode: str) -> str:
    t = tokens[mode]
    return f"""<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<style>
@font-face {{ font-family: 'Inter'; src: url('/__fonts/InterVariable.ttf'); font-weight: 100 900; }}
@font-face {{ font-family: 'Noto Sans SC'; src: url('/__fonts/NotoSansSC-VF.ttf'); font-weight: 100 900; }}
@font-face {{ font-family: 'JetBrains Mono'; src: url('/__fonts/JetBrainsMono-Regular.ttf'); font-weight: 400; }}
* {{ box-sizing: border-box; margin: 0; padding: 0; }}
html, body {{
  width: {LOGICAL_W}px; height: {LOGICAL_H}px; overflow: hidden;
  background: {t['surface']};
  font-family: 'Inter', 'Noto Sans SC', sans-serif;
  -webkit-font-smoothing: antialiased;
}}
.canvas {{ position: relative; width: {LOGICAL_W}px; height: {LOGICAL_H}px; }}
.node {{ position: absolute; }}
.heading {{
  left: 28px; top: 24px; width: 664px; height: 30px;
  font-size: 23px; font-weight: 650; line-height: 28px; letter-spacing: -0.01em;
  color: {t['text']}; display: flex; align-items: center; white-space: nowrap;
}}
.body {{
  left: 28px; top: 62px; width: 664px; height: 20px;
  font-size: 12px; font-weight: 400; line-height: 18px;
  color: {t['text_2']}; display: flex; align-items: center; white-space: nowrap;
}}
.mono {{
  left: 28px; top: 88px; width: 664px; height: 18px;
  font-family: 'JetBrains Mono', 'Noto Sans SC', monospace;
  font-variant-numeric: tabular-nums;
  font-size: 10.5px; font-weight: 400; line-height: 14px;
  color: {t['text_3']}; display: flex; align-items: center; white-space: nowrap;
}}
.btn {{
  top: 128px; width: 128px; height: 34px; border-radius: 8px;
  font-size: 11.5px; font-weight: 500; line-height: 16px;
  display: flex; align-items: center; justify-content: center; white-space: nowrap;
}}
.btn.primary {{ left: 28px; background: {t['accent']}; color: {t['on_accent']}; }}
.btn.secondary {{ left: 168px; background: {t['card']}; border: 1px solid {t['hairline']}; color: {t['text']}; }}
.btn.disabled {{ left: 308px; background: {t['card']}; border: 1px solid {t['hairline']}; color: {t['text_3']}; opacity: 0.45; }}
.sw {{ top: 137px; width: 28px; height: 16px; border-radius: 8px; }}
.sw .knob {{ position: absolute; top: 2px; width: 12px; height: 12px; border-radius: 6px; background: #fff; }}
.sw.on {{ left: 468px; background: {t['accent']}; }}
.sw.on .knob {{ left: 14px; }}
.sw.off {{ left: 512px; background: {t['card']}; border: 1px solid {t['hairline']}; }}
.sw.off .knob {{ left: 1px; top: 1px; }}
.card, .glass {{
  top: 192px; width: 320px; height: 116px; border-radius: 12px;
}}
.card {{ left: 28px; background: {t['card']}; border: 1px solid {t['hairline']}; }}
.glass {{ left: 372px; background: {t['glass']}; border: 1px solid {t['glass_border']}; }}
.card-title {{
  position: absolute; left: 15px; top: 13px; width: 288px; height: 20px;
  font-size: 13px; font-weight: 500; line-height: 18px; color: {t['text']}; white-space: nowrap;
}}
.card-sub {{
  position: absolute; left: 15px; top: 39px; width: 288px; height: 18px;
  font-size: 11px; font-weight: 400; line-height: 16px; color: {t['text_2']}; white-space: nowrap;
}}
</style>
</head>
<body>
<div class="canvas">
  <div class="node heading" data-id="gallery.heading">Aurora Studio · 组件保真画廊</div>
  <div class="node body" data-id="gallery.body">Inter 4.001 + Noto Sans SC 2.004 · 场景树与 Chromium 基线核对</div>
  <div class="node mono" data-id="gallery.mono">12月5日 周六 · 15:08 · 12.5 MB/s · 1440x900</div>
  <div class="node btn primary" data-id="gallery.btn.primary">应用更改</div>
  <div class="node btn secondary" data-id="gallery.btn.secondary">取消</div>
  <div class="node btn disabled" data-id="gallery.btn.disabled">不可用</div>
  <div class="node sw on" data-id="gallery.switch.on"><div class="knob"></div></div>
  <div class="node sw off" data-id="gallery.switch.off"><div class="knob"></div></div>
  <div class="node card" data-id="gallery.card">
    <div class="card-title">卡片容器 · 12 px 圆角</div>
    <div class="card-sub">纯色填充与 1 px 描边对齐设计令牌</div>
  </div>
  <div class="node glass" data-id="gallery.glass">
    <div class="card-title">玻璃面板 · glass / glass-border</div>
    <div class="card-sub">半透明层与减少透明回退统一取自 Theme</div>
  </div>
</div>
<script>
(async function() {{
  if (document.fonts && document.fonts.ready) await document.fonts.ready;
  await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
  const out = {{}};
  document.querySelectorAll('[data-id]').forEach(el => {{
    const r = el.getBoundingClientRect();
    out[el.dataset.id] = {{
      left: +r.left.toFixed(2), top: +r.top.toFixed(2),
      right: +r.right.toFixed(2), bottom: +r.bottom.toFixed(2),
      width: +r.width.toFixed(2), height: +r.height.toFixed(2),
    }};
  }});
  await fetch('/__bounds?key=' + encodeURIComponent(location.search), {{
    method: 'POST', headers: {{ 'Content-Type': 'application/json' }},
    body: JSON.stringify(out),
  }});
}})();
</script>
</body>
</html>"""


def load_png_rgb(path: Path, w: int, h: int) -> np.ndarray:
    raw = subprocess.check_output(["convert", str(path), "-depth", "8", "rgb:-"])
    return np.frombuffer(raw, dtype=np.uint8).reshape((h, w, 3))


def load_rgba_as_rgb(path: Path, w: int, h: int) -> np.ndarray:
    raw = path.read_bytes()
    arr = np.frombuffer(raw, dtype=np.uint8).reshape((h, w, 4))
    return arr[..., :3].copy()


def rgb_to_lab(rgb: np.ndarray):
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
    return 116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)


def ciede2000(rgb1: np.ndarray, rgb2: np.ndarray) -> np.ndarray:
    L1, a1, b1 = rgb_to_lab(rgb1)
    L2, a2, b2 = rgb_to_lab(rgb2)
    C1, C2 = np.hypot(a1, b1), np.hypot(a2, b2)
    C_bar = 0.5 * (C1 + C2)
    G = 0.5 * (1.0 - np.sqrt(C_bar**7 / (C_bar**7 + 25.0**7)))
    a1p, a2p = (1.0 + G) * a1, (1.0 + G) * a2
    C1p, C2p = np.hypot(a1p, b1), np.hypot(a2p, b2)
    h1p = np.where(C1p == 0.0, 0.0, np.degrees(np.arctan2(b1, a1p)) % 360.0)
    h2p = np.where(C2p == 0.0, 0.0, np.degrees(np.arctan2(b2, a2p)) % 360.0)
    dLp, dCp = L2 - L1, C2p - C1p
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
    Lp_bar, Cp_bar = 0.5 * (L1 + L2), 0.5 * (C1p + C2p)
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
    RC = 2.0 * np.sqrt(Cp_bar**7 / (Cp_bar**7 + 25.0**7))
    Lp_m50 = (Lp_bar - 50.0) ** 2
    SL = 1.0 + (0.015 * Lp_m50) / np.sqrt(20.0 + Lp_m50)
    SC = 1.0 + 0.045 * Cp_bar
    SH = 1.0 + 0.015 * Cp_bar * T
    RT = -np.sin(np.radians(2.0 * d_theta)) * RC
    return np.sqrt(
        np.maximum(0.0, (dLp / SL) ** 2 + (dCp / SC) ** 2 + (dHp / SH) ** 2 + RT * (dCp / SC) * (dHp / SH))
    )


def write_heatmap(de: np.ndarray, dest: Path) -> None:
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


def start_server(design_dir: Path, fonts_dir: Path, tokens: dict, collected: dict):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format, *args):
            pass

        def do_POST(self):
            parsed = urlparse(self.path)
            if parsed.path == "/__bounds":
                length = int(self.headers.get("Content-Length", "0"))
                payload = json.loads(self.rfile.read(length).decode("utf-8"))
                key = parse_qs(parsed.query).get("key", ["default"])[0]
                collected[key] = payload
                self.send_response(200)
                self.end_headers()
                return
            self.send_response(404)
            self.end_headers()

        def do_GET(self):
            parsed = urlparse(self.path)
            rel = parsed.path.lstrip("/")
            if rel == "__gallery.html":
                mode = parse_qs(parsed.query).get("theme", ["dark"])[0]
                body = gallery_html(tokens, mode).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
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


def run_chrome(chrome: Path, url: str, shot: Path, w: int, h: int, dpr: float, out_dir: Path) -> None:
    profile = out_dir / f".profile-{shot.stem}"
    subprocess.run(
        [
            str(chrome),
            f"--user-data-dir={profile}",
            "--disable-gpu",
            "--disable-lcd-text",
            "--disable-background-networking",
            f"--window-size={w},{h}",
            f"--force-device-scale-factor={dpr}",
            "--virtual-time-budget=2000",
            f"--screenshot={shot}",
            url,
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=True,
    )
    subprocess.run(["rm", "-rf", str(profile)], check=False)


def main() -> None:
    design_dir, fonts_dir, chrome, out_dir = map(Path, sys.argv[1:5])
    tokens = json.loads((out_dir / "tokens.json").read_text())
    collected: dict = {}
    httpd, port = start_server(design_dir, fonts_dir, tokens, collected)
    report: dict = {"gallery": {}, "design_references": {}}

    try:
        for mode in ("dark", "light"):
            scene = load_scene_bounds(out_dir / f"skia-{mode}-scene.json")
            report["gallery"][mode] = {}
            for scale_120 in SCALES:
                dpr = scale_120 / 120.0
                pw, ph = phys_dim(LOGICAL_W, scale_120), phys_dim(LOGICAL_H, scale_120)
                shot = out_dir / f"chrome-gallery-{mode}-{scale_120}.png"
                query = f"?theme={mode}&scale={scale_120}"
                run_chrome(chrome, f"http://127.0.0.1:{port}/__gallery.html{query}", shot, LOGICAL_W, LOGICAL_H, dpr, out_dir)
                dom = collected.get(query, {})
                assert len(dom) == len(scene) == 10, f"expected 10 nodes, got dom={len(dom)} scene={len(scene)}"
                outside = []
                max_err = 0.0
                for key in sorted(scene):
                    d, s = dom[key], scene[key]
                    err = max(
                        abs(s["left"] - d["left"]),
                        abs(s["top"] - d["top"]),
                        abs(s["width"] - d["width"]),
                        abs(s["height"] - d["height"]),
                    )
                    max_err = max(max_err, err)
                    if err > 0.5:
                        outside.append((key, round(err, 2)))
                assert not outside, f"gallery geometry error ({mode}@{scale_120}): {outside}"

                chrome_rgb = load_png_rgb(shot, pw, ph)
                skia_rgb = load_rgba_as_rgb(out_dir / f"skia-{mode}-{scale_120}.rgba", pw, ph)
                subprocess.run(
                    ["convert", "-size", f"{pw}x{ph}", "-depth", "8", "rgb:-", str(out_dir / f"skia-{mode}-{scale_120}.png")],
                    input=skia_rgb.tobytes(),
                    check=True,
                )
                de = ciede2000(skia_rgb, chrome_rgb)
                if scale_120 == 120:
                    write_heatmap(de, out_dir / f"heatmap-gallery-{mode}.png")

                # Check per-node pure-fill & component ΔE2000.
                per_node = {}
                for key, b in scene.items():
                    x0 = max(0, phys_dim(b["left"], scale_120))
                    y0 = max(0, phys_dim(b["top"], scale_120))
                    x1 = min(pw, phys_dim(b["right"], scale_120))
                    y1 = min(ph, phys_dim(b["bottom"], scale_120))
                    patch = de[y0:y1, x0:x1]
                    per_node[key] = {
                        "mean_de2000": round(float(np.mean(patch)), 3),
                        "p95_de2000": round(float(np.percentile(patch, 95)), 3),
                    }
                full_mean = round(float(np.mean(de)), 3)
                full_p99 = round(float(np.percentile(de, 99)), 3)
                assert full_mean <= 2.5, f"gallery full ΔE2000 too high ({mode}@{scale_120}): {full_mean}"
                # Solid surface fill interior check (card + glass lower half without text)
                card_interior = de[phys_dim(252, scale_120):phys_dim(300, scale_120), phys_dim(40, scale_120):phys_dim(336, scale_120)]
                glass_interior = de[phys_dim(252, scale_120):phys_dim(300, scale_120), phys_dim(384, scale_120):phys_dim(680, scale_120)]
                assert float(np.mean(card_interior)) <= 0.5, f"card fill ΔE2000={np.mean(card_interior)}"
                assert float(np.mean(glass_interior)) <= 0.5, f"glass fill ΔE2000={np.mean(glass_interior)}"

                report["gallery"][mode][str(scale_120)] = {
                    "matched_nodes": len(scene),
                    "within_0_5px": len(scene) - len(outside),
                    "max_geom_err_px": round(max_err, 2),
                    "full_mean_de2000": full_mean,
                    "full_p99_de2000": full_p99,
                    "per_node": per_node,
                }
                print(
                    f"[gallery {mode}@{scale_120}] nodes=10/10 max_geom={max_err:.2f}px "
                    f"full_de2000_mean={full_mean} p99={full_p99} "
                    f"card_fill={np.mean(card_interior):.3f} glass_fill={np.mean(glass_interior):.3f}"
                )

        # In-place Chromium reference captures for Settings (1120x720) and States (dialogs)
        for page, query, w, h in [
            ("settings-appearance-dark", "settings.html?page=appearance&theme=dark", 1120, 720),
            ("settings-appearance-light", "settings.html?page=appearance&theme=light", 1120, 720),
            ("states-dialogs-dark", "states.html?group=dialogs&theme=dark", 1440, 900),
            ("states-dialogs-light", "states.html?group=dialogs&theme=light", 1440, 900),
        ]:
            shot = out_dir / f"chrome-{page}.png"
            run_chrome(chrome, f"http://127.0.0.1:{port}/{query}", shot, w, h, 1.0, out_dir)
            assert shot.exists() and shot.stat().st_size > 0, f"missing reference {shot}"
            report["design_references"][page] = {"size": f"{w}x{h}", "bytes": shot.stat().st_size}
    finally:
        httpd.shutdown()

    (out_dir / "report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    print(f"Fidelity gallery report saved: {out_dir / 'report.json'}")


if __name__ == "__main__":
    main()
