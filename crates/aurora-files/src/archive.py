"""ZIP creation and ZIP/TAR extraction for Aurora Files."""

import contextlib
import os
from pathlib import Path
import shutil
import stat
import sys
import tarfile
import tempfile
import zipfile


def add_zip_entry(archive, path, name):
    mode = path.lstat().st_mode
    if stat.S_ISDIR(mode):
        archive.write(path, name + "/")
        for child in sorted(path.iterdir()):
            add_zip_entry(archive, child, name + "/" + child.name)
    elif stat.S_ISREG(mode):
        archive.write(path, name)
    else:
        raise ValueError("Cannot archive a symbolic link or special file")


def create(target, sources):
    if not sources:
        raise ValueError("Select at least one file or folder")
    fd, staged = tempfile.mkstemp(prefix=".aurora-zip-", dir=target.parent)
    try:
        with os.fdopen(fd, "wb") as output, zipfile.ZipFile(
            output, "w", zipfile.ZIP_DEFLATED
        ) as archive:
            for source in sources:
                if source.is_dir() and target.resolve().is_relative_to(source.resolve()):
                    raise ValueError("The archive would be inside a source folder")
                add_zip_entry(archive, source, source.name)
        # A hard link publishes the closed archive without replacing a file
        # concurrently created under the requested name.
        os.link(staged, target)
    finally:
        os.unlink(staged)


def extract_entry(root, name, is_dir, reader):
    # Linux treats backslashes as ordinary characters. Reject them as well
    # because ZIP users may interpret them as path separators.
    path = Path(name)
    if path.is_absolute() or ".." in path.parts or "\\" in name or "\0" in name:
        raise ValueError("The archive contains an unsafe path")
    if not path.parts:
        if is_dir:
            return
        raise ValueError("The archive contains an empty file name")
    target = root / path
    if is_dir:
        target.mkdir(parents=True, exist_ok=True)
    else:
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as output, reader() as content:
            shutil.copyfileobj(content, output, 1024 * 1024)


def extract(source, target):
    # The final directory is user-selected and must be a new directory.
    # Keep other files untouched and clear partial results on ordinary errors.
    target.mkdir(mode=0o700)
    try:
        if zipfile.is_zipfile(source):
            with zipfile.ZipFile(source) as archive:
                for entry in archive.infolist():
                    if stat.S_ISLNK(entry.external_attr >> 16):
                        raise ValueError("The archive contains a symbolic link")
                    extract_entry(
                        target, entry.filename, entry.is_dir(), lambda: archive.open(entry)
                    )
        else:
            with tarfile.open(source, mode="r|*") as archive:
                for entry in archive:
                    if not (entry.isdir() or entry.isfile()):
                        raise ValueError("The archive contains a link or special file")
                    extract_entry(
                        target, entry.name, entry.isdir(), lambda: archive.extractfile(entry)
                    )
    except BaseException:
        with contextlib.suppress(OSError):
            shutil.rmtree(target)
        raise


try:
    action, output, *inputs = sys.argv[1:]
    if action == "zip":
        create(Path(output), [Path(item) for item in inputs])
    elif action == "extract" and len(inputs) == 1:
        extract(Path(inputs[0]), Path(output))
    else:
        raise ValueError("Invalid archive operation")
except (OSError, ValueError, RuntimeError, tarfile.TarError, zipfile.BadZipFile) as error:
    sys.exit(str(error))
