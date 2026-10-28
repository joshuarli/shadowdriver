"""Tests for :mod:`grab.chromium_telemetry`.

``src/chromium_telemetry.rs``'s ``mod tests`` is ported here, plus the part of
the contract other modules depend on: the two TSV files are read back **by
index** (``src/status.rs`` looks columns up from the header; ``tests/golden.rs``
zips the header with each row), so these tests parse the produced files by
index and assert every column, including the deliberate
``cdp_command_timeouts`` ↔ ``commands_timed_out`` mismatch.
"""

from __future__ import annotations

import asyncio
import math
from dataclasses import fields
from pathlib import Path
from types import SimpleNamespace

import pytest

from grab import chromium_telemetry
from grab.chromium_telemetry import (
    CHROMIUM_LIVE_COLUMNS,
    CHROMIUM_LIVE_HEADER,
    CHROMIUM_LOG_COLUMNS,
    CHROMIUM_LOG_HEADER,
    CHROMIUM_STATS_INTERVAL,
    STRESS_LIVE_TELEMETRY_ENV,
    STRESS_LIVE_TELEMETRY_INTERVAL,
    CdpStats,
    ChromiumLiveStats,
    ChromiumProcessStats,
    ChromiumStats,
    ChromiumTabStartupStats,
    ChromiumTabStats,
    ChromiumTelemetry,
    TelemetryDestination,
    TelemetryError,
    TelemetryMode,
    cpu_sample,
    pool_chromium_live_stats,
    pool_chromium_stats,
)

# The header literals as frozen strings. `src/status.rs` and `tests/golden.rs`
# depend on both the names and their order, so a change must break this test.
EXPECTED_CHROMIUM_LOG_HEADER = (
    "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\t"
    "active_tabs_high_water\tcdp_live_connections\tcdp_live_connections_high_water\t"
    "cdp_tab_connections_created\tcdp_commands\tcdp_pending\tcdp_pending_high_water\t"
    "cdp_pending_lock_contentions\tcdp_pending_lock_wait_ns\tcdp_pending_lock_max_wait_ns\t"
    "cdp_handler_lock_contentions\tcdp_handler_lock_wait_ns\tcdp_handler_lock_max_wait_ns\t"
    "cdp_bytes_sent\tcdp_bytes_received\tcdp_largest_received_message_bytes\tcdp_write_queue_depth\t"
    "cdp_write_queue_high_water\tcdp_response_body_commands\tcdp_response_body_bytes\t"
    "cdp_response_body_in_flight\tcdp_response_body_in_flight_high_water\tcdp_json_parse_ns\t"
    "cdp_json_parse_max_ns\tcdp_command_timeouts\tcdp_dropped_responses\tcdp_dropped_events\t"
    "cdp_late_responses\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\t"
    "process_rss_reports\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\t"
    "nodes\tjs_event_listeners\tcpu_time_seconds\tcpu_delta_seconds\tcpu_percent\tprocess_type\t"
    "pid\tprocess_cpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes"
)

EXPECTED_CHROMIUM_LIVE_HEADER = (
    "timestamp_ms\tactive_tabs\tactive_tabs_high_water\ttab_startup_concurrency\ttab_startups_started\t"
    "tab_startups_completed\ttab_startups_failed\ttab_startups_in_flight\ttab_startup_queue_wait_ns\t"
    "tab_target_create_ns\ttab_websocket_connect_ns\ttab_target_attach_ns\ttab_target_preparation_ns\t"
    "cdp_live_connections\tcdp_tab_connections_created\tcdp_pending\tcdp_pending_high_water\t"
    "chromium_processes\tchromium_process_cpu_seconds\tchromium_process_rss_bytes"
)


class _BrowserError(Exception):
    """Stand-in for the binding's ``BrowserError``: the port reads ``kind``."""

    def __init__(self, kind: str, message: str) -> None:
        super().__init__(message)
        self.kind = kind


