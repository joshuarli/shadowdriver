"""``grab status``: the human summary of one mirror's crawl state.

Port of ``src/status.rs``. The command reads ``_grab/state.db`` plus the files
grab itself writes: ``_grab/grab.log``, and — with ``--cpu`` — ``_grab/chromium.log``
and ``_grab/chromium-telemetry.meta``. Every state database read is a query, so
inspecting a paused or completed crawl never mutates it.

The printed layout is user-visible behaviour: labels, ordering, and every
derived number are ports of the Rust ``println!`` calls. Where Rust formats a
value (``format_duration``, ``format_bytes``, ``{:.1}``), the Python formatter
reproduces the Rust rounding rather than using ``round()``.

``chromium.log`` is parsed *by column index* against the header written by
``grab.chromium_telemetry``: the parser is header-driven, so it reads the frozen
header contract rather than a position table of its own. Two traps in that
contract are load-bearing and mirror the Rust:

* the header names ``cdp_command_timeouts`` for the scalar the telemetry layer
  calls ``commands_timed_out``, so the header literal — not the metric name — is
  what appears in the file;
* the header repeats the name ``process_rss_bytes`` (column 39 holds the summed
  process RSS, column 51 the per-process row value), so column lookup must take
  the *first* match.

Both are read the same way here: by looking the literal name up in the header.
"""

from __future__ import annotations

import math
import sqlite3
from collections.abc import Sequence
from dataclasses import dataclass, field
from itertools import pairwise
from pathlib import Path

from grab import required, whitespace
from grab.required import RequiredResourcesSummary
from grab.seen import load_omitted_bodies
from grab.verify import REPLAY_CHECKS, REPLAY_NOT_CHECKED

__all__ = [
    "ChromiumLogSummary",
    "ChromiumSnapshot",
    "CpuBucket",
    "CpuSample",
    "CpuSummary",
    "EvidenceSummary",
    "FinalizationStatus",
    "LogSummary",
    "QueueStats",
    "RunHistory",
    "SitePolicySummary",
    "StatusError",
    "StatusReport",
    "VerificationSummary",
    "WorkerConfig",
    "contributor_ids",
    "format_bucket_time",
    "format_bytes",
    "format_duration",
    "json_bool",
    "json_usize",
    "load_counts",
    "load_evidence_summary",
    "load_finalization_status",
    "load_latest_verification",
    "load_queue_stats",
    "load_run_history",
    "load_site_policy_summary",
    "load_worker_config",
    "parse_chromium_log",
    "parse_latest_log",
    "parse_log_time",
    "print_chromium_summary",
    "print_counts",
    "print_cpu_summary",
    "print_retry_status",
    "print_status",
    "read_chromium_telemetry_mode",
    "status",
    "summarize_cpu",
]

_U64_MAX = 2**64 - 1
_BYTE_UNITS: tuple[str, ...] = ("B", "KiB", "MiB", "GiB")


class StatusError(RuntimeError):
    """A status read failed (the ``Err`` side of ``Result<StatusReport, String>``)."""


@dataclass(slots=True)
class LogSummary:
    """What the latest run in ``grab.log`` reports (``src/status.rs:8``)."""

    duration: float = 0.0
    page_completions: int = 0
    asset_completions: int = 0
    fallback_assets: int = 0
    fallback_original_assets: int = 0
    browser_assets: int = 0
    first_page: float | None = None
    last_page: float | None = None
    first_asset: float | None = None
    last_asset: float | None = None
    sitemap_urls: int | None = None
    fallback_protocols: dict[str, int] = field(default_factory=dict)


@dataclass(slots=True)
class ChromiumSnapshot:
    """One ``snapshot`` row of ``chromium.log`` (``src/status.rs:23``)."""

    timestamp_ms: int = 0
    targets: int = 0
    page_targets: int = 0
    worker_targets: int = 0
    active_tabs: int = 0
    processes: int = 0
    open_fds: int = 0
    process_rss_bytes: int = 0
    js_heap_used_bytes: int = 0
    js_heap_total_bytes: int = 0
    documents: int = 0
    nodes: int = 0
    js_event_listeners: int = 0
    cpu_time_seconds: float = 0.0
    cpu_delta_seconds: float = 0.0
    cpu_percent: float = 0.0


@dataclass(slots=True)
class CpuBucket:
    """One 30-second Chromium CPU bucket (``src/status.rs:73``)."""

    start_seconds: float
    end_seconds: float
    cpu_percent: float


@dataclass(slots=True)
class CpuSample:
    """One CPU observation fed to :func:`summarize_cpu` (``src/status.rs:80``)."""

    timestamp_ms: int
    cpu_delta_seconds: float
    cpu_percent: float


@dataclass(slots=True)
class CpuSummary:
    """Distribution of Chromium CPU across one log (``src/status.rs:54``)."""

    samples: int = 0
    cpu_seconds: float = 0.0
    mean_percent: float = 0.0
    time_weighted_percent: float = 0.0
    median_percent: float = 0.0
    p90_percent: float = 0.0
    p95_percent: float = 0.0
    p99_percent: float = 0.0
    stddev_percent: float = 0.0
    coefficient_of_variation: float = 0.0
    max_to_mean: float = 0.0
    at_least_10_percent: int = 0
    at_least_50_percent: int = 0
    at_least_100_percent: int = 0
    buckets: list[CpuBucket] = field(default_factory=list)


@dataclass(slots=True)
class ChromiumLogSummary:
    """Aggregated ``chromium.log`` evidence (``src/status.rs:43``)."""

    snapshots: int = 0
    first_timestamp_ms: int | None = None
    last_timestamp_ms: int | None = None
    shutdown: ChromiumSnapshot = field(default_factory=ChromiumSnapshot)
    last_active: ChromiumSnapshot | None = None
    peak: ChromiumSnapshot = field(default_factory=ChromiumSnapshot)
    cpu: CpuSummary = field(default_factory=CpuSummary)


