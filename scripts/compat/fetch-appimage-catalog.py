#!/usr/bin/env python3
"""Aggregate and freeze a popular x86_64 AppImage catalog for UF23.

Sources combined:
1. portable-linux-apps.github.io (AM/AppMan x86_64 catalog)
2. appimage.github.io/feed.json (official community JSON catalog)
3. appimagehub.com/browse?ord=down (probed; recorded if unreachable)
4. Curated Chinese & desktop ecosystem AppImages required by UF23
"""
from __future__ import annotations

import concurrent.futures
import datetime as dt
import json
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

USER_AGENT = "Aurora-UF23-Compat/1.0"
FEED_URL = "https://appimage.github.io/feed.json"
AM_LIST_URL = "https://raw.githubusercontent.com/ivan-hc/AM/main/programs/x86_64-apps"
APPIMAGEHUB_URL = "https://www.appimagehub.com/browse?ord=down"


# Candidate popular AppImages:
# (slug, name, category, toolkit_hint, resolver_kind, resolver_arg, extra_notes)
# resolver_kind:
#   "github": owner/repo (resolves latest release expanded_assets for x86_64 .AppImage)
#   "github_pat": owner/repo|regex (matches asset URL regex)
#   "direct": direct URL
#   "am_script": AM program script name (extracts static/release URL)
#   "kde_cdn": directory index URL + regex
CANDIDATES = [
    # --- Explicitly named in docs/development-plan.md ---
    ("obsidian", "Obsidian", "Productivity", "Electron", "github", "obsidianmd/obsidian-releases", "Knowledge base"),
    ("bitwarden", "Bitwarden", "Security", "Electron", "github_pat", "bitwarden/clients|Bitwarden-[0-9.]+-x86_64\\.AppImage$", "Password manager (desktop release)"),
    ("keepassxc", "KeePassXC", "Security", "Qt", "github", "keepassxreboot/keepassxc", "Password manager"),
    ("audacity", "Audacity", "Audio", "wxWidgets/Qt", "github", "audacity/audacity", "Audio editor"),
    ("krita", "Krita", "Graphics", "Qt", "kde_cdn", "https://download.kde.org/stable/krita/|krita-[0-9.]+-x86_64\\.AppImage", "Digital painting"),
    ("kdenlive", "Kdenlive", "Video", "Qt", "kde_cdn", "https://download.kde.org/stable/kdenlive/|kdenlive-[0-9.]+-x86_64\\.AppImage|linux/", "Video editor"),
    ("artcraftlauncher", "ArtCraftLauncher", "Graphics", "Electron/Custom", "github", "storytold/craft-launcher", "ArtCraft launcher"),
    ("godot", "Godot Engine", "Development", "Custom/OpenGL", "github", "pkgforge-dev/Godot-AppImage", "Game engine (AM/pkgforge AppImage)"),
    ("blender", "Blender", "Graphics", "Custom/OpenGL", "am_script", "blender", "3D creation suite"),
    ("qqmusic", "QQ Music", "Audio", "Electron", "direct", "https://dldir1.qq.com/music/clntupate/linux/AppImage/qqmusic-1.1.5.AppImage", "Chinese music client"),
    ("wechat", "WeChat", "Network", "Qt/Custom", "direct", "https://dldir1v6.qq.com/weixin/Universal/Linux/WeChatLinux_x86_64.AppImage", "Chinese messaging client"),

    # --- High-popularity cross-catalog Desktop AppImages (AM + appimage.github.io) ---
    ("localsend", "LocalSend", "Network", "Flutter", "github", "localsend/localsend", "Local file sharing"),
    ("ksnip", "ksnip", "Utility", "Qt", "github", "ksnip/ksnip", "Screenshot tool (X11)"),
    ("flameshot", "Flameshot", "Utility", "Qt", "github", "flameshot-org/flameshot", "Screenshot tool"),
    ("joplin", "Joplin", "Productivity", "Electron", "github", "laurent22/joplin", "Note taking"),
    ("logseq", "Logseq", "Productivity", "Electron", "github", "logseq/logseq", "Knowledge graph"),
    ("zettlr", "Zettlr", "Productivity", "Electron", "github", "Zettlr/Zettlr", "Markdown editor"),
    ("marktext", "MarkText", "Productivity", "Electron", "github", "marktext/marktext", "Markdown editor"),
    ("anytype", "Anytype", "Productivity", "Electron", "github", "anyproto/anytype-ts", "Local-first workspace"),
    ("standard-notes", "Standard Notes", "Productivity", "Electron", "github", "standardnotes/app", "Encrypted notes"),
    ("notesnook", "Notesnook", "Productivity", "Electron", "github", "streetwriters/notesnook", "Private notes"),
    ("freecad", "FreeCAD", "Graphics", "Qt", "github", "FreeCAD/FreeCAD", "3D CAD modeler"),
    ("inkscape", "Inkscape", "Graphics", "GTK", "am_script", "inkscape", "Vector graphics"),
    ("gimp", "GIMP", "Graphics", "GTK", "github", "ivan-hc/GIMP-appimage", "Image editor (AM community AppImage)"),
    ("darktable", "darktable", "Graphics", "GTK", "github", "darktable-org/darktable", "RAW photo workflow"),
    ("upscayl", "Upscayl", "Graphics", "Electron", "github", "upscayl/upscayl", "AI image upscaler"),
    ("drawio", "draw.io", "Graphics", "Electron", "github", "jgraph/drawio-desktop", "Diagram editor"),
    ("pencils2d", "Pencil2D", "Graphics", "Qt", "github", "pencil2d/pencil", "2D animation"),
    ("musescore", "MuseScore Studio", "Audio", "Qt", "github", "musescore/MuseScore", "Music notation"),
    ("lmms", "LMMS", "Audio", "Qt", "github", "LMMS/lmms", "Digital audio workstation"),
    ("losslesscut", "LosslessCut", "Video", "Electron", "github", "mifi/lossless-cut", "Lossless video trimmer"),
    ("shotcut", "Shotcut", "Video", "Qt", "github", "mltframework/shotcut", "Video editor"),
    ("freetube", "FreeTube", "Video", "Electron", "github", "FreeTubeApp/FreeTube", "YouTube client"),
    ("stremio", "Stremio", "Video", "Qt/WebEngine", "am_script", "stremio", "Media center"),
    ("heroic", "Heroic Games Launcher", "Game", "Electron", "github", "Heroic-Games-Launcher/HeroicGamesLauncher", "Epic/GOG/Amazon launcher"),
    ("prismlauncher", "Prism Launcher", "Game", "Qt", "github", "PrismLauncher/PrismLauncher", "Minecraft launcher"),
    ("pcsx2", "PCSX2", "Game", "Qt", "github", "PCSX2/pcsx2", "PS2 emulator"),
    ("rpcs3", "RPCS3", "Game", "Qt", "github", "RPCS3/rpcs3-binaries-linux", "PS3 emulator"),
    ("ppsspp", "PPSSPP", "Game", "Qt/SDL", "am_script", "ppsspp", "PSP emulator"),
    ("flycast", "Flycast", "Game", "SDL/OpenGL", "github", "flyinghead/flycast", "Dreamcast emulator"),
    ("duckstation", "DuckStation", "Game", "Qt", "github", "stenzek/duckstation", "PS1 emulator"),
    ("azahar", "Azahar", "Game", "Qt", "github", "azahar-emu/azahar", "3DS emulator"),
    ("heroic-umu", "ProtonUp-Qt", "Game", "Qt", "github", "DavidoTek/ProtonUp-Qt", "Proton compatibility manager"),
    ("vesktop", "Vesktop", "Network", "Electron", "github", "Vencord/Vesktop", "Discord client"),
    ("element", "Element", "Network", "Electron", "am_script", "element", "Matrix client"),
    ("ferdium", "Ferdium", "Network", "Electron", "github", "ferdium/ferdium-app", "Multi-service messenger"),
    ("session", "Session", "Network", "Electron", "github", "session-foundation/session-desktop", "Private messenger"),
    ("zen-browser", "Zen Browser", "Network", "Gecko/GTK", "github", "zen-browser/desktop", "Firefox-based browser"),
    ("librewolf", "LibreWolf", "Network", "Gecko/GTK", "am_script", "librewolf", "Privacy browser"),
    ("floorp", "Floorp", "Network", "Gecko/GTK", "am_script", "floorp", "Firefox-based browser"),
    ("qbittorrent", "qBittorrent", "Network", "Qt", "am_script", "qbittorrent", "BitTorrent client"),
    ("rustdesk", "RustDesk", "Network", "Flutter", "github", "rustdesk/rustdesk", "Remote desktop"),
    ("nextcloud", "Nextcloud Desktop", "Network", "Qt", "github", "nextcloud-releases/desktop", "Cloud sync client"),
    ("telegram", "Telegram Desktop", "Network", "Qt", "github", "Portable-Linux-Apps/Telegram-AppImage", "Messaging client (AM AppImage)"),
    ("vscodium", "VSCodium", "Development", "Electron", "github", "VSCodium/vscodium", "Code editor"),
    ("bruno", "Bruno", "Development", "Electron", "github", "usebruno/bruno", "API client"),
    ("insomnia", "Insomnia", "Development", "Electron", "github", "Kong/insomnia", "API client"),
    ("beekeeper-studio", "Beekeeper Studio", "Development", "Electron", "github", "beekeeper-studio/beekeeper-studio", "SQL client"),
    ("podman-desktop", "Podman Desktop", "Development", "Electron", "github", "podman-desktop/podman-desktop", "Container GUI"),
    ("gitbutler", "GitButler", "Development", "Tauri/WebKit", "am_script", "gitbutler", "Git client"),
    ("lapce", "Lapce", "Development", "Floem/Wayland", "am_script", "lapce", "Rust code editor"),
    ("orcaslicer", "OrcaSlicer", "Graphics", "wxWidgets/GTK", "github", "OrcaSlicer/OrcaSlicer", "3D printer slicer"),
    ("prusaslicer", "PrusaSlicer", "Graphics", "wxWidgets/GTK", "github", "prusa3d/PrusaSlicer", "3D printer slicer"),
    ("cura", "UltiMaker Cura", "Graphics", "Qt", "github", "Ultimaker/Cura", "3D printer slicer"),
    ("cryptomator", "Cryptomator", "Security", "JavaFX", "github", "cryptomator/cryptomator", "Cloud encryption"),
    ("veracrypt", "VeraCrypt", "Security", "wxWidgets/GTK", "am_script", "veracrypt", "Disk encryption"),
    ("ente-auth", "Ente Auth", "Security", "Flutter", "github", "ente-io/ente", "2FA authenticator"),
    ("balena-etcher", "balenaEtcher", "Utility", "Electron", "github", "balena-io/etcher", "OS image flasher"),
    ("rpi-imager", "Raspberry Pi Imager", "Utility", "Qt", "github", "raspberrypi/rpi-imager", "SD card imager"),
    ("onlyoffice", "ONLYOFFICE Desktop Editors", "Office", "Qt", "github", "ONLYOFFICE/appimage-desktopeditors", "Office suite"),
    ("libreoffice", "LibreOffice", "Office", "GTK/VCL", "github", "ivan-hc/LibreOffice-appimage", "Office suite (AM AppImage)"),
    ("sioyek", "Sioyek", "Office", "Qt", "github", "ahrm/sioyek", "PDF viewer"),
    ("foliate", "Foliate", "Office", "GTK", "am_script", "foliate", "E-book reader"),
    ("superproductivity", "Super Productivity", "Productivity", "Electron", "github", "johannesjo/super-productivity", "Task tracker"),
    ("appflowy", "AppFlowy", "Productivity", "Flutter", "github", "AppFlowy-IO/AppFlowy", "Open Notion alternative"),
    ("siyuan", "SiYuan", "Productivity", "Electron", "github", "siyuan-note/siyuan", "Chinese/EN knowledge base"),
    ("clash-verge", "Clash Verge Rev", "Network", "Tauri", "github", "clash-verge-rev/clash-verge-rev", "Proxy GUI"),
    ("alacritty", "Alacritty", "System", "Wayland/OpenGL", "am_script", "alacritty", "Terminal emulator"),
    ("wezterm", "WezTerm", "System", "Wayland/OpenGL", "github", "wezterm/wezterm", "Terminal emulator"),
    ("kitty", "Kitty", "System", "Wayland/OpenGL", "am_script", "kitty", "Terminal emulator"),
    ("ghostty", "Ghostty", "System", "GTK4", "github", "pkgforge-dev/ghostty-appimage", "Terminal emulator"),
    ("peazip", "PeaZip", "Utility", "Qt/GTK", "am_script", "peazip", "Archive manager"),
    ("vlc", "VLC", "Video", "Qt", "github", "ivan-hc/VLC-appimage", "Media player"),
    ("mpv", "mpv", "Video", "Wayland/OpenGL", "github", "pkgforge-dev/mpv-appimage", "Media player"),
    ("handbrake", "HandBrake", "Video", "GTK", "am_script", "handbrake", "Video transcoder"),
    ("kodi", "Kodi", "Video", "Custom/OpenGL", "am_script", "kodi", "Media center"),
    ("bottles", "Bottles", "Game", "GTK4", "am_script", "bottles", "Wine manager"),
    ("sunshine", "Sunshine", "Network", "Qt/Web", "github", "LizardByte/Sunshine", "Game streaming host"),
    ("moonlight", "Moonlight", "Network", "Qt", "github", "moonlight-stream/moonlight-qt", "Game streaming client"),
    ("qbittorrent-enhanced", "qBittorrent Enhanced", "Network", "Qt", "github", "c0re100/qBittorrent-Enhanced-Edition", "BitTorrent client"),
    ("thunderbird", "Thunderbird", "Network", "Gecko/GTK", "am_script", "thunderbird", "Email client"),
    ("bambu-studio", "Bambu Studio", "Graphics", "wxWidgets/GTK", "github", "bambulab/BambuStudio", "3D slicer"),
    ("heroic-2", "Chiaki-ng", "Game", "Qt", "github", "streetpea/chiaki-ng", "PlayStation Remote Play"),
    ("imhex", "ImHex", "Development", "GLFW/ImGui", "github", "WerWolv/ImHex", "Hex editor"),
    ("openscad", "OpenSCAD", "Graphics", "Qt", "am_script", "openscad", "Parametric 3D CAD"),
    ("stellarium", "Stellarium", "Science", "Qt", "github", "Stellarium/stellarium", "Planetarium"),
    ("qgis", "QGIS", "Science", "Qt", "am_script", "qgis", "GIS"),
    ("anki", "Anki", "Education", "Qt", "am_script", "anki", "Flashcards"),
    ("calibre", "Calibre", "Office", "Qt", "am_script", "calibre", "E-book manager"),
    ("zotero", "Zotero", "Office", "Gecko/GTK", "am_script", "zotero", "Reference manager"),
]


