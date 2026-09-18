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
import tempfile
from pathlib import Path


def check_not_repo_checkout(package_file: str, repo_root: Path | None) -> None:
    site_packages = Path(package_file).parent
    if "site-packages" not in site_packages.parts:
        raise AssertionError(f"package not loaded from site-packages: {package_file}")
    if repo_root is not None and Path(package_file).is_relative_to(repo_root):
        raise AssertionError(f"package shadows the source checkout: {package_file}")


async def run_async_checks() -> None:
    import shadowdriver

    assert shadowdriver.Browser is not None
    assert shadowdriver.Tab is not None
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

    asyncio.run(run_async_checks())
    print("smoke: async operations ok")

    if args.with_browser:
        asyncio.run(run_browser_check())
        print("smoke: browser operations ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