@dataclass(slots=True)
class WorkerConfig:
    """Worker knobs recorded in ``meta`` (``src/status.rs:86``)."""

    workers: int | None = None
    asset_workers: int | None = None
    asset_per_host: int | None = None
    browser_pages: int | None = None


@dataclass(slots=True)
class RunHistory:
    """Cumulative crawl-run evidence (``src/status.rs:112``)."""

    completed: int = 0
    active: int = 0
    interrupted: int = 0
    runtime_budget: int = 0
    pages: int = 0
    assets: int = 0
    page_errors: int = 0
    asset_errors: int = 0
    skipped: int = 0


@dataclass(slots=True)
class EvidenceSummary:
    """Retained attempt and browser-generation counts (``src/status.rs:125``)."""

    page_attempts: int = 0
    asset_attempts: int = 0
    failed_attempts: int = 0
    retry_attempts: int = 0
    browser_generations: int = 0


@dataclass(slots=True)
class VerificationSummary:
    """The latest replay verification (``src/status.rs:134``)."""

    status: str = ""
    pages_checked: int = 0
    pages_passed: int = 0
    pages_failed: int = 0
    external_request_failures: int = 0
    browser_generation: int | None = None
    browser_product: str = ""


@dataclass(slots=True)
class SitePolicySummary:
    """The site policy the last page attempt used (``src/status.rs:145``)."""

    hash: str = ""
    contributors: list[str] = field(default_factory=list)
    platforms: list[str] = field(default_factory=list)


@dataclass(slots=True)
class QueueStats:
    """Queue state for one of ``pages``/``assets`` (``src/status.rs:152``)."""

    seen: int = 0
    retry: int = 0
    failed: int = 0
    attempts: int = 0
    max_attempts: int = 0


@dataclass(slots=True)
class FinalizationStatus:
    """Last image finalization, from ``diagnostics/integrity.json`` (``src/status.rs:161``)."""

    images_converted: int = 0
    images_kept_original: int = 0
    images_skipped: int = 0
    bytes_saved: int = 0
    broken_local_references: int = 0
    remote_resource_dependencies: int = 0
    integrity_clean: bool = False


@dataclass(slots=True)
class StatusReport:
    """Everything ``grab status`` reports about one mirror (``src/status.rs:94``)."""

    root: Path
    workers: WorkerConfig
    pages: dict[str, int]
    assets: dict[str, int]
    page_queue: QueueStats
    asset_queue: QueueStats
    log: LogSummary
    chromium: ChromiumLogSummary | None
    chromium_telemetry_mode: str | None
    history: RunHistory
    evidence: EvidenceSummary
    site_policy: SitePolicySummary | None
    verification: VerificationSummary | None
    finalization: FinalizationStatus | None
    required_resources: RequiredResourcesSummary | None = None


# -- scalar formatting ----------------------------------------------------


def _parse_u64(text: str) -> int | None:
    """Port of Rust ``str::parse::<u64>()``: ASCII decimal, optional ``+``, no whitespace."""
    if not text:
        return None
    digits = text.removeprefix("+")
    if not digits.isascii() or not digits.isdecimal():
        return None
    value = int(digits)
    return value if value <= _U64_MAX else None


def _parse_f64(text: str) -> float | None:
    """Port of Rust ``str::parse::<f64>()``: no surrounding whitespace, no underscores."""
    if not text or text != text.strip() or "_" in text:
        return None
    try:
        return float(text)
    except ValueError:
        return None


def _round_to_u64(seconds: float) -> int:
    """Port of Rust's ``f64::round() as u64``: half away from zero, NaN and negatives saturate to 0."""
    if math.isnan(seconds) or seconds <= 0.0:
        return 0
    if math.isinf(seconds) or seconds >= float(_U64_MAX):
        return _U64_MAX
    return math.floor(seconds + 0.5)


def format_duration(seconds: float) -> str:
    """Render a duration the way ``src/status.rs:1106`` does."""
    total = _round_to_u64(seconds)
    hours, remainder = divmod(total, 3600)
    minutes, secs = divmod(remainder, 60)
    if hours > 0:
        return f"{hours}h {minutes}m {secs}s"
    if minutes > 0:
        return f"{minutes}m {secs}s"
    return f"{secs}s"


def format_bytes(count: int) -> str:
    """Render a byte count the way ``src/status.rs:1120`` does."""
    value = float(count)
    unit = 0
    while value >= 1024.0 and unit < len(_BYTE_UNITS) - 1:
        value /= 1024.0
        unit += 1
    if unit == 0:
        return f"{count} B"
    return f"{value:.1f} {_BYTE_UNITS[unit]}"


def _rust_lines(text: str) -> list[str]:
    """Split like Rust's ``str::lines``: terminated by ``\\n``, a trailing ``\\r`` is dropped.

    ``str.splitlines`` would additionally split on ``\\v``, ``\\f`` and the
    Unicode line separators, which would desynchronise the column-indexed TSV
    parse below.
    """
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    return [line.removesuffix("\r") for line in lines]


# -- single log parsing ---------------------------------------------------


def parse_log_time(line: str) -> float | None:
    """Read the ``+12.5s`` prefix of a ``grab.log`` line (``src/status.rs:1089``)."""
    if not line.startswith("+"):
        return None
    body = line[1:]
    if "s" not in body:
        return None
    return _parse_f64(body.split("s", 1)[0])


