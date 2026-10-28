"""CLI subcommand contracts that need no browser.

`grab check` is deliberately filesystem-only — it rescans saved HTML and CSS
without touching Chromium or crawl state — so a hand-built mirror is a
legitimate fixture and these tests stay in the default suite. It checks visual
references by default; `--all-references` restores the broader metadata and
navigation audit. The crawl-driven subcommands (`status`, `diff`, `explain`,
`verify`) get their coverage from the browser contracts and their own module
tests.

Exit codes are part of the contract: `check` fails on broken local references
by default, and remote dependencies only fail under `--include-remote-links`.
"""

from __future__ import annotations

from pathlib import Path

import pytest


def build_mirror(root: Path, *, broken: bool = False, remote: bool = False) -> Path:
    """A minimal but valid mirror: one page, one asset, one stylesheet."""
    mirror = root / "example.com"
    assets = mirror / "_grab" / "example.com"
    assets.mkdir(parents=True)

    (assets / "base.css").write_text("body { color: #111; }\n")
    (assets / "logo.svg").write_text(
        '<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8"/></svg>\n'
    )

    link_markup = ""
    if broken:
        link_markup = '<img src="_grab/example.com/missing.png" alt="gone">'
    if remote:
        link_markup += '<img src="https://cdn.example.net/tracker.png" alt="remote">'
        link_markup += '<a href="https://elsewhere.example/page">outbound</a>'

    (mirror / "index.html").write_text(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">"
        '<title>Fixture</title>'
        '<link rel="stylesheet" href="_grab/example.com/base.css">'
        "</head><body><h1>Fixture</h1>"
        '<img src="_grab/example.com/logo.svg" alt="logo">'
        f"{link_markup}"
        "</body></html>"
    )
    return mirror


def test_check_accepts_a_clean_mirror(tmp_path: Path, run_grab) -> None:
    mirror = build_mirror(tmp_path)

    result = run_grab("check", str(mirror))

    assert result.returncode == 0, result.stdout + result.stderr


def test_check_fails_on_a_broken_local_reference(tmp_path: Path, run_grab) -> None:
    mirror = build_mirror(tmp_path, broken=True)

    result = run_grab("check", str(mirror))

    assert result.returncode == 1
    # The default summary reports counts; the URLs appear under --verbose.
    assert "1 broken local reference" in result.stdout


def test_check_ignores_remote_references_by_default(tmp_path: Path, run_grab) -> None:
    mirror = build_mirror(tmp_path, remote=True)

    result = run_grab("check", str(mirror))

    assert result.returncode == 0, result.stdout + result.stderr


def test_check_reports_remote_references_when_asked(tmp_path: Path, run_grab) -> None:
    mirror = build_mirror(tmp_path, remote=True)

    result = run_grab("check", "--include-remote-links", str(mirror))

    assert result.returncode == 1
    output = result.stdout
    # Visual remote resources are counted; non-visual navigation is ignored by
    # the default visual audit.
    assert "1 remote resource dependency" in output
    assert "0 remote navigation links" in output


def test_check_verbose_lists_findings(tmp_path: Path, run_grab) -> None:
    mirror = build_mirror(tmp_path, broken=True)

    quiet = run_grab("check", str(mirror))
    verbose = run_grab("check", "--verbose", str(mirror))

    assert quiet.returncode == verbose.returncode == 1
    # Verbose names each finding; the default run only counts them.
    assert "missing.png" not in quiet.stdout
    assert "missing.png" in verbose.stdout


def test_status_requires_a_state_database(tmp_path: Path, run_grab) -> None:
    mirror = build_mirror(tmp_path)

    result = run_grab("status", str(mirror))

    # No crawl state was ever written, so this must fail loudly rather than
    # invent a summary.
    assert result.returncode == 1
    assert result.stderr.strip()


def test_help_lists_the_subcommands(run_grab) -> None:
    result = run_grab("--help")

    assert result.returncode == 0
    for subcommand in ("diff", "status", "check", "explain", "verify"):
        assert subcommand in result.stdout


@pytest.mark.parametrize("subcommand", ["diff", "check", "status", "explain", "verify"])
def test_subcommands_reject_missing_arguments(subcommand: str, run_grab) -> None:
    result = run_grab(subcommand)

    assert result.returncode == 1
    assert "grab" in result.stderr


def test_stress_compare_is_the_benchmark_replacement(tmp_path: Path) -> None:
    """The stress benchmark compares both implementations on the same fixture.

    ``chromium_stress_baseline`` is a one-sample external-process benchmark in
    the Rust suite. ``tools/stress_compare.py`` runs both implementations over
    one fixture and reports wall clock and peak RSS. This test ensures a
    comparison that did not happen fails rather than reporting a pass.
    """
    import shutil
    import subprocess
    import sys

    tools = Path(__file__).resolve().parent.parent / "tools" / "stress_compare.py"
    assert tools.is_file()

    # Neither command crawls anything, so there are no pages to compare. The
    # tool must say so and exit nonzero rather than printing a budget verdict.
    # `true` lives in /bin on Alpine and /usr/bin elsewhere.
    true = shutil.which("true")
    assert true is not None
    result = subprocess.run(
        [
            sys.executable,
            str(tools),
            "--fixture",
            str(Path(__file__).resolve().parent / "fixtures" / "rendering"),
            "--rust-bin",
            true,
            "--python-command",
            true,
            "--workdir",
            str(tmp_path / "stress"),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    assert result.returncode == 1, result.stdout + result.stderr
    assert "CANNOT COMPARE" in result.stdout
