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
from pathlib import Path

REQUIRED_PREFIXES = ("shadowdriver/__init__.py", "shadowdriver/py.typed", "shadowdriver/_native.pyi")

FORBIDDEN_SUBSTRINGS = (
    "node_modules/",
    "/target/",
    "__pycache__/",
    ".pytest_cache/",
    ".git/",
)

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

        native = [n for n in names if n.startswith("shadowdriver/_native.") and n != "shadowdriver/_native.pyi"]
        if len(native) != 1:
            return fail(f"{path}: expected exactly one native extension, found {native}")
        if not native[0].endswith((".so", ".pyd", ".dylib")):
            return fail(f"{path}: unexpected native suffix: {native[0]}")

        if "shadowdriver.so" in names or "shadowdriver.pyd" in names:
            return fail(f"{path}: legacy top-level native artifact must not ship alongside the package")

        for name in names:
            lowered = name.lower()
            if any(part in lowered for part in FORBIDDEN_SUBSTRINGS) or lowered.endswith(FORBIDDEN_SUFFIXES):
                return fail(f"{path}: forbidden source/build artifact in wheel: {name}")

        dist_info = next((n.split("/")[0] for n in names if n.endswith(".dist-info/METADATA")), None)
        if dist_info is None:
            return fail(f"{path}: missing .dist-info/METADATA")
        if not any(n == f"{dist_info}/WHEEL" for n in names):
            return fail(f"{path}: missing .dist-info/WHEEL")
        if not any(n == f"{dist_info}/RECORD" for n in names):
            return fail(f"{path}: missing .dist-info/RECORD")
        if not any(n.startswith(f"{dist_info}/licenses/") for n in names):
            return fail(f"{path}: missing packaged license file under {dist_info}/licenses/")

        metadata = email.message_from_bytes(archive.read(f"{dist_info}/METADATA"))
        name = metadata.get("Name")
        version = metadata.get("Version")
        if name != "shadowdriver":
            return fail(f"{path}: distribution name is {name!r}, expected 'shadowdriver'")
        if not version:
            return fail(f"{path}: empty Version metadata")
        if expected_version is not None and version != expected_version:
            return fail(f"{path}: version {version!r} != expected {expected_version!r}")

        requires_python = metadata.get("Requires-Python") or ""
        if "3.13" not in requires_python:
            return fail(f"{path}: Requires-Python {requires_python!r} does not pin >= 3.13")
        if metadata.get_all("Requires-Dist"):
            return fail(f"{path}: unexpected runtime dependencies: {metadata.get_all('Requires-Dist')}")
        if not (metadata.get("License-Expression") or metadata.get("License")):
            return fail(f"{path}: missing license metadata")

        wheel_info = email.message_from_bytes(archive.read(f"{dist_info}/WHEEL"))
        tags = wheel_info.get_all("Tag") or []
        if not tags:
            return fail(f"{path}: no Tag entries in WHEEL")
        if not any("-abi3-" in tag for tag in tags):
            return fail(f"{path}: expected an abi3 tag, found {tags}")
        for tag in tags:
            parts = tag.split("-")
            platform = parts[-1]
            if platform.startswith("linux_") and not platform.startswith(("manylinux", "musllinux")):
                return fail(f"{path}: non-portable Linux tag {platform!r}; build manylinux instead")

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
