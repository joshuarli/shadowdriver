"""Required-resource preservation: conclusions over omitted browser bodies."""

from __future__ import annotations

import sqlite3
from pathlib import Path

from grab import required, status
from grab.required import OmissionOutcome, RequiredResourcesConclusion
from grab.seen import BodyOmissionRecord, CrawlRunProvenance, OmittedBodies, OmittedBodyRow, ResourceMeta, Seen


def row(url: str, asset_status: str | None, page_key: str = "https://example.com/") -> OmittedBodyRow:
    return OmittedBodyRow(
        page_key=page_key,
        url=url,
        resource_type="Stylesheet",
        reason="read_failed",
        detail="",
        asset_status=asset_status,
    )


def covering(rows: list[OmittedBodyRow], assessed: int = 1, visited: int = 1, truncated: int = 0) -> OmittedBodies:
    return OmittedBodies(rows, assessed, visited, truncated)


def test_no_omission_is_complete() -> None:
    summary = required.summarize(covering([]))

    assert summary.conclusion is RequiredResourcesConclusion.COMPLETE
    assert summary.omitted == 0


def test_an_omission_nothing_references_does_not_count_against_the_mirror() -> None:
    summary = required.summarize(covering([row("https://example.com/api", None)]))

    assert summary.conclusion is RequiredResourcesConclusion.COMPLETE
    assert (summary.omitted, summary.unreferenced) == (1, 1)
    assert required.assess_omission(row("https://example.com/api", None)).outcome is OmissionOutcome.UNREFERENCED


def test_published_after_omission_is_recovered_not_complete() -> None:
    summary = required.summarize(
        covering([row("https://example.com/a.css", "done"), row("https://example.com/api", None)])
    )

    assert summary.conclusion is RequiredResourcesConclusion.RECOVERED
    assert (summary.published, summary.missing, summary.unreferenced) == (1, 0, 1)


def test_any_referenced_omission_without_a_published_asset_is_incomplete() -> None:
    summary = required.summarize(
        covering(
            [row("https://example.com/a.css", "done")]
            + [row(f"https://example.com/{index}.png", status) for index, status in enumerate(["failed", "skipped", "seen"])]
        )
    )

    assert summary.conclusion is RequiredResourcesConclusion.INCOMPLETE
    assert summary.missing == 3
    assert summary.missing_samples == [f"https://example.com/{index}.png" for index in range(3)]


def test_the_summary_line_reports_coverage_gaps() -> None:
    summary = required.summarize(covering([row("https://example.com/a.css", "done")], assessed=2, visited=5, truncated=1))

    assert summary.pages_unassessed == 3
    assert summary.describe() == (
        "recovered — 1 omitted browser bodies: 1 published, 0 missing, 0 unreferenced; "
        "3 pages not assessed; 1 pages with truncated omission lists"
    )


def test_missing_samples_are_bounded() -> None:
    summary = required.summarize(
        covering([row(f"https://example.com/{index}.png", "failed") for index in range(required.MAX_SAMPLES + 4)])
    )

    assert summary.missing == required.MAX_SAMPLES + 4
    assert len(summary.missing_samples) == required.MAX_SAMPLES


def test_recording_a_page_again_replaces_its_earlier_omissions(tmp_path: Path) -> None:
    seen = Seen(0)
    seen.open(tmp_path / "state.db")
    seen.begin_run_with_provenance("crawl", CrawlRunProvenance.empty())
    page = "https://example.com/"
    assert seen.offer_page(page, page, 0, "", "seed")
    seen.mark_visited_meta(page, page, ResourceMeta(local_path="index.html", content_type="text/html"))
    css = BodyOmissionRecord(
        url="https://example.com/a.css",
        asset_key="https://example.com/a.css",
        resource_type="Stylesheet",
        reason="read_failed",
        detail="boom",
    )

    seen.record_body_capture(page, [css], 1, False)
    seen.mark_asset_done_meta(css.asset_key, ResourceMeta(local_path="a.css", content_type="text/css"))
    first = seen.omitted_bodies()
    assert [(item.url, item.asset_status) for item in first.rows] == [(css.url, "done")]
    assert (first.pages_assessed, first.pages_visited) == (1, 1)

    seen.record_body_capture(page, [], 0, False)
    second = seen.omitted_bodies()
    assert second.rows == []
    assert second.pages_assessed == 1, "a page with nothing omitted is still assessed"
    seen.save(tmp_path / "state.db")

    connection = sqlite3.connect(f"{(tmp_path / 'state.db').as_uri()}?mode=ro", uri=True)
    try:
        assert status.load_required_resources(connection) is not None
    finally:
        connection.close()
