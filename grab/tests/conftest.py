"""Shared test fixtures.

Two things live here that the rest of the suite should not reinvent:

* a deterministic local fixture site, so tests never depend on a public
  website;
* a way to run the real CLI as a subprocess, which is how the browser-marked
  contracts are driven — in-process invocation would share the event loop and
  the module state with the test that is asserting on the result.

The default `pytest` selection excludes the `browser`, `network`, and `stress`
markers (see pyproject.toml), mirroring the Rust suite's `--ignored` set.
"""

from __future__ import annotations

import asyncio
import os
import subprocess
import sys
from collections.abc import Callable, Iterator
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent
FIXTURES = REPO_ROOT / "tests" / "fixtures"


def pytest_asyncio_loop_factories(
    config: pytest.Config, item: pytest.Item
) -> dict[str, Callable[[], asyncio.AbstractEventLoop]] | None:
    """Run pytest-asyncio tests on uvloop without its deprecated policy API."""
    try:
        import uvloop
    except ImportError:
        return None
    return {"uvloop": uvloop.new_event_loop}


# `tools/` holds the migration tooling, including the fixture server. Tests
# import from it rather than duplicating a second server.
_TOOLS = REPO_ROOT / "tools"
if str(_TOOLS) not in sys.path:
    sys.path.insert(0, str(_TOOLS))

#: ``GRAB_HOME`` as this session inherited it, before any test set its own.
#: :func:`run_grab` needs the distinction: a value a test chose is the point of
#: the test, an inherited one is an accident of the developer's shell.
_AMBIENT_GRAB_HOME = os.environ.get("GRAB_HOME")

from fixture_site import FixtureSite, serve_fixture  # noqa: E402


@pytest.fixture
def fixtures_dir() -> Path:
    return FIXTURES


@pytest.fixture
def rendering_site() -> Iterator[FixtureSite]:
    """The JavaScript-rendering fixture, served on loopback."""
    with serve_fixture(FIXTURES / "rendering") as site:
        yield site


@pytest.fixture
def capture_resources_site() -> Iterator[FixtureSite]:
    """The resource/lazy-loading fixture, served on loopback."""
    with serve_fixture(FIXTURES / "capture-resources") as site:
        yield site


class GrabResult:
    """Outcome of one CLI invocation."""

    def __init__(self, process: subprocess.CompletedProcess[str]) -> None:
        self.returncode = process.returncode
        self.stdout = process.stdout
        self.stderr = process.stderr

    def __repr__(self) -> str:
        return f"GrabResult(returncode={self.returncode})"


@pytest.fixture
def run_grab(tmp_path: Path) -> object:
    """Factory fixture: run the CLI as a subprocess and capture its output.

    Invokes the installed package with the test process's own interpreter
    (``python -m grab``) rather than importing grab in-process, so the CLI is
    exercised across a real process boundary. The console entry point itself is
    covered by ``test_cli_subcommands.py``.
    """

    def _run(*args: str, cwd: Path | None = None, timeout: float = 300.0) -> GrabResult:
        command = [sys.executable, "-m", "grab", *args]
        env = dict(os.environ)
        # Point every mirror at the test's temp directory, unless the test
        # pointed it somewhere itself: a batch crawl asserts the caller-chosen
        # home it set with `monkeypatch.setenv`. A GRAB_HOME inherited from the
        # developer's shell is replaced rather than honoured.
        if env.get("GRAB_HOME") in (None, _AMBIENT_GRAB_HOME):
            env["GRAB_HOME"] = str(tmp_path / "home")
        process = subprocess.run(
            command,
            cwd=str(cwd or REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=timeout,
            env=env,
            check=False,
        )
        return GrabResult(process)

    return _run
