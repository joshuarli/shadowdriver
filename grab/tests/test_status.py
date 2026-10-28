"""Port of the ``mod tests`` in ``src/status.rs`` plus the state.db read paths.

Fixtures are written directly: a ``state.db`` built from :func:`grab.seen.init_schema`
(so the schema under test is the real one), the log files grab itself writes, and
an ``integrity.json`` in the finalizer's own compact format.
"""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest

from grab import seen, status
from grab.status import (
    ChromiumSnapshot,
    CpuSample,
    LogSummary,
    StatusError,
    parse_chromium_log,
    parse_latest_log,
    read_chromium_telemetry_mode,
    status as status_report,
    summarize_cpu,
)

# The header ``grab.chromium_telemetry`` writes (``src/chromium_telemetry.rs:349``).
# It is a frozen contract: the parser below reads it by column name, and the
# duplicated ``process_rss_bytes`` name and the ``cdp_command_timeouts`` literal
# are both load-bearing.
CHROMIUM_LOG_HEADER = (
    "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\tactive_tabs_high_water"
    "\tcdp_live_connections\tcdp_live_connections_high_water\tcdp_tab_connections_created\tcdp_commands"
    "\tcdp_pending\tcdp_pending_high_water\tcdp_pending_lock_contentions\tcdp_pending_lock_wait_ns"
    "\tcdp_pending_lock_max_wait_ns\tcdp_handler_lock_contentions\tcdp_handler_lock_wait_ns"
    "\tcdp_handler_lock_max_wait_ns\tcdp_bytes_sent\tcdp_bytes_received\tcdp_largest_received_message_bytes"
    "\tcdp_write_queue_depth\tcdp_write_queue_high_water\tcdp_response_body_commands\tcdp_response_body_bytes"
    "\tcdp_response_body_in_flight\tcdp_response_body_in_flight_high_water\tcdp_json_parse_ns"
    "\tcdp_json_parse_max_ns\tcdp_command_timeouts\tcdp_dropped_responses\tcdp_dropped_events"
    "\tcdp_late_responses\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\tprocess_rss_reports"
    "\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\tnodes\tjs_event_listeners"
    "\tcpu_time_seconds\tcpu_delta_seconds\tcpu_percent\tprocess_type\tpid\tprocess_cpu_time_seconds"
    "\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes"
)

# Column indices inside that header, spelled out so the test fails loudly if the
# contract moves.
_INDEX_TIMESTAMP_MS = 0
_INDEX_TARGETS = 2
_INDEX_PAGE_TARGETS = 3
_INDEX_WORKER_TARGETS = 4
_INDEX_ACTIVE_TABS = 5
_INDEX_PROCESSES = 34
_INDEX_OPEN_FDS = 35
_INDEX_AGGREGATE_RSS = 39
_INDEX_JS_HEAP_USED = 40
_INDEX_DOCUMENTS = 42
_INDEX_NODES = 43
_INDEX_JS_EVENT_LISTENERS = 44
_INDEX_CPU_TIME_SECONDS = 45
_INDEX_CPU_DELTA_SECONDS = 46
_INDEX_CPU_PERCENT = 47
_INDEX_PER_PROCESS_RSS = 51


def _snapshot_row(**fields: int | float | str) -> str:
    """Build one 56-column snapshot row, empty everywhere it is not stated."""
    row: list[str] = [""] * 56
    row[1] = "snapshot"
    for name, value in fields.items():
        index = {
            "timestamp_ms": _INDEX_TIMESTAMP_MS,
            "targets": _INDEX_TARGETS,
            "page_targets": _INDEX_PAGE_TARGETS,
            "worker_targets": _INDEX_WORKER_TARGETS,
            "active_tabs": _INDEX_ACTIVE_TABS,
            "processes": _INDEX_PROCESSES,
            "open_fds": _INDEX_OPEN_FDS,
            "process_rss_bytes": _INDEX_AGGREGATE_RSS,
            "js_heap_used_bytes": _INDEX_JS_HEAP_USED,
            "documents": _INDEX_DOCUMENTS,
            "nodes": _INDEX_NODES,
            "js_event_listeners": _INDEX_JS_EVENT_LISTENERS,
            "cpu_time_seconds": _INDEX_CPU_TIME_SECONDS,
            "cpu_delta_seconds": _INDEX_CPU_DELTA_SECONDS,
            "cpu_percent": _INDEX_CPU_PERCENT,
            "per_process_rss_bytes": _INDEX_PER_PROCESS_RSS,
        }[name]
        row[index] = str(value)
    return "\t".join(row)


