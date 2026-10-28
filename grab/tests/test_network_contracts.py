"""Contracts that need outbound network access and a real Chromium.

These are the `#[ignore]`d Rust contract tests that reach a public site. They
are marked ``network`` **and** ``browser`` so they are excluded from the default
`make test` run twice over, exactly as `cargo test` skips them by default.

They are the only tests in the suite permitted to touch the internet; everything
else uses the loopback fixture server.
"""

from __future__ import annotations

from pathlib import Path

import pytest

pytestmark = [pytest.mark.network, pytest.mark.browser]

# The fixture site named by the Rust contracts. A public ad-blocking test page
# whose rendered DOM carries one `data-status` marker per probe.
ADBLOCK_TESTER = "adblock-tester.com"


def crawl_adblock_tester(run_grab, tmp_path: Path, *, ublock: bool) -> str:
    """Port of ``integration.rs::run_grab``."""
    args = ["--out", str(tmp_path / "mirrors"), "--force", "--single"]
    if not ublock:
        args.append("--no-ublock")
    args.append(ADBLOCK_TESTER)

    result = run_grab(*args, timeout=300.0)
    assert result.returncode == 0, f"grab failed\nstdout:\n{result.stdout}\nstderr:\n{result.stderr}"

    index = tmp_path / "mirrors" / ADBLOCK_TESTER / "index.html"
    assert index.is_file(), f"expected a captured index at {index}"
    return index.read_text()


def test_adblock_tester_completes_with_ublock(run_grab, tmp_path: Path) -> None:
    """Port of ``chromium_adblock_tester_completes_with_ublock``.

    Ignored in Rust as "requires Chromium, uBlock Origin, and network access".
    """
    html = crawl_adblock_tester(run_grab, tmp_path, ublock=True)

    assert "AdBlock Tester" in html, "captured page is not the adblock tester"
    assert html.count('data-status="blocked"') >= 10, "uBlock result markers are missing"
    assert 'data-status="unblocked"' not in html, "captured page contains unblocked results"
    assert 'data-status="likelyUnblocked"' not in html, "captured page contains likely-unblocked results"
    assert 'data-status="likelyBlocked"' in html, "the likely-blocked result is missing"


def test_adblock_tester_without_ublock_shows_unblocked_results(run_grab, tmp_path: Path) -> None:
    """Port of ``chromium_adblock_tester_without_ublock_shows_unblocked_results``."""
    html = crawl_adblock_tester(run_grab, tmp_path, ublock=False)

    assert 'data-status="unblocked"' in html or 'data-status="likelyUnblocked"' in html, (
        "disabling uBlock did not produce an unblocked result"
    )