def parse_latest_log(path: Path) -> LogSummary:
    """Summarize the *latest* run in ``grab.log`` (``src/status.rs:823``).

    A run boundary is a parsed timestamp that moves backwards: the log is
    append-only across invocations, so the final backwards jump starts the run
    this report is about.
    """
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError as error:
        raise StatusError(f"{path}: failed to read grab.log: {error}") from error
    except OSError as error:
        raise StatusError(f"{path}: failed to read grab.log: {error}") from error

    current = LogSummary()
    latest = LogSummary()
    previous_time: float | None = None

    for line in _rust_lines(text):
        time = parse_log_time(line)
        if time is None:
            continue
        if previous_time is not None and time < previous_time:
            latest = current
            current = LogSummary()
        previous_time = time
        current.duration = max(current.duration, time)

        if "INFO cloner::conn:" in line:
            for field in whitespace.split_whitespace(line):
                if field.startswith("version="):
                    version = field[len("version=") :]
                    current.fallback_protocols[version] = current.fallback_protocols.get(version, 0) + 1
                    break

        if "sitemap:" in line and "URLs collected" in line:
            collected = line.split("sitemap:", 1)[1]
            fields = whitespace.split_whitespace(collected)
            if fields:
                count = _parse_u64(fields[0])
                if count is not None:
                    current.sitemap_urls = count

        if "INFO cloner::progress:" not in line:
            continue
        if "_grab/" in line:
            current.asset_completions += 1
            if current.first_asset is None:
                current.first_asset = time
            current.last_asset = time
            if "(fallback)" in line or "(fallback original)" in line:
                current.fallback_assets += 1
            if "(fallback original)" in line:
                current.fallback_original_assets += 1
            if "(fallback)" not in line and "(fallback original)" not in line:
                current.browser_assets += 1
        else:
            current.page_completions += 1
            if current.first_page is None:
                current.first_page = time
            current.last_page = time

    if current.duration > 0.0 or previous_time is not None:
        latest = current
    return latest


def read_chromium_telemetry_mode(path: Path) -> str | None:
    """Read ``mode=`` from ``chromium-telemetry.meta`` (``src/status.rs:999``)."""
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return None
    for line in _rust_lines(text):
        if line.startswith("mode="):
            mode = line[len("mode=") :]
            return mode if mode in ("single-site-process", "shared-process") else None
    return None


def parse_chromium_log(path: Path) -> ChromiumLogSummary | None:
    """Aggregate ``chromium.log``, or ``None`` when it was never written (``src/status.rs:890``).

    Rows are matched by column *name* against the header line, so a future
    column insertion stays readable as long as the names survive. Only
    ``kind == "snapshot"`` rows contribute; ``process`` and ``tab`` rows exist so
    a sample group can be read as one complete block.
    """
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return None
    except UnicodeDecodeError as error:
        raise StatusError(f"{path}: failed to read chromium.log: {error}") from error
    except OSError as error:
        raise StatusError(f"{path}: failed to read chromium.log: {error}") from error

    lines = _rust_lines(text)
    if not lines:
        return ChromiumLogSummary()
    # First-wins: the header repeats ``process_rss_bytes`` for the aggregate and
    # the per-process columns, and the aggregate is the one this summary reads.
    index: dict[str, int] = {}
    for position, column in enumerate(lines[0].split("\t")):
        index.setdefault(column, position)
    kind_index = index.get("kind", 1)
    has_cpu_percent = "cpu_percent" in index

    def field(fields: Sequence[str], name: str) -> int | None:
        position = index.get(name)
        if position is None or position >= len(fields) or not fields[position]:
            return None
        return _parse_u64(fields[position])

    def field_f64(fields: Sequence[str], name: str) -> float | None:
        position = index.get(name)
        if position is None or position >= len(fields) or not fields[position]:
            return None
        return _parse_f64(fields[position])

    summary = ChromiumLogSummary()
    cpu_samples: list[CpuSample] = []
    for line in lines[1:]:
        fields = line.split("\t")
        if (fields[kind_index] if kind_index < len(fields) else None) != "snapshot":
            continue
        timestamp_ms = field(fields, "timestamp_ms")
        if timestamp_ms is None:
            continue
        snapshot = ChromiumSnapshot(
            timestamp_ms=timestamp_ms,
            targets=field(fields, "targets") or 0,
            page_targets=field(fields, "page_targets") or 0,
            worker_targets=field(fields, "worker_targets") or 0,
            active_tabs=field(fields, "active_tabs") or 0,
            processes=field(fields, "processes") or 0,
            open_fds=field(fields, "open_fds") or 0,
            process_rss_bytes=field(fields, "process_rss_bytes") or 0,
            js_heap_used_bytes=field(fields, "js_heap_used_bytes") or 0,
            js_heap_total_bytes=field(fields, "js_heap_total_bytes") or 0,
            documents=field(fields, "documents") or 0,
            nodes=field(fields, "nodes") or 0,
            js_event_listeners=field(fields, "js_event_listeners") or 0,
            cpu_time_seconds=field_f64(fields, "cpu_time_seconds") or 0.0,
            cpu_delta_seconds=field_f64(fields, "cpu_delta_seconds") or 0.0,
            cpu_percent=field_f64(fields, "cpu_percent") or 0.0,
        )
        if has_cpu_percent:
            cpu_samples.append(
                CpuSample(
                    timestamp_ms=timestamp_ms,
                    cpu_delta_seconds=snapshot.cpu_delta_seconds,
                    cpu_percent=snapshot.cpu_percent,
                )
            )
        summary.snapshots += 1
        if summary.first_timestamp_ms is None:
            summary.first_timestamp_ms = timestamp_ms
        summary.last_timestamp_ms = timestamp_ms
        summary.shutdown = snapshot
        if snapshot.active_tabs > 0:
            summary.last_active = snapshot
        peak = summary.peak
        peak.targets = max(peak.targets, snapshot.targets)
        peak.page_targets = max(peak.page_targets, snapshot.page_targets)
        peak.worker_targets = max(peak.worker_targets, snapshot.worker_targets)
        peak.active_tabs = max(peak.active_tabs, snapshot.active_tabs)
        peak.processes = max(peak.processes, snapshot.processes)
        peak.open_fds = max(peak.open_fds, snapshot.open_fds)
        peak.process_rss_bytes = max(peak.process_rss_bytes, snapshot.process_rss_bytes)
        peak.js_heap_used_bytes = max(peak.js_heap_used_bytes, snapshot.js_heap_used_bytes)
        peak.js_heap_total_bytes = max(peak.js_heap_total_bytes, snapshot.js_heap_total_bytes)
        peak.documents = max(peak.documents, snapshot.documents)
        peak.nodes = max(peak.nodes, snapshot.nodes)
        peak.js_event_listeners = max(peak.js_event_listeners, snapshot.js_event_listeners)
        peak.cpu_time_seconds = max(peak.cpu_time_seconds, snapshot.cpu_time_seconds)
        peak.cpu_delta_seconds = max(peak.cpu_delta_seconds, snapshot.cpu_delta_seconds)
        peak.cpu_percent = max(peak.cpu_percent, snapshot.cpu_percent)

    summary.cpu = summarize_cpu(cpu_samples)
    return summary


