"""Process-owned Chromium resource telemetry.

Port of ``src/chromium_telemetry.rs``. A batch owns one browser process, so
Chromium telemetry is coordinated here rather than emitted from individual
site runs: one owner task samples the pool, serializes every file write onto a
single blocking executor thread, and removes a site only after its final
sample is durably appended.

Two mechanisms are asyncio-native rather than one-for-one translations:

* ``shadowdriver::rt::spawn_blocking`` becomes one
  :class:`~concurrent.futures.ThreadPoolExecutor` owned by the sampling task.
  Every TSV write for every site goes through it, so file I/O never blocks the
  event loop and samples cannot interleave inside a file.
* ``async_channel`` + ``oneshot`` become :class:`asyncio.Queue` plus
  :class:`asyncio.Future` acknowledgements. The observable contract is
  unchanged: ``complete_site`` resolves only after that site's final row has
  been written, and a batch of completions already queued collapses into one
  sample.

The two TSV schemas are a wire contract: ``status.py`` and the golden tests
parse ``chromium.log`` / ``chromium-live.tsv`` *by index*, so
:data:`CHROMIUM_LOG_COLUMNS` and :data:`CHROMIUM_LIVE_COLUMNS` are pinned
against ``append_chromium_stats`` / ``append_chromium_live_stats`` in the Rust
source. Note the deliberate mismatch ``cdp_command_timeouts`` (header) versus
``commands_timed_out`` (the source field and :class:`CdpStats`); it is
preserved on purpose.

Every write also stamps ``_grab/chromium-telemetry.meta`` with the process
mode, because the file is shared-process evidence: each active site receives
the same sample and records whether that sample came from a single-site or a
shared browser process.

Cadence comes from :class:`grab.runtime.Interval`, whose first tick is
immediate — ``runtime::interval`` seeds ``next`` with ``Instant::now()``
(``src/runtime.rs:89``). So an owner samples once as soon as it starts, then
every :data:`CHROMIUM_STATS_INTERVAL` (or, under
:data:`STRESS_LIVE_TELEMETRY_ENV`, writes a ``chromium-live.tsv`` row every
:data:`STRESS_LIVE_TELEMETRY_INTERVAL`).
"""

from __future__ import annotations

import asyncio
import contextlib
import decimal
import enum
import math
import os
import sys
import time
from collections.abc import Awaitable, Iterable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Protocol, TextIO

from grab.runtime import Interval

__all__ = [
    "CHROMIUM_LIVE_COLUMNS",
    "CHROMIUM_LIVE_FILE",
    "CHROMIUM_LIVE_HEADER",
    "CHROMIUM_LOG_COLUMNS",
    "CHROMIUM_LOG_FILE",
    "CHROMIUM_LOG_HEADER",
    "CHROMIUM_STATS_INTERVAL",
    "CHROMIUM_TELEMETRY_META_FILE",
    "POOL_CLOSED_ERRORS",
    "POOL_CLOSED_KIND",
    "STRESS_LIVE_TELEMETRY_ENV",
    "STRESS_LIVE_TELEMETRY_INTERVAL",
    "CdpStats",
    "ChromiumLiveStats",
    "ChromiumPool",
    "ChromiumProcessStats",
    "ChromiumStats",
    "ChromiumTabStartupStats",
    "ChromiumTabStats",
    "ChromiumTelemetry",
    "PoolClosedError",
    "TelemetryDestination",
    "TelemetryError",
    "TelemetryMode",
    "cpu_sample",
    "is_pool_closed",
    "pool_chromium_live_stats",
    "pool_chromium_stats",
]

# ``config::CHROMIUM_STATS_INTERVAL`` — the steady-state sampling cadence.
CHROMIUM_STATS_INTERVAL = 5.0

# Any value (including the empty string) enables the CDP-free high-frequency
# sampler, matching ``std::env::var_os(...).is_some()``.
STRESS_LIVE_TELEMETRY_ENV = "GRAB_STRESS_LIVE_TELEMETRY"
STRESS_LIVE_TELEMETRY_INTERVAL = 0.1

CHROMIUM_LOG_FILE = "chromium.log"
CHROMIUM_LIVE_FILE = "chromium-live.tsv"
CHROMIUM_TELEMETRY_META_FILE = "chromium-telemetry.meta"

# Column lists copied verbatim from the Rust header literals. Do not reorder:
# consumers index into these rows positionally.
CHROMIUM_LOG_HEADER = (
    "timestamp_ms\tkind\ttargets\tpage_targets\tworker_targets\tactive_tabs\tactive_tabs_high_water\t"
    "cdp_live_connections\tcdp_live_connections_high_water\tcdp_tab_connections_created\tcdp_commands\t"
    "cdp_pending\tcdp_pending_high_water\tcdp_pending_lock_contentions\tcdp_pending_lock_wait_ns\t"
    "cdp_pending_lock_max_wait_ns\tcdp_handler_lock_contentions\tcdp_handler_lock_wait_ns\t"
    "cdp_handler_lock_max_wait_ns\tcdp_bytes_sent\tcdp_bytes_received\tcdp_largest_received_message_bytes\t"
    "cdp_write_queue_depth\tcdp_write_queue_high_water\tcdp_response_body_commands\tcdp_response_body_bytes\t"
    "cdp_response_body_in_flight\tcdp_response_body_in_flight_high_water\tcdp_json_parse_ns\t"
    "cdp_json_parse_max_ns\tcdp_command_timeouts\tcdp_dropped_responses\tcdp_dropped_events\t"
    "cdp_late_responses\tprocesses\topen_fds\tprocess_memory_reports\tprocess_memory_bytes\t"
    "process_rss_reports\tprocess_rss_bytes\tjs_heap_used_bytes\tjs_heap_total_bytes\tdocuments\tnodes\t"
    "js_event_listeners\tcpu_time_seconds\tcpu_delta_seconds\tcpu_percent\tprocess_type\tpid\t"
    "process_cpu_time_seconds\tprocess_rss_bytes\ttarget_id\turl\theap_used_bytes\theap_total_bytes"
)
CHROMIUM_LOG_COLUMNS = tuple(CHROMIUM_LOG_HEADER.split("\t"))

