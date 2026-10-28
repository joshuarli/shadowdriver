"""Behaviour of the run counters, ported from ``stats::tests``."""

from __future__ import annotations

from grab.errors import ErrorKind
from grab.stats import MAX_RECORDED_FAILURES, Failure, Stats


def test_record_page_counts_paths_once_per_key_and_links_separately() -> None:
    stats = Stats()

    stats.record_page("a.html", deduped=False)
    stats.record_page("b.html", deduped=False)
    stats.record_page("a.html", deduped=False)

    snapshot = stats.snapshot()
    assert snapshot.pages == 3
    assert snapshot.page_paths == 2
    assert snapshot.pages_linked == 0

    stats.record_page("a.html", deduped=True)
    snapshot = stats.snapshot()
    assert snapshot.pages == 4
    assert snapshot.page_paths == 2
    assert snapshot.pages_linked == 1


def test_counter_families_are_independent() -> None:
    stats = Stats()

    stats.record_asset()
    stats.record_asset()
    stats.record_asset_skipped()
    stats.record_page_error()
    stats.record_asset_error()
    stats.record_asset_error()
    stats.record_asset_error()
    stats.record_skipped()

    snapshot = stats.snapshot()
    assert snapshot.assets == 2
    assert snapshot.asset_skipped == 1
    assert snapshot.page_errors == 1
    assert snapshot.asset_errors == 3
    assert snapshot.skipped == 1
    assert snapshot.pages == 0


def test_snapshot_is_a_copy() -> None:
    stats = Stats()
    stats.record_page("a.html", deduped=False)

    snapshot = stats.snapshot()
    stats.record_page("b.html", deduped=False)

    assert snapshot.pages == 1
    assert stats.snapshot().pages == 2


def test_recorded_failures_are_bounded_and_ordered() -> None:
    stats = Stats()
    for index in range(MAX_RECORDED_FAILURES + 25):
        stats.record_failure(
            Failure(
                kind=ErrorKind.PAGE_RENDER,
                url=f"https://example.com/{index}",
                referer="https://example.com/",
                reason="boom",
            )
        )

    failures = stats.recorded_failures()
    assert len(failures) == MAX_RECORDED_FAILURES
    assert failures[0].url == "https://example.com/0"


def test_recorded_failures_returns_a_copy() -> None:
    stats = Stats()
    stats.record_failure(Failure(kind=ErrorKind.TIMEOUT, url="u", referer="r", reason="x"))

    failures = stats.recorded_failures()
    failures.clear()

    assert len(stats.recorded_failures()) == 1
