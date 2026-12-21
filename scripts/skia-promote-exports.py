#!/usr/bin/env python3
"""Promote rust-skia C++ binding symbols from STV_HIDDEN to STV_DEFAULT.

Upstream rust-skia prebuilt static archives compile Skia with
`-fvisibility=hidden`, leaving only the `C_*` wrappers in `libskia-bindings.a`
with default visibility. Rust's `skia-safe` also calls ~1.7k C++ methods
declared with `#[link_name = "..."]` in `bindings.rs` directly, so a shared
`libaurora-skia.so.<N>` built from the pinned prebuilt archives must promote
those exact symbols in unpacked temporary archive copies (and link with
`-Wl,-Bsymbolic` so internal PC-relative calls stay local).
"""

import os
import re
import struct
import subprocess
import sys
import tempfile


def collect_binding_symbols(bindings_path: str) -> set[str]:
    text = open(bindings_path, encoding="utf-8").read()
    syms: set[str] = set()
    for a, b in re.findall(
        r'link_name\s*=\s*"\\u\{1\}([^"]+)"|link_name\s*=\s*"([^"]+)"', text
    ):
        syms.add(a or b)
    for m in re.finditer(r'extern\s+"C"\s*\{(.*?)\}', text, re.S):
        for name in re.findall(r"\bpub\s+(?:fn|static)\s+([A-Za-z0-9_]+)\b", m.group(1)):
            syms.add(name)
    return syms


def promote_elf64_object(path: str, wanted: set[str], found: set[str]) -> bool:
    data = bytearray(open(path, "rb").read())
    if len(data) < 64 or data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        return False
    e_shoff = struct.unpack_from("<Q", data, 40)[0]
    e_shentsize, e_shnum = struct.unpack_from("<HH", data, 58)
    shdrs = [
        struct.unpack_from("<IIQQQQIIQQ", data, e_shoff + i * e_shentsize)
        for i in range(e_shnum)
    ]
    changed = False
    for sh in shdrs:
        _, sh_type, _, _, sh_offset, sh_size, sh_link, _, _, sh_entsize = sh
        if sh_type != 2 or sh_entsize < 24:  # SHT_SYMTAB
            continue
        str_off = shdrs[sh_link][4]
        str_size = shdrs[sh_link][5]
        strtab = bytes(data[str_off : str_off + str_size])
        count = sh_size // sh_entsize
        for idx in range(count):
            off = sh_offset + idx * sh_entsize
            st_name, st_info, st_other, st_shndx = struct.unpack_from("<IBBH", data, off)
            if st_shndx == 0:  # SHN_UNDEF
                continue
            bind = st_info >> 4
            if bind not in (1, 2):  # STB_GLOBAL, STB_WEAK
                continue
            end = strtab.find(b"\x00", st_name)
            name = strtab[st_name:end].decode("ascii", "ignore")
            if name in wanted:
                found.add(name)
                if (st_other & 0x3) != 0:  # STV_HIDDEN/INTERNAL/PROTECTED -> STV_DEFAULT
                    data[off + 5] = st_other & ~0x3
                    changed = True
    if changed:
        open(path, "wb").write(data)
    return changed


def main() -> int:
    if len(sys.argv) != 3:
        sys.stderr.write("usage: skia-promote-exports.py <skia-binaries-dir> <out-rsp>\n")
        return 2
    d, rsp_path = sys.argv[1], sys.argv[2]
    wanted = collect_binding_symbols(os.path.join(d, "bindings.rs"))
    found: set[str] = set()
    promoted_objs = 0

    for arc in sorted(os.listdir(d)):
        if not arc.endswith(".a") or arc == "libskia-bindings.a":
            continue
        arc_path = os.path.join(d, arc)
        members = subprocess.check_output(["ar", "t", arc_path], text=True).splitlines()
        if len(members) != len(set(members)):
            raise RuntimeError(f"duplicate archive member names in {arc}")
        work = tempfile.mkdtemp(dir=d)
        subprocess.check_call(["ar", "x", arc_path], cwd=work)
        modified = []
        for member in members:
            obj_path = os.path.join(work, member)
            if os.path.isfile(obj_path) and promote_elf64_object(obj_path, wanted, found):
                modified.append(member)
                promoted_objs += 1
        if modified:
            for i in range(0, len(modified), 200):
                subprocess.check_call(["ar", "r", arc_path] + modified[i : i + 200], cwd=work)
            subprocess.check_call(["ranlib", arc_path])

    out = subprocess.check_output(
        [
            "nm",
            "--defined-only",
            "-g",
            "-p",
            "--format=posix",
            os.path.join(d, "libskia-bindings.a"),
        ],
        text=True,
    )
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[0] in wanted:
            found.add(parts[0])

    with open(rsp_path, "w", encoding="utf-8") as rsp:
        for sym in sorted(found):
            rsp.write(f"-Wl,-u,{sym}\n")

    print(
        f"skia-promote-exports: bindings={len(wanted)} matched={len(found)} promoted_objs={promoted_objs}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