CHROMIUM_LIVE_HEADER = (
    "timestamp_ms\tactive_tabs\tactive_tabs_high_water\ttab_startup_concurrency\ttab_startups_started\t"
    "tab_startups_completed\ttab_startups_failed\ttab_startups_in_flight\ttab_startup_queue_wait_ns\t"
    "tab_target_create_ns\ttab_websocket_connect_ns\ttab_target_attach_ns\ttab_target_preparation_ns\t"
    "cdp_live_connections\tcdp_tab_connections_created\tcdp_pending\tcdp_pending_high_water\t"
    "chromium_processes\tchromium_process_cpu_seconds\tchromium_process_rss_bytes"
)
CHROMIUM_LIVE_COLUMNS = tuple(CHROMIUM_LIVE_HEADER.split("\t"))

# A snapshot row carries the scalar columns only; the process-only and
# tab-only trailing columns stay empty so every row of a sample group has the
# same width as the header. The leading blocks are the widths each specialized
# row pads across to reach its own columns.
_SNAPSHOT_TRAILING_COLUMNS = len(CHROMIUM_LOG_COLUMNS) - 48
_PROCESS_LEADING_COLUMNS = 46
_PROCESS_TRAILING_COLUMNS = 4
_TAB_LEADING_COLUMNS = 50


class TelemetryError(Exception):
    """A Chromium telemetry failure.

    The Rust side returns ``Result<(), String>`` from its sampling task; the
    port raises this exception with the same message text so callers can report
    it without depending on the port's internals.
    """


class TelemetryMode(enum.Enum):
    """Whether one browser process serves one site or several."""

    SINGLE_SITE_PROCESS = "single-site-process"
    SHARED_PROCESS = "shared-process"

    def as_str(self) -> str:
        """Wire spelling, read back by ``status.py`` from the meta file."""
        return self.value


@dataclass(frozen=True, slots=True)
class TelemetryDestination:
    """One site's telemetry sink: its index and the ``_grab/state.db`` path."""

    site_index: int
    state_path: Path


class PoolClosedError(Exception):
    """The browser pool was closed on purpose (e.g. a runtime-budget stop).

    Raised by the pool adapters below and the only pool error the samplers
    swallow: a budget stop must not be recast as an infrastructure failure.
    """


# ``BrowserError.kind`` for an intentional close (the binding exposes
# ``BrowserError`` as one exception class carrying a ``kind`` string).
POOL_CLOSED_KIND = "pool_closed"

# Seam for a binding that ships a dedicated exception class instead of a
# ``kind``. Fill this in — nothing else in the module needs to change.
POOL_CLOSED_ERRORS: tuple[type[BaseException], ...] = ()


def is_pool_closed(error: BaseException) -> bool:
    """Whether a shadowdriver error means the pool was closed intentionally."""
    return isinstance(error, POOL_CLOSED_ERRORS) or getattr(error, "kind", None) == POOL_CLOSED_KIND


# ---------------------------------------------------------------------------
# shadowdriver adapter
#
# This is the only code that knows the binding's snapshot shape. The binding
# being added concurrently exposes ``Pool.chromium_stats() -> ChromiumStats |
# None`` and ``Pool.chromium_live_stats() -> ChromiumLiveStats`` as dataclasses
# whose field names are the original struct fields in snake_case.
# If a name lands differently, adjust the ``_adapt_*`` functions only: the
# samplers and the TSV writers speak the dataclasses below.
# ---------------------------------------------------------------------------


class ChromiumPool(Protocol):
    """The slice of ``shadowdriver.Pool`` this module consumes."""

    def chromium_stats(self) -> Awaitable[object | None]:
        """One CDP-collected snapshot, or ``None`` when no browser is running."""
        ...

    def chromium_live_stats(self) -> Awaitable[object]:
        """One CDP-free snapshot read from pool-owned state only."""
        ...


async def pool_chromium_stats(pool: ChromiumPool) -> ChromiumStats | None:
    """Adapter for ``Pool.chromium_stats()``.

    Returns ``None`` when the binding reports no browser. Raises
    :class:`PoolClosedError` when the binding reports an intentional close, so the
    samplers have exactly one error to recognize.
    """
    try:
        snapshot = await pool.chromium_stats()
    except Exception as error:
        if is_pool_closed(error):
            raise PoolClosedError(str(error)) from error
        raise
    return None if snapshot is None else _adapt_stats(snapshot)