def http_get_text(url: str, timeout: int = 18) -> tuple[str, str]:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.geturl(), resp.read().decode("utf-8", errors="replace")


def pick_x86_64_appimage(urls: list[str], extra_regex: str | None = None) -> str | None:
    filtered = []
    for u in urls:
        lu = u.lower()
        if not lu.endswith(".appimage"):
            continue
        if any(bad in lu for bad in ("arm64", "aarch64", "armv7", "armhf", "i386", "i686", "riscv", "ppc64", "s390x", ".zsync", ".sha256", ".asc", ".sig", "debug", "ubuntu-18", "centos")):
            continue
        if extra_regex and not re.search(extra_regex, u):
            continue
        filtered.append(u)
    if not filtered:
        return None
    # Prefer explicit x86_64 / amd64 / linux-x64 and newer Ubuntu / glibc or standard builds
    def score(u: str) -> tuple[int, int, int]:
        lu = u.lower()
        s1 = 2 if ("x86_64" in lu or "amd64" in lu or "x64" in lu) else 1
        s2 = 0 if ("gtk2" in lu or "legacy" in lu or "old" in lu or "qt5" in lu or "fedora" in lu) else 1
        s3 = 1 if ("ubuntu-24" in lu or "ubuntu24" in lu or "ubuntu-22" in lu or "qt6" in lu or "wayland" in lu) else 0
        return (s1, s2, s3)
    filtered.sort(key=score, reverse=True)
    return filtered[0]


