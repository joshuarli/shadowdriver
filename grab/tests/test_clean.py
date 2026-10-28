"""Build cleanup must preserve browser state owned by sibling applications."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent


@pytest.mark.parametrize("target", ["clean", "clean-browser"])
def test_clean_only_removes_grabs_managed_browser_profile(tmp_path: Path, target: str) -> None:
    home = tmp_path / "home"
    grab_profile = home / ".cache" / "grab" / "profile-chromium"
    shared_profile = home / ".cache" / "shadowdriver" / "chromium-profile"
    shared_extensions = home / ".cache" / "shadowdriver" / "extensions"
    grab_profile.mkdir(parents=True)
    shared_profile.mkdir(parents=True)
    shared_extensions.mkdir(parents=True)
    (grab_profile / "owned").write_text("grab")
    (shared_profile / "authenticated").write_text("keep")
    (shared_extensions / "extension.crx").write_text("keep")

    result = subprocess.run(
        ["make", "-f", str(REPO_ROOT / "Makefile"), target],
        cwd=tmp_path,
        env={**os.environ, "HOME": str(home)},
        capture_output=True,
        text=True,
        check=False,
    )

    assert result.returncode == 0, result.stderr
    assert not grab_profile.exists()
    assert (shared_profile / "authenticated").read_text() == "keep"
    assert (shared_extensions / "extension.crx").read_text() == "keep"
