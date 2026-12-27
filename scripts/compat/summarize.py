#!/usr/bin/env python3
"""Summarize UF23 compatibility JSON results for triage and reporting."""
from __future__ import annotations

import glob
import json
import sys
from collections import Counter
from pathlib import Path


def summarize(kind: str, results_root: Path) -> None:
    files = sorted(glob.glob(str(results_root / kind / "*.json")))
    rows = [json.loads(Path(f).read_text(encoding="utf-8")) for f in files]
    rows.sort(key=lambda r: r.get("rank", 999))
    print(f"=== {kind.upper()} ({len(rows)} results) ===")
    print("Status:", dict(Counter(r.get("overall_status") for r in rows)))
    if kind == "flatpak":
        print("Install methods:", dict(Counter((r.get("install_method") or "")[:24] for r in rows)))
    icon_stats = Counter()
    for r in rows:
        reg = r.get("signals", {}).get("install_and_registry", {}).get("registry") or {}
        icon_stats[(bool(reg.get("found")), bool(reg.get("icon_exists")), reg.get("icon_ext") or "")] += 1
    print("Registry/Icon (found, icon_exists, ext):", dict(icon_stats))

    print("\n--- FAILS ---")
    for r in rows:
        if r.get("overall_status") in ("fail", "error"):
            vis = (r.get("signals", {}).get("window_and_visual", {}).get("visual") or {}).get("status")
            la = r.get("signals", {}).get("launch_and_audit") or {}
            print(
                f"#{r.get('rank', 0):3d} {r['app_id']:38s} vis={str(vis):21s} "
                f"cat={str(r.get('failure_category')):22s} rc={la.get('early_exit_code')} "
                f"xw={la.get('xwayland_display')} | {r.get('failure_summary', '')[:90]}"
            )
            tail = (la.get("app_log_tail") or "").splitlines()
            for line in tail[-4:]:
                if line.strip():
                    print("      APP:", line[:140])

    print("\n--- PASS_WITH_WARNING ---")
    for r in rows:
        if r.get("overall_status") == "pass_with_warning":
            inter = r.get("signals", {}).get("interaction") or {}
            print(
                f"#{r.get('rank', 0):3d} {r['app_id']:38s} cat={str(r.get('failure_category')):20s} "
                f"focus={inter.get('focus_ok')} resize={inter.get('resize_ok')} close={inter.get('close_window_ok')}"
            )


def main() -> int:
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("out/compat-uf23/results")
    kinds = sys.argv[2:] if len(sys.argv) > 2 else ["flatpak", "appimage"]
    for k in kinds:
        if (root / k).is_dir():
            summarize(k, root)
            print()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
