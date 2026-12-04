#!/usr/bin/env python3
"""Stage or verify the pinned Ubuntu packages for the Desktop QA file picker."""

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import tempfile
from urllib.error import HTTPError, URLError
from urllib.parse import quote
from urllib.request import urlopen


LOCK = Path(__file__).resolve().parents[1] / "containers/runtime-qa/desktop/picker-packages.lock.json"
ARCHIVE = "https://snapshot.ubuntu.com/ubuntu/"
CHUNK_BYTES = 64 * 1024


def package_lock():
    lock = json.loads(LOCK.read_text(encoding="utf-8"))
    snapshot = lock["snapshot"]
    if not re.fullmatch(r"[0-9]{8}T[0-9]{6}Z", snapshot):
        raise ValueError("invalid Ubuntu snapshot timestamp")
    packages = {}
    for record in lock["packages"]:
        path = PurePosixPath(record["path"])
        name = path.name
        if (
            not re.fullmatch(r"pool/main/[a-z0-9][a-z0-9+./_~:-]*\.deb", record["path"])
            or path.as_posix() != record["path"]
            or ".." in path.parts
            or name in packages
            or type(record["size"]) is not int
            or record["size"] <= 0
            or not re.fullmatch(r"[0-9a-f]{64}", record["sha256"])
        ):
            raise ValueError(f"invalid Desktop QA package lock entry: {name}")
        packages[name] = record
    if not packages:
        raise ValueError("Desktop QA package lock is empty")
    return snapshot, packages


def verify(directory, packages):
    if directory.is_symlink() or {file.name for file in directory.iterdir()} != set(packages):
        raise ValueError("Desktop QA package directory differs from the reviewed package set")
    for name, record in packages.items():
        path = directory / name
        if path.is_symlink() or not path.is_file() or path.stat().st_size != record["size"]:
            raise ValueError(f"invalid Desktop QA package file: {name}")
        with path.open("rb") as package:
            actual = hashlib.file_digest(package, "sha256").hexdigest()
        if actual != record["sha256"]:
            raise ValueError(f"Desktop QA package checksum mismatch: {name}")


def open_package(snapshot, path):
    encoded = quote(path)
    try:
        return urlopen(f"{ARCHIVE}{snapshot}/{encoded}", timeout=60)
    except HTTPError as error:
        if error.code not in (429, 500, 502, 503, 504):
            raise
        error.close()
    except (URLError, TimeoutError):
        pass
    # The archive has the same pool layout. Only the exact bytes in the
    # reviewed lock can pass verify() and leave the temporary directory.
    return urlopen(f"https://archive.ubuntu.com/ubuntu/{encoded}", timeout=60)


def download(output, snapshot, packages):
    with tempfile.TemporaryDirectory(prefix="desktop-qa-picker-", dir=output.parent) as temporary:
        staged = Path(temporary) / "packages"
        staged.mkdir()
        for name, record in packages.items():
            remaining = record["size"]
            with open_package(snapshot, record["path"]) as response, (staged / name).open("xb") as package:
                while data := response.read(min(CHUNK_BYTES, remaining + 1)):
                    remaining -= len(data)
                    if remaining < 0:
                        raise ValueError(f"Desktop QA package exceeds its locked size: {name}")
                    package.write(data)
        verify(staged, packages)
        staged.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["download", "verify"])
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    try:
        snapshot, packages = package_lock()
        if args.operation == "download":
            download(args.directory, snapshot, packages)
        else:
            verify(args.directory, packages)
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