async def pool_chromium_live_stats(pool: ChromiumPool) -> ChromiumLiveStats:
    """Adapter for ``Pool.chromium_live_stats()``. See :func:`pool_chromium_stats`."""
    try:
        return _adapt_live_stats(await pool.chromium_live_stats())
    except Exception as error:
        if is_pool_closed(error):
            raise PoolClosedError(str(error)) from error
        raise


def _attribute(source: object, name: str) -> object:
    try:
        return getattr(source, name)
    except AttributeError as error:
        raise TelemetryError(
            f"Chromium telemetry snapshot has no {name!r}; the shadowdriver binding shape changed"
        ) from error


def _int(source: object, name: str) -> int:
    value = _attribute(source, name)
    if not isinstance(value, int):
        raise TelemetryError(f"Chromium telemetry field {name!r} must be an int, got {type(value).__name__}")
    return value


def _optional_int(source: object, name: str) -> int | None:
    value = _attribute(source, name)
    if value is None:
        return None
    if not isinstance(value, int):
        raise TelemetryError(f"Chromium telemetry field {name!r} must be an int or None, got {type(value).__name__}")
    return value


def _optional_float(source: object, name: str) -> float | None:
    value = _attribute(source, name)
    if value is None:
        return None
    if not isinstance(value, int | float):
        raise TelemetryError(
            f"Chromium telemetry field {name!r} must be a number or None, got {type(value).__name__}"
        )
    return float(value)


def _text(source: object, name: str) -> str:
    value = _attribute(source, name)
    if not isinstance(value, str):
        raise TelemetryError(f"Chromium telemetry field {name!r} must be a str, got {type(value).__name__}")
    return value


def _items(source: object, name: str) -> list[object]:
    value = _attribute(source, name)
    if not isinstance(value, list | tuple):
        raise TelemetryError(f"Chromium telemetry field {name!r} must be a sequence, got {type(value).__name__}")
    return list(value)


@dataclass(frozen=True, slots=True)
class CdpStats:
    """The CDP transport counters serialized into ``chromium.log``.

    A deliberate subset of the binding's ``CdpStats``: exactly the columns the
    TSV schema carries. Defaults mirror ``CdpStats::default()``.
    """

    live_connections: int = 0
    live_connections_high_water: int = 0
    tab_connections_created: int = 0
    commands_started: int = 0
    commands_timed_out: int = 0
    pending_commands: int = 0
    pending_commands_high_water: int = 0
    pending_lock_contentions: int = 0
    pending_lock_wait_ns: int = 0
    pending_lock_max_wait_ns: int = 0
    handler_lock_contentions: int = 0
    handler_lock_wait_ns: int = 0
    handler_lock_max_wait_ns: int = 0
    bytes_sent: int = 0
    bytes_received: int = 0
    largest_received_message_bytes: int = 0
    write_queue_depth: int = 0
    write_queue_high_water: int = 0
    response_body_commands: int = 0
    response_body_bytes: int = 0
    response_body_in_flight: int = 0
    response_body_in_flight_high_water: int = 0
    json_parse_ns: int = 0
    json_parse_max_ns: int = 0
    dropped_responses: int = 0
    dropped_events: int = 0
    late_responses: int = 0


@dataclass(frozen=True, slots=True)
class ChromiumTabStartupStats:
    """The target-startup timings serialized into ``chromium-live.tsv``."""

    concurrency_limit: int = 0
    started: int = 0
    completed: int = 0
    failed: int = 0
    in_flight: int = 0
    queue_wait_ns: int = 0
    target_create_ns: int = 0
    websocket_connect_ns: int = 0
    target_attach_ns: int = 0
    target_preparation_ns: int = 0


@dataclass(frozen=True, slots=True)
class ChromiumProcessStats:
    """One Chromium process in a snapshot."""

    process_type: str
    pid: int
    cpu_time_seconds: float | None = None
    memory_bytes: int | None = None
    rss_bytes: int | None = None


@dataclass(frozen=True, slots=True)
class ChromiumTabStats:
    """One Chromium tab in a snapshot."""

    target_id: str
    url: str
    heap_used_bytes: int | None = None
    heap_total_bytes: int | None = None
    documents: int | None = None
    nodes: int | None = None
    js_event_listeners: int | None = None


@dataclass(frozen=True, slots=True)
class ChromiumStats:
    """A CDP-collected process snapshot."""

    target_count: int
    page_target_count: int
    worker_target_count: int
    active_tab_count: int
    active_tab_high_water: int
    tab_startup: ChromiumTabStartupStats
    cdp: CdpStats
    open_fd_count: int | None
    processes: tuple[ChromiumProcessStats, ...]
    tabs: tuple[ChromiumTabStats, ...]


@dataclass(frozen=True, slots=True)
class ChromiumLiveStats:
    """A CDP-free snapshot read from pool-owned state."""

    active_tab_count: int
    active_tab_high_water: int
    tab_startup: ChromiumTabStartupStats
    cdp: CdpStats
    browser_process_count: int
    browser_process_cpu_seconds: float | None
    browser_process_rss_bytes: int | None


