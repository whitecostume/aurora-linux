#!/usr/bin/env python3
"""Scan non-test Rust sources for hard-coded CJK literals and `== Language::*` checks.

See `docs/adr/0005-localization.md` (L1):
- Existing legacy violations are recorded in `scripts/i18n-hardcoding-baseline.tsv`
  as a line-number-independent multiset of `(path, kind, snippet)` entries.
- Any *new* violation outside the allowlist fails `just check`.
- L3 burns the baseline down to zero and turns this into a zero-tolerance gate.
"""

from __future__ import annotations

import argparse
from collections import Counter
from pathlib import Path
from rust_test_layout import is_unit_test_file
import re
import subprocess
import sys

CJK_RE = re.compile(r"[\u3400-\u4DBF\u4E00-\u9FFF]")
LANG_VARIANT = r"Language::(?:ZhCn|En|Ja|It|De|Fr|Es|Ru|PtBr)\b"
LANG_COMPARE_PATTERNS = [
    re.compile(rf"(?:==|!=)\s*{LANG_VARIANT}"),
    re.compile(rf"{LANG_VARIANT}\s*(?:==|!=)"),
    re.compile(rf"matches!\s*\([^;{{}}]*language\s*\(\s*\)[^;{{}}]*{LANG_VARIANT}"),
]

# Intentional allowlist (ADR-0005 §5 / development-plan L1/L3):
# - Localization infrastructure crates
# - Typography font specimens (`aurora-text`)
# - Deterministic CI test fixtures (`aurora-ime`, `aurora-lock` greeter fixture, `aurora-scene` probe)
ALLOWLIST_PREFIXES = (
    "crates/aurora-common/src/i18n.rs",
    "crates/aurora-i18n/",
    "crates/aurora-i18n-build/",
    "crates/aurora-text/",
    "crates/aurora-ime/src/bin/ime.rs",
    "crates/aurora-lock/src/greeter_fixture.rs",
    "crates/aurora-scene/src/probe/",
)


def is_allowlisted(relpath: str) -> bool:
    if relpath.endswith("/build.rs") or is_unit_test_file(Path(relpath)):
        return True
    parts = relpath.split("/")
    if len(parts) >= 3 and parts[2] in ("tests", "examples", "benches"):
        return True
    return any(relpath == p or relpath.startswith(p) for p in ALLOWLIST_PREFIXES)


