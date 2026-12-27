#!/usr/bin/env python3
"""Isolated single-app compatibility probe for UF23.

Intended to run inside:
    unshare --user --map-current-user --pid --fork --kill-child --mount-proc \
        python3 scripts/compat/run-single-app.py ...

Collects all 5 UF23 signals:
  1. Launcher registry visibility, display name & icon resolution (`aurora-open --inspect-app`)
  2. Launch via `aurora-appd`, liveness, exit code/signal, stderr & audit log
  3. Headless compositor window mapping + automated screenshot pixel analysis
     (detecting shadow-only ghost windows, solid black/white/blank screens, zero-size)
  4. Basic window interaction: focus, maximize/unmaximize resize, clean close & orphan check
  5. Structured JSON result written to `--result-json`
"""
from __future__ import annotations

import argparse
import json
import math
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image, ImageChops


def wait_for_file(path: Path, timeout: float = 15.0, socket_only: bool = False) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            if not socket_only:
                return True
            try:
                import stat
                if stat.S_ISSOCK(path.stat().st_mode):
                    return True
            except OSError:
                pass
        time.sleep(0.05)
    return False


def control_call(sock_path: Path, req: dict, timeout: float = 8.0) -> dict:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(timeout)
        s.connect(str(sock_path))
        s.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
        f = s.makefile("r", encoding="utf-8")
        hello = json.loads(f.readline())
        if not hello.get("ok"):
            raise RuntimeError(f"control hello failed: {hello}")
        s.sendall((json.dumps(req) + "\n").encode("utf-8"))
        line = f.readline()
        if not line:
            raise RuntimeError("empty reply from control socket")
        return json.loads(line)


def get_snapshot(sock_path: Path) -> dict:
    reply = control_call(sock_path, {"kind": "snapshot"})
    if not reply.get("ok"):
        raise RuntimeError(f"snapshot failed: {reply}")
    return json.loads(reply["data"])


def take_screenshot(sock_path: Path, out_path: Path, timeout: float = 12.0) -> bool:
    if out_path.exists():
        out_path.unlink()
    reply = control_call(sock_path, {"kind": "screenshot", "path": str(out_path)}, timeout=timeout)
    if not reply.get("ok"):
        return False
    deadline = time.monotonic() + 6.0
    while time.monotonic() < deadline:
        if out_path.exists() and out_path.stat().st_size > 1000:
            try:
                with Image.open(out_path) as im:
                    im.load()
                    if im.size == (1440, 900):
                        return True
            except Exception:
                pass
        time.sleep(0.08)
    return False