def _adapt_cdp(source: object) -> CdpStats:
    return CdpStats(
        live_connections=_int(source, "live_connections"),
        live_connections_high_water=_int(source, "live_connections_high_water"),
        tab_connections_created=_int(source, "tab_connections_created"),
        commands_started=_int(source, "commands_started"),
        commands_timed_out=_int(source, "commands_timed_out"),
        pending_commands=_int(source, "pending_commands"),
        pending_commands_high_water=_int(source, "pending_commands_high_water"),
        pending_lock_contentions=_int(source, "pending_lock_contentions"),
        pending_lock_wait_ns=_int(source, "pending_lock_wait_ns"),
        pending_lock_max_wait_ns=_int(source, "pending_lock_max_wait_ns"),
        handler_lock_contentions=_int(source, "handler_lock_contentions"),
        handler_lock_wait_ns=_int(source, "handler_lock_wait_ns"),
        handler_lock_max_wait_ns=_int(source, "handler_lock_max_wait_ns"),
        bytes_sent=_int(source, "bytes_sent"),
        bytes_received=_int(source, "bytes_received"),
        largest_received_message_bytes=_int(source, "largest_received_message_bytes"),
        write_queue_depth=_int(source, "write_queue_depth"),
        write_queue_high_water=_int(source, "write_queue_high_water"),
        response_body_commands=_int(source, "response_body_commands"),
        response_body_bytes=_int(source, "response_body_bytes"),
        response_body_in_flight=_int(source, "response_body_in_flight"),
        response_body_in_flight_high_water=_int(source, "response_body_in_flight_high_water"),
        json_parse_ns=_int(source, "json_parse_ns"),
        json_parse_max_ns=_int(source, "json_parse_max_ns"),
        dropped_responses=_int(source, "dropped_responses"),
        dropped_events=_int(source, "dropped_events"),
        late_responses=_int(source, "late_responses"),
    )


def _adapt_tab_startup(source: object) -> ChromiumTabStartupStats:
    return ChromiumTabStartupStats(
        concurrency_limit=_int(source, "concurrency_limit"),
        started=_int(source, "started"),
        completed=_int(source, "completed"),
        failed=_int(source, "failed"),
        in_flight=_int(source, "in_flight"),
        queue_wait_ns=_int(source, "queue_wait_ns"),
        target_create_ns=_int(source, "target_create_ns"),
        websocket_connect_ns=_int(source, "websocket_connect_ns"),
        target_attach_ns=_int(source, "target_attach_ns"),
        target_preparation_ns=_int(source, "target_preparation_ns"),
    )


def _adapt_process(source: object) -> ChromiumProcessStats:
    return ChromiumProcessStats(
        process_type=_text(source, "process_type"),
        pid=_int(source, "pid"),
        cpu_time_seconds=_optional_float(source, "cpu_time_seconds"),
        memory_bytes=_optional_int(source, "memory_bytes"),
        rss_bytes=_optional_int(source, "rss_bytes"),
    )


def _adapt_tab(source: object) -> ChromiumTabStats:
    return ChromiumTabStats(
        target_id=_text(source, "target_id"),
        url=_text(source, "url"),
        heap_used_bytes=_optional_int(source, "heap_used_bytes"),
        heap_total_bytes=_optional_int(source, "heap_total_bytes"),
        documents=_optional_int(source, "documents"),
        nodes=_optional_int(source, "nodes"),
        js_event_listeners=_optional_int(source, "js_event_listeners"),
    )


def _adapt_stats(source: object) -> ChromiumStats:
    return ChromiumStats(
        target_count=_int(source, "target_count"),
        page_target_count=_int(source, "page_target_count"),
        worker_target_count=_int(source, "worker_target_count"),
        active_tab_count=_int(source, "active_tab_count"),
        active_tab_high_water=_int(source, "active_tab_high_water"),
        tab_startup=_adapt_tab_startup(_attribute(source, "tab_startup")),
        cdp=_adapt_cdp(_attribute(source, "cdp")),
        open_fd_count=_optional_int(source, "open_fd_count"),
        processes=tuple(_adapt_process(item) for item in _items(source, "processes")),
        tabs=tuple(_adapt_tab(item) for item in _items(source, "tabs")),
    )


def _adapt_live_stats(source: object) -> ChromiumLiveStats:
    return ChromiumLiveStats(
        active_tab_count=_int(source, "active_tab_count"),
        active_tab_high_water=_int(source, "active_tab_high_water"),
        tab_startup=_adapt_tab_startup(_attribute(source, "tab_startup")),
        cdp=_adapt_cdp(_attribute(source, "cdp")),
        browser_process_count=_int(source, "browser_process_count"),
        browser_process_cpu_seconds=_optional_float(source, "browser_process_cpu_seconds"),
        browser_process_rss_bytes=_optional_int(source, "browser_process_rss_bytes"),
    )


# ---------------------------------------------------------------------------
# CPU sampling
# ---------------------------------------------------------------------------


def _is_normal(value: float) -> bool:
    """``f64::is_normal``: finite, non-zero, and not subnormal."""
    return math.isfinite(value) and value != 0.0 and abs(value) >= sys.float_info.min


class _SampleClock:
    """The previous sample's instant (Rust's ``previous_sample: Instant``)."""

    __slots__ = ("last",)

    def __init__(self, now: float) -> None:
        self.last = now

    def elapsed(self) -> float:
        now = time.monotonic()
        elapsed = now - self.last
        self.last = now
        return elapsed