def summarize_cpu(samples: Sequence[CpuSample]) -> CpuSummary:
    """Percentile/weighted/bucketed CPU distribution (``src/status.rs:1007``).

    Percentiles come from the sorted samples, but the weighted average and the
    30-second buckets come from the *log order*: time only means anything in the
    order it was written.
    """
    if not samples:
        return CpuSummary()

    values = sorted(sample.cpu_percent for sample in samples)
    count = len(values)
    total = sum(values)
    mean = total / count
    variance = sum((value - mean) * (value - mean) for value in values) / count
    stddev = math.sqrt(variance)

    def percentile(fraction: float) -> float:
        rank = max(math.ceil(count * fraction), 1) - 1
        return values[min(rank, count - 1)]

    weighted_cpu = 0.0
    weighted_time = 0.0
    first_timestamp = samples[0].timestamp_ms
    buckets: dict[int, tuple[float, float]] = {}
    for previous, current in pairwise(samples):
        elapsed = max(current.timestamp_ms - previous.timestamp_ms, 0) / 1000.0
        if elapsed <= 0.0:
            continue
        weighted_cpu += current.cpu_delta_seconds
        weighted_time += elapsed
        bucket = max(current.timestamp_ms - first_timestamp, 0) // 30_000
        bucket_cpu, bucket_elapsed = buckets.get(bucket, (0.0, 0.0))
        buckets[bucket] = (bucket_cpu + current.cpu_delta_seconds, bucket_elapsed + elapsed)

    rendered_buckets = [
        CpuBucket(
            start_seconds=bucket * 30.0,
            end_seconds=(bucket + 1) * 30.0,
            cpu_percent=(cpu / elapsed * 100.0 if elapsed > 0.0 else 0.0),
        )
        for bucket, (cpu, elapsed) in sorted(buckets.items())
    ]

    return CpuSummary(
        samples=count,
        cpu_seconds=weighted_cpu,
        mean_percent=mean,
        time_weighted_percent=(weighted_cpu / weighted_time * 100.0 if weighted_time > 0.0 else 0.0),
        median_percent=percentile(0.50),
        p90_percent=percentile(0.90),
        p95_percent=percentile(0.95),
        p99_percent=percentile(0.99),
        stddev_percent=stddev,
        coefficient_of_variation=(stddev / mean if mean > 0.0 else 0.0),
        max_to_mean=(values[-1] / mean if mean > 0.0 else 0.0),
        at_least_10_percent=sum(1 for value in values if value >= 10.0),
        at_least_50_percent=sum(1 for value in values if value >= 50.0),
        at_least_100_percent=sum(1 for value in values if value >= 100.0),
        buckets=rendered_buckets,
    )


# -- state.db reads -------------------------------------------------------


def _count(value: object) -> int:
    """Read a ``COUNT``/``SUM`` result as ``usize`` (Rust's ``as usize`` on i64)."""
    if value is None:
        return 0
    if isinstance(value, int):
        return value
    if isinstance(value, float):
        return int(value)
    return int(str(value))


def load_counts(conn: sqlite3.Connection) -> tuple[dict[str, int], dict[str, int]]:
    """Manifest rows grouped by kind and status (``src/status.rs:497``)."""
    try:
        rows = conn.execute("SELECT kind, status, COUNT(*) FROM capture_manifest GROUP BY kind, status").fetchall()
    except sqlite3.Error as error:
        raise StatusError(f"query capture_manifest: {error}") from error

    pages: dict[str, int] = {}
    assets: dict[str, int] = {}
    for row in rows:
        kind, status, count = str(row[0]), str(row[1]), _count(row[2])
        if kind == "page":
            pages[status] = count
        elif kind == "asset":
            assets[status] = count
    return pages, assets


def load_worker_config(conn: sqlite3.Connection) -> WorkerConfig:
    """Worker counts recorded in ``meta`` (``src/status.rs:527``).

    A missing or unparseable value reads as "not recorded" rather than failing
    the whole report: an older mirror simply has fewer rows to show.
    """

    def load(key: str) -> int | None:
        try:
            row = conn.execute("SELECT value FROM meta WHERE key = ?1", (key,)).fetchone()
        except sqlite3.Error:
            return None
        return None if row is None else _parse_u64(str(row[0]))

    return WorkerConfig(
        workers=load("workers"),
        asset_workers=load("asset_workers"),
        asset_per_host=load("asset_per_host"),
        browser_pages=load("browser_pages"),
    )


