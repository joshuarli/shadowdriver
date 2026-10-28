"""Port of the ``mod tests`` in ``src/explain.rs``.

The ported test drives the real writer (:mod:`grab.seen`) so the explanation is
built from rows grab itself would have written; the added tests cover the
printing, the empty-target path, and a state database that predates the
evidence tables.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from grab import seen
from grab.errors import ErrorKind
from grab.explain import (
    ExplainError,
    ManifestExplanation,
    canonical_key_for,
    display_or_dash,
    explain,
    load_attempts,
    nonempty_suffix,
    print_explain,
)
from grab.seen import (
    CaptureAttemptFinish,
    CaptureAttemptKind,
    CaptureAttemptOutcome,
    CaptureAttemptStart,
    CrawlRunProvenance,
    Seen,
)

KEY = "https://example.test/about"


def _seed_fixture(tmp_path: Path) -> Path:
    """The Rust test's mirror: one run, one failed attempt, one discovery."""
    root = tmp_path / "mirror"
    (root / "_grab").mkdir(parents=True)
    state_path = root / "_grab" / "state.db"

    seen = Seen(0)
    seen.open(state_path)
    seen.begin_run_with_provenance(
        "crawl",
        CrawlRunProvenance(
            package_version="fixture",
            config_hash="config",
            config_snapshot="cookies_configured=false",
            seed_origin="https://example.test",
        ),
    )
    seen.offer_page(KEY, KEY, 1, "https://example.test/", "html")
    attempt = seen.begin_capture_attempt(
        CaptureAttemptStart(
            kind=CaptureAttemptKind.PAGE,
            key=KEY,
            url=KEY,
            browser_session_id=None,
            capture_policy_hash="policy",
            site_policy_hash="site-policy",
            policy_contributors_json="[]",
        )
    )
    seen.finish_capture_attempt(
        attempt,
        CaptureAttemptFinish(
            outcome=CaptureAttemptOutcome.FAILED,
            final_url="",
            http_status=None,
            content_type="",
            content_length=None,
            content_hash="",
            failure_kind="page-render",
            failure_reason="fixture failure",
            readiness_termination="deadline",
            readiness_json="{}",
            stage_timings_json="[]",
            hook_results_json="[]",
            fingerprint_json="null",
            network_observations_truncated=False,
            classifier_id="fixture",
            classification_decision="failed",
        ),
    )
    seen.mark_failed_reason(KEY, KEY, ErrorKind.PAGE_RENDER, "fixture failure")
    seen.set_manifest_latest_attempt(CaptureAttemptKind.PAGE, KEY, attempt)
    connection = sqlite3.connect(state_path)
    try:
        connection.execute("UPDATE capture_manifest SET local_path='about/index.html' WHERE key=?1", (KEY,))
        connection.commit()
    finally:
        connection.close()
    seen.record_discovery("page", KEY, KEY, 1, "html", "https://example.test/", False, "duplicate")
    return root


# Port of `explain_joins_current_state_attempts_and_discovery_rollups` (src/explain.rs:366).
def test_explain_joins_current_state_attempts_and_discovery_rollups(tmp_path: Path) -> None:
    root = _seed_fixture(tmp_path)

    report = explain(root, KEY)
    assert report.canonical_key == KEY
    assert report.manifest is not None
    assert report.manifest.latest_attempt_id is not None
    assert len(report.attempts) == 1
    assert report.attempts[0].failure_kind == "page-render"
    assert len(report.discoveries) == 1
    assert report.discoveries[0].reason == "duplicate"

    local_path_report = explain(root, "about/index.html")
    assert local_path_report.canonical_key == KEY
    assert len(local_path_report.attempts) == 1


