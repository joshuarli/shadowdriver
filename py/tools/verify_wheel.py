"""Validate a built shadowdriver wheel without installing it.

Inspects the wheel as a ZIP archive: required package content, forbidden
source-tree/build junk, distribution metadata, ABI/platform tags, and the
absence of a legacy top-level native artifact.

Usage:
    python tools/verify_wheel.py dist/*.whl [--expected-version 0.1.0]
"""

from __future__ import annotations

import argparse
import email
import sys
import zipfile
from pathlib import Path, PurePosixPath

REQUIRED_PREFIXES = ("shadowdriver/__init__.py", "shadowdriver/py.typed", "shadowdriver/_native.pyi")

FORBIDDEN_COMPONENTS = {
    ".git",
    ".pytest_cache",
    "__pycache__",
    "node_modules",
    "target",
}

FORBIDDEN_SUFFIXES = (
    ".rs",
    ".ts",
    ".tsx",
    "Cargo.toml",
    "Cargo.lock",
    "package-lock.json",
    "tsconfig.json",
    ".oxlintrc.json",
    ".oxfmtrc.json",
)

NATIVE_SUFFIXES = (".so", ".pyd", ".dylib")


def fail(message: str) -> int:
    print(f"verify_wheel: error: {message}", file=sys.stderr)
    return 1


def verify_wheel(path: Path, expected_version: str | None) -> int:
    if path.suffix != ".whl":
        return fail(f"{path}: not a .whl file")
    try:
        archive = zipfile.ZipFile(path)
    except zipfile.BadZipFile:
        return fail(f"{path}: not a valid ZIP archive")
    with archive:
        names = archive.namelist()

        for required in REQUIRED_PREFIXES:
            if required not in names:
                return fail(f"{path}: missing required file {required}")

        native = [n for n in names if n.startswith("shadowdriver/_native.") and n.endswith(NATIVE_SUFFIXES)]
        if len(native) != 1:
            return fail(f"{path}: expected exactly one native extension, found {native}")

        extra_native = [
            name
            for name in names
            if name.endswith(NATIVE_SUFFIXES) and name != native[0]
        ]
        if extra_native:
            return fail(f"{path}: unexpected native artifacts: {extra_native}")

        for name in names:
            lowered = name.lower()
            parts = {part.casefold() for part in PurePosixPath(name).parts}
            if parts & FORBIDDEN_COMPONENTS or lowered.endswith(tuple(s.casefold() for s in FORBIDDEN_SUFFIXES)):
                return fail(f"{path}: forbidden source/build artifact in wheel: {name}")

        dist_infos = {n.split("/", 1)[0] for n in names if n.endswith(".dist-info/METADATA")}
        if len(dist_infos) != 1:
            return fail(f"{path}: expected exactly one .dist-info/METADATA, found {sorted(dist_infos)}")
        dist_info = next(iter(dist_infos))
        if not any(n == f"{dist_info}/METADATA" for n in names):
            return fail(f"{path}: missing .dist-info/METADATA")
        if not any(n == f"{dist_info}/WHEEL" for n in names):
            return fail(f"{path}: missing .dist-info/WHEEL")
        if not any(n == f"{dist_info}/RECORD" for n in names):
            return fail(f"{path}: missing .dist-info/RECORD")
        metadata = email.message_from_bytes(archive.read(f"{dist_info}/METADATA"))
        name = metadata.get("Name")
        version = metadata.get("Version")
        if name != "shadowdriver":
            return fail(f"{path}: distribution name is {name!r}, expected 'shadowdriver'")
        if not version:
            return fail(f"{path}: empty Version metadata")
        if expected_version is not None and version != expected_version:
            return fail(f"{path}: version {version!r} != expected {expected_version!r}")
        filename_parts = path.name[:-4].split("-")
        if len(filename_parts) < 5 or filename_parts[0] != "shadowdriver":
            return fail(f"{path}: filename is not a shadowdriver wheel")
        if filename_parts[1] != version:
            return fail(f"{path}: filename version {filename_parts[1]!r} != metadata {version!r}")
        if dist_info != f"shadowdriver-{version}.dist-info":
            return fail(f"{path}: dist-info directory {dist_info!r} does not match version {version!r}")

        requires_python = metadata.get("Requires-Python") or ""
        if requires_python.replace(" ", "") != ">=3.13":
            return fail(f"{path}: Requires-Python must be exactly '>=3.13', got {requires_python!r}")
        if metadata.get_all("Requires-Dist"):
            return fail(f"{path}: unexpected runtime dependencies: {metadata.get_all('Requires-Dist')}")
        if metadata.get("License-Expression") != "MIT":
            return fail(f"{path}: missing SPDX MIT license expression")
        if not metadata.get_all("License-File"):
            return fail(f"{path}: missing License-File metadata")
        if not any(n.startswith(f"{dist_info}/licenses/") for n in names):
            return fail(f"{path}: missing packaged license file under {dist_info}/licenses/")

        wheel_info = email.message_from_bytes(archive.read(f"{dist_info}/WHEEL"))
        tags = wheel_info.get_all("Tag") or []
        if not tags:
            return fail(f"{path}: no Tag entries in WHEEL")
        if not all(tag.startswith("cp313-abi3-") for tag in tags):
            return fail(f"{path}: expected only cp313-abi3 tags, found {tags}")
        for tag in tags:
            platform = tag.split("-", 2)[2]
            if not platform.startswith("macosx_11_0_"):
                return fail(f"{path}: unsupported platform tag {platform!r}; only macOS 11 wheels are released")
            if not platform.endswith(("_arm64", "_x86_64", "_universal2")):
                return fail(f"{path}: unsupported macOS architecture in tag {platform!r}")

    print(f"verify_wheel: ok: {path.name} ({native[0]}, version {version})")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate shadowdriver release wheels.")
    parser.add_argument("wheels", nargs="+", help="Wheel files to verify.")
    parser.add_argument("--expected-version", default=None, help="Required distribution version.")
    args = parser.parse_args(argv)

    code = 0
    for wheel in args.wheels:
        code |= verify_wheel(Path(wheel), args.expected_version)
    return code


if __name__ == "__main__":
    raise SystemExit(main())