_RUN_HISTORY_SQL = """SELECT
        COALESCE(SUM(status = 'completed'), 0),
        COALESCE(SUM(status = 'running'), 0),
        COALESCE(SUM(status = 'interrupted'), 0),
        COALESCE(SUM(termination_reason = 'runtime-budget'), 0),
        COALESCE(SUM(pages), 0),
        COALESCE(SUM(assets), 0),
        COALESCE(SUM(page_errors), 0),
        COALESCE(SUM(asset_errors), 0),
        COALESCE(SUM(skipped), 0)
     FROM crawl_runs"""

# ``status`` intentionally reads an existing mirror without mutating it. Older
# state databases therefore have no v8 reason column yet; the legacy query
# retains their normal history instead of making inspection fail.
_LEGACY_RUN_HISTORY_SQL = """SELECT
        COALESCE(SUM(status = 'completed'), 0),
        COALESCE(SUM(status = 'running'), 0),
        COALESCE(SUM(status = 'interrupted'), 0),
        COALESCE(SUM(pages), 0),
        COALESCE(SUM(assets), 0),
        COALESCE(SUM(page_errors), 0),
        COALESCE(SUM(asset_errors), 0),
        COALESCE(SUM(skipped), 0)
     FROM crawl_runs"""


def load_run_history(conn: sqlite3.Connection) -> RunHistory:
    """Cumulative work across every crawl run (``src/status.rs:546``)."""
    try:
        row = conn.execute(_RUN_HISTORY_SQL).fetchone()
    except sqlite3.OperationalError as error:
        message = str(error)
        if "no such column: termination_reason" in message:
            try:
                legacy = conn.execute(_LEGACY_RUN_HISTORY_SQL).fetchone()
            except sqlite3.Error as legacy_error:
                raise StatusError(f"query legacy crawl_runs: {legacy_error}") from legacy_error
            if legacy is None:  # pragma: no cover - an aggregate always returns one row
                return RunHistory()
            return RunHistory(
                completed=_count(legacy[0]),
                active=_count(legacy[1]),
                interrupted=_count(legacy[2]),
                runtime_budget=0,
                pages=_count(legacy[3]),
                assets=_count(legacy[4]),
                page_errors=_count(legacy[5]),
                asset_errors=_count(legacy[6]),
                skipped=_count(legacy[7]),
            )
        if "no such table: crawl_runs" in message:
            return RunHistory()
        raise StatusError(f"query crawl_runs: {error}") from error
    if row is None:  # pragma: no cover - an aggregate always returns one row
        return RunHistory()
    return RunHistory(
        completed=_count(row[0]),
        active=_count(row[1]),
        interrupted=_count(row[2]),
        runtime_budget=_count(row[3]),
        pages=_count(row[4]),
        assets=_count(row[5]),
        page_errors=_count(row[6]),
        asset_errors=_count(row[7]),
        skipped=_count(row[8]),
    )


def load_evidence_summary(conn: sqlite3.Connection) -> EvidenceSummary:
    """Retained attempts and browser generations (``src/status.rs:612``)."""
    try:
        row = conn.execute(
            "SELECT"
            " COALESCE(SUM(kind = 'page'), 0),"
            " COALESCE(SUM(kind = 'asset'), 0),"
            " COALESCE(SUM(outcome = 'failed'), 0),"
            " COALESCE(SUM(outcome = 'retry'), 0)"
            " FROM capture_attempts"
        ).fetchone()
    except sqlite3.OperationalError as error:
        if "no such table: capture_attempts" in str(error):
            return EvidenceSummary()
        raise StatusError(f"query capture attempts: {error}") from error
    try:
        generation_row = conn.execute("SELECT COUNT(*) FROM browser_sessions").fetchone()
    except sqlite3.Error as error:
        raise StatusError(f"query browser sessions: {error}") from error
    if row is None or generation_row is None:  # pragma: no cover - aggregates always return one row
        return EvidenceSummary()
    return EvidenceSummary(
        page_attempts=_count(row[0]),
        asset_attempts=_count(row[1]),
        failed_attempts=_count(row[2]),
        retry_attempts=_count(row[3]),
        browser_generations=_count(generation_row[0]),
    )


def load_latest_verification(conn: sqlite3.Connection) -> VerificationSummary | None:
    """The newest verification run, if any (``src/status.rs:655``)."""
    try:
        row = conn.execute(
            "SELECT v.status,v.pages_checked,v.pages_passed,v.pages_failed,"
            " b.generation,b.product"
            " FROM verification_runs v"
            " LEFT JOIN browser_sessions b ON b.id=v.browser_session_id"
            " ORDER BY v.id DESC LIMIT 1"
        ).fetchone()
    except sqlite3.Error:
        return None
    if row is None:
        return None
    # A verification whose browser session is missing makes the left join null:
    # the Rust mapper reads a non-nullable String there, so that read fails and
    # the whole lookup degrades to "no verification recorded".
    if row[0] is None or row[5] is None:
        return None
    try:
        failures_row = conn.execute(
            "SELECT COUNT(*) FROM verification_pages p"
            " JOIN verification_runs v ON v.id=p.verification_run_id"
            " WHERE v.id=(SELECT MAX(id) FROM verification_runs)"
            "   AND p.failure_kind='external_request'"
        ).fetchone()
    except sqlite3.Error as error:
        raise StatusError(f"load verification external failures: {error}") from error
    return VerificationSummary(
        status=str(row[0]),
        pages_checked=_count(row[1]),
        pages_passed=_count(row[2]),
        pages_failed=_count(row[3]),
        external_request_failures=_count(failures_row[0]) if failures_row is not None else 0,
        browser_generation=None if row[4] is None else int(row[4]),
        browser_product=str(row[5]),
    )


