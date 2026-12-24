#!/usr/bin/env python3
"""Create inert Type 2 test data: ELF marker + a real SquashFS payload.

There is deliberately no executable runtime. Successful metadata inspection
therefore proves the installer never executes the downloaded payload.
"""
import argparse
import pathlib
import platform
import subprocess
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument('output', type=pathlib.Path)
parser.add_argument('--name', default='Aurora Notes')
parser.add_argument('--bare', action='store_true')
parser.add_argument('--apprun-no-sandbox', action='store_true')
parser.add_argument('--size-mib', type=int, default=0)
args = parser.parse_args()
with tempfile.TemporaryDirectory(prefix='aurora-appimage-fixture-') as temp:
    temp = pathlib.Path(temp)
    root = temp / 'root'
    root.mkdir()
    (root / 'AppRun').write_text('#!/bin/sh\nexit 0\n')
    if not args.bare:
        (root / 'fancy.desktop').write_text(
            '[Desktop Entry]\nType=Application\nName=' + args.name + '\n'
            'Comment=A payload-provided tool\nIcon=/opt/fancy.png\nVersion=2.0\n'
            'StartupWMClass=FancyTool\n'
            + ('Exec=AppRun --no-sandbox %U\n' if args.apprun_no_sandbox else 'Exec=AppRun %U\n') +
            'Categories=Utility;Graphics;\nMimeType=image/png;\n')
        import base64
        (root / 'fancy.png').write_bytes(base64.b64decode(
            'iVBORw0KGgoAAAANSUhEUgAAACgAAAAoCAYAAACM/rhtAAAAR0lEQVRYw+3OQRWAIABAMSAMfUhOJE3h+x62'
            'BJt3n2f82KoDgoJ1QFCwDggK1gFBwTogKFgHBAXrgKBgHRAUrAOCgnVA8GsvHLkClVj2gxkAAAAASUVORK5CYII='))
        (root / '.DirIcon').symlink_to('fancy.png')
    archive = temp / 'payload.squashfs'
    subprocess.run(['mksquashfs',str(root),str(archive),'-noappend','-no-progress','-processors','1'],
                   check=True, stdout=subprocess.DEVNULL)
    header = bytearray(4096)
    header[:4] = b'\x7fELF'
    header[4:7] = bytes([2,1,1])
    header[18:20] = {'x86_64': 62, 'aarch64': 183, 'riscv64': 243}[platform.machine()].to_bytes(2, 'little')
    header[8:11] = b'AI\x02'
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open('wb') as out:
        out.write(header)
        out.write(archive.read_bytes())
        # Extra padding makes cancellation/progress reproducible without
        # inflating the archive or copying random fixture data into the repo.
        if args.size_mib:
            out.truncate(args.size_mib * 1024 * 1024)
    args.output.chmod(0o644)