class _FakePool:
    """Stands in for ``shadowdriver.Pool``; only the two adapter methods matter."""

    def __init__(
        self,
        *,
        stats: object | None = None,
        live: object | None = None,
        error: Exception | None = None,
        gate: asyncio.Event | None = None,
    ) -> None:
        self._stats = stats
        self._live = live
        self._error = error
        self._gate = gate
        self.stats_calls = 0
        self.live_calls = 0

    async def chromium_stats(self) -> object | None:
        self.stats_calls += 1
        if self._gate is not None:
            await self._gate.wait()
        if self._error is not None:
            raise self._error
        return self._stats

    async def chromium_live_stats(self) -> object:
        self.live_calls += 1
        return self._live


def _destination(root: Path, index: int) -> TelemetryDestination:
    return TelemetryDestination(site_index=index, state_path=root / f"site{index}" / "_grab" / "state.db")


def _read(path: Path) -> tuple[str, list[list[str]]]:
    """Read a TSV back the way ``status.py`` and ``golden.rs`` do: by index."""
    lines = path.read_text(encoding="utf-8").splitlines()
    return lines[0], [line.split("\t") for line in lines[1:]]


def _stats(cpu: float, pid: int) -> ChromiumStats:
    """The closure used by the Rust test, as a builder."""
    return ChromiumStats(
        target_count=0,
        page_target_count=0,
        worker_target_count=0,
        active_tab_count=0,
        active_tab_high_water=0,
        tab_startup=ChromiumTabStartupStats(),
        cdp=CdpStats(),
        open_fd_count=None,
        processes=(
            ChromiumProcessStats(process_type="browser", pid=pid, cpu_time_seconds=cpu),
        ),
        tabs=(),
    )


def _rich_stats() -> ChromiumStats:
    """Distinctive values in every serialized column."""
    return ChromiumStats(
        target_count=3,
        page_target_count=2,
        worker_target_count=1,
        active_tab_count=5,
        active_tab_high_water=7,
        tab_startup=ChromiumTabStartupStats(),
        cdp=CdpStats(
            live_connections=11,
            live_connections_high_water=13,
            tab_connections_created=17,
            commands_started=19,
            commands_timed_out=23,
            pending_commands=29,
            pending_commands_high_water=31,
            pending_lock_contentions=37,
            pending_lock_wait_ns=41,
            pending_lock_max_wait_ns=43,
            handler_lock_contentions=47,
            handler_lock_wait_ns=53,
            handler_lock_max_wait_ns=59,
            bytes_sent=61,
            bytes_received=67,
            largest_received_message_bytes=71,
            write_queue_depth=73,
            write_queue_high_water=79,
            response_body_commands=83,
            response_body_bytes=89,
            response_body_in_flight=97,
            response_body_in_flight_high_water=101,
            json_parse_ns=103,
            json_parse_max_ns=107,
            dropped_responses=109,
            dropped_events=113,
            late_responses=127,
        ),
        open_fd_count=131,
        processes=(
            ChromiumProcessStats(
                process_type="browser", pid=7, cpu_time_seconds=10.5, memory_bytes=1024, rss_bytes=2048
            ),
            ChromiumProcessStats(process_type="renderer", pid=8),
        ),
        tabs=(
            ChromiumTabStats(
                target_id="tab-1",
                url="https://example.com/",
                heap_used_bytes=4096,
                heap_total_bytes=8192,
                documents=3,
                nodes=5,
                js_event_listeners=6,
            ),
        ),
    )


def _rich_live_stats() -> ChromiumLiveStats:
    return ChromiumLiveStats(
        active_tab_count=5,
        active_tab_high_water=7,
        tab_startup=ChromiumTabStartupStats(
            concurrency_limit=4,
            started=5,
            completed=6,
            failed=7,
            in_flight=8,
            queue_wait_ns=9,
            target_create_ns=10,
            websocket_connect_ns=11,
            target_attach_ns=12,
            target_preparation_ns=13,
        ),
        cdp=CdpStats(live_connections=11, tab_connections_created=17, pending_commands=29, pending_commands_high_water=31),
        browser_process_count=2,
        browser_process_cpu_seconds=10.5,
        browser_process_rss_bytes=2048,
    )


# ---------------------------------------------------------------------------
# Ported from src/chromium_telemetry.rs
# ---------------------------------------------------------------------------


