#!/usr/bin/env python3
"""Generate localized .desktop entries and polkit .policy files from i18n/<lang>/desktop.ftl.

Called during image installation (`image/install-aurora.sh`) so all nine 1.0
languages stay synchronized with the single Fluent catalogue under `i18n/`.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
from xml.sax.saxutils import escape as xml_escape

# BCP-47 directory tag -> POSIX/XML locale tag used in .desktop and polkit files.
# English is the unlocalized default (`Name=`, `Comment=`, `<message>`).
LOCALIZED_LANGS: list[tuple[str, str]] = [
    ("zh-CN", "zh_CN"),
    ("ja", "ja"),
    ("it", "it"),
    ("de", "de"),
    ("fr", "fr"),
    ("es", "es"),
    ("ru", "ru"),
    ("pt-BR", "pt_BR"),
]
ALL_LANGS = ["en"] + [bcp47 for bcp47, _ in LOCALIZED_LANGS]

DESKTOP_KEYS: dict[str, tuple[str, str]] = {
    "aurora-appimage-install.desktop": (
        "desktop-aurora-appimage-install-name",
        "desktop-aurora-appimage-install-comment",
    ),
    "aurora-editor.desktop": (
        "desktop-aurora-editor-name",
        "desktop-aurora-editor-comment",
    ),
    "aurora-files.desktop": (
        "desktop-aurora-files-name",
        "desktop-aurora-files-comment",
    ),
    "aurora-flatpak-install.desktop": (
        "desktop-aurora-flatpak-install-name",
        "desktop-aurora-flatpak-install-comment",
    ),
    "aurora-font-install.desktop": (
        "desktop-aurora-font-install-name",
        "desktop-aurora-font-install-comment",
    ),
    "aurora-settings.desktop": (
        "desktop-aurora-settings-name",
        "desktop-aurora-settings-comment",
    ),
    "aurora-store.desktop": (
        "desktop-aurora-store-name",
        "desktop-aurora-store-comment",
    ),
    "aurora-term.desktop": (
        "desktop-aurora-term-name",
        "desktop-aurora-term-comment",
    ),
    "org.aurora.Calendar.desktop": (
        "desktop-org-aurora-calendar-name",
        "desktop-org-aurora-calendar-comment",
    ),
}

POLKIT_ACTION_KEYS: dict[str, str] = {
    "org.aurora.accounts.password": "polkit-accounts-password",
    "org.aurora.accounts.profile": "polkit-accounts-profile",
    "org.aurora.accounts.create": "polkit-accounts-create",
    "org.aurora.accounts.edit": "polkit-accounts-edit",
    "org.aurora.accounts.reset": "polkit-accounts-reset",
    "org.aurora.accounts.role": "polkit-accounts-role",
    "org.aurora.accounts.disable": "polkit-accounts-disable",
    "org.aurora.accounts.delete": "polkit-accounts-delete",
    "org.aurora.accounts.terminate": "polkit-accounts-terminate",
    "org.aurora.accounts.migrate": "polkit-accounts-migrate",
    "org.aurora.update.apply": "polkit-update-apply",
}

SIMPLE_FTL_LINE = re.compile(r"^([a-zA-Z0-9_-]+)\s*=\s*(.+?)\s*$")


def load_desktop_ftl(i18n_root: Path) -> dict[str, dict[str, str]]:
    catalogues: dict[str, dict[str, str]] = {}
    for lang in ALL_LANGS:
        path = i18n_root / lang / "desktop.ftl"
        if not path.is_file():
            raise FileNotFoundError(f"missing {path}")
        entries: dict[str, str] = {}
        for raw in path.read_text(encoding="utf-8").splitlines():
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            m = SIMPLE_FTL_LINE.match(line)
            if m:
                entries[m.group(1)] = m.group(2)
        catalogues[lang] = entries
    return catalogues


def localize_desktop(path: Path, name_key: str, comment_key: str, catalogues: dict[str, dict[str, str]]) -> None:
    lines = path.read_text(encoding="utf-8").splitlines()
    out: list[str] = []
    inserted = False
    for line in lines:
        if re.match(r"^(Name|Comment)(\[[^\]]+\])?=", line):
            if not inserted:
                out.append(f"Name={catalogues['en'][name_key]}")
                for bcp47, posix in LOCALIZED_LANGS:
                    out.append(f"Name[{posix}]={catalogues[bcp47][name_key]}")
                out.append(f"Comment={catalogues['en'][comment_key]}")
                for bcp47, posix in LOCALIZED_LANGS:
                    out.append(f"Comment[{posix}]={catalogues[bcp47][comment_key]}")
                inserted = True
            continue
        out.append(line)
    if not inserted:
        raise ValueError(f"{path} has no Name= line to anchor localized entries")
    path.write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")


def localize_policy(path: Path, catalogues: dict[str, dict[str, str]]) -> None:
    content = path.read_text(encoding="utf-8")

    action_re = re.compile(
        r'(<action\s+id="([^"]+)">)(.*?)(</action>)',
        re.S,
    )
    msg_re = re.compile(r"\n?([ \t]*)<message(?:\s+xml:lang=\"[^\"]+\")?>.*?</message>", re.S)

    def replace_action(match: re.Match[str]) -> str:
        open_tag, action_id, body, close_tag = match.groups()
        key = POLKIT_ACTION_KEYS.get(action_id)
        if key is None:
            raise ValueError(f"unmapped polkit action {action_id} in {path}")
        first_msg = msg_re.search(body)
        if first_msg is None:
            raise ValueError(f"action {action_id} in {path} has no <message> element")
        indent = first_msg.group(1)
        messages = [f"{indent}<message>{xml_escape(catalogues['en'][key])}</message>"]
        for bcp47, posix in LOCALIZED_LANGS:
            messages.append(
                f'{indent}<message xml:lang="{posix}">{xml_escape(catalogues[bcp47][key])}</message>'
            )
        replacement_block = "\n" + "\n".join(messages)
        # Replace the first <message ...> with the full 9-language block and drop any others.
        replaced = False

        def sub_msg(_m: re.Match[str]) -> str:
            nonlocal replaced
            if not replaced:
                replaced = True
                return replacement_block
            return ""

        new_body = msg_re.sub(sub_msg, body)
        return f"{open_tag}{new_body}{close_tag}"

    updated = action_re.sub(replace_action, content)
    path.write_text(updated, encoding="utf-8", newline="\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--i18n", type=Path, required=True, help="Path to i18n/ directory")
    parser.add_argument("--destdir", type=Path, required=True, help="Installed image root")
    args = parser.parse_args()

    catalogues = load_desktop_ftl(args.i18n)

    apps_dir = args.destdir / "usr/share/applications"
    for filename, (name_key, comment_key) in DESKTOP_KEYS.items():
        target = apps_dir / filename
        if not target.is_file():
            raise FileNotFoundError(f"missing installed desktop file: {target}")
        localize_desktop(target, name_key, comment_key, catalogues)

    polkit_dir = args.destdir / "usr/share/polkit-1/actions"
    for filename in ("org.aurora.accounts.policy", "org.aurora.update.policy"):
        target = polkit_dir / filename
        if not target.is_file():
            raise FileNotFoundError(f"missing installed polkit policy: {target}")
        localize_policy(target, catalogues)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
