"""Smoke-test an installed shadowdriver wheel from outside the source tree.

Install the wheel with ``--no-index --no-deps`` into a fresh environment,
then run this script with that environment's Python from a directory that is
not the repository checkout. Pass ``--with-browser`` to also launch Chromium
through the installed package (requires a discoverable Chromium binary).

Usage:
    python tools/smoke_installed.py [--repo-root PATH] [--with-browser]
"""

from __future__ import annotations

import argparse
import asyncio
import importlib.metadata
import sys
import sysconfig
import tempfile
from pathlib import Path


def check_not_repo_checkout(package_file: str, repo_root: Path | None) -> None:
    package_path = Path(package_file).resolve()
    install_roots = {
        Path(sysconfig.get_path("purelib")).resolve(),
        Path(sysconfig.get_path("platlib")).resolve(),
    }
    if not any(package_path.is_relative_to(root) for root in install_roots):
        raise AssertionError(f"package not loaded from the active environment: {package_file}")
    if repo_root is not None and package_path.is_relative_to(repo_root.resolve()):
        raise AssertionError(f"package shadows the source checkout: {package_file}")


async def run_async_checks(repo_root: Path | None) -> None:
    import shadowdriver
    import shadowdriver._native as native

    assert shadowdriver.Browser is not None
    assert shadowdriver.Tab is not None
    if native.__file__ is None:
        raise AssertionError("native module has no filesystem path")
    check_not_repo_checkout(native.__file__, repo_root)
    if Path(native.__file__).resolve().parent != Path(shadowdriver.__file__).resolve().parent:
        raise AssertionError(f"native module is not beside the public package: {native.__file__}")
    await shadowdriver.sleep(1)
    await shadowdriver.think(min_s=0.01, max_s=0.02)
    binary = await shadowdriver.default_chromium_binary()
    profile = await shadowdriver.default_profile_dir()
    assert isinstance(binary, Path)
    assert isinstance(profile, Path)


async def run_browser_check() -> None:
    import shadowdriver

    with tempfile.TemporaryDirectory(prefix="shadowdriver-wheel-smoke-") as profile:
        browser, tab = await shadowdriver.ensure_browser(
            profile_dir=Path(profile),
            persistent=False,
        )
        try:
            provenance = await browser.provenance()
            assert isinstance(provenance, dict)
            assert provenance["generation"] >= 1
            await tab.navigate("about:blank")
            assert await tab.evaluate("1 + 1") == 2
        finally:
            await tab.close()
            await browser.close(terminate=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Smoke-test an installed shadowdriver wheel.")
    parser.add_argument("--repo-root", default=None, help="Repository root that must not shadow the install.")
    parser.add_argument("--with-browser", action="store_true", help="Also launch Chromium through the wheel.")
    args = parser.parse_args(argv)

    import shadowdriver

    repo_root = Path(args.repo_root).resolve() if args.repo_root else None
    check_not_repo_checkout(shadowdriver.__file__, repo_root)
    print(f"smoke: package at {shadowdriver.__file__}")
    print(f"smoke: native at {shadowdriver._native.__file__}")

    installed = importlib.metadata.version("shadowdriver")
    assert shadowdriver.__version__ == installed, (shadowdriver.__version__, installed)
    print(f"smoke: version {installed}")

    asyncio.run(run_async_checks(repo_root))
    print("smoke: async operations ok")

    if args.with_browser:
        asyncio.run(run_browser_check())
        print("smoke: browser operations ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