def test_cpu_sample_ignores_first_sample_and_pid_reset() -> None:
    previous: dict[int, float] = {}
    assert cpu_sample(_stats(10.0, 1), previous, 5.0) == (10.0, 0.0, 0.0)
    assert cpu_sample(_stats(11.0, 1), previous, 5.0) == (11.0, 1.0, 20.0)
    assert cpu_sample(_stats(0.5, 1), previous, 5.0)[1] == 0.0


@pytest.mark.parametrize("elapsed", [0.0, math.inf, math.nan])
def test_cpu_sample_treats_a_non_normal_elapsed_as_zero_percent(elapsed: float) -> None:
    previous: dict[int, float] = {}
    cpu_sample(_stats(10.0, 1), previous, elapsed)
    assert cpu_sample(_stats(11.0, 1), previous, elapsed) == (11.0, 1.0, 0.0)


def test_cpu_sample_skips_processes_without_a_cpu_time() -> None:
    previous: dict[int, float] = {}
    stats = ChromiumStats(
        target_count=0,
        page_target_count=0,
        worker_target_count=0,
        active_tab_count=0,
        active_tab_high_water=0,
        tab_startup=ChromiumTabStartupStats(),
        cdp=CdpStats(),
        open_fd_count=None,
        processes=(
            ChromiumProcessStats(process_type="browser", pid=1, cpu_time_seconds=4.0),
            ChromiumProcessStats(process_type="gpu", pid=2),
        ),
        tabs=(),
    )
    assert cpu_sample(stats, previous, 2.0) == (4.0, 0.0, 0.0)
    assert previous == {1: 4.0}


# ---------------------------------------------------------------------------
# chromium.log: the by-index contract
# ---------------------------------------------------------------------------


async def test_chromium_log_columns_by_index(tmp_path: Path) -> None:
    destination = _destination(tmp_path, 0)
    pool = _FakePool(stats=_rich_stats())
    telemetry = ChromiumTelemetry.start(pool, [destination])
    await telemetry.complete_site(0)
    await telemetry.shutdown()

    header, rows = _read(destination.state_path.parent / "chromium.log")
    assert header == CHROMIUM_LOG_HEADER == EXPECTED_CHROMIUM_LOG_HEADER
    assert len(CHROMIUM_LOG_COLUMNS) == 56
    assert all(len(row) == 56 for row in rows)
    # Two sample groups: one as soon as the owner starts (the first interval
    # tick is immediate) and one at the completion acknowledgement.
    assert len(rows) == 8
    snapshot, browser, renderer, tab = rows[:4]
    assert [row[1] for row in rows[:4]] == ["snapshot", "process", "process", "tab"]
    # One sample group shares one timestamp.
    assert snapshot[0].isdigit()
    assert {row[0] for row in rows[:4]} == {snapshot[0]}

    expected = {
        1: "snapshot",
        2: "3",  # targets
        3: "2",  # page_targets
        4: "1",  # worker_targets
        5: "5",  # active_tabs
        6: "7",  # active_tabs_high_water
        7: "11",  # cdp_live_connections
        8: "13",  # cdp_live_connections_high_water
        9: "17",  # cdp_tab_connections_created
        10: "19",  # cdp_commands <- CdpStats.commands_started
        11: "29",  # cdp_pending
        12: "31",  # cdp_pending_high_water
        13: "37",  # cdp_pending_lock_contentions
        14: "41",  # cdp_pending_lock_wait_ns
        15: "43",  # cdp_pending_lock_max_wait_ns
        16: "47",  # cdp_handler_lock_contentions
        17: "53",  # cdp_handler_lock_wait_ns
        18: "59",  # cdp_handler_lock_max_wait_ns
        19: "61",  # cdp_bytes_sent
        20: "67",  # cdp_bytes_received
        21: "71",  # cdp_largest_received_message_bytes
        22: "73",  # cdp_write_queue_depth
        23: "79",  # cdp_write_queue_high_water
        24: "83",  # cdp_response_body_commands
        25: "89",  # cdp_response_body_bytes
        26: "97",  # cdp_response_body_in_flight
        27: "101",  # cdp_response_body_in_flight_high_water
        28: "103",  # cdp_json_parse_ns
        29: "107",  # cdp_json_parse_max_ns
        # The header says `cdp_command_timeouts`; the value is the scalar
        # `commands_timed_out`. The mismatch is deliberate and load-bearing.
        30: "23",
        31: "109",  # cdp_dropped_responses
        32: "113",  # cdp_dropped_events
        33: "127",  # cdp_late_responses
        34: "2",  # processes
        35: "131",  # open_fds
        36: "1",  # process_memory_reports (only the browser reports one)
        37: "1024",  # process_memory_bytes
        38: "1",  # process_rss_reports
        39: "2048",  # process_rss_bytes
        40: "4096",  # js_heap_used_bytes
        41: "8192",  # js_heap_total_bytes
        42: "3",  # documents
        43: "5",  # nodes
        44: "6",  # js_event_listeners
        45: "10.5",  # cpu_time_seconds
        46: "0",  # cpu_delta_seconds (first sample)
        47: "0",  # cpu_percent (first sample)
    }
    for index, value in expected.items():
        assert snapshot[index] == value, CHROMIUM_LOG_COLUMNS[index]
    assert snapshot[48:] == [""] * 8  # the snapshot rows leave the per-process and per-tab columns empty

    assert browser[:2] == [snapshot[0], "process"]
    assert browser[2:48] == [""] * 46
    assert browser[48:52] == ["browser", "7", "10.5", "2048"]
    assert browser[52:] == [""] * 4
    assert renderer[2:48] == [""] * 46
    assert renderer[48:52] == ["renderer", "8", "", ""]  # absent cpu/rss stay empty
    assert renderer[52:] == [""] * 4

    assert tab[2:52] == [""] * 50
    assert tab[52:] == ["tab-1", "https://example.com/", "4096", "8192"]