# Port of `test_load_finalization_status` (src/status.rs:1139).
def test_load_finalization_status(tmp_path: Path) -> None:
    path = tmp_path / "grab-status-integrity.json"
    path.write_text(
        '{"image_candidates":4,"images_converted":2,"images_kept_original":1,"images_skipped":1,'
        '"bytes_saved":42,"broken_local_references":3,"remote_resource_dependencies":1,'
        '"integrity_clean":false}',
        encoding="utf-8",
    )
    report = status.load_finalization_status(path)
    assert report is not None
    assert report.images_converted == 2
    assert report.bytes_saved == 42
    assert report.broken_local_references == 3
    assert report.integrity_clean is False
    assert report.images_kept_original == 1
    assert report.images_skipped == 1
    assert report.remote_resource_dependencies == 1


def test_load_finalization_status_is_optional_and_needs_the_clean_flag(tmp_path: Path) -> None:
    assert status.load_finalization_status(tmp_path / "absent.json") is None
    path = tmp_path / "integrity.json"
    path.write_text('{"images_converted":1}', encoding="utf-8")
    assert status.load_finalization_status(path) is None


# Port of `test_parse_latest_log_ignores_previous_runs` (src/status.rs:1155).
def test_parse_latest_log_ignores_previous_runs(tmp_path: Path) -> None:
    path = tmp_path / "grab-status-test.log"
    path.write_text(
        "+10.0s INFO cloner::progress:   old.html\n"
        "+0.0s INFO grab: starting\n"
        "+2.0s INFO cloner::progress:   index.html\n"
        "+3.0s INFO cloner::progress:   _grab/image.png (1 KB) (fallback)\n"
        "+3.2s INFO cloner::progress:   _grab/original.png (1 MB) (fallback original)\n"
        "+3.5s INFO cloner::conn: server does not support HTTP/2; requests will serialise per-host "
        "host=example.com version=HTTP/1.1\n"
        "+4.0s INFO grab::cloner: sitemap: 12 URLs collected, all enqueued\n"
        "+4.0s INFO grab::cloner: sitemap https://example.com/sitemap.xml collected 12 URLs\n",
        encoding="utf-8",
    )

    result = parse_latest_log(path)
    assert result.page_completions == 1
    assert result.asset_completions == 2
    assert result.fallback_assets == 2
    assert result.fallback_original_assets == 1
    assert result.browser_assets == 0
    assert result.fallback_protocols.get("HTTP/1.1") == 1
    assert result.sitemap_urls == 12
    assert result.duration == 4.0
    assert result.first_page == 2.0
    assert result.last_page == 2.0
    assert result.first_asset == 3.0
    assert result.last_asset == 3.2


def test_parse_latest_log_empty_file_is_an_empty_summary(tmp_path: Path) -> None:
    path = tmp_path / "empty.log"
    path.write_text("", encoding="utf-8")
    assert parse_latest_log(path) == LogSummary()


def test_parse_latest_log_missing_file_reports_the_failure(tmp_path: Path) -> None:
    with pytest.raises(StatusError, match=r"failed to read grab\.log"):
        parse_latest_log(tmp_path / "grab.log")


# Port of `test_parse_chromium_log_summarizes_snapshots` (src/status.rs:1181).
# The header here is the one that test uses, which predates the current
# telemetry columns; the parser is header-driven so both remain readable.
def test_parse_chromium_log_summarizes_snapshots(tmp_path: Path) -> None:
    path = tmp_path / "grab-status-test-chromium.log"
    path.write_text(
        "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\tprocesses\topen_fds"
        "\tprocess_memory_reports\tprocess_memory_bytes\tprocess_rss_reports\tprocess_rss_bytes"
        "\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\tnodes\tjs_event_listeners\tprocess_type\tpid"
        "\tcpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes\n"
        "1000\tsnapshot\t2\t1\t0\t1\t7\t20\t0\t0\t7\t1024\t512\t1024\t2\t3\t4\n"
        "2000\tprocess\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t\tbrowser\t1\n"
        "3000\tsnapshot\t9\t4\t2\t3\t3\t30\t0\t0\t10\t4096\t2048\t4096\t5\t6\t7\n",
        encoding="utf-8",
    )

    result = parse_chromium_log(path)
    assert result is not None
    assert result.snapshots == 2
    assert result.first_timestamp_ms == 1000
    assert result.last_timestamp_ms == 3000
    assert result.shutdown.targets == 9
    assert result.last_active is not None
    assert result.last_active.active_tabs == 3
    assert result.peak.process_rss_bytes == 4096
    assert result.peak.open_fds == 30
    assert result.peak.js_heap_used_bytes == 2048