def contributor_ids(json_text: str) -> list[str]:
    """Extract every ``"id":"..."`` value from a contributors blob (``src/status.rs:725``)."""
    values: list[str] = []
    rest = json_text
    while True:
        marker = rest.find('"id":"')
        if marker < 0:
            break
        after = rest[marker + len('"id":"') :]
        end = after.find('"')
        if end < 0:
            break
        values.append(after[:end])
        rest = after[end + 1 :]
    return values


def load_site_policy_summary(conn: sqlite3.Connection) -> SitePolicySummary | None:
    """The site policy of the last page attempt plus its detected platforms (``src/status.rs:693``)."""
    try:
        row = conn.execute(
            "SELECT site_policy_hash,policy_contributors_json"
            " FROM capture_attempts"
            " WHERE kind='page' AND site_policy_hash != ''"
            " ORDER BY id DESC LIMIT 1"
        ).fetchone()
    except sqlite3.Error:
        return None
    if row is None:
        return None
    hash_value, contributors_json = str(row[0]), str(row[1])
    try:
        cursor = conn.execute(
            "SELECT DISTINCT platform FROM platform_detections"
            " WHERE run_id=(SELECT MAX(id) FROM crawl_runs) ORDER BY platform"
        )
    except sqlite3.Error as error:
        raise StatusError(f"prepare platform status: {error}") from error
    try:
        rows = cursor.fetchall()
    except sqlite3.Error as error:
        raise StatusError(f"read platform status: {error}") from error
    platforms = [str(entry[0]) for entry in rows]
    platforms.sort()
    return SitePolicySummary(
        hash=hash_value,
        contributors=contributor_ids(contributors_json),
        platforms=platforms,
    )


def load_queue_stats(conn: sqlite3.Connection) -> tuple[QueueStats, QueueStats]:
    """Queue state for ``pages`` and ``assets`` (``src/status.rs:738``)."""

    def load_table(table: str) -> QueueStats:
        query = (
            f"SELECT status, COUNT(*), COALESCE(SUM(attempts), 0),"
            f" COALESCE(MAX(attempts), 0) FROM {table} GROUP BY status"
        )
        try:
            rows = conn.execute(query).fetchall()
        except sqlite3.Error as error:
            raise StatusError(f"query {table}: {error}") from error
        stats = QueueStats()
        for row in rows:
            status, count, attempts, max_attempts = str(row[0]), _count(row[1]), _count(row[2]), _count(row[3])
            if status == "seen":
                stats.seen = count
            elif status == "retry":
                stats.retry = count
            elif status == "failed":
                stats.failed = count
            stats.attempts += attempts
            stats.max_attempts = max(stats.max_attempts, max_attempts)
        return stats

    return load_table("pages"), load_table("assets")


def json_usize(json_text: str, key: str) -> int | None:
    """Read a non-negative integer field without parsing the document (``src/status.rs:797``).

    The integrity report is grab's own compact JSON, so this stays a scan: it
    deliberately does not tolerate whitespace between ``:`` and the digits, which
    matches the writer and the Rust reader.
    """
    _, separator, rest = json_text.partition(f'"{key}":')
    if not separator:
        return None
    digits = ""
    for character in rest:
        if not character.isascii() or not character.isdigit():
            break
        digits += character
    if not digits:
        return None
    return int(digits)


def json_bool(json_text: str, key: str) -> bool | None:
    """Read a boolean field without parsing the document (``src/status.rs:804``)."""
    _, separator, rest = json_text.partition(f'"{key}":')
    if not separator:
        return None
    value = whitespace.trim_start(rest)
    if value.startswith("true"):
        return True
    if value.startswith("false"):
        return False
    return None


def load_finalization_status(path: Path) -> FinalizationStatus | None:
    """Read ``_grab/diagnostics/integrity.json`` when finalization wrote one (``src/status.rs:776``)."""
    if not path.is_file():
        return None
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError as error:
        raise StatusError(f"{path}: read integrity report: {error}") from error
    except OSError as error:
        raise StatusError(f"{path}: read integrity report: {error}") from error
    integrity_clean = json_bool(text, "integrity_clean")
    if integrity_clean is None:
        return None

    def integer(key: str) -> int:
        value = json_usize(text, key)
        return 0 if value is None else value

    return FinalizationStatus(
        images_converted=integer("images_converted"),
        images_kept_original=integer("images_kept_original"),
        images_skipped=integer("images_skipped"),
        bytes_saved=integer("bytes_saved"),
        broken_local_references=integer("broken_local_references"),
        remote_resource_dependencies=integer("remote_resource_dependencies"),
        integrity_clean=integrity_clean,
    )


# -- the report -----------------------------------------------------------


def status(root: Path, show_cpu: bool) -> StatusReport:
    """Collect the status report for one mirror root (``src/status.rs:172``)."""
    grab_dir = root / "_grab"
    state_path = grab_dir / "state.db"
    log_path = grab_dir / "grab.log"
    conn = _open_state(root, state_path)
    try:
        pages, assets = load_counts(conn)
        page_queue, asset_queue = load_queue_stats(conn)
        workers = load_worker_config(conn)
        log = parse_latest_log(log_path)
        chromium = parse_chromium_log(grab_dir / "chromium.log") if show_cpu else None
        chromium_telemetry_mode = (
            read_chromium_telemetry_mode(grab_dir / "chromium-telemetry.meta") if show_cpu else None
        )
        history = load_run_history(conn)
        evidence = load_evidence_summary(conn)
        site_policy = load_site_policy_summary(conn)
        verification = load_latest_verification(conn)
        required_resources = load_required_resources(conn)
    finally:
        conn.close()
    finalization = load_finalization_status(grab_dir / "diagnostics" / "integrity.json")
    return StatusReport(
        root=root,
        workers=workers,
        pages=pages,
        assets=assets,
        page_queue=page_queue,
        asset_queue=asset_queue,
        log=log,
        chromium=chromium,
        chromium_telemetry_mode=chromium_telemetry_mode,
        history=history,
        evidence=evidence,
        site_policy=site_policy,
        verification=verification,
        finalization=finalization,
        required_resources=required_resources,
    )