async def test_chromium_log_is_appended_with_the_header_written_once(tmp_path: Path) -> None:
    first, second = _destination(tmp_path, 0), _destination(tmp_path, 1)
    telemetry = ChromiumTelemetry.start(_FakePool(stats=_rich_stats()), [first, second])
    # Site 1 has not finished by the first completion and is sampled again.
    await telemetry.complete_site(0)
    await telemetry.complete_site(1)
    await telemetry.shutdown()
    path = second.state_path.parent / "chromium.log"
    text = path.read_text(encoding="utf-8")
    assert text.count(CHROMIUM_LOG_HEADER) == 1
    assert text.endswith("\n")
    header, rows = _read(path)
    assert header == CHROMIUM_LOG_HEADER
    # Three samples, each with its snapshot/process/tab group: the owner's
    # immediate first sample, the first completion, then site 1 alone.
    assert [row[1] for row in rows] == ["snapshot", "process", "process", "tab"] * 3
    _, first_rows = _read(first.state_path.parent / "chromium.log")
    assert len(first_rows) == 8


async def test_tab_fields_cannot_break_the_column_count(tmp_path: Path) -> None:
    destination = _destination(tmp_path, 0)
    stats = ChromiumStats(
        target_count=0,
        page_target_count=0,
        worker_target_count=0,
        active_tab_count=1,
        active_tab_high_water=1,
        tab_startup=ChromiumTabStartupStats(),
        cdp=CdpStats(),
        open_fd_count=None,
        processes=(),
        tabs=(ChromiumTabStats(target_id="tab\t1", url="https://example.com/a\nb\rc"),),
    )
    telemetry = ChromiumTelemetry.start(_FakePool(stats=stats), [destination])
    await telemetry.complete_site(0)
    await telemetry.shutdown()
    _, rows = _read(destination.state_path.parent / "chromium.log")
    tab = rows[-1]
    assert len(tab) == 56
    assert tab[52:] == ["tab 1", "https://example.com/a b c", "", ""]


# ---------------------------------------------------------------------------
# chromium-live.tsv: the by-index contract
# ---------------------------------------------------------------------------


