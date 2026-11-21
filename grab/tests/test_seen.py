"""Tests for :mod:`grab.seen`, ported from the ``mod tests`` block of ``src/seen.rs``.

Each test below carries its Rust name; where the Rust test used a process-global
temp file (``tmp_path(name)``) this port uses pytest's ``tmp_path`` fixture.
Added tests at the bottom cover port behavior the Rust suite exercised only
indirectly.
"""

from __future__ import annotations

import hashlib
import sqlite3
import threading
from pathlib import Path
from typing import Any

import pytest

from grab.seen import (
    SCHEMA_VERSION,
    AssetResumeEntry,
    BrowserSessionProvenance,
    CaptureAttemptFinish,
    CaptureAttemptKind,
    CaptureAttemptOutcome,
    CaptureAttemptStart,
    CrawlRunProvenance,
    ErrorKind,
    PageOffer,
    PageResumeEntry,
    Progress,
    ResourceMeta,
    Seen,
    SeenError,
    VerificationFailureKind,
    VerificationPageStatus,
    bounded_evidence_text,
    init_schema,
    readiness_evidence_json,
)

# ---------------------------------------------------------------------------
# Fixtures and helpers.
# ---------------------------------------------------------------------------


@pytest.fixture
def seen() -> Seen:
    """An in-memory handle, matching ``Seen::new(0)`` in the Rust tests."""
    return Seen(0)


def query(handle: Seen, sql: str, params: tuple = ()) -> list[tuple[Any, ...]]:
    """Reach through the handle to assert on stored rows."""
    return handle._db.execute(sql, params).fetchall()


def scalar(handle: Seen, sql: str, params: tuple = ()) -> Any:
    """The SQL decides the value's type; callers compare against literals."""
    rows = query(handle, sql, params)
    assert rows, f"expected one row from {sql!r}"
    return rows[0][0]


def browser_provenance(generation: int = 1) -> BrowserSessionProvenance:
    """A ``BrowserSessionProvenance`` shaped exactly like shadowdriver's."""
    return {
        "generation": generation,
        "product": "Chrome/152.0.0.0",
        "revision": "r123",
        "protocol_version": "1.3",
        "user_agent": "test-agent",
        "js_version": "12.3",
        "headless": True,
        "viewport_width": 1280,
        "viewport_height": 720,
        "locale": "en-US",
        "timezone": "America/Los_Angeles",
        "launch_policy_hash": "launch",
        "capture_build_hash": "capture",
        "extensions": [
            {"manifest_version": 3, "name": "Fixture extension", "version": "1.0.0", "content_hash": "extension-content"}
        ],
        "observed_extension_ids": ["abcdef"],
        "capture_components": [{"name": "fixture-component", "content_hash": "component-content"}],
    }


def attempt_start(kind: CaptureAttemptKind, key: str, url: str) -> CaptureAttemptStart:
    return CaptureAttemptStart(
        kind=kind,
        key=key,
        url=url,
        browser_session_id=None,
        capture_policy_hash="policy-a",
        site_policy_hash="site-a",
        policy_contributors_json="[]",
    )


# ---------------------------------------------------------------------------
# Ported from src/seen.rs `mod tests` (line numbers are the Rust functions).
# ---------------------------------------------------------------------------


def test_offer_dedups(seen: Seen) -> None:
    assert seen.offer("a")
    assert not seen.offer("a")
    assert seen.offer("b")


def test_mark_visited(seen: Seen) -> None:
    seen.offer("a")
    seen.mark_visited("a")
    assert seen.is_visited("a")
    assert seen.visited_count() == 1


def test_not_found_is_visited(seen: Seen) -> None:
    seen.mark_not_found("a", "https://ex.com/a")
    assert seen.is_visited("a")
    assert not seen.offer("a")


def test_mark_failed_clears_on_visited(seen: Seen) -> None:
    seen.offer("a")
    seen.mark_failed("a", "https://ex.com/a")
    assert len(seen.failed_entries()) == 1
    seen.offer("a")
    seen.mark_visited("a")
    assert len(seen.failed_entries()) == 0


def test_failed_not_reoffered_same_run(seen: Seen) -> None:
    seen.offer("a")
    seen.mark_failed("a", "https://ex.com/a")
    assert not seen.offer("a")


def test_failed_reoffered_after_entries_cleared(seen: Seen) -> None:
    seen.offer("a")
    seen.mark_failed("a", "https://ex.com/a")
    assert seen.failed_entries() == [("a", "https://ex.com/a")]
    assert seen.offer("a")


def test_done_asset_is_not_offered_again(seen: Seen) -> None:
    assert seen.offer_asset("https://ex.com/a.png", "https://ex.com/")
    seen.mark_asset_done("https://ex.com/a.png")
    assert not seen.offer_asset("https://ex.com/a.png", "https://ex.com/again")


def test_a_state_db_that_is_not_a_database_is_recreated(tmp_path: Path) -> None:
    """An unreadable header is state with no version, not an error to report.

    Reading the version is the Rust's ``.unwrap_or(0)``; the 0 that comes back
    from a damaged file takes the recreate arm. Letting the driver's error
    escape left the handle bound to its in-memory database, so the crawl
    persisted nothing and the damaged file wedged every later run.
    """
    path = tmp_path / "_grab" / "state.db"
    path.parent.mkdir(parents=True)
    path.write_bytes(b"not a database at all" * 40)

    handle = Seen(0)
    loaded = handle.open(path)

    assert loaded.state_found, "the damaged file was found, then replaced"
    assert scalar(handle, "PRAGMA user_version") == SCHEMA_VERSION
    assert scalar(handle, "SELECT COUNT(*) FROM sqlite_master") > 0

    resumed = Seen(0)
    resumed.open(path)
    assert resumed.is_visited("k1") is False, "the replacement is a usable database"