def resolve_github(repo: str, regex: str | None = None) -> tuple[str | None, str]:
    # Follow /releases/latest redirect to get tag, then fetch expanded_assets HTML (no API rate limit!)
    latest_url = f"https://github.com/{repo}/releases/latest"
    try:
        final_url, html = http_get_text(latest_url, timeout=18)
    except Exception:
        return None, ""
    m = re.search(r"/releases/tag/([^/?#]+)", final_url)
    tag = urllib.parse.unquote(m.group(1)) if m else ""
    urls = []
    if tag:
        exp_url = f"https://github.com/{repo}/releases/expanded_assets/{urllib.parse.quote(tag, safe='')}"
        try:
            _, exp_html = http_get_text(exp_url, timeout=18)
            for path in re.findall(r'href="(/' + re.escape(repo) + r'/releases/download/[^"]+)"', exp_html):
                urls.append("https://github.com" + path)
        except Exception:
            pass
    if not urls:
        for path in re.findall(r'href="(/' + re.escape(repo) + r'/releases/download/[^"]+)"', html):
            urls.append("https://github.com" + path)
    chosen = pick_x86_64_appimage(urls, regex)
    if not chosen:
        # Try releases list page (for repos where latest release is mobile/cli/beta tag)
        try:
            _, rel_html = http_get_text(f"https://github.com/{repo}/releases", timeout=18)
            tags = re.findall(r'href="/' + re.escape(repo) + r'/releases/tag/([^"]+)"', rel_html)
            seen_tags = []
            for t in tags:
                if t not in seen_tags:
                    seen_tags.append(t)
                if len(seen_tags) >= 5:
                    break
            for t in seen_tags:
                exp_url = f"https://github.com/{repo}/releases/expanded_assets/{t}"
                try:
                    _, exp_html = http_get_text(exp_url, timeout=15)
                    t_urls = ["https://github.com" + p for p in re.findall(r'href="(/' + re.escape(repo) + r'/releases/download/[^"]+)"', exp_html)]
                    chosen = pick_x86_64_appimage(t_urls, regex)
                    if chosen:
                        tag = urllib.parse.unquote(t)
                        break
                except Exception:
                    continue
        except Exception:
            pass
    return chosen, tag