def strip_comments_and_tests(source: str) -> list[tuple[int, str, list[tuple[int, str]]]]:
    """Return `(line_no, code_without_strings_or_comments, [(line_no, literal)])`
    for non-test code.
    """
    n = len(source)
    i = 0
    line = 1
    brace_depth = 0
    # Pending `#[cfg(test)]` / `#[cfg(all(test, ...))]` skips the next item block.
    pending_test_attr = False
    skip_until_depth: int | None = None

    code_lines: dict[int, list[str]] = {}
    literals: list[tuple[int, str]] = []

    def emit_code(ln: int, ch: str) -> None:
        if skip_until_depth is None:
            code_lines.setdefault(ln, []).append(ch)

    while i < n:
        ch = source[i]
        nxt = source[i + 1] if i + 1 < n else ""

        # Line comment
        if ch == "/" and nxt == "/":
            i += 2
            while i < n and source[i] != "\n":
                i += 1
            continue

        # Nested block comment
        if ch == "/" and nxt == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if source[i] == "\n":
                    line += 1
                    i += 1
                elif i + 1 < n and source[i] == "/" and source[i + 1] == "*":
                    depth += 1
                    i += 2
                elif i + 1 < n and source[i] == "*" and source[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue

        # Raw string literal: r"...", r#"..."#, br#"..."#
        raw_match = None
        if ch == "r" or (ch == "b" and nxt == "r"):
            j = i + (2 if ch == "b" else 1)
            hashes = 0
            while j < n and source[j] == "#":
                hashes += 1
                j += 1
            if j < n and source[j] == '"':
                raw_match = (j + 1, hashes)
        if raw_match is not None:
            start_line = line
            j, hashes = raw_match
            buf = []
            end_seq = '"' + ("#" * hashes)
            while j < n:
                if source.startswith(end_seq, j):
                    j += len(end_seq)
                    break
                if source[j] == "\n":
                    line += 1
                buf.append(source[j])
                j += 1
            if skip_until_depth is None:
                literals.append((start_line, "".join(buf)))
                emit_code(start_line, '""')
            i = j
            continue

        # Regular or byte string literal
        if ch == '"' or (ch == "b" and nxt == '"'):
            start_line = line
            j = i + (2 if ch == "b" else 1)
            buf = []
            while j < n:
                c = source[j]
                if c == "\\":
                    if j + 1 < n:
                        if source[j + 1] == "\n":
                            line += 1
                        buf.append(source[j : j + 2])
                        j += 2
                        continue
                if c == '"':
                    j += 1
                    break
                if c == "\n":
                    line += 1
                buf.append(c)
                j += 1
            if skip_until_depth is None:
                literals.append((start_line, "".join(buf)))
                emit_code(start_line, '""')
            i = j
            continue

        # Char literal (distinguish from lifetimes `'a` / `'static`)
        if ch == "'" and i + 2 < n:
            if source[i + 1] == "\\":
                end = source.find("'", i + 2)
                if end != -1 and end - i <= 12:
                    if skip_until_depth is None:
                        literals.append((line, source[i + 1 : end]))
                        emit_code(line, "''")
                    i = end + 1
                    continue
            elif source[i + 2] == "'":
                if skip_until_depth is None:
                    literals.append((line, source[i + 1]))
                    emit_code(line, "''")
                i += 3
                continue

        # Attribute detection for `#[cfg(test)]`, `#[cfg(all(test, ...))]`,
        # `#[cfg(feature = "skia-clock-test")]`, `#[test]`
        if ch == "#" and nxt == "[" and skip_until_depth is None:
            end = source.find("]", i + 2)
            if end != -1:
                attr_text = source[i : end + 1]
                compact = re.sub(r"\s+", "", attr_text)
                if (
                    compact == "#[cfg(test)]"
                    or compact == "#[test]"
                    or compact.startswith("#[cfg(all(test,")
                    or compact == '#[cfg(feature="skia-clock-test")]'
                ):
                    pending_test_attr = True
                line += attr_text.count("\n")
                i = end + 1
                continue

        if ch == "{":
            if pending_test_attr and skip_until_depth is None:
                skip_until_depth = brace_depth
                pending_test_attr = False
            brace_depth += 1
            emit_code(line, ch)
            i += 1
            continue

        if ch == "}":
            brace_depth = max(0, brace_depth - 1)
            if skip_until_depth is not None and brace_depth == skip_until_depth:
                skip_until_depth = None
                i += 1
                continue
            emit_code(line, ch)
            i += 1
            continue

        if ch == ";" and pending_test_attr and skip_until_depth is None:
            # e.g. `#[cfg(test)] mod tests;`
            pending_test_attr = False
            i += 1
            continue

        if ch == "\n":
            line += 1
        emit_code(line, ch)
        i += 1

    out_lines = [
        (ln, "".join(chars), [])
        for ln, chars in sorted(code_lines.items())
    ]
    return out_lines, literals


def normalize_snippet(text: str) -> str:
    collapsed = " ".join(text.split())
    if len(collapsed) > 120:
        collapsed = collapsed[:117] + "..."
    return collapsed.replace("\t", " ")


def scan_file(root: Path, relpath: str) -> list[tuple[str, str, str, int]]:
    """Return list of `(relpath, kind, snippet, line_no)` violations."""
    source = (root / relpath).read_text(encoding="utf-8")
    code_lines, literals = strip_comments_and_tests(source)
    violations: list[tuple[str, str, str, int]] = []

    for ln, lit in literals:
        if CJK_RE.search(lit):
            violations.append((relpath, "cjk-literal", normalize_snippet(lit), ln))

    for ln, code, _ in code_lines:
        for pat in LANG_COMPARE_PATTERNS:
            for m in pat.finditer(code):
                violations.append((relpath, "lang-compare", normalize_snippet(m.group(0)), ln))

    return violations


def list_rust_files(root: Path) -> list[str]:
    output = subprocess.check_output(
        [
            "git",
            "-C",
            str(root),
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            "crates/*.rs",
            "crates/**/*.rs",
        ],
        text=True,
    )
    files = sorted({line.strip() for line in output.splitlines() if line.strip().endswith(".rs")})
    return [f for f in files if (root / f).is_file() and not is_allowlisted(f)]


def load_baseline(path: Path) -> Counter[tuple[str, str, str]]:
    counts: Counter[tuple[str, str, str]] = Counter()
    if not path.is_file():
        return counts
    for raw in path.read_text(encoding="utf-8").splitlines():
        if not raw or raw.startswith("#"):
            continue
        parts = raw.split("\t", 2)
        if len(parts) == 3:
            counts[(parts[0], parts[1], parts[2])] += 1
    return counts


def save_baseline(path: Path, violations: list[tuple[str, str, str, int]]) -> None:
    lines = [
        "# Baseline of legacy i18n hardcoding violations outside i18n/ (ADR-0005 L1).",
        "# Format: <relative-path>\\t<kind>\\t<snippet>",
        "# New violations fail `just check`. Burn this file down to zero in L3.",
    ]
    for relpath, kind, snippet in sorted((v[0], v[1], v[2]) for v in violations):
        lines.append(f"{relpath}\t{kind}\t{snippet}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path("."))
    parser.add_argument(
        "--baseline",
        type=Path,
        default=Path("scripts/i18n-hardcoding-baseline.tsv"),
    )
    parser.add_argument("--update-baseline", action="store_true")
    parser.add_argument(
        "--extra-file",
        action="append",
        default=[],
        help="Additional relative file path to scan (used by self-tests).",
    )
    args = parser.parse_args()

    root = args.root.resolve()
    baseline_path = args.baseline if args.baseline.is_absolute() else root / args.baseline

    files = list_rust_files(root)
    for extra in args.extra_file:
        if extra not in files and (root / extra).is_file():
            files.append(extra)

    violations: list[tuple[str, str, str, int]] = []
    for rel in files:
        violations.extend(scan_file(root, rel))

    if args.update_baseline:
        save_baseline(baseline_path, violations)
        by_kind = Counter(v[1] for v in violations)
        print(
            f"Updated {baseline_path}: {len(violations)} baseline entries "
            f"(cjk-literal={by_kind['cjk-literal']}, lang-compare={by_kind['lang-compare']})"
        )
        return 0

    if not baseline_path.is_file():
        print(f"Missing baseline file: {baseline_path}", file=sys.stderr)
        return 1

    baseline = load_baseline(baseline_path)
    seen: Counter[tuple[str, str, str]] = Counter()
    new_violations: list[tuple[str, str, str, int]] = []
    for relpath, kind, snippet, ln in violations:
        key = (relpath, kind, snippet)
        seen[key] += 1
        if seen[key] > baseline[key]:
            new_violations.append((relpath, kind, snippet, ln))

    if new_violations:
        print(
            f"i18n hardcoding check FAILED: {len(new_violations)} new violation(s) found:",
            file=sys.stderr,
        )
        for relpath, kind, snippet, ln in new_violations:
            print(f"  {relpath}:{ln} [{kind}] {snippet}", file=sys.stderr)
        print(
            "Move user-facing text into i18n/<lang>/<component>.ftl instead of hard-coding "
            "CJK strings or branching on `Language` variants (see ADR-0005 / AGENTS.md).",
            file=sys.stderr,
        )
        return 1

    current_total = len(violations)
    baseline_total = sum(baseline.values())
    if baseline_total == 0:
        print("i18n hardcoding OK: 0 violations (strict blocking gate active)")
    elif current_total < baseline_total:
        print(
            f"i18n hardcoding OK: 0 new violations ({current_total} legacy, "
            f"{baseline_total - current_total} fewer than baseline — run with --update-baseline to ratchet)"
        )
    else:
        print(f"i18n hardcoding OK: 0 new violations ({current_total} recorded in L3 baseline)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