async def test_chromium_live_columns_by_index(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv(STRESS_LIVE_TELEMETRY_ENV, "1")
    destination = _destination(tmp_path, 0)
    pool = _FakePool(stats=_rich_stats(), live=_rich_live_stats())
    telemetry = ChromiumTelemetry.start(pool, [destination])
    await asyncio.sleep(STRESS_LIVE_TELEMETRY_INTERVAL * 3.5)
    await telemetry.shutdown()

    header, rows = _read(destination.state_path.parent / "chromium-live.tsv")
    assert header == CHROMIUM_LIVE_HEADER == EXPECTED_CHROMIUM_LIVE_HEADER
    assert len(CHROMIUM_LIVE_COLUMNS) == 20
    assert len(rows) >= 2
    assert all(len(row) == 20 for row in rows)
    expected = {
        1: "5",  # active_tabs
        2: "7",  # active_tabs_high_water
        3: "4",  # tab_startup_concurrency
        4: "5",  # tab_startups_started
        5: "6",  # tab_startups_completed
        6: "7",  # tab_startups_failed
        7: "8",  # tab_startups_in_flight
        8: "9",  # tab_startup_queue_wait_ns
        9: "10",  # tab_target_create_ns
        10: "11",  # tab_websocket_connect_ns
        11: "12",  # tab_target_attach_ns
        12: "13",  # tab_target_preparation_ns
        13: "11",  # cdp_live_connections
        14: "17",  # cdp_tab_connections_created
        15: "29",  # cdp_pending
        16: "31",  # cdp_pending_high_water
        17: "2",  # chromium_processes
        18: "10.5",  # chromium_process_cpu_seconds
        19: "2048",  # chromium_process_rss_bytes
    }
    for row in rows:
        assert row[0].isdigit()
        for index, value in expected.items():
            assert row[index] == value, CHROMIUM_LIVE_COLUMNS[index]


@pytest.mark.parametrize("value", ["1", ""])
async def test_stress_live_sampling_is_enabled_by_the_variable_being_set(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, value: str
) -> None:
    # Rust uses `var_os(..).is_some()`, so even an empty value enables it.
    monkeypatch.setenv(STRESS_LIVE_TELEMETRY_ENV, value)
    destination = _destination(tmp_path, 0)
    telemetry = ChromiumTelemetry.start(_FakePool(stats=_rich_stats(), live=_rich_live_stats()), [destination])
    await asyncio.sleep(STRESS_LIVE_TELEMETRY_INTERVAL * 2.5)
    await telemetry.shutdown()
    assert (destination.state_path.parent / "chromium-live.tsv").is_file()


async def test_live_sampling_is_off_without_the_variable(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv(STRESS_LIVE_TELEMETRY_ENV, raising=False)
    destination = _destination(tmp_path, 0)
    pool = _FakePool(stats=_rich_stats(), live=_rich_live_stats())
    telemetry = ChromiumTelemetry.start(pool, [destination])
    await telemetry.complete_site(0)
    await telemetry.shutdown()
    assert not (destination.state_path.parent / "chromium-live.tsv").exists()
    assert pool.live_calls == 0


def test_sampling_intervals_match_the_rust_constants() -> None:
    assert CHROMIUM_STATS_INTERVAL == 5.0
    assert STRESS_LIVE_TELEMETRY_INTERVAL == 0.1
    assert STRESS_LIVE_TELEMETRY_ENV == "GRAB_STRESS_LIVE_TELEMETRY"


# ---------------------------------------------------------------------------
# Mode, acknowledgements, and failure handling
# ---------------------------------------------------------------------------


async def test_mode_is_recorded_in_the_meta_file(tmp_path: Path) -> None:
    single = _destination(tmp_path, 0)
    telemetry = ChromiumTelemetry.start(_FakePool(stats=_rich_stats()), [single])
    assert telemetry.mode is TelemetryMode.SINGLE_SITE_PROCESS
    await telemetry.complete_site(0)
    await telemetry.shutdown()
    meta = single.state_path.parent / "chromium-telemetry.meta"
    assert meta.read_text(encoding="utf-8") == "mode=single-site-process\n"
    assert TelemetryMode.SINGLE_SITE_PROCESS.as_str() == "single-site-process"
    assert TelemetryMode.SHARED_PROCESS.as_str() == "shared-process"

    first, second = _destination(tmp_path / "shared", 0), _destination(tmp_path / "shared", 1)
    pool = _FakePool(stats=_rich_stats(), live=_rich_live_stats())
    shared = ChromiumTelemetry.start(pool, [second, first])
    assert shared.mode is TelemetryMode.SHARED_PROCESS
    await shared.complete_site(0)
    await shared.complete_site(1)
    await shared.shutdown()
    for destination in (first, second):
        meta = destination.state_path.parent / "chromium-telemetry.meta"
        assert meta.read_text(encoding="utf-8") == "mode=shared-process\n"


async def test_completion_is_an_ack_boundary_for_one_site_only(tmp_path: Path) -> None:
    first, second = _destination(tmp_path, 0), _destination(tmp_path, 1)
    pool = _FakePool(stats=_rich_stats())
    telemetry = ChromiumTelemetry.start(pool, [first, second])
    await asyncio.sleep(0.05)  # let the owner's immediate first sample land

    # Both sites are active, so one process sample lands in both logs.
    await telemetry.complete_site(0)
    assert pool.stats_calls == 2
    _, after_first = _read(first.state_path.parent / "chromium.log")
    _, after_second = _read(second.state_path.parent / "chromium.log")
    assert [row[1] for row in after_first] == ["snapshot", "process", "process", "tab"] * 2
    assert [row[1] for row in after_second] == ["snapshot", "process", "process", "tab"] * 2

    # Site 0 is retired; site 1 keeps sampling.
    await telemetry.complete_site(1)
    assert pool.stats_calls == 3
    _, still_first = _read(first.state_path.parent / "chromium.log")
    _, still_second = _read(second.state_path.parent / "chromium.log")
    assert len(still_first) == len(after_first)
    assert len(still_second) == len(after_second) + 4
    await telemetry.shutdown()


async def test_completions_queued_together_collapse_into_one_sample(tmp_path: Path) -> None:
    first, second = _destination(tmp_path, 0), _destination(tmp_path, 1)
    pool = _FakePool(stats=_rich_stats())
    telemetry = ChromiumTelemetry.start(pool, [first, second])
    await asyncio.sleep(0.05)  # let the owner's immediate first sample land
    before = pool.stats_calls

    # Both completions are enqueued before the owner drains its channel, so the
    # owner observes both at once and writes one sample group for each.
    await asyncio.gather(telemetry.complete_site(0), telemetry.complete_site(1))
    assert pool.stats_calls == before + 1
    await telemetry.shutdown()


async def test_pool_closed_is_swallowed(tmp_path: Path) -> None:
    destination = _destination(tmp_path, 0)
    pool = _FakePool(error=_BrowserError("pool_closed", "browser pool closed"))
    telemetry = ChromiumTelemetry.start(pool, [destination])
    # A runtime-budget stop closes the pool on purpose: no sample is written,
    # but nothing here may be recast as an infrastructure failure.
    await telemetry.complete_site(0)
    await telemetry.shutdown()
    assert not (destination.state_path.parent / "chromium.log").exists()
    assert chromium_telemetry.is_pool_closed(_BrowserError("pool_closed", "x"))


async def test_pool_closed_exception_class_seam(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    class _ClosedError(Exception):
        pass

    monkeypatch.setattr(chromium_telemetry, "POOL_CLOSED_ERRORS", (_ClosedError,))
    destination = _destination(tmp_path, 0)
    telemetry = ChromiumTelemetry.start(_FakePool(error=_ClosedError("gone")), [destination])
    await telemetry.complete_site(0)
    await telemetry.shutdown()


async def test_other_pool_failures_surface_with_the_rust_message(tmp_path: Path) -> None:
    destination = _destination(tmp_path, 0)
    pool = _FakePool(error=RuntimeError("boom"))
    telemetry = ChromiumTelemetry.start(pool, [destination])
    await asyncio.sleep(0.05)  # the owner's first sample fails and the owner stops
    assert pool.stats_calls == 1
    # `try_send` fails once the owner is gone, exactly like a dropped channel.
    with pytest.raises(TelemetryError, match="Chromium telemetry owner is unavailable"):
        await telemetry.complete_site(0)
    # The owner's own failure is reported once, and not swallowed.
    with pytest.raises(TelemetryError, match="could not collect Chromium resource snapshot: boom"):
        await telemetry.shutdown()


async def test_a_completion_queued_while_the_owner_stops_is_refused(tmp_path: Path) -> None:
    destination = _destination(tmp_path, 0)
    gate = asyncio.Event()
    pool = _FakePool(error=RuntimeError("boom"), gate=gate)
    telemetry = ChromiumTelemetry.start(pool, [destination])

    # The owner is blocked inside its first sample when the completion is
    # enqueued, so the message is never drained and its acknowledgement sender
    # is dropped when the owner stops — the same path as Rust dropping the
    # receiver with a message still in the channel.
    completion = asyncio.ensure_future(telemetry.complete_site(0))
    await asyncio.sleep(0)
    gate.set()
    with pytest.raises(TelemetryError, match="Chromium telemetry owner stopped before site completion"):
        await completion


async def test_a_completion_after_the_owner_stopped_is_refused(tmp_path: Path) -> None:
    destination = _destination(tmp_path, 0)
    telemetry = ChromiumTelemetry.start(_FakePool(stats=_rich_stats(), error=None), [destination])
    await telemetry.shutdown()
    with pytest.raises(TelemetryError, match="Chromium telemetry owner is unavailable"):
        await telemetry.complete_site(0)


# ---------------------------------------------------------------------------
# The shadowdriver adapter
# ---------------------------------------------------------------------------


def _binding_cdp() -> SimpleNamespace:
    return SimpleNamespace(**{field.name: index for index, field in enumerate(fields(CdpStats), start=1)})


def _binding_snapshot() -> SimpleNamespace:
    return SimpleNamespace(
        target_count=1,
        page_target_count=1,
        worker_target_count=0,
        active_tab_count=2,
        active_tab_high_water=3,
        tab_startup=SimpleNamespace(
            concurrency_limit=4,
            started=5,
            completed=6,
            failed=7,
            in_flight=8,
            queue_wait_ns=9,
            target_create_ns=10,
            websocket_connect_ns=11,
            target_attach_ns=12,
            target_preparation_ns=13,
        ),
        cdp=_binding_cdp(),
        open_fd_count=None,
        processes=[
            SimpleNamespace(process_type="browser", pid=1, cpu_time_seconds=2.5, memory_bytes=3, rss_bytes=4)
        ],
        tabs=[
            SimpleNamespace(
                target_id="t",
                url="u",
                heap_used_bytes=5,
                heap_total_bytes=6,
                documents=7,
                nodes=8,
                js_event_listeners=9,
            )
        ],
    )


async def test_the_adapter_reads_the_binding_shape() -> None:
    adapted = await pool_chromium_stats(_FakePool(stats=_binding_snapshot()))
    assert isinstance(adapted, ChromiumStats)
    assert (adapted.target_count, adapted.page_target_count, adapted.worker_target_count) == (1, 1, 0)
    assert adapted.cdp.commands_timed_out == 5  # the fifth binding field
    assert adapted.open_fd_count is None
    assert adapted.processes == (
        ChromiumProcessStats(
            process_type="browser", pid=1, cpu_time_seconds=2.5, memory_bytes=3, rss_bytes=4
        ),
    )
    assert adapted.tabs[0].js_event_listeners == 9
    assert await pool_chromium_stats(_FakePool(stats=None)) is None


async def test_the_adapter_reports_a_missing_binding_field() -> None:
    snapshot = _binding_snapshot()
    del snapshot.cdp.pending_commands_high_water
    with pytest.raises(TelemetryError, match="has no 'pending_commands_high_water'"):
        await pool_chromium_stats(_FakePool(stats=snapshot))


async def test_the_adapter_maps_the_live_snapshot() -> None:
    live = SimpleNamespace(
        active_tab_count=2,
        active_tab_high_water=3,
        tab_startup=SimpleNamespace(
            concurrency_limit=4,
            started=5,
            completed=6,
            failed=7,
            in_flight=8,
            queue_wait_ns=9,
            target_create_ns=10,
            websocket_connect_ns=11,
            target_attach_ns=12,
            target_preparation_ns=13,
        ),
        cdp=_binding_cdp(),
        browser_process_count=14,
        browser_process_cpu_seconds=15.5,
        browser_process_rss_bytes=16,
    )
    adapted = await pool_chromium_live_stats(_FakePool(live=live))
    assert isinstance(adapted, ChromiumLiveStats)
    assert adapted.browser_process_cpu_seconds == 15.5
    assert adapted.browser_process_rss_bytes == 16
    assert adapted.tab_startup.target_preparation_ns == 13