def cpu_sample(
    stats: ChromiumStats,
    previous: dict[int, float],
    elapsed: float,
) -> tuple[float, float, float]:
    """Per-sample CPU totals, deltas, and busy percentage.

    The first sample of a pid — and any pid whose counter went backwards, e.g.
    after a browser restart — contributes no delta. ``previous`` is updated in
    place with the current counters.
    """
    total = 0.0
    delta = 0.0
    for process in stats.processes:
        current = process.cpu_time_seconds
        if current is None:
            continue
        total += current
        old = previous.get(process.pid)
        previous[process.pid] = current
        if old is not None and current >= old:
            delta += current - old
    percent = delta / elapsed * 100.0 if _is_normal(elapsed) else 0.0
    return (total, delta, percent)


# ---------------------------------------------------------------------------
# TSV writers
# ---------------------------------------------------------------------------


def _format_float(value: float) -> str:
    """Render an ``f64`` the way Rust's ``Display`` does.

    Rust never uses exponent notation for ``{}`` and drops the trailing ``.0``
    of integral values, so ``10.0`` is ``10`` and ``1e-05`` is ``0.00001``.
    Python's ``repr`` carries the same shortest round-trip digits; only the
    exponent spelling differs, so expand it.
    """
    if not math.isfinite(value):
        if math.isnan(value):
            return "NaN"
        return "inf" if value > 0 else "-inf"
    if value == 0.0:
        return "-0" if math.copysign(1.0, value) < 0 else "0"
    if value.is_integer():
        return str(int(value))
    return format(decimal.Decimal(repr(value)), "f")


def _optional_float_field(value: float | None) -> str:
    return "" if value is None else _format_float(value)


def _optional_int_field(value: int | None) -> str:
    return "" if value is None else str(value)


def _clean_field(value: str) -> str:
    """Keep one row on one line: tab, CR, and LF become spaces."""
    return value.replace("\t", " ").replace("\r", " ").replace("\n", " ")


def _write_row(file: TextIO, fields: Sequence[str]) -> None:
    file.write("\t".join(fields) + "\n")


def _sum_tab_field(stats: ChromiumStats, name: str) -> int:
    """Rust's ``stats.tabs.iter().filter_map(value).sum::<u64>()``."""
    return sum(value for tab in stats.tabs if (value := getattr(tab, name)) is not None)


def _snapshot_row(
    stats: ChromiumStats,
    timestamp_ms: int,
    cpu_time_seconds: float,
    cpu_delta_seconds: float,
    cpu_percent: float,
) -> list[str]:
    """The ``kind=snapshot`` row, in :data:`CHROMIUM_LOG_COLUMNS` order."""
    process_memory_reports = sum(1 for process in stats.processes if process.memory_bytes is not None)
    process_memory_bytes = sum(process.memory_bytes or 0 for process in stats.processes)
    process_rss_reports = sum(1 for process in stats.processes if process.rss_bytes is not None)
    process_rss_bytes = sum(process.rss_bytes or 0 for process in stats.processes)
    row = [
        str(timestamp_ms),
        "snapshot",
        str(stats.target_count),
        str(stats.page_target_count),
        str(stats.worker_target_count),
        str(stats.active_tab_count),
        str(stats.active_tab_high_water),
        str(stats.cdp.live_connections),
        str(stats.cdp.live_connections_high_water),
        str(stats.cdp.tab_connections_created),
        str(stats.cdp.commands_started),
        str(stats.cdp.pending_commands),
        str(stats.cdp.pending_commands_high_water),
        str(stats.cdp.pending_lock_contentions),
        str(stats.cdp.pending_lock_wait_ns),
        str(stats.cdp.pending_lock_max_wait_ns),
        str(stats.cdp.handler_lock_contentions),
        str(stats.cdp.handler_lock_wait_ns),
        str(stats.cdp.handler_lock_max_wait_ns),
        str(stats.cdp.bytes_sent),
        str(stats.cdp.bytes_received),
        str(stats.cdp.largest_received_message_bytes),
        str(stats.cdp.write_queue_depth),
        str(stats.cdp.write_queue_high_water),
        str(stats.cdp.response_body_commands),
        str(stats.cdp.response_body_bytes),
        str(stats.cdp.response_body_in_flight),
        str(stats.cdp.response_body_in_flight_high_water),
        str(stats.cdp.json_parse_ns),
        str(stats.cdp.json_parse_max_ns),
        str(stats.cdp.commands_timed_out),
        str(stats.cdp.dropped_responses),
        str(stats.cdp.dropped_events),
        str(stats.cdp.late_responses),
        str(len(stats.processes)),
        _optional_int_field(stats.open_fd_count),
        str(process_memory_reports),
        str(process_memory_bytes),
        str(process_rss_reports),
        str(process_rss_bytes),
        str(_sum_tab_field(stats, "heap_used_bytes")),
        str(_sum_tab_field(stats, "heap_total_bytes")),
        str(_sum_tab_field(stats, "documents")),
        str(_sum_tab_field(stats, "nodes")),
        str(_sum_tab_field(stats, "js_event_listeners")),
        _format_float(cpu_time_seconds),
        _format_float(cpu_delta_seconds),
        _format_float(cpu_percent),
    ]
    row.extend([""] * _SNAPSHOT_TRAILING_COLUMNS)
    return row


def _process_row(process: ChromiumProcessStats, timestamp_ms: int) -> list[str]:
    """A ``kind=process`` row; ``process_type`` lands in the ``process_type`` column."""
    row = [str(timestamp_ms), "process"]
    row.extend([""] * _PROCESS_LEADING_COLUMNS)
    row.append(_clean_field(process.process_type))
    row.append(str(process.pid))
    row.append(_optional_float_field(process.cpu_time_seconds))
    row.append(_optional_int_field(process.rss_bytes))
    row.extend([""] * _PROCESS_TRAILING_COLUMNS)
    return row