# Port of `test_parse_chromium_log_is_optional` (src/status.rs:1205).
def test_parse_chromium_log_is_optional(tmp_path: Path) -> None:
    assert parse_chromium_log(tmp_path / "grab-status-test-missing-chromium.log") is None


def test_parse_chromium_log_reads_the_frozen_header_contract(tmp_path: Path) -> None:
    """The writer's own header, read by column name, including its two traps."""
    path = tmp_path / "chromium.log"
    path.write_text(
        CHROMIUM_LOG_HEADER
        + "\n"
        + _snapshot_row(
            timestamp_ms=1000,
            targets=2,
            page_targets=1,
            worker_targets=0,
            active_tabs=1,
            processes=7,
            open_fds=20,
            process_rss_bytes=4096,
            js_heap_used_bytes=2048,
            documents=2,
            nodes=3,
            js_event_listeners=4,
            cpu_time_seconds=1.5,
            cpu_delta_seconds=0.5,
            cpu_percent=10.0,
            # The per-process column repeats the aggregate name; the aggregate
            # (first match) is the one the summary reads.
            per_process_rss_bytes=999,
        )
        + "\n",
        encoding="utf-8",
    )

    result = parse_chromium_log(path)
    assert result is not None
    assert result.snapshots == 1
    assert result.peak.process_rss_bytes == 4096
    assert result.peak.open_fds == 20
    assert result.peak.targets == 2
    assert result.shutdown.js_event_listeners == 4
    # `cdp_command_timeouts` is the header literal for the scalar telemetry calls
    # `commands_timed_out`; nothing in the summary reads it, and its presence
    # must not disturb the columns around it.
    assert result.cpu.samples == 1
    assert result.cpu.mean_percent == 10.0


# Port of `shared_chromium_telemetry_metadata_is_recognized` (src/status.rs:1212).
def test_shared_chromium_telemetry_metadata_is_recognized(tmp_path: Path) -> None:
    path = tmp_path / "chromium-telemetry.meta"
    path.write_text("mode=shared-process\n", encoding="utf-8")
    assert read_chromium_telemetry_mode(path) == "shared-process"
    path.write_text("mode=unknown\n", encoding="utf-8")
    assert read_chromium_telemetry_mode(path) is None
    path.write_text("mode=single-site-process\n", encoding="utf-8")
    assert read_chromium_telemetry_mode(path) == "single-site-process"
    assert read_chromium_telemetry_mode(tmp_path / "absent.meta") is None


# Port of `test_summarize_cpu_uses_weighted_average_and_buckets` (src/status.rs:1226).
def test_summarize_cpu_uses_weighted_average_and_buckets() -> None:
    samples = [
        CpuSample(timestamp_ms=0, cpu_delta_seconds=0.0, cpu_percent=0.0),
        CpuSample(timestamp_ms=10_000, cpu_delta_seconds=1.0, cpu_percent=10.0),
        CpuSample(timestamp_ms=40_000, cpu_delta_seconds=3.0, cpu_percent=10.0),
    ]

    summary = summarize_cpu(samples)
    assert summary.samples == 3
    assert summary.cpu_seconds == pytest.approx(4.0, abs=1e-12)
    assert summary.time_weighted_percent == pytest.approx(10.0, abs=1e-12)
    assert len(summary.buckets) == 2
    assert summary.buckets[0].cpu_percent == pytest.approx(10.0, abs=1e-12)
    assert summary.buckets[1].cpu_percent == pytest.approx(10.0, abs=1e-12)
    # 40s of samples land in two 30-second buckets anchored at the first sample.
    assert (summary.buckets[0].start_seconds, summary.buckets[0].end_seconds) == (0.0, 30.0)
    assert (summary.buckets[1].start_seconds, summary.buckets[1].end_seconds) == (30.0, 60.0)
    assert summary.median_percent == 10.0
    assert summary.p99_percent == 10.0
    assert summary.at_least_10_percent == 2