def test_explain_prints_the_joined_record(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    root = _seed_fixture(tmp_path)
    report = explain(root, KEY)
    assert report.manifest is not None

    print_explain(report)
    printed = capsys.readouterr().out
    lines = printed.splitlines()
    assert lines[0] == f"Explain: {KEY}"
    assert lines[1] == f"Canonical key: {KEY}"
    assert lines[2] == f"Current state: page failed (latest attempt {report.manifest.latest_attempt_id})"
    assert lines[3] == "Local path: about/index.html"
    assert lines[4] == "Current failure: page-render: fixture failure"
    assert "Final URL:" not in printed
    assert "  run 1 attempt 1: failed" in printed
    assert "    capture policy: policy" in printed
    assert "    site policy: site-policy" in printed
    assert "    readiness: deadline" in printed
    assert "    failure: page-render: fixture failure" in printed
    assert "    classification: failed (fixture)" in printed
    assert "Discovery decisions:" in printed
    assert "  page rejected (duplicate, 1 occurrence)" in printed
    assert "    from https://example.test/ via html" in printed
    # `latest_attempt_id` is recorded, so the report names it; the attempt
    # carries no browser session, so no generation is claimed.
    assert "browser generation" not in printed


def _raw_fixture(tmp_path: Path) -> Path:
    """A mirror with explicit timestamps, a browser generation, and detections."""
    root = tmp_path / "raw"
    grab_dir = root / "_grab"
    grab_dir.mkdir(parents=True)
    connection = sqlite3.connect(grab_dir / "state.db")
    seen.init_schema(connection)
    connection.execute(
        "INSERT INTO capture_manifest(kind, key, status, final_url, local_path, latest_attempt_id,"
        " failure_kind, failure_reason) VALUES('page', ?1, 'visited', 'https://ex.test/final',"
        " 'index.html', 1, '', '')",
        (KEY,),
    )
    connection.execute(
        "INSERT INTO browser_sessions(id, run_id, generation, product)"
        " VALUES(1, 1, 3, 'Chrome/141')"
    )
    connection.execute(
        "INSERT INTO capture_attempts(id, run_id, kind, key, attempt_index, outcome, browser_session_id,"
        " capture_policy_hash, site_policy_hash, policy_contributors_json, started_at, finished_at,"
        " readiness_termination, classifier_id, classification_decision)"
        " VALUES(1, 1, 'page', ?1, 1, 'success', 1, 'capture-policy', 'site-policy',"
        " '[{\"id\":\"shopify\"}]', '2024-01-01T00:00:00.000Z', '2024-01-01T00:00:01.000Z',"
        " 'stable', 'classifier', 'accepted')",
        (KEY,),
    )
    for platform, detector, evidence, recaptured in (
        ("shopify", "meta-generator", "substack.com", 0),
        ("woocommerce", "script-src", "cdn.example", 1),
    ):
        connection.execute(
            "INSERT INTO platform_detections(run_id, page_key, host, platform, detector_id, evidence,"
            " seed_recaptured) VALUES(1, ?1, 'example.test', ?2, ?3, ?4, ?5)",
            (KEY, platform, detector, evidence, recaptured),
        )
    connection.commit()
    connection.close()
    return root


def test_explain_prints_final_url_policy_contributors_and_detections(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    root = _raw_fixture(tmp_path)
    report = explain(root, KEY)
    assert report.manifest is not None
    assert report.manifest.kind == "page"

    print_explain(report)
    assert capsys.readouterr().out.splitlines() == [
        f"Explain: {KEY}",
        f"Canonical key: {KEY}",
        "Current state: page visited (latest attempt 1)",
        "Final URL: https://ex.test/final",
        "Local path: index.html",
        "Attempts:",
        "  run 1 attempt 1: success, browser generation 3",
        "    started: 2024-01-01T00:00:00.000Z",
        "    finished: 2024-01-01T00:00:01.000Z",
        "    capture policy: capture-policy",
        "    site policy: site-policy",
        '    policy contributors: [{"id":"shopify"}]',
        "    readiness: stable",
        "    classification: accepted (classifier)",
        "Discovery decisions: none recorded",
        "Platform detection:",
        "  shopify via meta-generator (substack.com)",
        "  woocommerce via script-src (cdn.example); seed recaptured",
    ]


def test_explain_reports_an_unknown_target(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    root = _raw_fixture(tmp_path)
    report = explain(root, "https://ex.test/never-crawled")
    assert report.manifest is None
    assert report.attempts == []
    assert report.discoveries == []
    assert report.platform_detections == []

    print_explain(report)
    assert capsys.readouterr().out.splitlines() == [
        "Explain: https://ex.test/never-crawled",
        "Canonical key: https://ex.test/never-crawled",
        "Current state: no manifest row",
        "Attempts: none",
        "Discovery decisions: none recorded",
    ]


def test_explain_reports_a_missing_state_db(tmp_path: Path) -> None:
    root = tmp_path / "empty"
    root.mkdir()
    with pytest.raises(ExplainError) as caught:
        explain(root, KEY)
    assert "no state.db found at" in str(caught.value)
    # Reporting, not creating: the lookup must not leave a database behind.
    assert not (root / "_grab" / "state.db").exists()


def test_load_attempts_reports_a_database_without_the_evidence_tables(tmp_path: Path) -> None:
    path = tmp_path / "bare.db"
    connection = sqlite3.connect(path)
    connection.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
    connection.commit()
    with pytest.raises(ExplainError, match="query attempts"):
        load_attempts(connection, KEY)
    connection.close()


def test_discoveries_sort_rejections_before_acceptances(tmp_path: Path) -> None:
    root = _seed_fixture(tmp_path)
    state_path = root / "_grab" / "state.db"
    connection = sqlite3.connect(state_path)
    try:
        connection.execute(
            "INSERT INTO discovery_events(run_id, kind, raw_url, canonical_key, source_url,"
            " discovery_source, accepted, reason, occurrences)"
            " VALUES(1, 'page', ?1, ?1, 'https://example.test/', 'html', 1, 'linked', 3)",
            (KEY,),
        )
        connection.commit()
    finally:
        connection.close()

    discoveries = explain(root, KEY).discoveries
    assert [(entry.accepted, entry.reason) for entry in discoveries] == [
        (False, "duplicate"),
        (True, "linked"),
    ]
    assert discoveries[1].occurrences == 3


def test_manifest_canonical_key_prefers_the_matched_row(tmp_path: Path) -> None:
    """A local-path lookup explains the row's own key, not the argument."""
    root = _raw_fixture(tmp_path)
    report = explain(root, "index.html")
    assert report.target == "index.html"
    assert report.canonical_key == KEY


def test_canonical_key_for_falls_back_to_the_raw_target() -> None:
    assert canonical_key_for(KEY) == KEY
    assert canonical_key_for("not a url") == "not a url"


def test_small_formatting_helpers() -> None:
    assert nonempty_suffix("") == ""
    assert nonempty_suffix("boom") == ": boom"
    assert display_or_dash("") == "-"
    assert display_or_dash("html") == "html"


def test_manifest_explanation_defaults_read_as_not_recorded() -> None:
    entry = ManifestExplanation(
        kind="page",
        status="visited",
        final_url="",
        local_path="",
        latest_attempt_id=None,
        failure_kind="",
        failure_reason="",
    )
    assert entry.failure_kind == ""
    assert entry.latest_attempt_id is None
