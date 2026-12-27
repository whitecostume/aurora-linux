#!/usr/bin/env python3
"""Resumable batch runner for UF23 Flatpak Top 100 & Popular AppImage testing.

Usage:
    python3 scripts/compat/run-batch.py --kind flatpak --start 1 --end 25
    python3 scripts/compat/run-batch.py --kind appimage --start 1 --end 25
    python3 scripts/compat/run-batch.py --kind flatpak --ids org.mozilla.firefox,org.videolan.VLC
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFESTS = ROOT / "scripts" / "compat" / "manifests"
SINGLE_RUNNER = ROOT / "scripts" / "compat" / "run-single-app.py"


def ensure_flatpak_repo(repo_dir: Path) -> None:
    repo_dir.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env["FLATPAK_USER_DIR"] = str(repo_dir)
    # Seed from existing user flatpak repo if empty so shared runtimes are reused
    if not (repo_dir / "repo" / "config").exists():
        default_user = Path.home() / ".local" / "share" / "flatpak"
        if (default_user / "repo" / "config").exists():
            print(f"[setup] Seeding {repo_dir} from {default_user} (reusing cached runtimes)...", flush=True)
            subprocess.run(["cp", "-a", "--reflink=auto", f"{default_user}/.", str(repo_dir)], check=True)
        else:
            subprocess.run(
                [
                    "flatpak",
                    "remote-add",
                    "--user",
                    "--if-not-exists",
                    "flathub",
                    "https://dl.flathub.org/repo/flathub.flatpakrepo",
                ],
                env=env,
                check=True,
            )


def list_installed_flatpaks(repo_dir: Path) -> set[str]:
    env = os.environ.copy()
    env["FLATPAK_USER_DIR"] = str(repo_dir)
    p = subprocess.run(
        ["flatpak", "list", "--user", "--app", "--columns=application"],
        env=env,
        capture_output=True,
        text=True,
    )
    return {line.strip() for line in p.stdout.splitlines() if line.strip()}


def install_flatpak(app: dict, bin_dir: Path, repo_dir: Path, ref_cache: Path) -> tuple[bool, str, str]:
    """Install via `aurora-flatpak install` (real user path), fallback to `flatpak install` if .flatpakref fails."""
    app_id = app["app_id"]
    env = os.environ.copy()
    env["FLATPAK_USER_DIR"] = str(repo_dir)

    installed = list_installed_flatpaks(repo_dir)
    if app_id in installed:
        return True, "already_installed", ""

    ref_cache.mkdir(parents=True, exist_ok=True)
    ref_path = ref_cache / f"{app_id}.flatpakref"
    ref_url = app.get("flatpakref_url") or f"https://dl.flathub.org/repo/appstream/{app_id}.flatpakref"
    aurora_err = ""
    try:
        req = urllib.request.Request(ref_url, headers={"User-Agent": "Aurora-UF23-Compat/1.0"})
        with urllib.request.urlopen(req, timeout=25) as resp:
            ref_path.write_bytes(resp.read())
        p = subprocess.run(
            [str(bin_dir / "aurora-flatpak"), "install", "--replace", str(ref_path)],
            env=env,
            capture_output=True,
            text=True,
            timeout=240,
        )
        if p.returncode == 0:
            return True, "aurora-flatpak", ""
        aurora_err = (p.stderr or p.stdout).strip()[-400:]
    except Exception as exc:
        aurora_err = str(exc)

    # Fallback: direct flatpak install --user (and record why aurora-flatpak failed)
    try:
        p2 = subprocess.run(
            ["flatpak", "install", "--user", "-y", "--noninteractive", "flathub", app_id],
            env=env,
            capture_output=True,
            text=True,
            timeout=240,
        )
        if p2.returncode == 0:
            return True, f"flatpak-cli-fallback (aurora-flatpak err: {aurora_err[:160]})", ""
        return False, "install_failed", f"aurora-flatpak: {aurora_err} | flatpak: {(p2.stderr or p2.stdout).strip()[-400:]}"
    except Exception as exc:
        return False, "install_failed", f"aurora-flatpak: {aurora_err} | flatpak: {exc}"


def uninstall_flatpak_app(app_id: str, repo_dir: Path) -> None:
    """Remove app payload while keeping shared runtimes cached to bound disk usage."""
    env = os.environ.copy()
    env["FLATPAK_USER_DIR"] = str(repo_dir)
    subprocess.run(
        ["flatpak", "uninstall", "--user", "-y", "--noninteractive", app_id],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        timeout=90,
    )


def download_appimage(app: dict, dl_dir: Path) -> tuple[Path | None, str]:
    dl_dir.mkdir(parents=True, exist_ok=True)
    fname = app.get("filename") or f"{app['slug']}.AppImage"
    if not fname.lower().endswith(".appimage"):
        fname += ".AppImage"
    dest = dl_dir / fname
    if dest.exists() and dest.stat().st_size > 100_000:
        return dest, ""
    tmp_dest = dl_dir / (fname + ".part")
    try:
        p = subprocess.run(
            [
                "curl",
                "-fsSL",
                "--retry",
                "2",
                "--connect-timeout",
                "20",
                "--max-time",
                "300",
                "-A",
                "Aurora-UF23-Compat/1.0",
                "-o",
                str(tmp_dest),
                app["download_url"],
            ],
            capture_output=True,
            text=True,
            timeout=320,
        )
        if p.returncode != 0:
            tmp_dest.unlink(missing_ok=True)
            return None, (p.stderr or p.stdout).strip()[-300:]
        tmp_dest.rename(dest)
        return dest, ""
    except Exception as exc:
        tmp_dest.unlink(missing_ok=True)
        return None, str(exc)


def run_isolated_worker(cmd: list[str], timeout: float) -> tuple[int, str]:
    wrapped = [
        "unshare",
        "--user",
        "--map-current-user",
        "--pid",
        "--fork",
        "--kill-child",
        "--mount-proc",
        *cmd,
    ]
    try:
        p = subprocess.run(wrapped, capture_output=True, text=True, timeout=timeout)
        return p.returncode, (p.stderr or p.stdout).strip()[-500:]
    except subprocess.TimeoutExpired:
        return 124, f"worker timed out after {timeout}s"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--kind", choices=["flatpak", "appimage"], required=True)
    ap.add_argument("--start", type=int, default=1)
    ap.add_argument("--end", type=int, default=100)
    ap.add_argument("--ids", help="Comma-separated app_ids or slugs")
    ap.add_argument("--resume", action="store_true", help="Skip items with existing result JSON")
    ap.add_argument("--only-failed", action="store_true", help="Re-run only non-pass items")
    ap.add_argument("--keep-installed", action="store_true", help="Do not uninstall Flatpak / delete AppImage after test")
    ap.add_argument("--network", action="store_true", help="Run with network policy enabled")
    ap.add_argument("--map-timeout", type=float, default=35.0)
    ap.add_argument("--bin-dir", default=str(Path(os.environ.get("CARGO_TARGET_DIR", Path.home() / "aurora-target")) / "debug"))
    ap.add_argument("--out-dir", default=str(ROOT / "out" / "compat-uf23"))
    args = ap.parse_args()

    manifest_file = MANIFESTS / ("flatpak-top100.json" if args.kind == "flatpak" else "appimage-popular.json")
    manifest = json.loads(manifest_file.read_text(encoding="utf-8"))
    apps = manifest["apps"]

    if args.ids:
        wanted = {x.strip() for x in args.ids.split(",") if x.strip()}
        key = "app_id" if args.kind == "flatpak" else "slug"
        selected = [a for a in apps if a[key] in wanted]
    else:
        selected = [a for a in apps if args.start <= a["rank"] <= args.end]

    bin_dir = Path(args.bin_dir).resolve()
    out_dir = Path(args.out_dir).resolve()
    res_dir = out_dir / "results" / args.kind
    shot_dir = out_dir / "screenshots" / args.kind
    res_dir.mkdir(parents=True, exist_ok=True)
    shot_dir.mkdir(parents=True, exist_ok=True)

    # Ensure /tmp/.X11-unix is clean & writable if possible
    flatpak_repo = Path.home() / "aurora-compat-flatpak"
    cache_dir = Path.home() / "aurora-compat-cache"
    preinstalled: set[str] = set()
    if args.kind == "flatpak":
        ensure_flatpak_repo(flatpak_repo)
        preinstalled = list_installed_flatpaks(flatpak_repo)

    counts = {"pass": 0, "pass_with_warning": 0, "fail": 0, "error": 0, "skipped": 0}
    for app in selected:
        key_id = app["app_id"] if args.kind == "flatpak" else app["slug"]
        safe_name = key_id.replace("/", "_")
        res_json = res_dir / f"{safe_name}.json"

        if res_json.exists():
            prev = json.loads(res_json.read_text(encoding="utf-8"))
            if args.resume and not args.only_failed:
                counts["skipped"] += 1
                print(f"[#{app['rank']:3d}] SKIP {key_id} (prev={prev.get('overall_status')})", flush=True)
                continue
            if args.only_failed and prev.get("overall_status") == "pass":
                counts["skipped"] += 1
                continue

        t_start = time.monotonic()
        print(f"[#{app['rank']:3d}] {args.kind.upper()} {key_id} ({app['name']}) ...", end=" ", flush=True)

        extra_meta: dict = {
            "rank": app["rank"],
            "name": app["name"],
            "version": app.get("version", ""),
            "runtime": app.get("runtime", ""),
            "category": app.get("main_category") or app.get("category") or "",
        }

        if args.kind == "flatpak":
            arches = app.get("arches") or []
            if arches and "x86_64" not in arches:
                rec = {
                    **extra_meta,
                    "kind": "flatpak",
                    "app_id": key_id,
                    "overall_status": "fail",
                    "failure_category": "arch_unsupported",
                    "failure_summary": f"Upstream Flatpak arches={arches} (no x86_64)",
                }
                res_json.write_text(json.dumps(rec, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
                counts["fail"] += 1
                print("FAIL (no x86_64)", flush=True)
                continue

            ok, method, err = install_flatpak(app, bin_dir, flatpak_repo, cache_dir / "flatpakrefs")
            extra_meta["install_method"] = method
            if not ok:
                rec = {
                    **extra_meta,
                    "kind": "flatpak",
                    "app_id": key_id,
                    "overall_status": "fail",
                    "failure_category": "install_failed",
                    "failure_summary": err[:400],
                }
                res_json.write_text(json.dumps(rec, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
                counts["fail"] += 1
                print(f"INSTALL_FAIL ({err[:80]})", flush=True)
                continue

            worker_cmd = [
                sys.executable,
                str(SINGLE_RUNNER),
                "--kind",
                "flatpak",
                "--app-id",
                key_id,
                "--bin-dir",
                str(bin_dir),
                "--flatpak-repo",
                str(flatpak_repo),
                "--screenshot-dir",
                str(shot_dir),
                "--result-json",
                str(res_json),
                "--map-timeout",
                str(args.map_timeout),
            ]
            if args.network:
                worker_cmd.append("--network")

            rc, out_msg = run_isolated_worker(worker_cmd, timeout=args.map_timeout + 55.0)
            if not args.keep_installed and key_id not in preinstalled:
                uninstall_flatpak_app(key_id, flatpak_repo)

        else:
            img_path, dl_err = download_appimage(app, cache_dir / "appimages")
            if img_path is None:
                rec = {
                    **extra_meta,
                    "kind": "appimage",
                    "app_id": key_id,
                    "overall_status": "fail",
                    "failure_category": "download_failed",
                    "failure_summary": dl_err[:400],
                }
                res_json.write_text(json.dumps(rec, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
                counts["fail"] += 1
                print(f"DL_FAIL ({dl_err[:80]})", flush=True)
                continue

            worker_cmd = [
                sys.executable,
                str(SINGLE_RUNNER),
                "--kind",
                "appimage",
                "--app-id",
                key_id,
                "--bin-dir",
                str(bin_dir),
                "--appimage-path",
                str(img_path),
                "--screenshot-dir",
                str(shot_dir),
                "--result-json",
                str(res_json),
                "--map-timeout",
                str(args.map_timeout),
            ]
            if args.network:
                worker_cmd.append("--network")

            rc, out_msg = run_isolated_worker(worker_cmd, timeout=args.map_timeout + 80.0)
            if not args.keep_installed:
                img_path.unlink(missing_ok=True)

        # Merge catalog metadata into result JSON
        if res_json.exists():
            data = json.loads(res_json.read_text(encoding="utf-8"))
        else:
            data = {
                "kind": args.kind,
                "app_id": key_id,
                "overall_status": "error",
                "failure_category": "worker_timeout" if rc == 124 else "worker_crash",
                "failure_summary": out_msg,
            }
        data.update(extra_meta)
        data["elapsed_seconds"] = round(time.monotonic() - t_start, 1)
        res_json.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

        st = data.get("overall_status", "error")
        counts[st] = counts.get(st, 0) + 1
        vis = (data.get("signals", {}).get("window_and_visual", {}).get("visual") or {}).get("status", "-")
        cat = data.get("failure_category") or ""
        reg = data.get("signals", {}).get("install_and_registry", {}).get("registry") or {}
        icon_ok = "icon:ok" if reg.get("icon_exists") else "icon:MISS"
        print(f"{st.upper()} ({vis}, {icon_ok}, {data['elapsed_seconds']}s) {cat}", flush=True)

    print(f"\n=== Batch summary ({args.kind}) ===\n{json.dumps(counts, indent=2)}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