def _tab_row(tab: ChromiumTabStats, timestamp_ms: int) -> list[str]:
    """A ``kind=tab`` row; tab fields land in the trailing four columns."""
    row = [str(timestamp_ms), "tab"]
    row.extend([""] * _TAB_LEADING_COLUMNS)
    row.append(_clean_field(tab.target_id))
    row.append(_clean_field(tab.url))
    row.append(_optional_int_field(tab.heap_used_bytes))
    row.append(_optional_int_field(tab.heap_total_bytes))
    return row


def _write_telemetry_mode(directory: Path, mode: TelemetryMode) -> None:
    """Stamp the shared-process mode. Every sample rewrites it."""
    (directory / CHROMIUM_TELEMETRY_META_FILE).write_text(f"mode={mode.as_str()}\n", encoding="utf-8")


def _append_chromium_stats(
    state_path: Path,
    stats: ChromiumStats,
    cpu_time_seconds: float,
    cpu_delta_seconds: float,
    cpu_percent: float,
    mode: TelemetryMode,
) -> None:
    """Append one sample group: one scalar row, then process and tab rows."""
    directory = state_path.parent
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / CHROMIUM_LOG_FILE
    new_file = not path.exists()
    with open(path, "a", encoding="utf-8", newline="") as file:
        if new_file:
            file.write(CHROMIUM_LOG_HEADER + "\n")
        _write_telemetry_mode(directory, mode)
        timestamp_ms = int(time.time() * 1000)
        _write_row(file, _snapshot_row(stats, timestamp_ms, cpu_time_seconds, cpu_delta_seconds, cpu_percent))
        for process in stats.processes:
            _write_row(file, _process_row(process, timestamp_ms))
        for tab in stats.tabs:
            _write_row(file, _tab_row(tab, timestamp_ms))
        file.flush()


def _append_chromium_live_stats(state_path: Path, stats: ChromiumLiveStats, mode: TelemetryMode) -> None:
    """Append one CDP-free ``chromium-live.tsv`` row."""
    directory = state_path.parent
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / CHROMIUM_LIVE_FILE
    new_file = not path.exists()
    tab_startup = stats.tab_startup
    with open(path, "a", encoding="utf-8", newline="") as file:
        if new_file:
            file.write(CHROMIUM_LIVE_HEADER + "\n")
        _write_telemetry_mode(directory, mode)
        _write_row(
            file,
            [
                str(int(time.time() * 1000)),
                str(stats.active_tab_count),
                str(stats.active_tab_high_water),
                str(tab_startup.concurrency_limit),
                str(tab_startup.started),
                str(tab_startup.completed),
                str(tab_startup.failed),
                str(tab_startup.in_flight),
                str(tab_startup.queue_wait_ns),
                str(tab_startup.target_create_ns),
                str(tab_startup.websocket_connect_ns),
                str(tab_startup.target_attach_ns),
                str(tab_startup.target_preparation_ns),
                str(stats.cdp.live_connections),
                str(stats.cdp.tab_connections_created),
                str(stats.cdp.pending_commands),
                str(stats.cdp.pending_commands_high_water),
                str(stats.browser_process_count),
                _optional_float_field(stats.browser_process_cpu_seconds),
                _optional_int_field(stats.browser_process_rss_bytes),
            ],
        )
        file.flush()


# ---------------------------------------------------------------------------
# Sampling task
# ---------------------------------------------------------------------------


@dataclass(slots=True)
class _Complete:
    """A site reached its completion point and wants one last sample."""

    site_index: int
    ack: asyncio.Future[None]


@dataclass(slots=True)
class _Shutdown:
    ack: asyncio.Future[None]


_Message = _Complete | _Shutdown


def _write_stats_files(
    paths: Sequence[Path],
    stats: ChromiumStats,
    cpu_time_seconds: float,
    cpu_delta_seconds: float,
    cpu_percent: float,
    mode: TelemetryMode,
) -> str | None:
    """Blocking body: write one sample group for every active site."""
    for state_path in paths:
        try:
            _append_chromium_stats(state_path, stats, cpu_time_seconds, cpu_delta_seconds, cpu_percent, mode)
        except OSError as error:
            return f"could not write Chromium resource snapshot {state_path}: {error}"
    return None


def _write_live_files(paths: Sequence[Path], stats: ChromiumLiveStats, mode: TelemetryMode) -> str | None:
    """Blocking body: write one live row for every active site."""
    for state_path in paths:
        try:
            _append_chromium_live_stats(state_path, stats, mode)
        except OSError as error:
            return f"could not write Chromium stress live telemetry {state_path}: {error}"
    return None


def _discard_exception(future: asyncio.Future[Any]) -> None:
    """Observe a failure so an unawaited future is not reported as unhandled.

    Awaiters still receive the exception: observing it does not consume it.
    """
    if future.cancelled():
        return
    with contextlib.suppress(BaseException):
        future.exception()


def _resolve(ack: asyncio.Future[None], failure: str | None) -> None:
    if ack.done():
        return
    if failure is None:
        ack.set_result(None)
    else:
        ack.set_exception(TelemetryError(failure))