def test_save_load_round_trip(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "roundtrip.db"
    seen.open(path)

    seen.offer("k1")
    seen.mark_visited("k1")
    seen.offer("k2")
    seen.mark_failed("k2", "https://ex.com/fail")
    seen.offer("k3")
    seen.mark_not_found("k4", "https://ex.com/nf")
    seen.offer_asset("https://ex.com/a.png", "https://ex.com/")
    seen.offer_asset("https://ex.com/b.png", "https://ex.com/")
    seen.mark_asset_done("https://ex.com/b.png")
    seen.offer_asset("https://ex.com/c.png", "https://ex.com/")
    seen.mark_asset_failed("https://ex.com/c.png", "https://ex.com/")
    seen.save(path)

    resumed = Seen(0)
    loaded = resumed.open(path)
    assert loaded.state_found
    assert resumed.is_visited("k1")
    assert loaded.visited_count == 1
    assert loaded.unseen == [PageResumeEntry(url="k3", depth=0, referer="")]
    assert resumed.is_visited("k4")
    # k2 is failed -- the caller must drain failed_entries before re-offering.
    failed = dict(resumed.failed_entries())
    assert failed.get("k2") == "https://ex.com/fail"
    assert resumed.offer("k2")
    assert not resumed.offer("k3")

    assert loaded.assets_unseen == [AssetResumeEntry(url="https://ex.com/a.png", referer="https://ex.com/")]
    assert not resumed.offer_asset("https://ex.com/a.png", "https://ex.com/")
    assert not resumed.offer_asset("https://ex.com/b.png", "https://ex.com/")
    assert dict(resumed.asset_failed_entries()).get("https://ex.com/c.png") == "https://ex.com/"
    assert resumed.offer_asset("https://ex.com/c.png", "https://ex.com/")
    assert resumed.failed_entries() == []
    assert resumed.asset_failed_entries() == []


def test_visited_count_only_counts_visited(seen: Seen) -> None:
    seen.offer("a")
    seen.mark_visited("a")
    seen.mark_failed("b", "https://ex.com/b")
    seen.mark_not_found("c", "https://ex.com/c")
    seen.offer("d")  # offered but not yet visited
    assert seen.visited_count() == 1


def test_visited_blocks_reoffer(seen: Seen) -> None:
    seen.offer("a")
    seen.mark_visited("a")
    assert seen.is_visited("a")
    assert not seen.offer("a")


def test_asset_round_trip_through_file(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "asset-roundtrip.db"
    seen.open(path)
    seen.offer_asset("https://ex.com/a.css", "https://ex.com/")
    seen.mark_asset_done("https://ex.com/a.css")
    seen.offer_asset("https://ex.com/b.js", "https://ex.com/")
    seen.mark_asset_failed("https://ex.com/b.js", "https://ex.com/")
    seen.save(path)

    resumed = Seen(0)
    loaded = resumed.open(path)
    assert loaded.state_found
    # a.css was done -- it must not be re-offerable.
    assert not resumed.offer_asset("https://ex.com/a.css", "https://ex.com/again")
    # b.js was failed -- offerable after draining.
    failed = resumed.asset_failed_entries()
    assert len(failed) == 1
    assert failed[0][0] == "https://ex.com/b.js"
    assert resumed.offer_asset("https://ex.com/b.js", "https://ex.com/")


def test_finalized_asset_path_persists_for_update_and_resume_reuse(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "finalized-asset.db"
    seen.open(path)
    key = "https://ex.com/photo.jpg"
    seen.offer_asset_url(key, key, "https://ex.com/", "html")
    seen.mark_asset_done_meta(
        key,
        ResourceMeta(
            local_path="_grab/ex.com/photo.jpg",
            content_type="image/jpeg",
            content_length=100,
            content_hash="source",
        ),
    )
    seen.mark_asset_finalized(
        key,
        ResourceMeta(
            local_path="_grab/ex.com/photo.webp",
            content_type="image/webp",
            content_length=50,
            content_hash="webp",
        ),
    )
    assert seen.asset_local_path(key) == "_grab/ex.com/photo.webp"
    seen.save(path)

    resumed = Seen(0)
    resumed.open(path)
    assert resumed.asset_local_path(key) == "_grab/ex.com/photo.webp"
    assert any(
        resource.key == key
        and resource.local_path == "_grab/ex.com/photo.webp"
        and resource.content_type == "image/webp"
        for resource in resumed.completed_resources()
    )


def test_metadata_persisted(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "metadata.db"
    seen.open(path)
    seen.offer_page("https://ex.com/page", "https://ex.com/page", 2, "https://ex.com/", "html")
    seen.mark_visited_meta(
        "https://ex.com/page",
        "https://ex.com/page",
        ResourceMeta(
            local_path="page/index.html",
            content_type="text/html",
            content_length=123,
            content_hash="pagehash",
            etag='"abc"',
            last_modified="Sun, 21 Jun 2026 00:00:00 GMT",
        ),
    )
    seen.record_readiness(
        "https://ex.com/page",
        {
            "termination": "stable",
            "termination_reason": "stable",
            "stylesheet_count": 2,
            "stylesheet_order": ["/base.css", "/page.css"],
            "stylesheet_details": [
                {
                    "url": "/base.css",
                    "media": "all",
                    "disabled": False,
                    "readable": True,
                    "rule_count": 3,
                    "order": 0,
                }
            ],
        },
    )
    seen.offer_asset("https://ex.com/img", "https://ex.com/page")
    seen.mark_asset_done_meta(
        "https://ex.com/img",
        ResourceMeta(
            local_path="_grab/ex.com/img",
            content_type="image/png",
            content_length=456,
            content_hash="assethash",
        ),
    )
    seen.save(path)

    conn = sqlite3.connect(path)
    assert conn.execute(
        "SELECT local_path, content_type, content_length, etag FROM pages WHERE key=?1",
        ("https://ex.com/page",),
    ).fetchone() == ("page/index.html", "text/html", 123, '"abc"')
    assert conn.execute(
        "SELECT local_path, content_type, content_length FROM assets WHERE key=?1",
        ("https://ex.com/img",),
    ).fetchone() == ("_grab/ex.com/img", "image/png", 456)

    manifest = conn.execute(
        "SELECT status, local_path, content_hash, depth, referer, discovery_source, fetched_at,"
        " readiness_termination, readiness_json FROM capture_manifest WHERE kind='page' AND key=?1",
        ("https://ex.com/page",),
    ).fetchone()
    assert manifest[6]
    assert manifest[7] == "stable"
    assert '"termination_reason":"stable"' in manifest[8]
    assert "/base.css" in manifest[8]
    assert "stylesheet_details" in manifest[8]
    assert '"rule_count":3' in manifest[8]
    assert manifest[:6] == (
        "visited",
        "page/index.html",
        "pagehash",
        2,
        "https://ex.com/",
        "html",
    )

    assert conn.execute(
        "SELECT status, local_path, content_hash, referer FROM capture_manifest WHERE kind='asset' AND key=?1",
        ("https://ex.com/img",),
    ).fetchone() == ("done", "_grab/ex.com/img", "assethash", "https://ex.com/page")
    conn.close()


def test_prepare_update_requeues_html_only(seen: Seen) -> None:
    seen.offer_page("https://ex.com/", "https://ex.com/", 0, "", "seed")
    seen.mark_visited_meta(
        "https://ex.com/",
        "https://ex.com/",
        ResourceMeta(
            local_path="index.html",
            content_type="text/html",
            content_length=10,
            content_hash="hash",
        ),
    )
    seen.set_link_set_hash("https://ex.com/", "links")
    seen.offer_page("https://ex.com/file.pdf", "https://ex.com/file.pdf", 1, "https://ex.com/", "html")
    seen.mark_visited_meta(
        "https://ex.com/file.pdf",
        "https://ex.com/file.pdf",
        ResourceMeta(
            local_path="_grab/file.pdf",
            content_type="application/pdf",
            content_length=10,
            content_hash="pdf",
        ),
    )

    entries = seen.prepare_update()
    assert len(entries) == 1
    assert entries[0].url == "https://ex.com/"
    assert not seen.is_visited("https://ex.com/")
    assert seen.is_visited("https://ex.com/file.pdf")


def test_concurrent_offer_exactly_once() -> None:
    threads = 8
    keys = 100
    seen = Seen(0)
    accepted = [0] * keys
    accepted_lock = threading.Lock()

    def worker() -> None:
        for index in range(keys):
            key = f"https://example.com/page{index}"
            if seen.offer(key):
                with accepted_lock:
                    accepted[index] += 1

    handles = [threading.Thread(target=worker) for _ in range(threads)]
    for handle in handles:
        handle.start()
    for handle in handles:
        handle.join()
    for index in range(keys):
        assert accepted[index] == 1, f"key page{index} accepted {accepted[index]} times (want 1)"


def test_concurrent_visited_not_reoffered() -> None:
    keys = 50
    seen = Seen(0)
    for index in range(keys // 2):
        key = f"https://example.com/page{index}"
        assert seen.offer(key)
        seen.mark_visited(key)

    reoffers = [0]
    reoffers_lock = threading.Lock()

    def reoffer_worker() -> None:
        for index in range(keys // 2):
            if seen.offer(f"https://example.com/page{index}"):
                with reoffers_lock:
                    reoffers[0] += 1

    def offer_and_visit_worker() -> None:
        for index in range(keys // 2, keys):
            key = f"https://example.com/page{index}"
            seen.offer(key)
            seen.mark_visited(key)

    first = threading.Thread(target=reoffer_worker)
    second = threading.Thread(target=offer_and_visit_worker)
    first.start()
    second.start()
    first.join()
    second.join()

    assert reoffers[0] == 0, "visited keys must not be re-offered"
    assert seen.visited_count() == keys


def test_open_missing_is_ok(seen: Seen, tmp_path: Path) -> None:
    loaded = seen.open(tmp_path / "nonexistent.db")
    assert not loaded.state_found
    assert loaded.visited_count == 0
    assert loaded.unseen == []


def test_crawl_run_history(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "crawl-runs.db"
    seen = Seen(5)
    seen.open(path)
    seen.begin_run("crawl")
    seen.finish_run(Progress(pages=3, assets=4, page_errors=1, asset_errors=2, skipped=1))

    conn = sqlite3.connect(path)
    assert conn.execute(
        "SELECT status, pages, assets, page_errors, asset_errors, skipped FROM crawl_runs"
    ).fetchone() == ("completed", 3, 4, 1, 2, 1)
    conn.close()


def test_fresh_schema_has_provenance_policy_and_verification_surfaces(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "schema-current-fresh.db"
    seen.open(path)
    conn = sqlite3.connect(path)
    assert conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION

    for table in (
        "crawl_runs",
        "browser_sessions",
        "browser_extensions",
        "browser_observed_extension_ids",
        "browser_capture_components",
        "capture_attempts",
        "discovery_events",
        "platform_detections",
        "verification_runs",
        "verification_pages",
        "body_capture_pages",
        "body_omissions",
    ):
        found = conn.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", (table,)).fetchone()
        assert found is not None, f"missing {table}"

    for table, column in (
        ("crawl_runs", "package_version"),
        ("crawl_runs", "config_hash"),
        ("crawl_runs", "config_snapshot"),
        ("crawl_runs", "seed_origin"),
        ("capture_manifest", "latest_attempt_id"),
        ("capture_attempts", "network_observations_truncated"),
        ("capture_attempts", "site_policy_hash"),
        ("capture_attempts", "policy_contributors_json"),
        ("capture_attempts", "classifier_id"),
        ("capture_attempts", "classification_decision"),
        ("browser_extensions", "content_hash"),
        ("discovery_events", "occurrences"),
        ("platform_detections", "seed_recaptured"),
        ("verification_pages", "failure_reason"),
    ):
        names = {row[1] for row in conn.execute(f"PRAGMA table_info({table})")}
        assert column in names, f"missing {table}.{column}"
    conn.close()


def test_browser_sessions_deduplicate_one_generation_per_run(seen: Seen) -> None:
    seen.begin_run("crawl")
    browser = browser_provenance()
    first = seen.record_browser_session(browser)
    assert seen.record_browser_session(browser) == first
    replacement = browser_provenance(generation=2)
    second = seen.record_browser_session(replacement)
    assert first != second

    assert scalar(seen, "SELECT COUNT(*) FROM browser_sessions") == 2
    assert query(
        seen, "SELECT manifest_version, content_hash FROM browser_extensions WHERE browser_session_id=?1", (first,)
    ) == [(3, "extension-content")]
    assert scalar(
        seen, "SELECT extension_id FROM browser_observed_extension_ids WHERE browser_session_id=?1", (first,)
    ) == "abcdef"


def test_capture_attempts_append_and_manifest_points_to_latest_attempt(seen: Seen) -> None:
    seen.begin_run("crawl")
    key = "https://example.test/"
    seen.offer_page(key, key, 0, "", "seed")

    first = seen.begin_capture_attempt(attempt_start(CaptureAttemptKind.PAGE, key, key))
    seen.finish_capture_attempt(
        first,
        CaptureAttemptFinish(
            outcome=CaptureAttemptOutcome.RETRY,
            final_url="",
            http_status=429,
            content_type="text/html",
            content_length=12,
            content_hash="",
            failure_kind="rate_limited",
            failure_reason="fixture retry",
            readiness_termination="",
            readiness_json="{}",
            stage_timings_json="[]",
            hook_results_json="[]",
            fingerprint_json="{}",
            network_observations_truncated=False,
            classifier_id="fixture",
            classification_decision="failed",
        ),
    )

    second = seen.begin_capture_attempt(attempt_start(CaptureAttemptKind.PAGE, key, key))
    seen.finish_capture_attempt(second, CaptureAttemptFinish.success(key, "text/html", 99, "pagehash"))
    with pytest.raises(SeenError):
        seen.finish_capture_attempt(second, CaptureAttemptFinish.success(key, "text/html", None, ""))

    seen.mark_visited_meta(
        key,
        key,
        ResourceMeta(local_path="index.html", content_type="text/html", content_length=99, content_hash="pagehash"),
    )
    seen.set_manifest_latest_attempt(CaptureAttemptKind.PAGE, key, second)

    assert query(seen, "SELECT attempt_index, outcome, failure_kind FROM capture_attempts ORDER BY attempt_index") == [
        (1, "retry", "rate_limited"),
        (2, "success", ""),
    ]
    assert scalar(seen, "SELECT latest_attempt_id FROM capture_manifest WHERE kind='page' AND key=?1", (key,)) == second


def test_runtime_budget_closes_open_attempts_and_run_without_consuming_resume_work(seen: Seen) -> None:
    seen.begin_run("crawl")
    key = "https://example.test/queued"
    assert seen.offer_page(key, key, 0, "", "seed")
    attempt = seen.begin_capture_attempt(attempt_start(CaptureAttemptKind.PAGE, key, key))

    assert seen.interrupt_open_capture_attempts("runtime-budget") == 1
    seen.interrupt_run(Progress(), "runtime-budget")

    run = query(seen, "SELECT status, termination_reason, finished_at FROM crawl_runs")[0]
    assert run[0] == "interrupted"
    assert run[1] == "runtime-budget"
    assert run[2] is not None
    evidence = query(seen, "SELECT outcome, failure_kind, finished_at FROM capture_attempts WHERE id=?1", (attempt,))[0]
    assert evidence[0] == "retry"
    assert evidence[1] == "runtime-budget"
    assert evidence[2] is not None
    assert scalar(seen, "SELECT status FROM pages WHERE key=?1", (key,)) == "seen"


def test_discovery_events_roll_up_identical_decisions_per_run(seen: Seen) -> None:
    seen.begin_run("crawl")
    for _ in range(3):
        seen.record_discovery(
            "page",
            "https://example.test/about",
            "https://example.test/about",
            1,
            "link",
            "https://example.test/",
            False,
            "outside_scope",
        )
    assert query(seen, "SELECT occurrences, reason, accepted FROM discovery_events") == [(3, "outside_scope", 0)]


def test_old_state_db_is_discarded(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "old-schema.db"
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        PRAGMA user_version = 8;
        CREATE TABLE pages (
            key TEXT PRIMARY KEY,
            url TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0
        );
        """
    )
    conn.commit()
    conn.close()

    loaded = seen.open(path)
    assert loaded.state_found
    assert loaded.visited_count == 0
    assert loaded.unseen == []
    assert seen.offer_page("https://ex.com/new", "https://ex.com/new", 0, "", "")


def test_sitemap_trailing_slash_dedup(seen: Seen) -> None:
    """Regression: a sitemap URL may carry a trailing slash the crawled link lacks.

    ``grab.urlx.key`` owns the normalization; this checks the invariant the
    ``seen`` scheduler relies on -- one canonical key, one page.
    """
    urlx = pytest.importorskip("grab.urlx")
    crawled_key = urlx.key(urlx.Url.parse("https://example.com/about"))
    sitemap_key = urlx.key(urlx.Url.parse("https://example.com/about/"))
    assert crawled_key == sitemap_key, "trailing-slash sitemap URL must share the crawled URL's key"

    seen.offer(crawled_key)
    seen.mark_visited(crawled_key)
    assert seen.is_visited(sitemap_key), "sitemap URL must match the already-visited crawled URL"


# ---------------------------------------------------------------------------
# Added: behavior the Rust suite covers indirectly or not at all.
# ---------------------------------------------------------------------------


def test_schema_matches_the_rust_ddl() -> None:
    """The statements init_schema creates are the Rust DDL verbatim."""
    conn = sqlite3.connect(":memory:")
    init_schema(conn)
    created = {
        row[0]: " ".join((row[1] or "").split()) for row in conn.execute("SELECT name, sql FROM sqlite_master")
    }
    assert "CREATE TABLE pages" in created["pages"]
    assert "CHECK (status IN ('seen','visited','failed','not_found','skipped','retry'))" in created["pages"]
    assert "CHECK (status IN ('seen','done','failed','retry'))" in created["assets"]
    assert "PRIMARY KEY(kind, key)" in created["capture_manifest"]
    assert "CHECK ((run_id IS NOT NULL AND verification_run_id IS NULL)" in created["browser_sessions"]
    assert "UNIQUE(run_id, generation)" in created["browser_sessions"]
    assert "UNIQUE(verification_run_id, generation)" in created["browser_sessions"]
    assert "CHECK (kind IN ('page','asset'))" in created["capture_attempts"]
    assert "UNIQUE(run_id, kind, key, attempt_index)" in created["capture_attempts"]
    assert (
        "PRIMARY KEY(run_id, kind, canonical_key, accepted, reason, policy_id)"
        in created["discovery_events"]
    )
    assert "discovery_events_key_idx" in created
    assert "PRIMARY KEY(run_id,page_key,platform,detector_id)" in created["platform_detections"]
    assert "UNIQUE(verification_run_id, page_key)" in created["verification_pages"]
    assert created["capture_manifest_status_idx"] == (
        "CREATE INDEX capture_manifest_status_idx ON capture_manifest(status, kind)"
    )
    # init_schema is idempotent: a second call changes nothing.
    init_schema(conn)
    assert conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION


def test_pragmas_are_the_rust_pragmas(seen: Seen, tmp_path: Path) -> None:
    seen.open(tmp_path / "pragmas.db")
    db = seen._db
    assert db.execute("PRAGMA journal_mode").fetchone()[0] == "wal"
    assert db.execute("PRAGMA synchronous").fetchone()[0] == 1  # NORMAL
    assert db.execute("PRAGMA busy_timeout").fetchone()[0] == 5000
    # Rust declares no foreign keys, so this port must not enable them either.
    assert db.execute("PRAGMA foreign_keys").fetchone()[0] == 0


def test_bounded_evidence_text_truncates_on_a_character_boundary() -> None:
    assert bounded_evidence_text("short", 32) == "short"
    assert bounded_evidence_text("exactly-ten", 11) == "exactly-ten"
    assert bounded_evidence_text("abcdefghij", 4) == "abcd…[truncated]"
    # "✓" is three UTF-8 bytes; a two-byte limit must not split it.
    assert bounded_evidence_text("✓✓", 2) == "…[truncated]"
    assert bounded_evidence_text("a✓", 2) == "a…[truncated]"


def test_attempt_evidence_is_bounded(seen: Seen) -> None:
    seen.begin_run("crawl")
    attempt = seen.begin_capture_attempt(
        CaptureAttemptStart(
            kind=CaptureAttemptKind.ASSET,
            key="asset-key",
            url="https://example.com/a.png",
            browser_session_id=None,
            capture_policy_hash="p" * 400,
            site_policy_hash="s",
            policy_contributors_json="j",
        )
    )
    # `bounded_evidence_text` keeps `limit` bytes and then appends the marker
    # (src/seen.rs:2158), so a 400-byte hash stores 256 + 12 bytes.
    assert scalar(seen, "SELECT capture_policy_hash FROM capture_attempts") == "p" * 256 + "…[truncated]"
    seen.finish_capture_attempt(
        attempt,
        CaptureAttemptFinish(
            outcome=CaptureAttemptOutcome.FAILED,
            final_url="https://example.com/a.png",
            http_status=500,
            content_type="image/png",
            content_length=None,
            content_hash="",
            failure_kind=ErrorKind.ASSET_HTTP.value,
            failure_reason="boom",
            readiness_termination="",
            readiness_json="",
            stage_timings_json="",
            hook_results_json="",
            fingerprint_json="",
            network_observations_truncated=True,
            classifier_id="",
            classification_decision="",
        ),
    )
    row = query(
        seen,
        "SELECT outcome, http_status, content_length, failure_kind, network_observations_truncated"
        " FROM capture_attempts WHERE id=?1",
        (attempt,),
    )[0]
    assert row == ("failed", 500, None, "asset-http", 1)


def test_attempt_state_updates_require_an_open_row(seen: Seen) -> None:
    seen.begin_run("crawl")
    attempt = seen.begin_capture_attempt(attempt_start(CaptureAttemptKind.PAGE, "p", "https://example.com/"))
    seen.set_capture_attempt_browser_session(attempt, 7)
    seen.set_capture_attempt_policy_hash(attempt, "resolved")
    assert query(seen, "SELECT browser_session_id, capture_policy_hash FROM capture_attempts") == [(7, "resolved")]
    seen.finish_capture_attempt(attempt, CaptureAttemptFinish.success("", "text/html", None, ""))

    with pytest.raises(SeenError):
        seen.set_capture_attempt_browser_session(attempt, 8)
    with pytest.raises(SeenError):
        seen.set_capture_attempt_policy_hash(attempt, "late")


def test_evidence_requires_an_active_run(seen: Seen) -> None:
    with pytest.raises(SeenError):
        seen.record_browser_session(browser_provenance())
    with pytest.raises(SeenError):
        seen.begin_capture_attempt(attempt_start(CaptureAttemptKind.PAGE, "p", "https://example.com/"))
    # Discovery and platform evidence stay silent without a run, as in Rust.
    seen.record_discovery("page", "k", "u", None, "link", "", True, "accepted")
    seen.record_platform_detection("k", "host", "platform", "detector", "evidence", False)
    assert scalar(seen, "SELECT COUNT(*) FROM discovery_events") == 0
    assert scalar(seen, "SELECT COUNT(*) FROM platform_detections") == 0


def test_begin_run_closes_an_abandoned_run(seen: Seen) -> None:
    seen.begin_run("crawl")
    seen.begin_run_with_provenance("update", CrawlRunProvenance(package_version="2.0.0"))
    assert query(seen, "SELECT status, termination_reason, mode FROM crawl_runs ORDER BY id") == [
        ("interrupted", "abandoned", "crawl"),
        ("running", "", "update"),
    ]
    assert scalar(seen, "SELECT COUNT(*) FROM crawl_runs WHERE status='running'") == 1


def test_finish_and_interrupt_are_noops_without_a_run(seen: Seen) -> None:
    seen.finish_run(Progress(pages=1))
    seen.interrupt_run(Progress(pages=1), "signal")
    assert seen.interrupt_open_capture_attempts("signal") == 0
    assert scalar(seen, "SELECT COUNT(*) FROM crawl_runs") == 0


def test_max_attempts_exhaustion_deletes_failed_rows() -> None:
    """Both failure counters bump on mark_failed *and* on drain (src/seen.rs:1352, 1512)."""
    seen = Seen(3)
    seen.offer("a")
    seen.mark_failed("a", "https://example.com/a")  # attempts 1
    assert seen.failed_entries() == [("a", "https://example.com/a")]  # attempts 2
    assert seen.offer_page("a", "https://example.com/a", 0, "", "")
    seen.mark_failed("a", "https://example.com/a")  # attempts 3
    assert seen.failed_entries() == [], "an exhausted page must not be retried"
    assert scalar(seen, "SELECT COUNT(*) FROM pages") == 0
    # A later crawl of the same URL starts from a clean row.
    assert seen.offer_page("a", "https://example.com/a", 0, "", "")
    assert scalar(seen, "SELECT attempts FROM pages WHERE key='a'") == 0

    seen.offer_asset("asset", "")
    seen.mark_asset_failed("asset", "")
    assert seen.asset_failed_entries() == [("asset", "")]
    assert seen.offer_asset("asset", "")
    seen.mark_asset_failed("asset", "")
    assert seen.asset_failed_entries() == [], "an exhausted asset must not be retried"
    assert scalar(seen, "SELECT COUNT(*) FROM assets") == 0


def test_mark_asset_failed_keeps_url_and_referer(seen: Seen) -> None:
    seen.offer_asset_url("k", "https://example.com/a.png", "https://example.com/", "img")
    seen.mark_asset_failed_reason("k", "https://example.com/page", ErrorKind.TIMEOUT, "slow", None)
    assert query(seen, "SELECT url, referer, status, attempts FROM assets WHERE key='k'") == [
        ("https://example.com/a.png", "https://example.com/page", "failed", 1)
    ]
    assert query(
        seen,
        "SELECT status, failure_kind, failure_reason, http_status, local_path FROM capture_manifest"
        " WHERE kind='asset' AND key='k'",
    ) == [("failed", "timeout", "slow", None, "")]


def test_retry_asset_clears_only_failed_rows(seen: Seen) -> None:
    seen.offer_asset_url("k", "https://example.com/a.png", "https://example.com/", "img")
    seen.mark_asset_failed_reason("k", "https://example.com/", ErrorKind.ASSET_HTTP, "500", 500)
    assert seen.asset_failed_entries() == [("k", "https://example.com/")]
    assert seen.offer_asset("k", "https://example.com/")
    assert seen.asset_failed_entries() == []
    seen.mark_asset_failed("k", "")
    assert seen.retry_asset("k")
    assert not seen.retry_asset("k")


def test_mark_asset_skipped_records_a_done_scheduler_row(seen: Seen) -> None:
    seen.offer_asset("k", "")
    seen.mark_asset_skipped("k", ErrorKind.ROBOTS_DENIED, "robots.txt")
    assert seen.asset_is_done("k")
    assert not seen.offer_asset("k", "")
    assert query(seen, "SELECT status, failure_kind, failure_reason FROM capture_manifest") == [
        ("skipped", "robots-denied", "robots.txt")
    ]


def test_page_skipped_and_not_found_manifest_rows(seen: Seen) -> None:
    seen.offer_page("p", "https://example.com/p", 2, "https://example.com/", "link")
    seen.mark_page_skipped("p", "https://example.com/p", ErrorKind.ROBOTS_DENIED, "disallowed")
    assert seen.is_visited("p")
    assert query(
        seen,
        "SELECT kind, status, failure_kind, failure_reason, depth, referer, discovery_source FROM capture_manifest",
    ) == [("page", "skipped", "robots-denied", "disallowed", 2, "https://example.com/", "link")]

    seen.offer_page("missing", "https://example.com/missing", 1, "", "sitemap")
    seen.mark_not_found_status("missing", "https://example.com/missing", 404)
    assert query(
        seen,
        "SELECT status, http_status, failure_kind, final_url FROM capture_manifest WHERE key='missing'",
    ) == [("not_found", 404, "page-not-found", "https://example.com/missing")]


def test_manifest_upsert_preserves_previously_known_fields(seen: Seen) -> None:
    seen.offer_page("p", "https://example.com/p", 2, "https://example.com/", "link")
    seen.mark_visited_meta(
        "p",
        "https://example.com/p",
        ResourceMeta(
            local_path="p.html",
            content_type="text/html",
            content_length=10,
            content_hash="hash",
            etag='"e"',
            last_modified="Mon, 01 Jan 2024 00:00:00 GMT",
        ),
    )
    # A later failure replaces status and failure fields but keeps url, depth,
    # referer, and the last good content facts.
    seen.mark_failed_reason("p", "", ErrorKind.PAGE_RENDER, "boom")
    assert query(
        seen,
        "SELECT status, url, depth, referer, content_type, content_length, content_hash,"
        " failure_kind, failure_reason, render_backend FROM capture_manifest WHERE key='p'",
    ) == [
        (
            "failed",
            "https://example.com/p",
            2,
            "https://example.com/",
            "text/html",
            10,
            "hash",
            "page-render",
            "boom",
            "browser",
        )
    ]


def test_completed_resources_lists_only_terminal_rows(seen: Seen) -> None:
    seen.offer("p")
    seen.mark_visited_meta("p", "", ResourceMeta(local_path="index.html", content_type="text/html"))
    seen.offer_asset("a", "")
    seen.mark_asset_done_meta("a", ResourceMeta(local_path="a.css", content_type="text/css"))
    seen.offer_asset("skipped", "")
    seen.mark_asset_skipped("skipped", ErrorKind.ASSET_TOO_SMALL, "tiny")
    seen.offer("pending")

    assert [(resource.kind, resource.key, resource.local_path) for resource in seen.completed_resources()] == [
        ("asset", "a", "a.css"),
        ("page", "p", "index.html"),
    ]


def test_link_set_hash_and_page_hashes(seen: Seen) -> None:
    assert seen.page_hashes("p") == ("", "")
    seen.offer("p")
    seen.mark_visited_meta("p", "", ResourceMeta(content_hash="content-hash"))
    seen.set_link_set_hash("p", "links-hash")
    assert seen.page_hashes("p") == ("content-hash", "links-hash")


def test_asset_attempt_evidence(seen: Seen) -> None:
    assert seen.asset_attempt_evidence("missing") is None
    seen.offer_asset_url("a", "https://example.com/a.png", "https://example.com/", "img")
    seen.mark_asset_done_meta(
        "a", ResourceMeta(local_path="a.png", content_type="image/png", content_length=4, content_hash="h")
    )
    evidence = seen.asset_attempt_evidence("a")
    assert evidence is not None
    assert (evidence.status, evidence.final_url, evidence.http_status, evidence.content_length) == (
        "done",
        "https://example.com/a.png",
        200,
        4,
    )


def test_prepare_asset_update_requeues_done_assets(seen: Seen) -> None:
    seen.offer_asset_url("a", "https://example.com/a.png", "https://example.com/", "img")
    seen.mark_asset_done("a")
    seen.offer_asset_url("b", "https://example.com/b.png", "https://example.com/", "img")
    seen.mark_asset_done("b")
    seen.offer_asset("c", "")

    assert sorted(entry.url for entry in seen.prepare_asset_update()) == [
        "https://example.com/a.png",
        "https://example.com/b.png",
    ]
    # A single-asset update reports whether it changed anything and publishes
    # the new discovery source to the manifest.
    assert not seen.prepare_asset_for_update("a", "https://example.com/a.png", "", "full-update")
    assert not seen.asset_is_done("a")
    assert scalar(seen, "SELECT discovery_source FROM capture_manifest WHERE key='a'") == "full-update"


def test_mark_asset_reused_publishes_manifest(seen: Seen) -> None:
    seen.mark_asset_reused("a", "https://example.com/a.png", "https://example.com/", "images/a.png")
    assert seen.asset_is_done("a")
    assert query(
        seen, "SELECT status, discovery_source, local_path FROM capture_manifest WHERE kind='asset' AND key='a'"
    ) == [("done", "update-existing", "images/a.png")]


def test_mark_asset_done_rolls_back_when_manifest_publication_fails(seen: Seen) -> None:
    key = "https://example.com/a.png"
    seen.offer_asset_url(key, key, "https://example.com/", "img")
    seen._db.execute(
        "CREATE TRIGGER reject_asset_manifest BEFORE INSERT ON capture_manifest "
        "WHEN NEW.kind='asset' BEGIN SELECT RAISE(ABORT, 'manifest unavailable'); END"
    )

    with pytest.raises(SeenError, match="manifest"):
        seen.mark_asset_done_meta(key, ResourceMeta(local_path="_grab/example.com/a.png"))

    assert not seen.asset_is_done(key)
    assert scalar(seen, "SELECT COUNT(*) FROM capture_manifest WHERE kind='asset' AND key=?1", (key,)) == 0


def test_resume_recovers_a_done_asset_with_a_file_but_no_manifest(
    tmp_path: Path,
) -> None:
    state_path = tmp_path / "_grab" / "state.db"
    asset_path = "_grab/cdn.example.com/image.bin"
    url = "https://cdn.example.com/image.bin"
    payload = b"saved before the crash"
    file = tmp_path / asset_path
    file.parent.mkdir(parents=True)
    file.write_bytes(payload)

    first = Seen(0)
    first.open(state_path)
    first.offer_asset_url(url, url, "https://example.com/", "img")
    first._db.execute(
        "UPDATE assets SET status='done', local_path=?2, content_type='application/octet-stream', "
        "content_length=?3 WHERE key=?1",
        (url, asset_path, len(payload)),
    )
    first.save(state_path)

    resumed = Seen(0)
    resumed.open(state_path)
    resumed.reconcile_done_assets(tmp_path)

    assert query(
        resumed,
        "SELECT status, local_path, content_length, content_hash FROM capture_manifest "
        "WHERE kind='asset' AND key=?1",
        (url,),
    ) == [("done", asset_path, len(payload), hashlib.sha256(payload).hexdigest())]
    assert [resource.local_path for resource in resumed.completed_resources()] == [asset_path]


def test_offer_pages_bulk_returns_accepted_indexes(seen: Seen) -> None:
    offers = [
        PageOffer(key="a", url="https://example.com/a", depth=1, referer="", discovery_source="link"),
        PageOffer(key="b", url="https://example.com/b", depth=1, referer="", discovery_source="link"),
        PageOffer(key="a", url="https://example.com/a", depth=1, referer="", discovery_source="link"),
    ]
    assert seen.offer_pages_bulk(offers) == [0, 1]
    # A failed page rejoins only after failed_entries tags it retry.
    seen.mark_failed("a", "https://example.com/a")
    assert seen.offer_pages_bulk([offers[0]]) == []
    seen.failed_entries()
    assert seen.offer_pages_bulk([offers[0]]) == [0]


def test_open_preserves_unfinished_rows_across_restarts(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "drain.db"
    seen.open(path)
    seen.offer("parent")
    seen.mark_visited("parent")
    seen.offer_page("p", "https://example.com/p", 1, "", "link")
    seen.offer_asset("a", "")
    seen.save(path)

    first = Seen(0)
    loaded = first.open(path)
    assert [entry.url for entry in loaded.unseen] == ["p"]
    assert [entry.url for entry in loaded.assets_unseen] == ["a"]
    assert scalar(first, "SELECT COUNT(*) FROM pages WHERE status='seen'") == 1

    second = Seen(0)
    again = second.open(path)
    assert again.state_found
    assert again.visited_count == 1
    assert second.is_visited("parent")
    assert again.unseen == loaded.unseen
    assert again.assets_unseen == loaded.assets_unseen


def test_open_for_audit_does_not_drain_or_destroy(seen: Seen, tmp_path: Path) -> None:
    path = tmp_path / "audit.db"
    seen.open(path)
    seen.offer("p")
    seen.mark_visited("p")
    seen.save(path)

    auditor = Seen(0)
    auditor.open_for_audit(path)
    assert auditor.visited_count() == 1
    assert seen.is_visited("p")

    with pytest.raises(SeenError):
        Seen(0).open_for_audit(tmp_path / "absent.db")

    # A newer schema is refused instead of being recreated, so evidence survives.
    seen._db.execute("PRAGMA user_version = 99")
    with pytest.raises(SeenError):
        Seen(0).open_for_audit(path)
    assert path.exists()


def test_stale_wal_sidecars_do_not_survive_a_missing_db(tmp_path: Path) -> None:
    """A removed ``state.db`` must not be resurrected by its leftover WAL.

    ``open`` sweeps ``-wal``/``-shm`` when the database file is gone
    (src/seen.rs:1796-1799); without that, SQLite would try to recover from
    the orphaned log.
    """
    path = tmp_path / "state.db"
    (tmp_path / "state.db-wal").write_bytes(b"\x00" * 512)
    (tmp_path / "state.db-shm").write_bytes(b"\x00" * 512)
    handle = Seen(0)
    loaded = handle.open(path)
    assert not loaded.state_found
    assert loaded.visited_count == 0
    assert handle.offer_page("https://example.com/", "https://example.com/", 0, "", "seed")
    # The live connection owns a fresh WAL, so the stale bytes are gone.
    assert (tmp_path / "state.db-wal").read_bytes() != b"\x00" * 512


def test_meta_round_trip(seen: Seen) -> None:
    assert seen.load_meta("missing") is None
    seen.store_meta("checkpoint", "42")
    assert seen.load_meta("checkpoint") == "42"
    seen.store_meta("checkpoint", "43")
    assert seen.load_meta("checkpoint") == "43"


def test_readiness_evidence_json_matches_the_rust_shape() -> None:
    assert readiness_evidence_json({}) == (
        '{"termination":"","reason":"unknown","dom_mutations":0,"pending_network":0,"pending_images":0,'
        '"pending_xhr":0,"pending_fonts":0,"pending_custom_elements":0,"cdp_active_requests":0,'
        '"cdp_seen_requests":0,"stable_frames":0,"layout_shifts":0}'
    )
    encoded = readiness_evidence_json(
        {
            "termination": 'quote " and slash \\ and newline\n',
            "termination_reason": "timeout",
            "dom_mutations": 3,
            "pending_network": 1,
            "stable_frames": 2,
        }
    )
    assert encoded.startswith('{"termination":"quote \\" and slash \\\\ and newline\\n","reason":"timeout"')
    assert '"dom_mutations":3,' in encoded
    assert '"stable_frames":2,' in encoded


def test_record_readiness_renders_every_field_in_rust_order(seen: Seen) -> None:
    seen.offer("p")
    seen.mark_visited("p")
    seen.record_readiness(
        "p",
        {
            "termination": "stable",
            "termination_reason": "settled",
            "dom_mutations": 7,
            "last_mutation_ms": 12.5,
            "cdp_request_types": ["Document", "Script"],
            "active_network": [
                {
                    "session_id": "s",
                    "target_type": "page",
                    "frame_id": "f",
                    "resource_type": "XHR",
                    "url": "https://example.com/x",
                }
            ],
            "visual_stable": True,
            "stylesheet_count": 1,
            "hidden_content_samples": ["#modal"],
            "hidden_content_bounds": [{"selector": "#modal", "x": 1.0, "y": 2.0, "width": 3.0, "height": 4.0}],
            "stylesheet_order": ["a.css"],
            "stylesheet_details": [
                {
                    "url": "https://example.com/a.css",
                    "media": "all",
                    "disabled": False,
                    "readable": True,
                    "rule_count": 5,
                    "order": 0,
                }
            ],
        },
    )
    termination, summary = query(
        seen, "SELECT readiness_termination, readiness_json FROM capture_manifest WHERE key='p'"
    )[0]
    assert termination == "stable"
    assert summary.startswith('{"termination":"stable","termination_reason":"settled","dom_mutations":7')
    assert '"last_mutation_ms":12.5' in summary
    assert '"cdp_request_types":["Document","Script"]' in summary
    assert '"active_network":[{"session_id":"s","target_type":"page","frame_id":"f","resource_type":"XHR",' in summary
    assert '"visual_stable":true' in summary
    assert '"hidden_content_bounds":[{"selector":"#modal","x":1,"y":2,"width":3,"height":4}]' in summary
    assert '"stylesheet_order":["a.css"]' in summary
    assert '"rule_count":5,"order":0}]' in summary
    # Unset fields take the Rust Default values, and the snapshot is complete.
    assert '"visual_layout_height":0' in summary
    assert '"termination":' in summary
    assert summary.endswith("}")


def test_record_readiness_defaults_are_the_rust_defaults(seen: Seen) -> None:
    seen.offer("p")
    seen.mark_visited("p")
    seen.record_readiness("p", {"termination": "timeout"})
    summary = scalar(seen, "SELECT readiness_json FROM capture_manifest WHERE key='p'")
    assert summary.startswith('{"termination":"timeout","termination_reason":"unknown"')
    assert '"last_mutation_ms":0' in summary
    assert '"stylesheet_details":[]' in summary
    assert '"visual_stable":false' in summary


def test_verification_run_lifecycle(seen: Seen) -> None:
    verification = seen.begin_verification_run("0.1.0")
    session = seen.record_verification_browser_session(verification, browser_provenance())
    seen.set_verification_browser_session(verification, session)
    seen.record_verification_page(
        verification,
        "page-key",
        "https://example.com/",
        "index.html",
        VerificationPageStatus.FAILED,
        VerificationFailureKind.EXTERNAL_REQUEST,
        "external request to cdn.example.com",
        "{}",
    )
    # Re-verifying the same page replaces its row rather than duplicating it.
    seen.record_verification_page(
        verification,
        "page-key",
        "https://example.com/",
        "index.html",
        VerificationPageStatus.PASSED,
        None,
        "",
        "{}",
    )
    seen.finish_verification_run(verification, pages_checked=1, pages_passed=1, pages_failed=0)

    assert query(seen, "SELECT page_key, status, failure_kind FROM verification_pages") == [("page-key", "passed", "")]
    assert query(
        seen, "SELECT status, browser_session_id, pages_checked, pages_passed, pages_failed FROM verification_runs"
    ) == [("completed", session, 1, 1, 0)]
    assert query(seen, "SELECT run_id, verification_run_id, generation FROM browser_sessions") == [
        (None, verification, 1)
    ]

    with pytest.raises(SeenError):
        seen.finish_verification_run(verification, pages_checked=1, pages_passed=1, pages_failed=0)


def test_a_new_verification_run_fails_the_abandoned_one(seen: Seen) -> None:
    seen.begin_verification_run("0.1.0")
    second = seen.begin_verification_run("0.1.0")
    assert query(seen, "SELECT status, finished_at FROM verification_runs ORDER BY id") == [
        ("failed", query(seen, "SELECT finished_at FROM verification_runs WHERE id=1")[0][0]),
        ("running", None),
    ]
    assert scalar(seen, "SELECT COUNT(*) FROM verification_runs WHERE id=?1", (second,)) == 1


def test_page_completion_rolls_back_and_reopens_pending(tmp_path: Path) -> None:
    path = tmp_path / "state.db"
    state = Seen(0)
    state.open(path)
    key = "https://example.com/child"
    state.offer_page(key, key, 1, "https://example.com/", "link")
    state._db.execute("CREATE TRIGGER reject_page BEFORE INSERT ON capture_manifest WHEN NEW.kind='page' BEGIN SELECT RAISE(ABORT, 'manifest unavailable'); END")
    with pytest.raises(SeenError, match="manifest"):
        state.mark_visited_meta(key, key, ResourceMeta(local_path="child.html"))
    assert not state.is_visited(key)
    assert Seen(0).open(path).unseen[0].url == key


def test_legacy_visited_page_without_manifest_is_requeued(tmp_path: Path) -> None:
    path = tmp_path / "state.db"
    state = Seen(0)
    state.open(path)
    key = "https://example.com/"
    state.offer_page(key, key, 0, "", "seed")
    state._db.execute("UPDATE pages SET status='visited'")
    loaded = Seen(0).open(path)
    assert loaded.visited_count == 0
    assert loaded.unseen[0].url == key