def test_summarize_cpu_without_samples_is_empty() -> None:
    summary = summarize_cpu([])
    assert summary.samples == 0
    assert summary.buckets == []


def test_format_duration_and_bytes_match_the_rust_rounding() -> None:
    assert status.format_duration(0.0) == "0s"
    assert status.format_duration(59.4) == "59s"
    assert status.format_duration(0.5) == "1s"
    assert status.format_duration(61.0) == "1m 1s"
    assert status.format_duration(3661.0) == "1h 1m 1s"
    assert status.format_duration(-5.0) == "0s"
    assert status.format_bytes(0) == "0 B"
    assert status.format_bytes(1023) == "1023 B"
    assert status.format_bytes(1024) == "1.0 KiB"
    assert status.format_bytes(1024 * 1024) == "1.0 MiB"
    assert status.format_bytes(3 * 1024**3) == "3.0 GiB"


def test_json_helpers_require_compact_values() -> None:
    document = '{"a":1,"b":true,"c":false,"d":-3,"e": 4,"integrity_clean":true}'
    assert status.json_usize(document, "a") == 1
    # The Rust reader scans digits straight after the colon, so a space yields
    # "not recorded" rather than a value.
    assert status.json_usize(document, "e") is None
    assert status.json_usize(document, "d") is None
    assert status.json_usize(document, "missing") is None
    assert status.json_bool(document, "b") is True
    assert status.json_bool(document, "c") is False
    assert status.json_bool(document, "a") is None


def test_contributor_ids_reads_the_id_fields() -> None:
    assert status.contributor_ids('[{"id":"shopify","version":"1"},{"id":"substack"}]') == [
        "shopify",
        "substack",
    ]
    assert status.contributor_ids("[]") == []
    assert status.contributor_ids('{"id":"truncated') == []


def test_a_mirror_path_with_uri_metacharacters_still_opens(tmp_path: Path) -> None:
    """The state.db is opened by URI, so its path has to be escaped.

    A mirror directory name carries whatever the host did: urlx keeps a
    percent-escaped host, so `grab https://ex%61mple.com/` writes one. Read raw,
    `%61` decodes to a different path and a `?` truncates the URI, dropping
    `mode=ro` and creating the file the command was told to read.
    """
    root = tmp_path / "ex%61mple.com?x"
    connection = _create_state_db(root)
    connection.close()
    (root / "_grab" / "grab.log").write_text("", encoding="utf-8")

    report = status_report(root, False)

    assert report.pages, "the mirror's own state.db was read"
    assert not (tmp_path / "example.com").exists(), "no stray database was created"
    assert not (tmp_path / "ex%61mple.com").exists(), "no truncated-path database was created"


def _create_state_db(root: Path) -> sqlite3.Connection:
    """A state.db with the real schema, filled with one of every reported state."""
    grab_dir = root / "_grab"
    grab_dir.mkdir(parents=True, exist_ok=True)
    connection = sqlite3.connect(grab_dir / "state.db")
    seen.init_schema(connection)

    manifest_rows = [
        ("page", "https://ex.test/", "visited"),
        ("page", "https://ex.test/bad", "failed"),
        ("page", "https://ex.test/gone", "not_found"),
        ("page", "https://ex.test/skip", "skipped"),
        ("asset", "https://ex.test/a.css", "done"),
        ("asset", "https://ex.test/b.png", "failed"),
        ("asset", "https://ex.test/c.js", "skipped"),
    ]
    for kind, key, row_status in manifest_rows:
        connection.execute(
            "INSERT INTO capture_manifest(kind, key, status) VALUES(?1, ?2, ?3)",
            (kind, key, row_status),
        )

    # Queue state: one pending page, one page on retry with three attempts, one
    # failed page with two, and one retrying asset.
    connection.execute("INSERT INTO pages(key, status, attempts) VALUES('https://ex.test/pending', 'seen', 0)")
    connection.execute("INSERT INTO pages(key, status, attempts) VALUES('https://ex.test/retry', 'retry', 3)")
    connection.execute("INSERT INTO pages(key, status, attempts) VALUES('https://ex.test/failed', 'failed', 2)")
    connection.execute("INSERT INTO assets(key, status, attempts) VALUES('https://ex.test/r.css', 'retry', 1)")

    # Four runs whose work sums to 10 pages, 20 assets, 1 skipped, 2 page errors
    # and 3 asset errors.
    for status_value, reason, work in (
        ("completed", "", (6, 12, 1, 2, 1)),
        ("completed", "", (3, 6, 1, 1, 0)),
        ("running", "", (1, 2, 0, 0, 0)),
        ("interrupted", "runtime-budget", (0, 0, 0, 0, 0)),
    ):
        pages, assets, page_errors, asset_errors, skipped = work
        connection.execute(
            "INSERT INTO crawl_runs("
            "status, mode, pages, assets, page_errors, asset_errors, skipped, termination_reason"
            ") VALUES(?1, 'crawl', ?2, ?3, ?4, ?5, ?6, ?7)",
            (status_value, pages, assets, page_errors, asset_errors, skipped, reason),
        )

    for key, value in (
        ("workers", "4"),
        ("asset_workers", "8"),
        ("asset_per_host", "2"),
        ("browser_pages", "3"),
    ):
        connection.execute("INSERT INTO meta(key, value) VALUES(?1, ?2)", (key, value))
    connection.commit()
    return connection