def load_required_resources(conn: sqlite3.Connection) -> RequiredResourcesSummary | None:
    """Judge omitted browser bodies against the manifest, when any page recorded them."""
    try:
        omitted = load_omitted_bodies(conn)
    except sqlite3.Error:
        return None
    if omitted.pages_assessed == 0:
        return None
    return required.summarize(omitted)


def _open_state(root: Path, state_path: Path) -> sqlite3.Connection:
    """Open ``state.db`` for reading, mapping failures onto a status error.

    The file is checked for first: a bare ``sqlite3.connect`` creates an empty
    database, which would leave a stray ``_grab/state.db`` behind in a mirror
    that never had one. Reporting the absence is both more useful and
    non-destructive. (The original implementation created the file; the other
    read-only subcommands already guarded, so this is the more consistent
    behaviour too.)
    """
    if not state_path.is_file():
        raise StatusError(f"{root}: no state.db found at '{state_path}'")
    try:
        # `as_uri` percent-escapes the path; interpolating it raw would let a
        # `%XX` in a mirror directory name decode into a different path and a
        # `?` truncate the URI, dropping `mode=ro` and creating the file.
        # `grab.verify` opens the same file the same way.
        return sqlite3.connect(f"{state_path.as_uri()}?mode=ro", uri=True)
    except sqlite3.Error as error:
        raise StatusError(f"{root}: failed to open state.db: {error}") from error


# -- printing -------------------------------------------------------------


def print_counts(label: str, counts: dict[str, int], statuses: Sequence[str]) -> None:
    """Print one ``Pages:``/``Assets:`` line (``src/status.rs:1094``)."""
    values = [f"{counts[status]} {status}" for status in statuses if status in counts]
    if not values:
        print(f"{label}: none")
    else:
        print(f"{label}: {', '.join(values)}")


def print_retry_status(label: str, stats: QueueStats) -> None:
    """Print one ``Retries (...)`` line and its pending line (``src/status.rs:813``)."""
    print(
        f"Retries ({label}): {stats.retry} queued, {stats.failed} failed;"
        f" {stats.attempts} recorded attempts (max {stats.max_attempts})"
    )
    if stats.seen > 0:
        print(f"Pending ({label}): {stats.seen} queued")


def print_status(report: StatusReport) -> None:
    """Print the full report (``src/status.rs:216``)."""
    print(f"Crawl status: {report.root}")
    workers = report.workers
    if workers.workers is not None or workers.asset_workers is not None or workers.browser_pages is not None:
        parts: list[str] = []
        if workers.workers is not None:
            parts.append(f"{workers.workers} page")
        if workers.asset_workers is not None:
            parts.append(f"{workers.asset_workers} asset")
        if workers.asset_per_host is not None:
            parts.append(f"{workers.asset_per_host} per host")
        if workers.browser_pages is not None:
            parts.append(f"{workers.browser_pages} browser pages")
        print(f"Workers: {', '.join(parts)}")

    history = report.history
    if history.completed > 0 or history.active > 0 or history.interrupted > 0:
        print(
            f"Crawl runs: {history.completed} completed, {history.active} active,"
            f" {history.interrupted} interrupted"
        )
        if history.runtime_budget > 0:
            print(
                f"Bounded runs: {history.runtime_budget} stopped by runtime budget"
                " (partial mirrors were not finalized)"
            )
        print(
            f"Cumulative run work: {history.pages} pages, {history.assets} assets,"
            f" {history.skipped} skipped, {history.page_errors} page errors,"
            f" {history.asset_errors} asset errors"
        )

    evidence = report.evidence
    if evidence.page_attempts > 0 or evidence.asset_attempts > 0 or evidence.browser_generations > 0:
        print(
            f"Capture evidence: {evidence.page_attempts} page attempts,"
            f" {evidence.asset_attempts} asset attempts, {evidence.browser_generations} browser generations"
        )
        if evidence.failed_attempts > 0 or evidence.retry_attempts > 0:
            print(f"Attempt outcomes: {evidence.failed_attempts} failed, {evidence.retry_attempts} retry records")

    if report.site_policy is not None:
        policy = report.site_policy
        print(f"Site policy: {policy.hash}")
        if policy.contributors:
            print(f"Policy contributors: {', '.join(policy.contributors)}")
        if policy.platforms:
            print(f"Detected platforms: {', '.join(policy.platforms)}")

    if report.verification is not None:
        verification = report.verification
        suffix = "" if verification.external_request_failures == 1 else "s"
        print(
            f"Latest verification: {verification.status} — {verification.pages_checked} checked,"
            f" {verification.pages_passed} passed, {verification.pages_failed} failed,"
            f" {verification.external_request_failures} external dependency failure{suffix}"
        )
        print(f"Verification replay checks: {REPLAY_CHECKS}")
        print(f"Verification does not check: {REPLAY_NOT_CHECKED}")
        if verification.browser_generation is not None:
            product = f" ({verification.browser_product})" if verification.browser_product else ""
            print(f"Verification browser: generation {verification.browser_generation}{product}")

    print_counts("Pages", report.pages, ("visited", "failed", "not_found", "skipped"))
    print_counts("Assets", report.assets, ("done", "failed", "skipped"))
    print_retry_status("pages", report.page_queue)
    print_retry_status("assets", report.asset_queue)

    if report.finalization is not None:
        finalization = report.finalization
        print(
            f"Finalization: {finalization.images_converted} converted,"
            f" {finalization.images_kept_original} kept, {finalization.images_skipped} skipped,"
            f" {finalization.bytes_saved} bytes saved"
        )
        if finalization.integrity_clean:
            print("Integrity: clean — 0 broken local refs, 0 remote resource dependencies")
        else:
            print(
                f"Integrity: incomplete — {finalization.broken_local_references} broken local refs,"
                f" {finalization.remote_resource_dependencies} remote resource dependencies"
            )

    if report.required_resources is not None:
        print(f"Required resources: {report.required_resources.describe()}")
        for url in report.required_resources.missing_samples:
            print(f"  missing: {url}")

    log = report.log
    print(f"Latest run: {format_duration(log.duration)}")
    if log.first_page is not None and log.last_page is not None:
        print(f"Page completions: {log.page_completions} over {format_duration(log.last_page - log.first_page)}")
    if log.first_asset is not None and log.last_asset is not None:
        print(f"Asset completions: {log.asset_completions} over {format_duration(log.last_asset - log.first_asset)}")
    if log.fallback_assets > 0 or log.browser_assets > 0:
        print(
            f"Asset sources: {log.browser_assets} browser-captured, {log.fallback_assets} HTTP fallback"
            f" ({log.fallback_original_assets} fallback original)"
        )
    if log.fallback_protocols:
        protocols = ", ".join(
            f"{protocol} ({hosts} hosts)" for protocol, hosts in log.fallback_protocols.items()
        )
        print(f"HTTP fallback protocols: {protocols}")
    if log.last_page is not None and log.last_asset is not None and log.last_asset > log.last_page:
        print(f"Asset tail after last page: {format_duration(log.last_asset - log.last_page)}")
    if log.sitemap_urls is not None:
        print(f"Sitemap URLs collected: {log.sitemap_urls}")

    if report.chromium is not None:
        print_chromium_summary(report.chromium, report.chromium_telemetry_mode)


