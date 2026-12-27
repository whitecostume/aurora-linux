#!/usr/bin/env python3
"""Fetch and freeze Flathub Popular Top 100 desktop applications for UF23."""
from __future__ import annotations

import concurrent.futures
import datetime as dt
import json
import sys
import urllib.error
import urllib.request
from pathlib import Path

USER_AGENT = "Aurora-UF23-Compat/1.0"
POPULAR_URL = "https://flathub.org/api/v2/collection/popular"
APPSTREAM_URL = "https://flathub.org/api/v2/appstream/{app_id}"


def fetch_json(url: str, timeout: int = 20) -> dict:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def enrich_app(entry: dict) -> dict:
    app_id = entry["app_id"]
    try:
        meta = fetch_json(APPSTREAM_URL.format(app_id=app_id), timeout=20)
        releases = meta.get("releases") or []
        version = releases[0].get("version") if releases and isinstance(releases[0], dict) else None
        bundle = meta.get("bundle") or {}
        runtime = bundle.get("runtime") or entry.get("runtime") or ""
        categories = meta.get("categories") or entry.get("categories") or []
        entry["version"] = version or ""
        entry["runtime"] = runtime
        entry["categories"] = categories
        entry["flatpakref_url"] = f"https://dl.flathub.org/repo/appstream/{app_id}.flatpakref"
    except Exception as exc:
        entry["version"] = entry.get("version") or ""
        entry["enrich_error"] = str(exc)
    return entry


def main() -> int:
    out_path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("scripts/compat/manifests/flatpak-top100.json")
    out_path.parent.mkdir(parents=True, exist_ok=True)

    apps: list[dict] = []
    seen: set[str] = set()
    for page in range(1, 12):
        data = fetch_json(f"{POPULAR_URL}?page={page}&per_page=25")
        hits = data.get("hits") or []
        if not hits:
            break
        for h in hits:
            app_id = h.get("app_id")
            if not app_id or app_id in seen:
                continue
            seen.add(app_id)
            main_cat = h.get("main_categories")
            sub_cats = h.get("sub_categories") or []
            cats = ([main_cat] if isinstance(main_cat, str) else list(main_cat or [])) + list(sub_cats)
            apps.append(
                {
                    "rank": len(apps) + 1,
                    "app_id": app_id,
                    "name": h.get("name") or app_id,
                    "summary": h.get("summary") or "",
                    "developer": h.get("developer_name") or "",
                    "main_category": main_cat if isinstance(main_cat, str) else (main_cat[0] if main_cat else ""),
                    "categories": cats,
                    "runtime": h.get("runtime") or "",
                    "arches": h.get("arches") or [],
                    "installs_last_month": h.get("installs_last_month"),
                    "is_free_license": h.get("is_free_license"),
                    "verified": bool(h.get("verification_verified")),
                    "flatpakref_url": f"https://dl.flathub.org/repo/appstream/{app_id}.flatpakref",
                }
            )
            if len(apps) >= 100:
                break
        if len(apps) >= 100:
            break

    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
        apps = list(pool.map(enrich_app, apps))

    apps.sort(key=lambda item: item["rank"])
    payload = {
        "snapshot_date": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "source": "https://flathub.org/api/v2/collection/popular",
        "web_source": "https://flathub.org/en/apps/collection/popular/1",
        "count": len(apps),
        "apps": apps,
    }
    out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {len(apps)} Flatpak apps to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