def _latest_run_log(root: Path) -> None:
    (root / "_grab" / "grab.log").write_text(
        "+2.0s INFO cloner::progress:   index.html\n"
        "+3.0s INFO cloner::progress:   _grab/image.png (1 KB) (fallback)\n"
        "+3.2s INFO cloner::progress:   _grab/original.png (1 MB) (fallback original)\n"
        "+3.5s INFO cloner::conn: server does not support HTTP/2; requests will serialise per-host "
        "version=HTTP/1.1\n"
        "+4.0s INFO grab::cloner: sitemap: 12 URLs collected, all enqueued\n",
        encoding="utf-8",
    )


def test_status_reports_manifest_queue_and_log_state(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    connection = _create_state_db(tmp_path)
    _latest_run_log(tmp_path)
    connection.close()

    report = status_report(tmp_path, False)

    assert report.pages == {"visited": 1, "failed": 1, "not_found": 1, "skipped": 1}
    assert report.assets == {"done": 1, "failed": 1, "skipped": 1}
    assert report.page_queue == status.QueueStats(seen=1, retry=1, failed=1, attempts=5, max_attempts=3)
    assert report.asset_queue == status.QueueStats(seen=0, retry=1, failed=0, attempts=1, max_attempts=1)
    assert report.workers == status.WorkerConfig(workers=4, asset_workers=8, asset_per_host=2, browser_pages=3)
    assert report.history == status.RunHistory(
        completed=2,
        active=1,
        interrupted=1,
        runtime_budget=1,
        pages=10,
        assets=20,
        page_errors=2,
        asset_errors=3,
        skipped=1,
    )
    assert report.chromium is None
    assert report.chromium_telemetry_mode is None
    assert report.log.sitemap_urls == 12
    assert report.finalization is None

    status.print_status(report)
    printed = capsys.readouterr().out
    assert printed.splitlines() == [
        f"Crawl status: {tmp_path}",
        "Workers: 4 page, 8 asset, 2 per host, 3 browser pages",
        "Crawl runs: 2 completed, 1 active, 1 interrupted",
        "Bounded runs: 1 stopped by runtime budget (partial mirrors were not finalized)",
        "Cumulative run work: 10 pages, 20 assets, 1 skipped, 2 page errors, 3 asset errors",
        "Pages: 1 visited, 1 failed, 1 not_found, 1 skipped",
        "Assets: 1 done, 1 failed, 1 skipped",
        "Retries (pages): 1 queued, 1 failed; 5 recorded attempts (max 3)",
        "Pending (pages): 1 queued",
        "Retries (assets): 1 queued, 0 failed; 1 recorded attempts (max 1)",
        "Latest run: 4s",
        "Page completions: 1 over 0s",
        "Asset completions: 2 over 0s",
        "Asset sources: 0 browser-captured, 2 HTTP fallback (1 fallback original)",
        "HTTP fallback protocols: HTTP/1.1 (1 hosts)",
        "Asset tail after last page: 1s",
        "Sitemap URLs collected: 12",
    ]


def test_status_reports_evidence_policy_and_verification(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    connection = _create_state_db(tmp_path)
    _latest_run_log(tmp_path)
    connection.execute(
        "INSERT INTO browser_sessions(run_id, generation, product) VALUES(1, 7, 'Chrome/140')"
    )
    for kind, outcome in (("page", "failed"), ("page", "retry"), ("asset", "success")):
        connection.execute(
            "INSERT INTO capture_attempts(run_id, kind, key, attempt_index, outcome, site_policy_hash,"
            " policy_contributors_json) VALUES(1, ?1, ?2, 1, ?3, 'site-policy', "
            "'[{\"id\":\"shopify\"},{\"id\":\"substack\"}]')",
            (kind, f"https://ex.test/{kind}-{outcome}", outcome),
        )
    # `status` reports the platforms of the newest run, so the detection has to
    # belong to it.
    connection.execute(
        "INSERT INTO platform_detections(run_id, page_key, host, platform, detector_id, evidence)"
        " VALUES((SELECT MAX(id) FROM crawl_runs), 'https://ex.test/', 'ex.test', 'substack',"
        " 'meta-generator', 'substack.com')"
    )
    connection.execute(
        "INSERT INTO verification_runs(id, status, browser_session_id, pages_checked, pages_passed,"
        " pages_failed) VALUES(1, 'failed', 1, 3, 2, 1)"
    )
    connection.execute(
        "INSERT INTO verification_pages(verification_run_id, page_key, status, failure_kind)"
        " VALUES(1, 'https://ex.test/', 'failed', 'external_request')"
    )
    connection.commit()
    connection.close()

    report = status_report(tmp_path, False)

    assert report.evidence == status.EvidenceSummary(
        page_attempts=2,
        asset_attempts=1,
        failed_attempts=1,
        retry_attempts=1,
        browser_generations=1,
    )
    assert report.site_policy is not None
    assert report.site_policy.hash == "site-policy"
    assert report.site_policy.contributors == ["shopify", "substack"]
    assert report.site_policy.platforms == ["substack"]
    assert report.verification is not None
    assert report.verification.status == "failed"
    assert report.verification.external_request_failures == 1
    assert report.verification.browser_generation == 7
    assert report.verification.browser_product == "Chrome/140"

    status.print_status(report)
    printed = capsys.readouterr().out
    assert "Capture evidence: 2 page attempts, 1 asset attempts, 1 browser generations" in printed
    assert "Attempt outcomes: 1 failed, 1 retry records" in printed
    assert "Site policy: site-policy" in printed
    assert "Policy contributors: shopify, substack" in printed
    assert "Detected platforms: substack" in printed
    assert (
        "Latest verification: failed — 3 checked, 2 passed, 1 failed, 1 external dependency failure"
    ) in printed
    assert "Verification browser: generation 7 (Chrome/140)" in printed


def test_status_reports_finalization_when_integrity_json_exists(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    connection = _create_state_db(tmp_path)
    _latest_run_log(tmp_path)
    connection.close()
    diagnostics = tmp_path / "_grab" / "diagnostics"
    diagnostics.mkdir(parents=True)
    (diagnostics / "integrity.json").write_text(
        '{"schema_version":1,"images_converted":2,"images_kept_original":1,"images_skipped":1,'
        '"bytes_saved":42,"broken_local_references":0,"remote_resource_dependencies":0,'
        '"integrity_clean":true}',
        encoding="utf-8",
    )

    report = status_report(tmp_path, False)
    assert report.finalization is not None
    assert report.finalization.integrity_clean is True

    status.print_status(report)
    printed = capsys.readouterr().out
    assert "Finalization: 2 converted, 1 kept, 1 skipped, 42 bytes saved" in printed
    assert "Integrity: clean — 0 broken local refs, 0 remote resource dependencies" in printed


def test_status_cpu_block_reads_chromium_log_and_telemetry_mode(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    connection = _create_state_db(tmp_path)
    _latest_run_log(tmp_path)
    connection.close()
    grab_dir = tmp_path / "_grab"
    (grab_dir / "chromium.log").write_text(
        CHROMIUM_LOG_HEADER
        + "\n"
        + _snapshot_row(timestamp_ms=1000, targets=2, active_tabs=1, processes=7, open_fds=20, cpu_percent=10.0)
        + "\n"
        # 6s of CPU over the 30s interval the sample covers is a 20% bucket.
        + _snapshot_row(
            timestamp_ms=31_000,
            targets=4,
            active_tabs=2,
            processes=7,
            open_fds=22,
            cpu_delta_seconds=6.0,
            cpu_percent=20.0,
        )
        + "\n",
        encoding="utf-8",
    )
    (grab_dir / "chromium-telemetry.meta").write_text("mode=shared-process\n", encoding="utf-8")

    without_cpu = status_report(tmp_path, False)
    assert without_cpu.chromium is None
    status.print_status(without_cpu)
    assert "Chromium" not in capsys.readouterr().out

    report = status_report(tmp_path, True)
    assert report.chromium_telemetry_mode == "shared-process"
    assert report.chromium is not None
    assert report.chromium.snapshots == 2

    status.print_status(report)
    printed = capsys.readouterr().out
    assert "Chromium log: 2 snapshots over 30s" in printed
    assert "final recorded shared-process sample 4 total" in printed
    assert "Chromium CPU distribution: 2 samples" in printed
    assert "Chromium CPU bucket: 30s-60s 20.0%" in printed


def test_status_survives_a_state_db_without_the_run_reason_column(tmp_path: Path) -> None:
    """A pre-v8 ``crawl_runs`` keeps its history instead of failing inspection."""
    grab_dir = tmp_path / "_grab"
    grab_dir.mkdir(parents=True)
    connection = sqlite3.connect(grab_dir / "state.db")
    connection.executescript(
        "CREATE TABLE crawl_runs ("
        " id INTEGER PRIMARY KEY AUTOINCREMENT,"
        " status TEXT NOT NULL DEFAULT 'running',"
        " pages INTEGER NOT NULL DEFAULT 0,"
        " assets INTEGER NOT NULL DEFAULT 0,"
        " page_errors INTEGER NOT NULL DEFAULT 0,"
        " asset_errors INTEGER NOT NULL DEFAULT 0,"
        " skipped INTEGER NOT NULL DEFAULT 0);"
        "INSERT INTO crawl_runs(status, pages, assets, skipped) VALUES('completed', 1, 2, 3);"
    )
    connection.commit()
    connection.close()
    _latest_run_log(tmp_path)

    history = status.load_run_history(sqlite3.connect(grab_dir / "state.db"))
    assert history == status.RunHistory(completed=1, pages=1, assets=2, skipped=3)


def test_status_without_a_state_db_reports_the_failure(tmp_path: Path) -> None:
    """A missing database is reported, not created.

    ``grab status`` only reads; a bare ``sqlite3.connect`` would leave an empty
    ``_grab/state.db`` behind in a mirror that never had one.
    """
    (tmp_path / "_grab").mkdir()
    with pytest.raises(StatusError, match=r"no state\.db found"):
        status_report(tmp_path, False)
    assert not (tmp_path / "_grab" / "state.db").exists(), "status created a database"


def test_status_without_an_output_directory_reports_the_failure(tmp_path: Path) -> None:
    with pytest.raises(StatusError, match=r"no state\.db found"):
        status_report(tmp_path / "absent", False)


def test_print_status_labels_every_section_when_empty(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    """A mirror with an empty manifest still prints a complete, honest summary."""
    connection = _create_state_db(tmp_path)
    connection.execute("DELETE FROM capture_manifest")
    connection.commit()
    connection.close()
    _latest_run_log(tmp_path)

    report = status_report(tmp_path, False)
    status.print_status(report)
    printed = capsys.readouterr().out
    assert "Pages: none" in printed
    assert "Assets: none" in printed
    # Queue state lives in `pages`/`assets`, so it survives an empty manifest.
    assert "Retries (pages): 1 queued, 1 failed; 5 recorded attempts (max 3)" in printed


def test_chromium_snapshot_defaults_are_zero() -> None:
    assert ChromiumSnapshot() == ChromiumSnapshot(
        timestamp_ms=0,
        targets=0,
        page_targets=0,
        worker_targets=0,
        active_tabs=0,
        processes=0,
        open_fds=0,
        process_rss_bytes=0,
        js_heap_used_bytes=0,
        js_heap_total_bytes=0,
        documents=0,
        nodes=0,
        js_event_listeners=0,
        cpu_time_seconds=0.0,
        cpu_delta_seconds=0.0,
        cpu_percent=0.0,
    )