async def _recv_message(queue: asyncio.Queue[_Message]) -> _Message | None:
    """One channel receive. ``None`` is the Rust ``Message(None)`` arm."""
    try:
        return await queue.get()
    except asyncio.QueueShutDown:
        return None


async def _sample_stats(
    pool: ChromiumPool,
    active: dict[int, Path],
    mode: TelemetryMode,
    previous_cpu: dict[int, float],
    clock: _SampleClock,
    executor: ThreadPoolExecutor,
) -> str | None:
    """One CDP sample. Returns the Rust error string, or ``None`` on success."""
    if not active:
        return None
    try:
        stats = await pool_chromium_stats(pool)
    except PoolClosedError:
        # A runtime-budget stop intentionally closes the pool before every site
        # has reached its completion acknowledgement. There is no final live
        # browser sample to write in that state, but the crawl's durable
        # scheduler evidence remains valid and must not be recast as an
        # infrastructure failure.
        return None
    except Exception as error:
        return f"could not collect Chromium resource snapshot: {error}"
    if stats is None:
        return None
    cpu_time, cpu_delta, cpu_percent = cpu_sample(stats, previous_cpu, clock.elapsed())
    paths = list(active.values())
    try:
        return await asyncio.get_running_loop().run_in_executor(
            executor, _write_stats_files, paths, stats, cpu_time, cpu_delta, cpu_percent, mode
        )
    except Exception as error:
        return f"Chromium telemetry writer task failed: {error}"


async def _sample_live(
    pool: ChromiumPool,
    active: dict[int, Path],
    mode: TelemetryMode,
    executor: ThreadPoolExecutor,
) -> str | None:
    """One CDP-free sample. Returns the Rust error string, or ``None`` on success."""
    if not active:
        return None
    try:
        stats = await pool_chromium_live_stats(pool)
    except PoolClosedError:
        # Same reasoning as `_sample_stats`: the Rust live path reads only
        # pool-owned state and so never observes a closed pool, but an
        # intentional close must not become an infrastructure failure here.
        return None
    paths = list(active.values())
    try:
        return await asyncio.get_running_loop().run_in_executor(
            executor, _write_live_files, paths, stats, mode
        )
    except Exception as error:
        return f"Chromium live telemetry writer task failed: {error}"


class _Event(enum.Enum):
    SAMPLE = enum.auto()
    LIVE = enum.auto()
    MESSAGE = enum.auto()


async def _next_event(
    sample_interval: Interval,
    live_interval: Interval | None,
    receive: asyncio.Task[_Message | None],
    queue: asyncio.Queue[_Message],
) -> tuple[_Event, _Message | None, asyncio.Task[_Message | None]]:
    """Wait for the first of: sample tick, channel message, live tick.

    ``futures_lite::future::race`` polls the sample tick first, then the
    channel, then the live tick; the priority here matches. Cancelling a tick
    that did not fire leaves its schedule unadvanced, exactly like cancelling
    an ``Interval::tick`` future in Rust: an overdue tick fires immediately on
    the next iteration. The receive task is never cancelled — it is replaced
    once it delivers a message — so no queued message can be lost to a
    cancelled ``Queue.get``.
    """
    sample_wait = asyncio.ensure_future(sample_interval.tick())
    live_wait = asyncio.ensure_future(live_interval.tick()) if live_interval is not None else None
    waits: list[asyncio.Future[Any]] = [sample_wait, receive]
    if live_wait is not None:
        waits.append(live_wait)
    done, _ = await asyncio.wait(waits, return_when=asyncio.FIRST_COMPLETED)
    if sample_wait in done:
        event, message = _Event.SAMPLE, None
    elif receive in done:
        message = receive.result()
        receive = asyncio.ensure_future(_recv_message(queue))
        event = _Event.MESSAGE
    else:
        event, message = _Event.LIVE, None
    # No await between the wait returning and the caller draining the channel:
    # completions queued together must collapse into one sample, so this
    # window stays yield-free. The cancelled losers need no drain: ticks are
    # pure `asyncio.sleep` and the receive is a `queue.get`, neither of which
    # can fail with an exception — cancellation is their only outcome, and a
    # cancelled task is never reported as unretrieved.
    for waiter in waits:
        if waiter is not receive and waiter not in done:
            waiter.cancel()
    return event, message, receive