def resolve_kde_cdn(spec: str) -> tuple[str | None, str]:
    parts = spec.split("|")
    base, pat = parts[0], parts[1]
    subdir = parts[2] if len(parts) > 2 else ""
    try:
        _, html = http_get_text(base, timeout=18)
    except Exception:
        return None, ""
    # Find version subdirectories like 5.2.9/ or 26.12/
    dirs = re.findall(r'href="([0-9][0-9.\-a-zA-Z]*)/"', html)
    def ver_key(v: str) -> list[int]:
        return [int(x) for x in re.findall(r"\d+", v)]
    dirs.sort(key=ver_key, reverse=True)
    for d in dirs[:5]:
        sub_url = urllib.parse.urljoin(base, d + "/" + subdir)
        try:
            _, sub_html = http_get_text(sub_url, timeout=15)
        except Exception:
            continue
        matches = re.findall(r'href="([^"]+\.AppImage)"', sub_html, flags=re.IGNORECASE)
        full = [urllib.parse.urljoin(sub_url, m) for m in matches if re.search(pat, m, flags=re.IGNORECASE)]
        chosen = pick_x86_64_appimage(full)
        if chosen:
            return chosen, d
    return None, ""


def resolve_am_script(name: str) -> tuple[str | None, str]:
    url = f"https://raw.githubusercontent.com/ivan-hc/AM/main/programs/x86_64/{name}"
    try:
        _, script = http_get_text(url, timeout=15)
    except Exception:
        return None, ""
    # Check if it points to a github repo via SITE="owner/repo"
    m_site = re.search(r'SITE="([^"/]+/[^"/]+)"', script)
    if m_site:
        repo = m_site.group(1)
        chosen, tag = resolve_github(repo)
        if chosen:
            return chosen, tag
    # Check direct https://...AppImage in script
    direct = re.findall(r'https://[^\s"\')<>]+\.AppImage', script, flags=re.IGNORECASE)
    chosen = pick_x86_64_appimage(direct)
    if chosen:
        return chosen, ""
    return None, ""


