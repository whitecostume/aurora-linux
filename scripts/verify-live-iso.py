"""Validate the actual live ISO, including the offline install payload."""

import argparse
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


def output(*args):
    return subprocess.check_output(args, text=True)


def extract(iso, work, files):
    # Reading one ISO block per syscall across WSL's Windows mount can take
    # hours. xorriso reports all extents, including split ISO level 3 files.
    listing = output("xorriso", "-indev", iso, "-find", "/", "-type", "f",
                     "-exec", "report_lba", "--")
    with iso.open("rb") as medium:
        for name in files:
            extents = []
            for line in listing.splitlines():
                if line.startswith("File data lba:") and line.endswith(f"'/{name}'"):
                    fields = line.split(":", 1)[1].split(",", 4)
                    extents.append(tuple(map(int, fields[:4])))
            require(extents, f"missing ISO file {name}")
            path = work / name
            path.parent.mkdir(parents=True, exist_ok=True)
            size = extents[0][3]
            require(0 < size <= iso.stat().st_size, f"bad size for {name}")
            with path.open("wb") as dest:
                for index, (part, start, blocks, total) in enumerate(sorted(extents)):
                    require(index == part and size == total and start > 0 and blocks > 0,
                            f"broken extent for {name}")
                    medium.seek(start * 2048)
                    remaining = min(blocks * 2048, size - dest.tell())
                    while remaining:
                        chunk = medium.read(min(remaining, 8 * 1024 * 1024))
                        require(chunk, f"truncated ISO file {name}")
                        dest.write(chunk)
                        remaining -= len(chunk)
                require(dest.tell() == size, f"incomplete ISO file {name}")


def descriptor(squash, entry, *, metadata=False):
    digest = entry["digest"]
    require(re.fullmatch(r"sha256:[a-f0-9]{64}", digest), "invalid OCI digest")
    path = "var/lib/aurora-oci/blobs/sha256/" + digest[7:]
    size = 0
    sha = hashlib.sha256()
    data = bytearray()
    # Layers can be several gigabytes. Read them once without materialising
    # another copy of the entire bootc image in the temporary directory.
    with subprocess.Popen(["unsquashfs", "-cat", str(squash), path],
                          stdout=subprocess.PIPE) as proc:
        for chunk in iter(lambda: proc.stdout.read(1024 * 1024), b""):
            size += len(chunk)
            sha.update(chunk)
            if metadata and size <= 16 * 1024 * 1024:
                data.extend(chunk)
        require(proc.wait() == 0, f"unreadable blob {digest}")
    require(size == entry["size"] and size > 0, f"size mismatch for {digest}")
    require(sha.hexdigest() == digest[7:], f"corrupt blob {digest}")
    if metadata:
        require(size == len(data), "oversized OCI metadata")
        return json.loads(data)


def verify(iso, work):
    report = output("xorriso", "-indev", iso, "-report_el_torito", "plain")
    for platform in ("BIOS", "UEFI"):
        require(re.search(r"El Torito boot img\s*:\s*\d+\s+" + platform + r"\s+y\b", report),
                f"missing bootable {platform} entry")
    files = ["boot/grub/grub.cfg", "boot/grub2/grub.cfg", "images/vmlinuz",
             "images/initramfs.img", "LiveOS/squashfs.img"]
    extract(iso, work, files)
    grub = (work / files[0]).read_text()
    require(grub == (work / files[1]).read_text(), "inconsistent GRUB menus")
    require("linux /images/vmlinuz root=live:CDLABEL=" in grub
            and "initrd /images/initramfs.img" in grub, "invalid live kernel paths")
    squash = work / files[-1]

    def read(path):
        return output("unsquashfs", "-cat", squash, path)

    unit = read("etc/systemd/system/aurora-installer.service.d/live.conf")
    source = re.search(r"^Environment=AURORA_SOURCE_IMGREF=oci:/var/lib/aurora-oci:(\S+)$",
                       unit, re.MULTILINE)
    require(source and "--spawn-installer" in unit, "missing live installer configuration")
    index = json.loads(read("var/lib/aurora-oci/index.json"))
    matches = [m for m in index["manifests"] if m.get("annotations", {}).get(
        "org.opencontainers.image.ref.name") == source[1]]
    require(len(matches) == 1, "installer reference does not select exactly one image")
    manifest = descriptor(squash, matches[0], metadata=True)
    config = descriptor(squash, manifest["config"], metadata=True)
    require(config["os"] == "linux" and config["architecture"] == "amd64",
            "wrong OS or architecture")
    channel = config["config"].get("Labels", {}).get("org.aurora.update-ref")
    if channel:
        require(f"Environment=AURORA_TARGET_IMGREF={channel}" in unit.splitlines(),
                "wrong update channel on live medium")
    layers = manifest["layers"]
    require(layers and len(layers) == len(config["rootfs"]["diff_ids"]),
            "incomplete OCI layer list")
    for layer in layers:
        descriptor(squash, layer)
    print(f"Verified BIOS, UEFI, installer and {len(layers)} layers for {source[1]}")
    print(f"Embedded OCI manifest {matches[0]['digest']}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("iso", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="aurora-verify-iso.") as directory:
        verify(args.iso.resolve(strict=True), Path(directory))