async def _run_owner(
    pool: ChromiumPool,
    destinations: Sequence[TelemetryDestination],
    mode: TelemetryMode,
    queue: asyncio.Queue[_Message],
    executor: ThreadPoolExecutor,
) -> None:
    """The sampling loop. Port of the module-level ``run`` in the Rust source."""
    active: dict[int, Path] = {destination.site_index: destination.state_path for destination in destinations}
    # Any value — including the empty string — enables the stress sampler.
    stress_live = os.environ.get(STRESS_LIVE_TELEMETRY_ENV) is not None
    live_interval = Interval(STRESS_LIVE_TELEMETRY_INTERVAL) if stress_live else None
    sample_interval = Interval(CHROMIUM_STATS_INTERVAL)
    previous_cpu: dict[int, float] = {}
    clock = _SampleClock(time.monotonic())
    receive = asyncio.ensure_future(_recv_message(queue))

    while True:
        event, message, receive = await _next_event(sample_interval, live_interval, receive, queue)
        if event is _Event.SAMPLE:
            failure = await _sample_stats(pool, active, mode, previous_cpu, clock, executor)
            if failure is not None:
                raise TelemetryError(failure)
        elif event is _Event.LIVE:
            failure = await _sample_live(pool, active, mode, executor)
            if failure is not None:
                raise TelemetryError(failure)
        elif message is None:
            # The channel closed with nothing left to drain and no shutdown
            # acknowledgement was requested: the owner simply stops.
            return
        elif isinstance(message, _Complete):
            # Collapse completions already queued into one CDP observation.
            # Each acknowledgement waits for that one sample to be serialized
            # before its path is deactivated.
            completions = [message]
            shutdown: _Shutdown | None = None
            while True:
                try:
                    queued = queue.get_nowait()
                except (asyncio.QueueEmpty, asyncio.QueueShutDown):
                    break
                if isinstance(queued, _Complete):
                    completions.append(queued)
                else:
                    shutdown = queued
                    break
            failure = await _sample_stats(pool, active, mode, previous_cpu, clock, executor)
            for completion in completions:
                if failure is None:
                    active.pop(completion.site_index, None)
                _resolve(completion.ack, failure)
            if shutdown is not None:
                _resolve(shutdown.ack, failure)
                if failure is not None:
                    raise TelemetryError(failure)
                return
            if failure is not None:
                raise TelemetryError(failure)
        else:
            failure = await _sample_stats(pool, active, mode, previous_cpu, clock, executor)
            _resolve(message.ack, failure)
            if failure is not None:
                raise TelemetryError(failure)
            return


class ChromiumTelemetry:
    """Handle for the one process-level telemetry owner.

    ``complete_site`` is an acknowledgement boundary: after it resolves, that
    site's log receives no further rows from this browser process. Construct
    with :meth:`start` from a running event loop.
    """

    __slots__ = ("_executor", "_join_handle", "_mode", "_pending", "_pool", "_queue", "_task")

    def __init__(self, pool: ChromiumPool, destinations: Iterable[TelemetryDestination]) -> None:
        ordered = sorted(destinations, key=lambda destination: destination.site_index)
        self._mode = TelemetryMode.SHARED_PROCESS if len(ordered) > 1 else TelemetryMode.SINGLE_SITE_PROCESS
        self._pool = pool
        self._queue: asyncio.Queue[_Message] = asyncio.Queue()
        # Acknowledgements that must not be left pending if the owner exits early.
        self._pending: dict[asyncio.Future[None], str] = {}
        # One blocking thread owns every TSV write for every site.
        self._executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="grab-telemetry")
        self._task: asyncio.Task[None] = asyncio.get_running_loop().create_task(
            self._run_owner(ordered), name="grab-chromium-telemetry"
        )
        self._join_handle: asyncio.Task[None] | None = self._task
        self._task.add_done_callback(_discard_exception)

    @classmethod
    def start(cls, pool: ChromiumPool, destinations: Iterable[TelemetryDestination]) -> ChromiumTelemetry:
        """Start sampling ``pool`` for ``destinations``. Rust's ``start``."""
        return cls(pool, destinations)

    @property
    def mode(self) -> TelemetryMode:
        """Whether this owner is shared-process or single-site evidence."""
        return self._mode

    async def complete_site(self, site_index: int) -> None:
        """Sample once more, then retire ``site_index`` from the active set."""
        ack = self._new_ack("Chromium telemetry owner stopped before site completion")
        if not self._try_send(_Complete(site_index, ack)):
            self._pending.pop(ack, None)
            raise TelemetryError("Chromium telemetry owner is unavailable")
        await ack

    async def shutdown(self) -> None:
        """Stop sampling, then surface the owner's own failure, if any."""
        ack = self._new_ack("Chromium telemetry owner stopped during shutdown")
        command_result: Exception | None = None
        if self._try_send(_Shutdown(ack)):
            try:
                await ack
            except TelemetryError as error:
                command_result = error
        else:
            self._pending.pop(ack, None)
        await self._reap()
        if command_result is not None:
            raise command_result

    # -- internals ---------------------------------------------------------

    def _new_ack(self, stopped_message: str) -> asyncio.Future[None]:
        ack: asyncio.Future[None] = asyncio.get_running_loop().create_future()
        self._pending[ack] = stopped_message
        ack.add_done_callback(_discard_exception)
        return ack

    def _try_send(self, message: _Message) -> bool:
        """Best-effort enqueue. ``False`` once the owner can no longer drain it."""
        if self._task.done():
            return False
        self._queue.put_nowait(message)
        return True

    async def _reap(self) -> None:
        """Await and clear the owner task (Rust's ``join.take()``)."""
        handle = self._join_handle
        self._join_handle = None
        if handle is None:
            return
        try:
            await handle
        except (TelemetryError, asyncio.CancelledError):
            raise
        except Exception as error:
            raise TelemetryError(f"Chromium telemetry task failed: {error}") from error

    def _fail_pending(self) -> None:
        """Resolve acknowledgements the owner never processed (Rust drops their senders)."""
        pending, self._pending = self._pending, {}
        for ack, message in pending.items():
            if not ack.done():
                ack.set_exception(TelemetryError(message))

    async def _run_owner(self, destinations: Sequence[TelemetryDestination]) -> None:
        try:
            await _run_owner(self._pool, destinations, self._mode, self._queue, self._executor)
        finally:
            self._fail_pending()
            # The blocking executor is owned by this task, mirroring how the
            # Rust task owns its `spawn_blocking` calls.
            self._executor.shutdown(wait=True)