def analyze_frame(baseline_path: Path, shot_path: Path) -> dict:
    """Compare shot against empty desktop baseline to classify window visual content."""
    with Image.open(baseline_path) as b_im, Image.open(shot_path) as s_im:
        base = b_im.convert("RGB")
        shot = s_im.convert("RGB")

    diff = ImageChops.difference(base, shot)
    # Build binary mask where any channel differs by > 8
    diff_gray = diff.convert("L")
    mask = diff_gray.point(lambda p: 255 if p > 8 else 0)
    bbox = mask.getbbox()
    if not bbox:
        return {
            "status": "zero_size_or_invisible",
            "diff_px": 0,
            "bbox": None,
            "bbox_w": 0,
            "bbox_h": 0,
            "interior_diff_px": 0,
            "interior_mean_luma": 0.0,
            "interior_std": 0.0,
            "interior_unique_colors": 0,
        }

    x0, y0, x1, y1 = bbox
    bbox_w = x1 - x0
    bbox_h = y1 - y0
    # Count non-zero pixels in mask via histogram
    hist = mask.histogram()
    diff_px = hist[255]

    # Strong mask (>22 delta) excludes subtle drop-shadow darkening over wallpaper
    strong_mask = diff_gray.point(lambda p: 255 if p > 22 else 0)
    strong_bbox = strong_mask.getbbox()
    strong_px = strong_mask.histogram()[255]

    # Inset client interior by 36px horizontally and 42px top / 36px bottom to skip
    # soft drop shadow (~24px) and SSD titlebar (34px) when measuring window content.
    ix0 = min(x1 - 1, x0 + min(36, bbox_w // 6))
    iy0 = min(y1 - 1, y0 + min(48, bbox_h // 5))
    ix1 = max(ix0 + 1, x1 - min(36, bbox_w // 6))
    iy1 = max(iy0 + 1, y1 - min(36, bbox_h // 6))

    interior_mask = mask.crop((ix0, iy0, ix1, iy1))
    interior_diff_px = interior_mask.histogram()[255]
    interior_area = max(1, (ix1 - ix0) * (iy1 - iy0))
    interior_coverage = interior_diff_px / interior_area

    interior_rgb = shot.crop((ix0, iy0, ix1, iy1))
    # Downsample to max 240x160 for fast stats & quantized color counting
    thumb = interior_rgb.resize((min(240, max(1, ix1 - ix0)), min(160, max(1, iy1 - iy0))))
    luma = thumb.convert("L")
    pixels_l = list(luma.getdata())
    n = max(1, len(pixels_l))
    mean_l = sum(pixels_l) / n
    var_l = sum((v - mean_l) ** 2 for v in pixels_l) / n
    std_l = math.sqrt(var_l)

    # Quantize RGB to 4-bit per channel (4096 buckets) to ignore tiny dither noise
    quant_colors = len({(r >> 4, g >> 4, b >> 4) for r, g, b in thumb.getdata()})

    # Classify visual status
    if diff_px < 1000 or bbox_w < 32 or bbox_h < 32:
        status = "zero_size_or_invisible"
    elif interior_coverage < 0.08 or (strong_px < 800 and interior_diff_px < 1200):
        status = "shadow_only"
    elif mean_l < 7.0 and std_l < 3.0 and quant_colors <= 2:
        status = "solid_black"
    elif std_l < 1.2 and quant_colors <= 2 and interior_area > 10000:
        status = "solid_flat"
    else:
        status = "visible_ok"

    return {
        "status": status,
        "diff_px": diff_px,
        "strong_px": strong_px,
        "bbox": [x0, y0, x1, y1],
        "strong_bbox": list(strong_bbox) if strong_bbox else None,
        "bbox_w": bbox_w,
        "bbox_h": bbox_h,
        "interior_diff_px": interior_diff_px,
        "interior_coverage": round(interior_coverage, 3),
        "interior_mean_luma": round(mean_l, 2),
        "interior_std": round(std_l, 2),
        "interior_unique_colors": quant_colors,
    }


def list_live_child_comms(exclude_pids: set[int]) -> list[str]:
    """Inspect /proc inside our private PID namespace for remaining app processes."""
    comms = []
    my_pid = os.getpid()
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        pid = int(entry)
        if pid in (1, my_pid) or pid in exclude_pids:
            continue
        try:
            comm = Path(f"/proc/{pid}/comm").read_text(encoding="utf-8", errors="replace").strip()
            cmdline = Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\x00", b" ").decode("utf-8", errors="replace").strip()
            if comm in ("dbus-daemon", "aurora-comp", "aurora-portal", "Xwayland", "xdg-desktop-portal", "xdg-desktop-portal-gtk", "xdg-document-portal", "flatpak-portal", "xdg-permission-store", "fusermount3"):
                continue
            comms.append(f"{pid}:{comm}" + (f" ({cmdline[:80]})" if cmdline else ""))
        except OSError:
            continue
    return comms


def send_shell_cmd(shell_sock: socket.socket, cmd: dict) -> None:
    shell_sock.sendall((json.dumps(cmd) + "\n").encode("utf-8"))


def drain_shell(shell_sock: socket.socket) -> None:
    shell_sock.setblocking(False)
    try:
        while True:
            data = shell_sock.recv(65536)
            if not data:
                break
    except BlockingIOError:
        pass
    finally:
        shell_sock.setblocking(True)


def tail_text(path: Path, max_lines: int = 40, max_chars: int = 4000) -> str:
    if not path.exists():
        return ""
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""
    lines = text.splitlines()[-max_lines:]
    out = "\n".join(lines)
    return out[-max_chars:]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--kind", choices=["flatpak", "appimage"], required=True)
    ap.add_argument("--app-id", required=True, help="Flatpak app_id or AppImage slug")
    ap.add_argument("--bin-dir", required=True)
    ap.add_argument("--flatpak-repo", help="Shared user Flatpak repo path (for --kind flatpak)")
    ap.add_argument("--appimage-path", help="Local .AppImage file path (for --kind appimage)")
    ap.add_argument("--screenshot-dir", required=True)
    ap.add_argument("--result-json", required=True)
    ap.add_argument("--map-timeout", type=float, default=35.0)
    ap.add_argument("--network", action="store_true", help="Grant network policy for this test")
    args = ap.parse_args()

    bin_dir = Path(args.bin_dir).resolve()
    shot_dir = Path(args.screenshot_dir).resolve()
    shot_dir.mkdir(parents=True, exist_ok=True)
    result_path = Path(args.result_json).resolve()
    result_path.parent.mkdir(parents=True, exist_ok=True)

    result: dict = {
        "kind": args.kind,
        "app_id": args.app_id,
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "signals": {
            "install_and_registry": {},
            "launch_and_audit": {},
            "window_and_visual": {},
            "interaction": {},
        },
        "overall_status": "error",
        "failure_category": None,
        "failure_summary": "",
        "screenshots": {},
    }

    tmp = Path(tempfile.mkdtemp(prefix="aurora-compat-one."))
    procs: list[subprocess.Popen] = []
    shell_sock: socket.socket | None = None

    try:
        home = tmp / "home"
        data = tmp / "data"
        config = tmp / "config"
        cache = tmp / "cache"
        state = tmp / "state"
        run = tmp / "run"
        for d in (home, data, config, cache, state, run):
            d.mkdir(mode=0o700, parents=True, exist_ok=True)

        env = os.environ.copy()
        env.update(
            {
                "HOME": str(home),
                "XDG_DATA_HOME": str(data),
                "XDG_CONFIG_HOME": str(config),
                "XDG_CACHE_HOME": str(cache),
                "XDG_STATE_HOME": str(state),
                "XDG_RUNTIME_DIR": str(run),
                "AURORA_SESSION_FILE": str(tmp / "session.json"),
                "WAYLAND_DISPLAY": "wayland-compat",
                "AURORA_APPD_NO_CGROUP": "1",
                "AURORA_PORTAL_AUTO_APPROVE": "1",
                "AURORA_NETWORK_PROMPTS": "0",
                "AURORA_DEV_UNSIGNED": "1",
                "AURORA_TEST_SCREENSHOT_CLIENT": shutil.which("python3") or sys.executable,
                "XDG_SESSION_TYPE": "wayland",
                "XDG_CURRENT_DESKTOP": "Aurora",
                "LIBGL_ALWAYS_SOFTWARE": "1",
                "GALLIUM_DRIVER": "llvmpipe",
                "RUST_LOG": "aurora_comp=info,smithay=warn",
                "AURORA_XWAYLAND_DISPLAY_FILE": str(tmp / "xwayland-display"),
            }
        )
        for k in ("AURORA_BWRAP", "DISPLAY", "WAYLAND_SOCKET", "FLATPAK_USER_DIR", "DBUS_SESSION_BUS_ADDRESS"):
            env.pop(k, None)

        if args.network:
            pol_dir = config / "aurora" / "policies"
            pol_dir.mkdir(parents=True, exist_ok=True)

        # ---- Signal 1: Install (for AppImage) & Registry probe ----
        target_id = args.app_id
        if args.kind == "flatpak":
            if not args.flatpak_repo:
                raise RuntimeError("--flatpak-repo required for flatpak")
            os.symlink(args.flatpak_repo, data / "flatpak")
            result["signals"]["install_and_registry"]["install_ok"] = True
        else:
            if not args.appimage_path:
                raise RuntimeError("--appimage-path required for appimage")
            src_img = Path(args.appimage_path).resolve()
            inst_proc = subprocess.run(
                [str(bin_dir / "aurora-appimage"), "install", str(src_img)],
                env=env,
                capture_output=True,
                text=True,
                timeout=90,
            )
            result["signals"]["install_and_registry"]["install_rc"] = inst_proc.returncode
            result["signals"]["install_and_registry"]["install_stdout"] = inst_proc.stdout.strip()[:1000]
            result["signals"]["install_and_registry"]["install_stderr"] = inst_proc.stderr.strip()[:1000]
            if inst_proc.returncode != 0:
                result["signals"]["install_and_registry"]["install_ok"] = False
                result["overall_status"] = "fail"
                result["failure_category"] = "installer_or_package"
                result["failure_summary"] = (inst_proc.stderr or inst_proc.stdout).strip()[:300]
                result_path.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
                return 0
            result["signals"]["install_and_registry"]["install_ok"] = True
            # Determine installed AppImage id from installer stdout (`id: <id>`),
            # falling back to aurora_apps::appimage_id sanitization rules.
            target_id = ""
            for line in inst_proc.stdout.splitlines():
                if line.startswith("id:"):
                    target_id = line.split(":", 1)[1].strip()
                    break
            if not target_id:
                target_id = "".join(
                    ch.lower() if (ch.isascii() and (ch.isalnum() or ch in "-_.")) else ("-" if ch.isspace() else "")
                    for ch in src_img.stem
                ) or "appimage"
            result["signals"]["install_and_registry"]["installed_id"] = target_id

        # Query aurora-open --inspect-app using real aurora_apps::Registry::load()
        reg_proc = subprocess.run(
            [str(bin_dir / "aurora-open"), "--inspect-app", target_id],
            env=env,
            capture_output=True,
            text=True,
            timeout=15,
        )
        reg_info = {}
        if reg_proc.returncode == 0 and reg_proc.stdout.strip():
            try:
                reg_info = json.loads(reg_proc.stdout.strip())
            except json.JSONDecodeError:
                reg_info = {"raw": reg_proc.stdout.strip()[:300]}
        result["signals"]["install_and_registry"]["registry"] = reg_info
        if args.network and reg_info.get("id"):
            pol_path = config / "aurora" / "policies" / f"{reg_info['id']}.json"
            pol_path.write_text('{"network":true}\n', encoding="utf-8")
            pol_path.chmod(0o600)

        # ---- Start isolated D-Bus, headless compositor (with XWayland), portal ----
        bus_sock = tmp / "bus"
        env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={bus_sock}"
        bus_log = tmp / "bus.log"
        procs.append(
            subprocess.Popen(
                ["dbus-daemon", "--session", "--nofork", f"--address=unix:path={bus_sock}"],
                env=env,
                stdout=open(bus_log, "wb"),
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        )
        if not wait_for_file(bus_sock, timeout=10.0, socket_only=True):
            raise RuntimeError("dbus-daemon failed to start")

        # Start headless aurora-comp WITH XWayland enabled
        comp_log = tmp / "comp.log"
        procs.append(
            subprocess.Popen(
                [
                    str(bin_dir / "aurora-comp"),
                    "--backend",
                    "headless",
                    "--size",
                    "1440x900",
                    "--socket",
                    "wayland-compat",
                    "--exit-after-ms",
                    "120000",
                ],
                env=env,
                stdout=open(comp_log, "wb"),
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        )
        wl_sock = run / "wayland-compat"
        ctrl_sock = run / "aurora-control.sock"
        sh_sock_path = run / "aurora-shell.sock"
        if not wait_for_file(wl_sock, timeout=15.0, socket_only=True) or not wait_for_file(ctrl_sock, timeout=15.0, socket_only=True):
            raise RuntimeError(f"aurora-comp failed to start:\n{tail_text(comp_log)}")

        # Wait briefly for XWayland display file if Xwayland is available
        xw_file = tmp / "xwayland-display"
        if wait_for_file(xw_file, timeout=6.0):
            disp = xw_file.read_text(encoding="utf-8").strip()
            if disp.startswith(":"):
                env["DISPLAY"] = disp
                result["signals"]["launch_and_audit"]["xwayland_display"] = disp

        # Start aurora-portal (and let D-Bus activate flatpak-portal / xdg-desktop-portal as needed)
        portal_log = tmp / "portal.log"
        procs.append(
            subprocess.Popen(
                [str(bin_dir / "aurora-portal")],
                env=env,
                stdout=open(portal_log, "wb"),
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        )

        # Connect directly to aurora-shell.sock as the lightweight shell peer
        if wait_for_file(sh_sock_path, timeout=5.0, socket_only=True):
            shell_sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            shell_sock.settimeout(3.0)
            shell_sock.connect(str(sh_sock_path))
            send_shell_cmd(
                shell_sock,
                {"type": "set_work_area", "output": 0, "x": 0, "y": 32, "width": 1440, "height": 868},
            )
            time.sleep(0.15)
            drain_shell(shell_sock)

        # Capture empty-desktop baseline screenshot
        baseline_png = tmp / "baseline.png"
        if not take_screenshot(ctrl_sock, baseline_png):
            raise RuntimeError(f"baseline screenshot failed:\n{tail_text(comp_log)}")

        # ---- Signal 2: Launch via aurora-appd ----
        app_log = tmp / "app.log"
        if args.kind == "flatpak":
            launch_cmd = [str(bin_dir / "aurora-appd"), "flatpak", "--user", "--id", target_id]
        else:
            launch_cmd = [str(bin_dir / "aurora-appd"), "app-image", "--id", target_id]

        t0 = time.monotonic()
        app_proc = subprocess.Popen(
            launch_cmd,
            env=env,
            stdout=open(app_log, "wb"),
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        procs.append(app_proc)

        # ---- Signal 3: Wait for mapped window & analyze visual first frame ----
        mapped_windows: list[dict] = []
        map_elapsed: float | None = None
        deadline = time.monotonic() + args.map_timeout
        early_exit_code: int | None = None

        while time.monotonic() < deadline:
            rc = app_proc.poll()
            try:
                snap = get_snapshot(ctrl_sock)
                wins = snap.get("windows") or []
            except Exception:
                wins = []
            if wins:
                mapped_windows = wins
                map_elapsed = round(time.monotonic() - t0, 2)
                break
            if rc is not None:
                early_exit_code = rc
                # Give 1.5s grace in case a detached launcher process mapped a window
                grace = time.monotonic() + 1.5
                while time.monotonic() < grace:
                    try:
                        snap = get_snapshot(ctrl_sock)
                        if snap.get("windows"):
                            mapped_windows = snap["windows"]
                            map_elapsed = round(time.monotonic() - t0, 2)
                            break
                    except Exception:
                        pass
                    time.sleep(0.15)
                break
            time.sleep(0.2)

        # Check audit log
        audit_file = state / "aurora" / "audit" / "apps.log"
        audit_entries = []
        if audit_file.exists():
            for line in audit_file.read_text(encoding="utf-8", errors="replace").splitlines():
                try:
                    audit_entries.append(json.loads(line))
                except json.JSONDecodeError:
                    pass
        result["signals"]["launch_and_audit"].update(
            {
                "audit_recorded": len(audit_entries) > 0,
                "audit_count": len(audit_entries),
                "early_exit_code": early_exit_code,
                "alive_at_map": app_proc.poll() is None,
                "map_seconds": map_elapsed,
            }
        )

        safe_name = args.app_id.replace("/", "_")
        shot_main = shot_dir / f"{safe_name}.png"
        shot_resized = shot_dir / f"{safe_name}-resized.png"

        if not mapped_windows:
            # Capture desktop anyway to see if anything appeared unmapped or crashed
            take_screenshot(ctrl_sock, shot_main)
            result["screenshots"]["launch"] = str(shot_main)
            result["signals"]["window_and_visual"] = {
                "mapped": False,
                "window_count": 0,
                "visual": {"status": "no_window"},
            }
            app_tail = tail_text(app_log, 50, 3000)
            comp_tail = tail_text(comp_log, 30, 2000)
            result["signals"]["launch_and_audit"]["app_log_tail"] = app_tail
            result["signals"]["launch_and_audit"]["comp_log_tail"] = comp_tail
            result["overall_status"] = "fail"
            result["failure_category"], result["failure_summary"] = classify_failure(
                args.kind, early_exit_code, app_tail, comp_tail, "no_window"
            )
            result_path.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
            return 0

        # Poll up to 8s for visual content to settle (Electron/Qt/Flutter often paint late)
        best_visual = None
        for attempt in range(8):
            time.sleep(1.0 if attempt > 0 else 1.2)
            if take_screenshot(ctrl_sock, shot_main):
                vis = analyze_frame(baseline_png, shot_main)
                best_visual = vis
                if vis["status"] == "visible_ok" and vis["interior_unique_colors"] >= 8:
                    break
            # Re-check snapshot in case initial splash closed and main window appeared
            try:
                snap = get_snapshot(ctrl_sock)
                if snap.get("windows"):
                    mapped_windows = snap["windows"]
            except Exception:
                pass

        # Refresh mapped_windows right before interaction in case a splash screen
        # was replaced by the real main window (e.g. LibreOffice, GIMP, Qt apps).
        try:
            snap = get_snapshot(ctrl_sock)
            if snap.get("windows"):
                mapped_windows = snap["windows"]
        except Exception:
            pass

        result["screenshots"]["launch"] = str(shot_main)
        primary_win = mapped_windows[-1]
        win_id = primary_win["id"]
        result["signals"]["window_and_visual"] = {
            "mapped": True,
            "window_count": len(mapped_windows),
            "windows": mapped_windows,
            "visual": best_visual or {"status": "screenshot_failed"},
        }

        # ---- Signal 4: Interaction (Focus, Resize, Clean Close & Orphan Check) ----
        focus_ok = False
        resize_ok = False
        resize_visual = None
        close_window_ok = False
        process_exited_ok = False
        orphans: list[str] = []

        if shell_sock is not None:
            # 4a. Focus (re-check live window id if splash swapped)
            send_shell_cmd(shell_sock, {"type": "focus_window", "id": win_id})
            for _ in range(15):
                time.sleep(0.1)
                try:
                    snap = get_snapshot(ctrl_sock)
                    wins_now = snap.get("windows") or []
                    if snap.get("active") == win_id:
                        focus_ok = True
                        break
                    if wins_now and not any(w["id"] == win_id for w in wins_now):
                        win_id = wins_now[-1]["id"]
                        send_shell_cmd(shell_sock, {"type": "focus_window", "id": win_id})
                except Exception:
                    pass

            # 4b. Resize via maximize -> check screenshot -> unmaximize
            send_shell_cmd(shell_sock, {"type": "set_maximized", "id": win_id, "maximized": True})
            time.sleep(1.5)
            still_mapped = False
            try:
                snap = get_snapshot(ctrl_sock)
                still_mapped = any(w["id"] == win_id for w in (snap.get("windows") or []))
            except Exception:
                pass
            if still_mapped and take_screenshot(ctrl_sock, shot_resized):
                resize_visual = analyze_frame(baseline_png, shot_resized)
                result["screenshots"]["resized"] = str(shot_resized)
                before_area = (best_visual or {}).get("bbox_w", 0) * (best_visual or {}).get("bbox_h", 0)
                after_area = resize_visual.get("bbox_w", 0) * resize_visual.get("bbox_h", 0)
                # Consider resize OK if app stayed alive, non-black/non-shadow, and either
                # changed size or was already maximized/fullscreen.
                already_large = before_area >= (1300 * 780)
                grew_or_changed = abs(after_area - before_area) > 2000 or already_large
                resize_ok = (resize_visual["status"] == "visible_ok") and grew_or_changed
            send_shell_cmd(shell_sock, {"type": "set_maximized", "id": win_id, "maximized": False})
            time.sleep(0.6)

            # 4c. Close all mapped windows cleanly
            try:
                snap = get_snapshot(ctrl_sock)
                for w in snap.get("windows") or []:
                    send_shell_cmd(shell_sock, {"type": "close", "id": w["id"]})
            except Exception:
                send_shell_cmd(shell_sock, {"type": "close", "id": win_id})

            close_deadline = time.monotonic() + 8.0
            while time.monotonic() < close_deadline:
                try:
                    snap = get_snapshot(ctrl_sock)
                    if not (snap.get("windows") or []):
                        close_window_ok = True
                        break
                except Exception:
                    break
                time.sleep(0.2)

            # Wait up to 4s more for process exit after windows close
            exit_deadline = time.monotonic() + 4.0
            while time.monotonic() < exit_deadline:
                if app_proc.poll() is not None:
                    process_exited_ok = True
                    break
                time.sleep(0.2)

            if close_window_ok and not process_exited_ok:
                # Could be a tray-resident app or lingering helper; record remaining processes
                infra_pids = {p.pid for p in procs if p is not app_proc}
                orphans = list_live_child_comms(infra_pids)

        final_rc = app_proc.poll()
        result["signals"]["launch_and_audit"]["final_exit_code"] = final_rc
        result["signals"]["launch_and_audit"]["app_log_tail"] = tail_text(app_log, 40, 2500)
        result["signals"]["launch_and_audit"]["comp_log_tail"] = tail_text(comp_log, 25, 1800)
        result["signals"]["interaction"] = {
            "focus_ok": focus_ok,
            "resize_ok": resize_ok,
            "resize_visual": resize_visual,
            "close_window_ok": close_window_ok,
            "process_exited_ok": process_exited_ok,
            "remaining_processes_after_close": orphans,
        }

        vis_status = (best_visual or {}).get("status", "unknown")
        if vis_status == "visible_ok" and focus_ok:
            if not resize_ok:
                result["overall_status"] = "pass_with_warning"
                result["failure_category"] = "resize_or_maximize"
                result["failure_summary"] = f"window mapped & focused, resize check warning (status={(resize_visual or {}).get('status')})"
            elif not close_window_ok:
                result["overall_status"] = "pass_with_warning"
                result["failure_category"] = "close_behavior"
                result["failure_summary"] = "window did not close on ShellCommand::Close (may show confirm dialog or stay open)"
            else:
                result["overall_status"] = "pass"
        else:
            result["overall_status"] = "fail"
            result["failure_category"], result["failure_summary"] = classify_failure(
                args.kind,
                final_rc,
                result["signals"]["launch_and_audit"]["app_log_tail"],
                result["signals"]["launch_and_audit"]["comp_log_tail"],
                vis_status,
            )

        result_path.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        return 0
    except Exception as exc:
        result["overall_status"] = "error"
        result["failure_category"] = "harness_error"
        result["failure_summary"] = str(exc)
        result_path.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        return 0
    finally:
        if shell_sock is not None:
            try:
                shell_sock.close()
            except Exception:
                pass
        for p in reversed(procs):
            try:
                os.killpg(p.pid, signal.SIGTERM)
            except Exception:
                try:
                    p.terminate()
                except Exception:
                    pass
        time.sleep(0.3)
        for p in reversed(procs):
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except Exception:
                try:
                    p.kill()
                except Exception:
                    pass
        # Clean up this run's XWayland socket/lock so Smithay's 0..32 display
        # range does not exhaust across 100+ sequential batch tests.
        xw_disp = result.get("signals", {}).get("launch_and_audit", {}).get("xwayland_display")
        if isinstance(xw_disp, str) and xw_disp.startswith(":") and xw_disp[1:].isdigit():
            dnum = xw_disp[1:]
            for xfile in (Path(f"/tmp/.X11-unix/X{dnum}"), Path(f"/tmp/.X{dnum}-lock")):
                try:
                    xfile.unlink(missing_ok=True)
                except OSError:
                    pass
        shutil.rmtree(tmp, ignore_errors=True)


def classify_failure(kind: str, rc: int | None, app_log: str, comp_log: str, vis_status: str) -> tuple[str, str]:
    # Strip benign isolated-harness document-portal/settings warnings before pattern matching
    filtered_lines = [
        line for line in app_log.splitlines()
        if "Can't get document portal:" not in line
        and "Failed to read portal settings:" not in line
    ]
    filtered_app = "\n".join(filtered_lines)
    low = (filtered_app + "\n" + comp_log).lower()
    if vis_status == "shadow_only":
        return ("compositor_shadow_only", "Window mapped with shadow only and no client pixels rendered")
    if vis_status == "solid_black":
        return ("dmabuf_or_gpu", "Window rendered solid black frame (likely EGL/Vulkan/dmabuf fallback issue)")
    if vis_status in ("solid_flat", "zero_size_or_invisible"):
        return ("wayland_or_render", f"Window visual anomaly: {vis_status}")
    if "err_internet_disconnected" in low or "could not resolve host" in low or "network is unreachable" in low:
        return ("network_required", "Application requires network access (blocked by default deny-network sandbox)")
    if "cannot open display" in low or "could not connect to any x display" in low or "no protocol specified" in low or "qt.qpa.xcb: could not connect to display" in low or "failed to open display" in low or "missing x server or $display" in low or "xwayland unavailable" in low:
        return ("xwayland_or_display", "Application required X11 DISPLAY / XWayland")
    if "no usable sandbox" in low or "suid sandbox" in low or "clone" in low and "eperm" in low or "seccomp" in low or "operation not permitted" in low:
        return ("sandbox_or_seccomp", "Blocked by sandbox / seccomp / nested namespace constraint")
    if "vkcreateinstance" in low or "vulkan" in low and ("failed" in low or "error" in low or "no compatible" in low) or "glx" in low and "failed" in low or "failed to create opengl" in low or "eglinitialize" in low:
        return ("dmabuf_or_gpu", "GPU / Vulkan / OpenGL initialization failed under software llvmpipe")
    if "wl_display" in low or "wayland" in low and ("protocol error" in low or "fatal" in low):
        return ("wayland_protocol", "Wayland protocol error")
    if "org.freedesktop.portal" in low or "dbus" in low and ("failed" in low or "error" in low):
        return ("dbus_or_portal", "D-Bus or XDG Portal error")
    if "error while loading shared libraries" in low or "glibc_" in low or "cannot open shared object" in low or "fuse" in low and "appimage" in low:
        return ("upstream_packaging", "Missing shared library / glibc mismatch / upstream AppImage packaging issue")
    if rc is not None and rc < 0:
        return ("crash_signal", f"Terminated by signal {-rc}")
    if rc is not None and rc >= 128:
        return ("crash_signal", f"Terminated by wrapped signal {rc - 128}")
    summary_line = ""
    for line in reversed(app_log.splitlines()):
        s = line.strip()
        if s and not s.startswith("aurora-appd: launching"):
            summary_line = s[:220]
            break
    return ("launch_failure", f"No window mapped (rc={rc}): {summary_line or 'timeout'}")


if __name__ == "__main__":
    raise SystemExit(main())