def verify_head(url: str) -> tuple[bool, int | None, str]:
    req = urllib.request.Request(url, method="HEAD", headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(req, timeout=18) as resp:
            cl = resp.headers.get("Content-Length")
            return (200 <= resp.status < 400), (int(cl) if cl and cl.isdigit() else None), resp.geturl()
    except urllib.error.HTTPError as e:
        if e.code in (403, 405):
            # Fallback to 1-byte Range GET
            req2 = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Range": "bytes=0-15"})
            try:
                with urllib.request.urlopen(req2, timeout=18) as resp:
                    cr = resp.headers.get("Content-Range", "")
                    total = int(cr.split("/")[-1]) if "/" in cr and cr.split("/")[-1].isdigit() else None
                    return True, total, resp.geturl()
            except Exception:
                return False, None, url
        return False, None, url
    except Exception:
        return False, None, url


def main() -> int:
    out_path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("scripts/compat/manifests/appimage-popular.json")
    out_path.parent.mkdir(parents=True, exist_ok=True)

    # 1. Load AM list & appimage.github.io feed for cross-referencing
    am_names: set[str] = set()
    am_count = 0
    try:
        _, am_text = http_get_text(AM_LIST_URL, timeout=20)
        for line in am_text.splitlines():
            m = re.match(r"^[◆*]\s+([^\s:]+)\s*:", line.strip())
            if m:
                am_names.add(m.group(1).lower())
                am_count += 1
    except Exception as exc:
        print(f"WARN: AM list fetch failed: {exc}", file=sys.stderr)

    feed_names: set[str] = set()
    feed_repos: set[str] = set()
    feed_count = 0
    try:
        _, feed_text = http_get_text(FEED_URL, timeout=25)
        feed_data = json.loads(feed_text)
        for item in feed_data.get("items") or []:
            feed_count += 1
            n = (item.get("name") or "").lower()
            if n:
                feed_names.add(n)
            for link in item.get("links") or []:
                if link.get("type") == "GitHub" and link.get("url"):
                    feed_repos.add(link["url"].lower().strip("/"))
    except Exception as exc:
        print(f"WARN: feed.json fetch failed: {exc}", file=sys.stderr)

    # 2. Probe AppImageHub
    appimagehub_status = "unreachable"
    try:
        req = urllib.request.Request(APPIMAGEHUB_URL, headers={"User-Agent": USER_AGENT})
        with urllib.request.urlopen(req, timeout=10) as resp:
            appimagehub_status = f"http_{resp.status}"
    except Exception as exc:
        appimagehub_status = f"timeout_or_error: {exc}"

    def resolve_one(item: tuple) -> dict | None:
        slug, name, category, toolkit, kind, arg, note = item
        if kind == "github":
            url, ver = resolve_github(arg)
        elif kind == "github_pat":
            repo, pat = arg.split("|", 1)
            url, ver = resolve_github(repo, pat)
        elif kind == "kde_cdn":
            url, ver = resolve_kde_cdn(arg)
        elif kind == "am_script":
            url, ver = resolve_am_script(arg)
        elif kind == "direct":
            url, ver = arg, ""
        else:
            url, ver = None, ""

        if not url:
            return None

        ok, size_bytes, final_url = verify_head(url)
        if not ok:
            return None

        # Infer version from filename if tag missing
        if not ver:
            m_ver = re.search(r"[-_v]([0-9]+\.[0-9]+(?:\.[0-9]+)?)", Path(urllib.parse.urlparse(url).path).name)
            if m_ver:
                ver = m_ver.group(1)

        sources = []
        if slug.lower() in am_names or name.lower().replace(" ", "-") in am_names or (kind == "am_script"):
            sources.append("portable-linux-apps(AM)")
        repo_check = arg.split("|")[0].lower() if kind in ("github", "github_pat") else ""
        if name.lower().replace(" ", "_") in feed_names or slug.lower() in feed_names or (repo_check and repo_check in feed_repos):
            sources.append("appimage.github.io")
        if not sources:
            sources.append("upstream-official-release")

        return {
            "slug": slug,
            "name": name,
            "version": ver,
            "category": category,
            "toolkit_hint": toolkit,
            "download_url": url,
            "filename": Path(urllib.parse.urlparse(url).path).name,
            "size_bytes": size_bytes,
            "sources": sources,
            "notes": note,
        }

    resolved: list[dict] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
        for res in pool.map(resolve_one, CANDIDATES):
            if res is not None:
                resolved.append(res)

    # Deduplicate by download_url and assign ranks
    seen_urls: set[str] = set()
    final_apps: list[dict] = []
    for item in resolved:
        if item["download_url"] in seen_urls:
            continue
        seen_urls.add(item["download_url"])
        item["rank"] = len(final_apps) + 1
        final_apps.append(item)

    payload = {
        "snapshot_date": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "sources": {
            "portable_linux_apps_am": {"url": AM_LIST_URL, "entries_seen": am_count},
            "appimage_github_io": {"url": FEED_URL, "entries_seen": feed_count},
            "appimagehub": {"url": APPIMAGEHUB_URL, "status": appimagehub_status},
        },
        "count": len(final_apps),
        "apps": final_apps,
    }
    out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {len(final_apps)} verified x86_64 AppImages to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