def print_chromium_summary(summary: ChromiumLogSummary, telemetry_mode: str | None) -> None:
    """Print the ``Chromium ...`` block (``src/status.rs:375``)."""
    last = summary.last_timestamp_ms
    if last is None:
        return
    first = summary.first_timestamp_ms
    duration = (0 if first is None else max(last - first, 0)) / 1000.0
    print(f"Chromium log: {summary.snapshots} snapshots over {format_duration(duration)}")
    final_label = "final recorded shared-process sample" if telemetry_mode == "shared-process" else "shutdown"
    last_active = summary.last_active
    print(
        f"Chromium targets: peak {summary.peak.targets} total"
        f" ({summary.peak.page_targets} pages, {summary.peak.worker_targets} workers),"
        f" last active {last_active.targets if last_active else 0} total"
        f" ({last_active.page_targets if last_active else 0} pages,"
        f" {last_active.worker_targets if last_active else 0} workers);"
        f" {final_label} {summary.shutdown.targets} total"
    )
    print(
        f"Chromium memory: peak {format_bytes(summary.peak.process_rss_bytes)} RSS,"
        f" {format_bytes(summary.peak.js_heap_used_bytes)} JS heap;"
        f" last active {format_bytes(last_active.process_rss_bytes if last_active else 0)} RSS,"
        f" {format_bytes(last_active.js_heap_used_bytes if last_active else 0)} JS heap"
    )
    print(
        f"Chromium CPU: last active {last_active.cpu_percent if last_active else 0.0:.1f}%"
        f" ({last_active.cpu_delta_seconds if last_active else 0.0:.2f}s CPU / interval),"
        f" peak {summary.peak.cpu_percent:.1f}%, cumulative {summary.cpu.cpu_seconds:.1f}s"
    )
    print_cpu_summary(summary.cpu)
    print(
        f"Chromium processes: peak {summary.peak.processes},"
        f" last active {last_active.processes if last_active else 0};"
        f" active tabs: peak {summary.peak.active_tabs},"
        f" last active {last_active.active_tabs if last_active else 0}"
    )
    print(
        f"Chromium open file descriptors: peak {summary.peak.open_fds},"
        f" last active {last_active.open_fds if last_active else 0}"
    )
    print(
        f"Chromium DOM: peak {summary.peak.documents} documents, {summary.peak.nodes} nodes,"
        f" {summary.peak.js_event_listeners} event listeners;"
        f" last active {last_active.documents if last_active else 0} documents,"
        f" {last_active.nodes if last_active else 0} nodes,"
        f" {last_active.js_event_listeners if last_active else 0} event listeners"
    )


def print_cpu_summary(cpu: CpuSummary) -> None:
    """Print the CPU distribution block (``src/status.rs:462``)."""
    if cpu.samples == 0:
        return
    print(
        f"Chromium CPU distribution: {cpu.samples} samples,"
        f" weighted average {cpu.time_weighted_percent:.1f}%, mean {cpu.mean_percent:.1f}%,"
        f" median {cpu.median_percent:.1f}%, p90 {cpu.p90_percent:.1f}%, p95 {cpu.p95_percent:.1f}%,"
        f" p99 {cpu.p99_percent:.1f}%, stddev {cpu.stddev_percent:.1f}%,"
        f" CV {cpu.coefficient_of_variation:.2f}, max/mean {cpu.max_to_mean:.1f}x"
    )
    print(
        f"Chromium CPU bursts: {cpu.at_least_10_percent} samples >=10%,"
        f" {cpu.at_least_50_percent} >=50%, {cpu.at_least_100_percent} >=100%"
    )
    for bucket in cpu.buckets:
        print(
            f"Chromium CPU bucket: {format_bucket_time(bucket.start_seconds)}"
            f"-{format_bucket_time(bucket.end_seconds)} {bucket.cpu_percent:.1f}%"
        )


def format_bucket_time(seconds: float) -> str:
    """Render a bucket boundary (``src/status.rs:493``)."""
    return f"{seconds:.0f}s"
