#!/usr/bin/env bash
# Exercise the archive helper embedded in the Files binary.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
fixture="$(mktemp -d /tmp/aurora-files-archive.XXXXXX)"
trap 'rm -rf -- "$fixture"' EXIT
helper="$PWD/crates/aurora-files/src/archive.py"
mkdir -p "$fixture/source/empty"
printf 'Aurora archive\n' >"$fixture/source/hello.txt"
python3 -I "$helper" zip "$fixture/created.zip" "$fixture/source"
python3 -I "$helper" extract "$fixture/unpacked" "$fixture/created.zip"
cmp "$fixture/source/hello.txt" "$fixture/unpacked/source/hello.txt"
test -d "$fixture/unpacked/source/empty"

tar -czf "$fixture/source.tar.gz" -C "$fixture" source
python3 -I "$helper" extract "$fixture/unpacked-tar" "$fixture/source.tar.gz"
cmp "$fixture/source/hello.txt" "$fixture/unpacked-tar/source/hello.txt"

if python3 -I "$helper" zip "$fixture/created.zip" "$fixture/source"; then
    echo 'ZIP creation replaced an existing archive' >&2
    exit 1
fi
if python3 -I "$helper" extract "$fixture/unpacked" "$fixture/created.zip"; then
    echo 'Extraction replaced an existing directory' >&2
    exit 1
fi
cmp "$fixture/source/hello.txt" "$fixture/unpacked/source/hello.txt"

ln -s hello.txt "$fixture/source/link"
if python3 -I "$helper" zip "$fixture/linked.zip" "$fixture/source"; then
    echo 'ZIP creation followed a symbolic link' >&2
    exit 1
fi
test ! -e "$fixture/linked.zip"
tar -cf "$fixture/source-linked.tar" -C "$fixture" source
if python3 -I "$helper" extract "$fixture/rejected" "$fixture/source-linked.tar"; then
    echo 'Extraction accepted an archive containing a symbolic link' >&2
    exit 1
fi
test ! -e "$fixture/rejected"
echo 'Files archive passed: ZIP creation, ZIP and TAR extraction, collision and link protection'
