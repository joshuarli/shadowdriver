"""Site-local crawl engine.

Port of ``src/cloner.rs``: the largest module of the original. One ``Cloner``
owns one website's crawl: its output tree, its scheduler database view, its
page and asset worker pools, retry policy, the per-origin rate-limit gate, the
site-local browser circuit breaker, render-policy construction, the
CDP-response cache, and per-page diagnostics evidence.

Where the Rust uses ``Arc<Mutex<...>>`` around shared state this port uses a
plain attribute: every mutation happens on one event loop, so the lock adds
nothing. What is preserved exactly is the *order* of state changes and the
saturating arithmetic, because those are observable (see the module docstring
of `grab.admission` for the same note).

Workers are ``asyncio.Task``s. The Rust's ``WaitGroup``/``WorkQueue``/
``RuntimeBudget``/``BrowserAdmission``/``BrowserCircuit`` already exist in
`grab.admission` and are imported rather than re-ported; the edge-triggered
``race(notified, sleep(25ms))`` idiom is deliberate there and is used here too.
"""

from __future__ import annotations

import asyncio
import dataclasses
import hashlib
import logging
import math
import os
import secrets
import stat
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Final, cast
from urllib.parse import SplitResult, urlsplit

from grab import finalize, mirror, mirror_policy, required, robots, runtime, urlx, whitespace
from grab.admission import (
    BrowserAdmission,
    BrowserCircuit,
    PageOriginAdmission,
    PageOriginBackoff,
    RuntimeBudget,
    WaitGroup,
    WorkClaim,
    WorkQueue,
    race,
    wait_for_site_cancellation,
    wait_for_work_or_site_cancellation,
)
from grab.asset.download import (
    Downloader,
    DownloadError,
    FileBody,
    MemoryBody,
    TooLargeError,
    TooSmallError,
    backoff,
    collected_cache_key,
    downgrade_to_http,
    force_fallback,
    is_transient,
)
from grab.auth import BrowserCookieSource
from grab.config import (
    BROWSER_INFRA_REQUEUES,
    BROWSER_REQUEUE_BACKOFF_CAP,
    BROWSER_REQUEUE_EXPONENT_CAP,
    CHECKPOINT_INTERVAL,
    MAX_ASSET_RETRIES,
    MIN_PAGE_BYTES,
    PAGE_RENDER_RETRIES,
    RATE_LIMIT_REQUEUES,
    RETRY_BAN_MULTIPLIER,
    SHUTDOWN_GATE_POLL,
    Config,
    Traversal,
)
from grab.control import InteractionGate
from grab.errors import CrawlError, ErrorKind
from grab.events import EventWriter
from grab.page import classify
from grab.seen import (
    CaptureAttemptFinish,
    CaptureAttemptKind,
    CaptureAttemptOutcome,
    CaptureAttemptStart,
    CrawlRunProvenance,
    LoadResult,
    PageOffer,
    PageResumeEntry,
    # The stand-in for `grab.stats.Progress`: field-for-field identical, and
    # `Seen` accepts either. The alias keeps the interchange explicit where a
    # `stats.Progress` snapshot is handed to `Seen` rather than hidden in a cast.
    Progress as SeenProgress,
    ReadinessSnapshot,
    ResourceMeta,
    Seen,
    readiness_evidence_json,
)
from grab.site import platform as site_platform, registry as site_registry
from grab.site.policy import NamedHook
from grab.stats import Failure, RunResult, Stats

__all__ = [
    "AssetItem",
    "Cloner",
    "Inner",
    "PageItem",
    "SiteRunError",
    "browser_requeue_delay",
    "collected_cache_key",
    "format_size",
    "hook_results_json",
    "looks_like_browser_error_page",
    "looks_like_not_found_page",
    "looks_like_rate_limit_page",
    "looks_like_waf_challenge",
    "page_path_key",
    "page_render_policy",
    "render_error_kind",
    "rewrite_asset_reference",
    "should_recapture_platform_seed",
    "truncate_utf8",
]


# The Rust module target is `grab::cloner`; the sub-loggers below use explicit
# `cloner::*` targets, which is why only this one carries the `grab` prefix.
_log = logging.getLogger("grab.cloner")
_progress_log = logging.getLogger("cloner.progress")
_readiness_log = logging.getLogger("cloner.readiness")
_conn_log = logging.getLogger("cloner.conn")
_html_log = logging.getLogger("cloner.html")
# The Rust logs the collected-response cache decisions under `cloner::cdp`.
_cdp_log = logging.getLogger("cloner.cdp")

# ---------------------------------------------------------------------------
# Bounded constants (cloner.rs:354, 468, 469, 2262-2267)
# ---------------------------------------------------------------------------

# ---------------------------------------------------------------------------
# Small shared types (cloner.rs:311-348)
# ---------------------------------------------------------------------------

# `type Discovered = Arc<Mutex<FxHashSet<(Url, String)>>>` — every asset URL
# discovered from one page render, with its referer. One event loop, so a plain
# set is the whole story.
type Discovered = set[tuple[urlx.Url, str]]

# `RefSink`: the HTML/CSS rewriters report each referenced URL through this.
# The return value is the rewritten reference, exactly as in the Rust.
type RefSink = Callable[[urlx.Url, urlx.Kind], str]


@dataclass(slots=True)
class PageItem:
    """One queued page render (``cloner.rs:313``)."""

    u: urlx.Url
    depth: int
    browser_retries: int = 0
    rate_limit_retries: int = 0


@dataclass(slots=True)
class AssetItem:
    """One queued asset download (``cloner.rs:332``)."""

    u: urlx.Url
    referer: str
    retries: int = 0
    fallback: urlx.Url | None = None


class ActivePageGuard:
    """Keeps the site-local active-render counter honest across every early page
    return — notably 429 and browser-infrastructure requeues (``cloner.rs:322``).
    """

    __slots__ = ("_active_pages",)

    def __init__(self, active_pages: list[int]) -> None:
        # A one-element list stands in for the Rust `AtomicUsize`; the counter
        # is read as `c.active_pages[0]`.
        self._active_pages = active_pages

    def __enter__(self) -> ActivePageGuard:
        return self

    def __exit__(self, *exc: object) -> None:
        self._active_pages[0] -= 1


@dataclass(slots=True)
class HostRetryState:
    """Per-host retry coordinator state (``cloner.rs:344``).

    When transient asset download errors occur they are batched here instead of
    spawning an independent sleep-and-retry task per asset. A single
    coordinator per host drains the batch after the backoff window, avoiding
    the scatter of wake-up times that makes retries feel serial.
    """

    pending: list[AssetItem] = field(default_factory=list)
    coordinator_active: bool = False
    next_flush: float = 0.0


class SiteRunError(Exception):
    """A failure in the crawler's own task machinery (``cloner.rs:770``).

    Ordinary page and asset capture failures remain recorded in `RunResult` and
    are not site-fatal.
    """

    def __init__(self, reason: str) -> None:
        super().__init__(reason)
        self.reason = reason


def _out_root_of(cfg: Config, seed_host: str) -> Path:
    return cfg.host_dir(seed_host)


# ---------------------------------------------------------------------------
# Inner: the site-runner object (cloner.rs:726)
# ---------------------------------------------------------------------------


class Inner:
    """Everything one site run shares between its workers.

    Field names follow the Rust struct so the two can be read side by side. The
    Rust's ``collected_cache`` field is deliberately absent: the collected-body
    cache lives on `grab.asset.download.Downloader` (``c.dl``), which is also
    where the Rust's ``AssetResult`` assembly for a cache hit lives.
    """

    __slots__ = (
        "accept_exts",
        "active_pages",
        "asset_fallbacks",
        "asset_queue",
        "attached",
        "background_tasks",
        "browser_admission",
        "browser_circuit",
        "browser_gate",
        "cancellation",
        "cancelled",
        "canon_root",
        "cfg",
        "dl",
        "enqueued",
        "admitted_pages",
        "admitted_assets",
        "pending_assets",
        "events",
        "interaction",
        "out_root",
        "page_origin_backoff",
        "page_queue",
        "platform_by_host",
        "pool",
        "retry_batcher",
        "robots",
        "runtime_budget",
        "seed",
        "seed_host",
        "seen",
        "seen_content",
        "site_index",
        "started",
        "stats",
        "wg",
    )

    def __init__(
        self,
        cfg: Config,
        seed: urlx.Url,
        pool: Any,
        runtime_budget: RuntimeBudget,
        browser_admission: BrowserAdmission,
        site_index: int,
        auth_cookies: BrowserCookieSource | None = None,
        *,
        events: EventWriter | None = None,
        interaction: InteractionGate | None = None,
        attached: bool = False,
    ) -> None:
        self.cfg = cfg
        self.seed = seed
        self.seed_host = seed.host or ""
        self.out_root = _out_root_of(cfg, self.seed_host)
        self.pool = pool
        # The shared pool enforces process capacity. This gate preserves the
        # configured browser-page limit for this one website before a render
        # can consume another site's aggregate capacity.
        self.browser_gate = asyncio.Semaphore(max(cfg.browser_pages, 0))
        self.browser_admission = browser_admission
        self.site_index = site_index
        self.events = events
        self.interaction = interaction
        self.attached = attached

        # Scale per-host HTTP concurrency with the asset worker pool so --jobs
        # and --asset-workers are not silently capped by a smaller fixed origin
        # limit.
        dl_max_per_host = max(cfg.asset_workers, 1)
        dl_ban_threshold = (
            cfg.ban_threshold * RETRY_BAN_MULTIPLIER if cfg.retry_failed else cfg.ban_threshold
        )
        self.dl = Downloader(
            cfg.user_agent,
            cfg.timeout.total_seconds(),
            cfg.max_asset_bytes,
            cfg.min_asset_bytes,
            dl_ban_threshold,
            dl_max_per_host,
            cfg.http_only,
            auth_cookies=auth_cookies,
            auth_host=self.seed_host,
        )

        try:
            self.canon_root = self.out_root.resolve(strict=True)
        except OSError:
            self.canon_root = self.out_root
        self.accept_exts = frozenset(cfg.accept_asset_exts)
        self.robots = robots.allow_all()
        self.seen = Seen(cfg.max_attempts)
        self.stats = Stats()
        self.enqueued = 0
        self.admitted_pages: set[str] = set()
        self.admitted_assets: set[str] = set()
        self.pending_assets: set[str] = set()
        self.seen_content: dict[str, Path] = {}
        self.asset_fallbacks: dict[str, urlx.Url] = {}
        self.page_queue: WorkQueue[PageItem] = WorkQueue(max(cfg.workers, 1) * 8)
        self.asset_queue: WorkQueue[AssetItem] = WorkQueue(max(cfg.asset_workers, 1) * 8)
        self.retry_batcher: dict[str, HostRetryState] = {}
        self.page_origin_backoff: dict[str, PageOriginBackoff] = {}
        self.browser_circuit = BrowserCircuit()
        self.platform_by_host: dict[str, site_platform.Platform] = {}
        self.wg = WaitGroup()
        self.active_pages = [0]
        self.started = False
        self.cancelled = False
        self.cancellation = asyncio.Event()
        self.runtime_budget = runtime_budget
        self.background_tasks: list[asyncio.Task[Any]] = []

    # -- helpers used by the workers ----------------------------------------

    def mark_cancelled(self) -> bool:
        """Publish site cancellation; returns True when this call was the first.

        ``c.cancelled.swap(true, Ordering::AcqRel)`` (``cloner.rs:1438``) is
        also the cancellation publication used by a worker-failure abort.
        """
        if self.cancelled:
            return False
        self.cancelled = True
        self.cancellation.set()
        return True


def emit_progress(c: Inner) -> None:
    """Emit one progress record when a page or asset has just completed.

    The counters are the same live snapshot the progress text is written from;
    ``pages_queued`` includes pages waiting in the queue and pages currently
    rendering.
    """
    if c.events is None:
        return
    snapshot = c.stats.snapshot()
    c.events.progress(
        pages_done=snapshot.pages,
        pages_queued=len(c.page_queue) + c.active_pages[0],
        assets_done=snapshot.assets,
        browser_failures=snapshot.browser_failures,
        rate_limit_waits=snapshot.rate_limit_waits,
    )


class Cloner:
    """One website's crawl (``cloner.rs:763``)."""

    def __init__(
        self,
        seed: urlx.Url,
        cfg: Config,
        pool: Any,
        runtime_budget: RuntimeBudget | None = None,
        browser_admission: BrowserAdmission | None = None,
        site_index: int = 0,
        auth_cookies: BrowserCookieSource | None = None,
        *,
        events: EventWriter | None = None,
        interaction: InteractionGate | None = None,
        attached: bool = False,
    ) -> None:
        if runtime_budget is None:
            runtime_budget = RuntimeBudget()
        if browser_admission is None:
            browser_admission = BrowserAdmission(cfg.browser_pages)
        self.inner = Inner(
            cfg,
            seed,
            pool,
            runtime_budget,
            browser_admission,
            site_index,
            auth_cookies,
            events=events,
            interaction=interaction,
            attached=attached,
        )

    @classmethod
    def new(cls, seed: urlx.Url, cfg: Config, pool: Any) -> Cloner:
        """``Cloner::new`` (``cloner.rs:791``)."""
        return cls(seed, cfg, pool)

    @classmethod
    def with_runtime_budget_and_admission(
        cls,
        seed: urlx.Url,
        cfg: Config,
        pool: Any,
        runtime_budget: RuntimeBudget,
        browser_admission: BrowserAdmission,
        site_index: int,
        auth_cookies: BrowserCookieSource | None = None,
        events: EventWriter | None = None,
        interaction: InteractionGate | None = None,
        attached: bool = False,
    ) -> Cloner:
        """``Cloner::with_runtime_budget_and_admission`` (``cloner.rs:805``)."""
        return cls(
            seed,
            cfg,
            pool,
            runtime_budget,
            browser_admission,
            site_index,
            auth_cookies,
            events=events,
            interaction=interaction,
            attached=attached,
        )

    # ----------------------------------------------------------------- run

    async def run(self) -> RunResult:
        """Crawl the site; raises `SiteRunError` for the crawler's own failures."""
        c = self.inner

        state_path = c.out_root / "_grab" / "state.db"
        run_mode = _run_mode(c.cfg)
        run_provenance = crawl_run_provenance(c.cfg, c.seed)
        run_started = False
        if c.cfg.respect_robots:
            await load_robots(c)

        # Open state DB when resuming, updating, or retrying failed assets.
        should_open_state = (c.cfg.resume and not c.cfg.refresh) or c.cfg.retry_failed
        if should_open_state:
            run_started = await self._resume(c, state_path, run_mode, run_provenance)

        if not run_started:
            try:
                c.seen.begin_run_with_provenance(run_mode, run_provenance)
            except Exception as error:
                _log.warning("could not record crawl start: %s", error)

        close_event = asyncio.Event()
        checkpoint_stop = asyncio.Event()
        checkpoint_task: asyncio.Task[None] | None = None
        if c.cfg.persist:
            checkpoint_task = runtime.spawn(
                _checkpoint_supervisor(c, state_path, checkpoint_stop), name="checkpoint"
            )

        enqueue_page(c, c.seed, 0, "", "seed")

        # The coordinator starts this deadline only after browser startup and
        # site dispatch. A site-local supervisor translates that shared event
        # into queue closure and worker cancellation without terminating the
        # process-wide browser on behalf of one site.
        budget_done = asyncio.Event()
        budget_task = runtime.spawn(_runtime_budget_supervisor(c, budget_done), name="budget")

        worker_errors: list[str] = []
        page_workers = [
            runtime.spawn(_page_worker(c, worker_errors), name=f"page-worker-{index}")
            for index in range(max(c.cfg.workers, 1))
        ]
        asset_workers = [
            runtime.spawn(_asset_worker(c, worker_errors), name=f"asset-worker-{index}")
            for index in range(max(c.cfg.asset_workers, 1))
        ]
        sitemap_task: asyncio.Task[None] | None = None
        if c.cfg.follow_sitemap and not c.cfg.single:
            _log.info("seeding from sitemaps …")
            c.wg.add(1)
            sitemap_task = runtime.spawn(_sitemap_worker(c, worker_errors), name="sitemap")

        # Gate the close watcher: refuse to wait until the crawl has actually
        # started. Prevents the race where wg is 0 from pre-enqueue and we shut
        # down early.
        c.started = True
        close_task = runtime.spawn(_close_supervisor(c, close_event), name="close")

        infrastructure_errors: list[str] = []
        await close_event.wait()
        if close_task.cancelled():
            infrastructure_errors.append("crawl close supervisor stopped unexpectedly")
            abort_pending_work(c)
        elif (close_error := close_task.exception()) is not None:
            infrastructure_errors.append(f"crawl close supervisor failed: {close_error}")
        await _join_workers(page_workers, "page", infrastructure_errors)
        await _join_workers(asset_workers, "asset", infrastructure_errors)

        checkpoint_stop.set()
        if checkpoint_task is not None:
            await _await_task(checkpoint_task)
            if (checkpoint_error := checkpoint_task.exception()) is not None:
                infrastructure_errors.append(f"checkpoint task join failed: {checkpoint_error}")
            elif checkpoint_task.cancelled():
                infrastructure_errors.append("checkpoint task join failed: cancelled")
        if sitemap_task is not None:
            await _await_task(sitemap_task)
            if (sitemap_error := sitemap_task.exception()) is not None:
                infrastructure_errors.append(str(sitemap_error))
            elif sitemap_task.cancelled():
                infrastructure_errors.append("sitemap task join failed: cancelled")

        budget_done.set()
        await _await_task(budget_task)
        if (budget_error := budget_task.exception()) is not None:
            infrastructure_errors.append(f"runtime budget supervisor failed: {budget_error}")
        elif budget_task.cancelled():
            infrastructure_errors.append("runtime budget supervisor failed: cancelled")

        infrastructure_errors.extend(worker_errors)
        await join_background_tasks(c, infrastructure_errors)
        if infrastructure_errors:
            _record_failure_outcome(c, state_path, "; ".join(infrastructure_errors))
            raise SiteRunError("; ".join(infrastructure_errors))

        stop_reason = c.runtime_budget.termination_reason
        if stop_reason is not None:
            try:
                c.seen.interrupt_open_capture_attempts(stop_reason)
            except Exception as error:
                infrastructure_errors.append(str(error))
        if infrastructure_errors:
            raise SiteRunError("; ".join(infrastructure_errors))

        # A deliberately bounded run has a useful partial mirror and fully
        # terminal evidence, but cannot claim the finalizer's integrity audit.
        if stop_reason is not None:
            progress = c.stats.snapshot()
            try:
                c.seen.interrupt_run(cast("SeenProgress", progress), stop_reason)
            except Exception as error:
                _log.warning("reason=%s could not record interrupted crawl: %s", stop_reason, error)
            if c.cfg.persist:
                try:
                    save_state(c, state_path)
                except Exception as error:
                    _log.warning(
                        "reason=%s could not save interrupted resume state: %s", stop_reason, error
                    )
            return RunResult(
                progress=progress,
                out_dir=str(c.out_root),
                failures=c.stats.recorded_failures(),
                finalization=finalize.FinalizationSummary.failed(f"skipped: {stop_reason}"),
            )

        # Persist ordinary terminal crawl state before touching final artifacts.
        # If interrupted during finalization, resume can still rely on the
        # completed scheduler rows and rerun the idempotent finalizer.
        if c.cfg.persist:
            try:
                save_state(c, state_path)
            except Exception as error:
                _log.warning("could not save resume state: %s", error)
        try:
            finalization = finalize.run(c.out_root, c.seen)
        except Exception as error:
            reason = str(error)
            _log.warning("mirror finalization failed: %s", reason)
            c.stats.record_failure(
                Failure(
                    kind=ErrorKind.FINALIZATION,
                    url=str(c.out_root),
                    referer="",
                    reason=reason,
                )
            )
            finalization = finalize.FinalizationSummary.failed(reason)
        required_resources = required_resources_summary(c)
        progress = c.stats.snapshot()
        try:
            c.seen.finish_run(cast("SeenProgress", progress))
        except Exception as error:
            _log.warning("could not record crawl completion: %s", error)
        if c.cfg.persist:
            try:
                save_state(c, state_path)
            except Exception as error:
                _log.warning("could not save finalized resume state: %s", error)
        return RunResult(
            progress=progress,
            out_dir=str(c.out_root),
            failures=c.stats.recorded_failures(),
            finalization=finalization,
            required_resources=required_resources,
        )

    async def _resume(
        self,
        c: Inner,
        state_path: Path,
        run_mode: str,
        run_provenance: CrawlRunProvenance,
    ) -> bool:
        """The ``should_open_state`` half of ``run`` (``cloner.rs:905-1088``).

        Returns whether the run's start was recorded here, which is what the
        Rust's ``run_started`` flag tracks.
        """
        state_path.parent.mkdir(parents=True, exist_ok=True)
        resume_started = time.monotonic()
        try:
            loaded: LoadResult = c.seen.open(state_path)
        except Exception as error:
            _log.warning("could not load state: %s", error)
            return False
        c.seen.reconcile_done_assets(c.canon_root)
        run_started = False
        try:
            c.seen.begin_run_with_provenance(run_mode, run_provenance)
            run_started = True
        except Exception as error:
            _log.warning("could not record crawl start: %s", error)
        pending_pages = len(loaded.unseen)
        pending_assets = len(loaded.assets_unseen)
        _log.info(
            "resume: loaded state in %.3fs (%d visited, %d pending pages, %d pending assets)",
            time.monotonic() - resume_started,
            loaded.visited_count,
            pending_pages,
            pending_assets,
        )
        if c.cfg.update and not loaded.state_found:
            _log.warning(
                "--update requested but no prior state.db was found; starting a normal crawl"
            )
        if loaded.visited_count > 0:
            _log.info("resume: %d pages already done", loaded.visited_count)

        # Re-enqueue pages that were offered but not yet visited.
        if c.cfg.resume and not c.cfg.refresh:
            for entry in loaded.unseen:
                u = _try_parse(entry.url)
                if u is not None:
                    enqueue_restored_page(c, urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www), entry.depth)
            # Re-enqueue failed pages.
            for _, url_str in c.seen.failed_entries():
                u = _try_parse(url_str)
                if u is None:
                    continue
                enqueue_page(
                    c, urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www), 0, "", "retry"
                )

        asset_unseen_count = 0
        if c.cfg.resume and not c.cfg.refresh:
            for asset in loaded.assets_unseen:
                u = _try_parse(asset.url)
                if u is None:
                    continue
                enqueue_asset(
                    c, urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www), asset.referer, "resume", pending=True
                )
                asset_unseen_count += 1
            asset_failed_count = 0
            for url_str, referer in c.seen.asset_failed_entries():
                u = _try_parse(url_str)
                if u is None:
                    continue
                enqueue_asset(
                    c, urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www), referer, "retry"
                )
                asset_failed_count += 1
            asset_total = asset_unseen_count + asset_failed_count
            if asset_total > 0:
                _log.info(
                    "resume: %d asset downloads queued (%d unseen, %d failed retries)",
                    asset_total,
                    asset_unseen_count,
                    asset_failed_count,
                )
        elif c.cfg.retry_failed:
            for asset in loaded.assets_unseen:
                u = _try_parse(asset.url)
                if u is None:
                    continue
                enqueue_asset(
                    c,
                    urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www),
                    asset.referer,
                    "retry-failed",
                    pending=True,
                )
                asset_unseen_count += 1
            for url_str, referer in c.seen.asset_failed_entries():
                u = _try_parse(url_str)
                if u is None:
                    continue
                enqueue_asset(
                    c,
                    urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www),
                    referer,
                    "retry-failed",
                    pending=True,
                )
                asset_unseen_count += 1
            if asset_unseen_count > 0:
                _log.info("--retry-failed: %d failed assets requeued", asset_unseen_count)
            else:
                _log.info("--retry-failed: no failed assets to retry")

        if c.cfg.update and loaded.state_found:
            for entry in c.seen.prepare_update():
                u = _try_parse(entry.url)
                if u is None:
                    continue
                enqueue_existing_page(
                    c,
                    urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www),
                    entry.depth,
                    entry.referer,
                )
            if c.cfg.full_update:
                for asset in c.seen.prepare_asset_update():
                    u = _try_parse(asset.url)
                    if u is None:
                        continue
                    enqueue_existing_asset(
                        c, urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www), asset.referer
                    )
        _log.info(
            "resume: restored scheduler work in %.3fs (%d pages, %d assets)",
            time.monotonic() - resume_started,
            pending_pages,
            pending_assets,
        )

        c.seen.store_meta("workers", str(c.cfg.workers))
        c.seen.store_meta("asset_workers", str(c.cfg.asset_workers))
        c.seen.store_meta("asset_per_host", str(max(c.cfg.asset_workers, 1)))
        c.seen.store_meta("browser_pages", str(c.cfg.browser_pages))
        return run_started


def _run_mode(cfg: Config) -> str:
    if cfg.update:
        return "full-update" if cfg.full_update else "update"
    if cfg.retry_failed:
        return "retry-failed"
    return "resume" if cfg.resume else "crawl"


def _try_parse(raw: str) -> urlx.Url | None:
    try:
        return urlx.Url.parse(raw)
    except urlx.UrlxError:
        return None


def crawl_run_provenance(cfg: Config, seed: urlx.Url) -> CrawlRunProvenance:
    """``Config::crawl_run_provenance`` (``src/config.rs:319``).

    The snapshot itself is `grab.config`'s; the seed origin and the package
    version are this module's job because only the cloner knows the seed.
    """
    try:
        from importlib.metadata import version

        package_version = version("grab")
    except Exception:
        package_version = ""
    return CrawlRunProvenance(
        package_version=package_version,
        config_hash=cfg.config_hash(),
        config_snapshot=cfg.config_snapshot(),
        seed_origin=_origin(seed),
    )


def _origin(u: urlx.Url) -> str:
    """``url::Url::origin().ascii_serialization()`` without the userinfo."""
    if u.host is None:
        return f"{u.scheme}:"
    port = f":{u.port}" if u.port is not None else ""
    return f"{u.scheme}://{u.host}{port}"


async def _await_task(task: asyncio.Task[Any]) -> None:
    """Await a task that may already be cancelled without raising here."""
    try:
        await asyncio.wait({task})
    except Exception:
        pass


async def _join_workers(
    tasks: Sequence[asyncio.Task[None]], label: str, errors: list[str]
) -> None:
    """Await each worker in order, as the Rust's ``for h in joins`` does.

    The workers can still be running when this is reached: `_close_supervisor`
    releases the close event once the work drains *or* the site is cancelled,
    and a cancelled site deliberately leaves an outstanding claim for its owner
    to release. Reading a pending task's exception raises `InvalidStateError`,
    which would escape the shutdown path before the interrupted run is recorded
    — the Rust awaits its handles, so this awaits them too.
    """
    for task in tasks:
        await _await_task(task)
        if task.cancelled():
            errors.append(f"{label} worker join failed: cancelled")
            continue
        error = task.exception()
        if error is None:
            continue
        errors.append(str(error) if isinstance(error, SiteRunError) else f"{label} worker join failed: {error}")


async def _checkpoint_supervisor(c: Inner, state_path: Path, stop: asyncio.Event) -> None:
    """Periodic resume checkpoint (``cloner.rs:1100``)."""
    interval = runtime.Interval(CHECKPOINT_INTERVAL.total_seconds())
    while True:
        ticked = await race((_ticked(interval), _stopped(stop)))
        if not ticked:
            return
        try:
            save_state(c, state_path)
        except Exception as error:
            _log.warning("could not save resume checkpoint: %s", error)


async def _ticked(interval: runtime.Interval) -> bool:
    await interval.tick()
    return True


async def _stopped(stop: asyncio.Event) -> bool:
    await stop.wait()
    return False


async def _runtime_budget_supervisor(c: Inner, done: asyncio.Event) -> None:
    """Turn the batch deadline into site-local cancellation (``cloner.rs:1137``)."""
    stopped_by_budget = await race((_budget_stopped(c.runtime_budget), _stopped(done)))
    if stopped_by_budget:
        abort_pending_work(c)


async def _budget_stopped(budget: RuntimeBudget) -> bool:
    await budget.cancelled()
    return True


async def _close_supervisor(c: Inner, closed: asyncio.Event) -> None:
    """Close both work queues once the crawl has drained (``cloner.rs:1291``)."""
    try:
        while not c.started:
            await asyncio.sleep(SHUTDOWN_GATE_POLL.total_seconds())
        # Normal completion must drain every queued/in-flight claim before
        # workers are closed. An intentional batch stop is different: it has
        # already discarded unclaimed work and signalled every worker, so
        # waiting for a stale accounting claim would leave the durable
        # interrupted-run record open forever. Queue closure wakes idle
        # workers; their cancellation paths finish the remaining joins.
        drained = await wait_for_work_or_site_cancellation(c.wg, c.cancellation)
        if not drained:
            _log.debug("closing workers after explicit site cancellation")
        c.page_queue.close()
        c.asset_queue.close()
    finally:
        closed.set()


def abort_pending_work(c: Inner) -> None:
    """Stop all pending site work, discarding unclaimed queue items
    (``cloner.rs:1437``)."""
    if not c.mark_cancelled():
        return
    _log.warning("cancelling pending site work")
    c.pending_assets.clear()
    c.dl.collected_cache.clear()
    retry_claims = 0
    for batcher in c.retry_batcher.values():
        batcher.coordinator_active = False
        retry_claims += len(batcher.pending)
        batcher.pending.clear()
    discarded = c.page_queue.cancel() + c.asset_queue.cancel() + retry_claims
    c.wg.done_n(discarded)


def track_background_task(c: Inner, task: asyncio.Task[None]) -> None:
    """``cloner.rs:1459``."""
    c.background_tasks.append(task)


async def join_background_tasks(c: Inner, errors: list[str]) -> None:
    """Drain background tasks, including any they spawn while draining
    (``cloner.rs:1463``)."""
    while True:
        tasks = c.background_tasks
        c.background_tasks = []
        if not tasks:
            return
        for task in tasks:
            await _await_task(task)
            if task.cancelled():
                errors.append("background task join failed: cancelled")
                return
            if (error := task.exception()) is not None:
                errors.append(f"background task join failed: {error}")
                return


def _record_failure_outcome(c: Inner, state_path: Path, reason: str) -> None:
    """Persist resumable state for an infrastructure failure before it raises.

    A worker panic must not leave the run row ``running`` with open capture
    attempts: the next resume would relabel the run ``abandoned`` with no
    reason, and evidence would present the failed attempt as still active.
    Every step is best effort so persistence trouble cannot mask the failure
    that is about to be raised.
    """
    try:
        c.seen.interrupt_open_capture_attempts(reason)
    except Exception as error:
        _log.warning("could not close interrupted capture attempts: %s", error)
    progress = c.stats.snapshot()
    try:
        c.seen.interrupt_run(cast("SeenProgress", progress), reason)
    except Exception as error:
        _log.warning("could not record interrupted crawl: %s", error)
    if c.cfg.persist:
        try:
            save_state(c, state_path)
        except Exception as error:
            _log.warning("could not save interrupted resume state: %s", error)


# ---------------------------------------------------------------------------
# Workers (cloner.rs:1164-1283)
# ---------------------------------------------------------------------------


async def _page_worker(c: Inner, errors: list[str]) -> None:
    while (item := await c.page_queue.recv()) is not None:
        with WorkClaim(c.wg):
            # The wait helper polls, so a cancellation published between this
            # check and the race below is still observed.
            if c.cancelled:
                continue
            try:
                outcome = await race(
                    (_guarded_page(c, item), wait_for_site_cancellation(c.cancellation))
                )
            except SiteRunError:
                abort_pending_work(c)
                raise
            if outcome is False:
                reason = "page worker panicked"
                abort_pending_work(c)
                errors.append(reason)
                raise SiteRunError(reason)


async def _asset_worker(c: Inner, errors: list[str]) -> None:
    while (item := await c.asset_queue.recv()) is not None:
        with WorkClaim(c.wg):
            if c.cancelled:
                continue
            outcome = await race(
                (_guarded_asset(c, item), wait_for_site_cancellation(c.cancellation))
            )
            if outcome is False:
                reason = "asset worker panicked"
                abort_pending_work(c)
                errors.append(reason)
                raise SiteRunError(reason)


async def _sitemap_worker(c: Inner, errors: list[str]) -> None:
    with WorkClaim(c.wg):
        if c.cancelled:
            return
        outcome = await race(
            (_guarded_sitemap(c), wait_for_site_cancellation(c.cancellation))
        )
        if outcome is False:
            reason = "sitemap worker panicked"
            abort_pending_work(c)
            errors.append(reason)
            raise SiteRunError(reason)


async def _guarded_page(c: Inner, item: PageItem) -> bool:
    try:
        await process_page(c, item)
    except SiteRunError:
        raise
    except Exception:
        _log.exception("page worker panicked")
        return False
    return True


async def _guarded_asset(c: Inner, item: AssetItem) -> bool:
    try:
        await process_asset(c, item)
    except Exception:
        _log.exception("asset worker panicked")
        return False
    return True


async def _guarded_sitemap(c: Inner) -> bool:
    try:
        await seed_sitemaps(c)
    except Exception:
        _log.exception("sitemap worker panicked")
        return False
    return True


# ---------------------------------------------------------------------------
# Render policy construction (cloner.rs:1759-1831)
# ---------------------------------------------------------------------------


def page_render_policy(c: Inner, policy_url: urlx.Url) -> tuple[Any, str, str, bool]:
    """Build the render policy for one page.

    Runs for EVERY render — the HTTPS-upgrade probe, the retry loop, and the
    seed recapture — because the resulting `stable_hash()` is a decision input
    for `should_recapture_platform_seed`, not just evidence.

    Returns ``(policy, site_policy_hash, policy_contributors_json,
    allow_seed_recapture)``.
    """
    from shadowdriver import HookPhase

    host = policy_url.host or ""
    platform = c.platform_by_host.get(host)
    # `resolve_for_page` raises PolicyError for conflicting compiled
    # contributions; the Rust `expect`s here, and the shipped registry is
    # checked so that it cannot happen.
    resolved = site_registry.resolve_for_page(host, platform, c.cfg)
    policy = c.pool.default_render_policy()
    if resolved.auto_scroll is not None:
        policy.scroll = resolved.auto_scroll
    if resolved.settle_timeout_ms is not None:
        # The Rust converts milliseconds into a Duration; shadowdriver's
        # render policy takes seconds.
        policy.settle = resolved.settle_timeout_ms / 1000.0
    policy.hooks = [
        *policy.hooks,
        *named_hooks(resolved.document_start_hooks, HookPhase.DOCUMENT_START),
        *named_hooks(resolved.behavior_hooks, HookPhase.AFTER_INITIAL_SETTLE),
        *named_hooks(resolved.pre_capture_hooks, HookPhase.BEFORE_CAPTURE),
    ]
    policy.network_access.blocked_http_url_prefixes = [
        *policy.network_access.blocked_http_url_prefixes,
        *(rule.pattern for rule in resolved.request_blocks),
    ]
    policy.ignored_target_url_prefixes = [
        *policy.ignored_target_url_prefixes,
        *(rule.signal for rule in resolved.readiness_ignores),
    ]
    if c.cfg.offline_reveal:
        # The only FAIL_RENDER hook: a document that still hides its content is
        # not a usable offline capture.
        policy.hooks = [*policy.hooks, mirror_policy.offline_reveal_hook()]
    return (
        policy,
        resolved.stable_hash(),
        site_registry.contributors_json(resolved),
        resolved.allow_seed_recapture if resolved.allow_seed_recapture is not None else False,
    )


def named_hooks(hooks: Sequence[NamedHook], phase: Any) -> list[Any]:
    """Site hooks are declarative; every one of them uses ``CONTINUE``
    (``cloner.rs:1808``)."""
    from shadowdriver import HookFailurePolicy, ScriptHook

    return [
        ScriptHook(
            id=hook.id,
            phase=phase,
            source=hook.definition,
            failure_policy=HookFailurePolicy.CONTINUE,
        )
        for hook in hooks
    ]


def page_origin(url: urlx.Url) -> str:
    """``url.origin().ascii_serialization()`` (``cloner.rs:1820``)."""
    return _origin(url)


def retry_after(metadata: Any) -> float:
    """``Retry-After`` in seconds, defaulting to 10 (``cloner.rs:1824``)."""
    value = metadata.header("retry-after")
    seconds = 10.0
    if value is not None:
        try:
            parsed = float(whitespace.trim(value))
        except ValueError:
            parsed = float("nan")
        if math.isfinite(parsed) and parsed >= 0.0:
            seconds = parsed
    return seconds


def finish_page_origin_attempt(
    c: Inner,
    admission: PageOriginAdmission | None,
    rate_limit_delay: float | None,
    render_succeeded: bool,
) -> None:
    """Release one origin admission after a document render (``cloner.rs:1835``).

    A rate limit shrinks the window immediately; a non-rate-limited result
    grows it cautiously.
    """
    if admission is None:
        return
    entry = c.page_origin_backoff.get(admission.origin)
    if entry is None:
        return
    was_recovering = entry.recovering
    effective_delay = entry.finish(
        admission.recovery_probe, rate_limit_delay, render_succeeded, c.cfg.browser_pages
    )
    if effective_delay is not None:
        c.stats.record_rate_limit_wait()
        _log.warning(
            "page origin rate limited origin=%s delay_ms=%d consecutive_rate_limits=%d in_flight=%d",
            admission.origin,
            int(effective_delay * 1000),
            entry.consecutive_rate_limits,
            entry.in_flight,
        )
    elif was_recovering and admission.recovery_probe and render_succeeded:
        _log.info(
            "page origin recovered origin=%s window=%d", admission.origin, entry.concurrency
        )


def page_rate_limit_delay(result: Any) -> float | None:
    """The quiet period this attempt demands, if it was throttled
    (``cloner.rs:1867``)."""
    if isinstance(result, Exception):
        if result.error.kind == "http_status" and result.error.status == 429:
            return retry_after(result.error.response)
        return None
    disposition = classify_page_render(result)
    if isinstance(disposition, classify.Retry) and (
        disposition.reason is classify.RetryReason.RATE_LIMITED
    ):
        return retry_after(result.document_metadata)
    return None


def classify_page_render(render: Any) -> classify.PageDisposition:
    """A renderer can successfully capture an HTTP error document. Status is
    therefore part of page classification: accepting a 429 body as normal HTML
    bypasses the origin gate and turns the next worker wave into a retry herd
    (``cloner.rs:1894``).
    """
    if render.document_metadata.status == 429:
        return classify.Retry(classify.RetryReason.RATE_LIMITED)
    return classify.classify_rendered_html(render.html, MIN_PAGE_BYTES)


async def wait_for_page_origin(c: Inner, url: urlx.Url) -> PageOriginAdmission | None:
    """Claim one origin admission, or ``None`` when the site was cancelled
    (``cloner.rs:1904``)."""
    origin = page_origin(url)
    while True:
        entry = c.page_origin_backoff.get(origin)
        if entry is None:
            entry = PageOriginBackoff()
            c.page_origin_backoff[origin] = entry
        until = entry.wait_until_or_claim_admission(asyncio.get_running_loop().time())
        if until is None:
            # The admission module reports a claim as `None`; the probe flag is
            # set exactly when the claim came from the recovering branch, which
            # is the `recovery_probe` this returns (see its `finish` contract).
            return PageOriginAdmission(origin=origin, recovery_probe=entry.probe_active)
        if c.cancelled or not await race((_slept_until(until), _site_cancelled_flag(c))):
            return None


async def _slept_until(until: float) -> bool:
    loop = asyncio.get_running_loop()
    await asyncio.sleep(max(until - loop.time(), 0.0))
    return True


async def _site_cancelled_flag(c: Inner) -> bool:
    await wait_for_site_cancellation(c.cancellation)
    return False


# ---------------------------------------------------------------------------
# Page render attempt (cloner.rs:1723-2244)
# ---------------------------------------------------------------------------


@dataclass(slots=True)
class GrabBackendError:
    """The ``BrowserError::Backend { backend: "grab" }`` of a synthetic failure.

    ``shadowdriver``'s error types cannot be constructed from Python, so the
    synthetic path carries a value-compatible stand-in with the same classifier
    answers as ``BrowserError::Backend``.
    """

    message: str = "page render cancelled by runtime budget"
    backend: str = "grab"
    kind: str = "backend"
    status: int | None = None

    def is_infrastructure(self) -> bool:
        return True

    def is_transient_render_error(self) -> bool:
        return True


@dataclass(slots=True)
class DefaultRenderDiagnostics:
    """``shadowdriver::RenderDiagnostics::default()`` (``cloner.rs:1731``)."""

    render_policy_hash: str = ""
    stage_timings: list[Any] = field(default_factory=list)
    hook_results: list[Any] = field(default_factory=list)
    network_observations: list[Any] = field(default_factory=list)
    network_observations_truncated: bool = False
    total_network_observation_count: int = 0
    body_omissions: list[Any] = field(default_factory=list)
    body_omissions_truncated: bool = False
    total_body_omission_count: int = 0
    fingerprint: Any | None = None


class RenderFailure(Exception):  # noqa: N818 — the Rust name; see shadowdriver::RenderFailure
    """The ``Err`` half of a render attempt (``shadowdriver::RenderFailure``).

    The binding *raises* its ``RenderError`` for a failed render, so the
    failure `render_page_attempt` catches is the binding's own exception; the
    synthetic paths build this class instead. Both are ``Exception``
    subclasses, which is what lets ``isinstance(result, Exception)`` mean the
    Rust's ``Result::is_err()`` at every call site rather than only on the
    raises-a-browser-error path.
    """

    __slots__ = ("browser_generation", "diagnostics", "error")

    def __init__(
        self,
        error: Any,
        diagnostics: Any | None = None,
        browser_generation: int | None = None,
    ) -> None:
        super().__init__(str(error))
        self.error = error
        self.diagnostics = (
            diagnostics if diagnostics is not None else DefaultRenderDiagnostics()
        )
        self.browser_generation = browser_generation


class CancelledRenderFailure(RenderFailure):
    """A synthetic failure for a render a cancellation abandoned.

    Carries `GrabBackendError`, the stand-in for ``BrowserError::Backend {
    backend: "grab" }``, and no browser generation: no browser ran
    (``cloner.rs:1730``).
    """

    __slots__ = ()

    def __init__(self) -> None:
        super().__init__(GrabBackendError(), diagnostics=None, browser_generation=None)


@dataclass(slots=True)
class PageRenderAttempt:
    """One page render, successful or not (``cloner.rs:1723``).

    ``result`` is either a ``shadowdriver.RenderResult`` or a `RenderFailure`,
    so ``isinstance(result, Exception)`` is the Rust's ``is_err()``.
    """

    id: int | None
    result: Any
    diagnostics: Any
    origin_admission: PageOriginAdmission | None


def cancelled_page_render_attempt(attempt_id: int | None) -> PageRenderAttempt:
    """``cloner.rs:1730``."""
    diagnostics = DefaultRenderDiagnostics()
    return PageRenderAttempt(
        id=attempt_id,
        result=CancelledRenderFailure(),
        diagnostics=diagnostics,
        origin_admission=None,
    )


def cancelled_page_render_attempt_after_origin(
    c: Inner, attempt_id: int | None, admission: PageOriginAdmission
) -> PageRenderAttempt:
    """An admission is claimed before the browser and shared-pool queues. If the
    site is cancelled while waiting on either queue, return that capacity so a
    resumed run cannot inherit a stale origin claim (``cloner.rs:1750``)."""
    finish_page_origin_attempt(c, admission, None, False)
    return cancelled_page_render_attempt(attempt_id)


async def render_page_attempt(
    c: Inner, page_key: str, url: str, policy_url: urlx.Url
) -> PageRenderAttempt:
    """Three nested admission gates on the shared pool (``cloner.rs:1948``).

    Per-origin backoff, then the batch-wide round-robin `BrowserAdmission`,
    then this site's `browser_gate` semaphore. The pool is not the concurrency
    limiter; these are.
    """
    from shadowdriver import RenderError

    origin_admission = await wait_for_page_origin(c, policy_url)
    if origin_admission is None:
        return cancelled_page_render_attempt(None)
    await c.browser_circuit.acquire(c.cancellation)
    policy, site_policy_hash, policy_contributors_json, _ = page_render_policy(c, policy_url)
    policy_hash = policy.stable_hash()
    try:
        attempt_id: int | None = c.seen.begin_capture_attempt(
            CaptureAttemptStart(
                kind=CaptureAttemptKind.PAGE,
                key=page_key,
                url=url,
                browser_session_id=None,
                capture_policy_hash=policy_hash,
                site_policy_hash=site_policy_hash,
                policy_contributors_json=policy_contributors_json,
            )
        )
    except Exception as error:
        _log.warning("page=%s could not begin capture evidence: %s", url, error)
        attempt_id = None

    async with c.browser_gate:
        if c.cancelled:
            return cancelled_page_render_attempt_after_origin(c, attempt_id, origin_admission)
        admission_started = time.monotonic()
        permit = await c.browser_admission.acquire(c.site_index, c.cancellation)
        if permit is None:
            return cancelled_page_render_attempt_after_origin(c, attempt_id, origin_admission)
        with permit:
            if c.cancelled:
                return cancelled_page_render_attempt_after_origin(c, attempt_id, origin_admission)
            _log.debug(
                "shared browser admission granted wait_ms=%d",
                int((time.monotonic() - admission_started) * 1000),
            )
            if c.cancelled:
                return cancelled_page_render_attempt_after_origin(c, attempt_id, origin_admission)
            try:
                rendered: Any = await race(
                    (c.pool.render(url, policy=policy), _cancelled_render(c))
                )
            except RenderError as failure:
                rendered = failure
            if rendered is None:
                return cancelled_page_render_attempt_after_origin(
                    c, attempt_id, origin_admission
                )

    result = rendered
    diagnostics = result.diagnostics
    # A coordinator deadline or Ctrl-C deliberately closes Chromium to break
    # live renders. Those expected closures are not evidence that this site's
    # browser transport is unhealthy and must not open its circuit breaker.
    if not c.cancelled and not c.runtime_budget.is_cancelled:
        failed = isinstance(result, Exception) and result.error.is_infrastructure()
        c.browser_circuit.observe(failed, f"{result.error} url={url}" if failed else "")
        if failed:
            c.stats.record_browser_failure()
    if attempt_id is not None:
        generation = result.browser_generation
        resolved_policy_hash = result.diagnostics.render_policy_hash
        try:
            c.seen.set_capture_attempt_policy_hash(attempt_id, resolved_policy_hash)
        except Exception as error:
            _log.warning("page=%s could not attach render policy to capture attempt: %s", url, error)
        if generation is not None:
            provenance = c.pool.provenance_for_generation(generation)
            if provenance is not None:
                # Never queried on the failure path: the generation comes from
                # whichever side of the result carries one, and `seen`
                # deduplicates by (run_id, generation).
                try:
                    session_id = c.seen.record_browser_session(provenance)
                except Exception as error:
                    _log.warning("page=%s could not record browser session: %s", url, error)
                else:
                    try:
                        c.seen.set_capture_attempt_browser_session(attempt_id, session_id)
                    except Exception as error:
                        _log.warning(
                            "page=%s could not attach browser session to capture attempt: %s",
                            url,
                            error,
                        )
    return PageRenderAttempt(
        id=attempt_id,
        result=result,
        diagnostics=diagnostics,
        origin_admission=origin_admission,
    )


async def _cancelled_render(c: Inner) -> None:
    await wait_for_site_cancellation(c.cancellation)
    return


def finish_page_render_attempt(
    c: Inner,
    attempt_id: int | None,
    outcome: CaptureAttemptOutcome,
    render: Any | None,
    diagnostics: Any,
    failure_kind: str,
    failure_reason: str,
) -> None:
    """``cloner.rs:2076``."""
    if attempt_id is None:
        return
    if render is not None:
        final_url = render.final_url
        http_status: int | None = render.document_metadata.status
        content_type = render.document_metadata.header("content-type") or "text/html"
        content_length: int | None = len(render.html.encode())
        readiness_termination = render.readiness.termination
    else:
        final_url, http_status, content_type, content_length, readiness_termination = (
            "",
            None,
            "",
            None,
            "",
        )
    readiness_json = (
        readiness_evidence_json(readiness_mapping(render.readiness)) if render is not None else ""
    )
    classifier_id, classification_decision = page_classification(failure_kind, outcome)
    try:
        c.seen.finish_capture_attempt(
            attempt_id,
            CaptureAttemptFinish(
                outcome=outcome,
                final_url=final_url,
                http_status=http_status,
                content_type=content_type,
                content_length=content_length,
                content_hash="",
                failure_kind=failure_kind,
                failure_reason=failure_reason,
                readiness_termination=readiness_termination,
                readiness_json=readiness_json,
                stage_timings_json=stage_timings_json(diagnostics),
                hook_results_json=hook_results_json(diagnostics),
                fingerprint_json=fingerprint_json(diagnostics),
                network_observations_truncated=diagnostics.network_observations_truncated,
                classifier_id=classifier_id,
                classification_decision=classification_decision,
            ),
        )
    except Exception as error:
        _log.warning("could not finish capture evidence for attempt %s: %s", attempt_id, error)


def record_body_capture(c: Inner, page_key: str, result: Any) -> None:
    """Keep what the browser capture omitted from this page's response bodies.

    Capture is best effort and bounded, so these omissions do not fail the
    page. They are judged against published assets when the crawl ends.
    """
    try:
        records, total, truncated = required.omission_records(
            result.diagnostics, c.cfg.sort_query, c.cfg.strip_www
        )
        c.seen.record_body_capture(page_key, records, total, truncated)
    except Exception as error:
        _log.warning("could not record body capture evidence for %s: %s", page_key, error)


def required_resources_summary(c: Inner) -> required.RequiredResourcesSummary | None:
    """Judge omitted bodies against what the finished crawl published."""
    try:
        return required.summarize(c.seen.omitted_bodies())
    except Exception as error:
        _log.warning("could not assess required resources: %s", error)
        return None


def finish_completed_page_render_attempt(
    c: Inner, attempt_id: int | None, render: Any, content_hash: str
) -> None:
    """``cloner.rs:2132``."""
    if attempt_id is None:
        return
    diagnostics = render.diagnostics
    readiness_json = readiness_evidence_json(readiness_mapping(render.readiness))
    accept = classify.Accept()
    try:
        c.seen.finish_capture_attempt(
            attempt_id,
            CaptureAttemptFinish(
                outcome=CaptureAttemptOutcome.SUCCESS,
                final_url=render.final_url,
                http_status=render.document_metadata.status,
                content_type=render.document_metadata.header("content-type") or "text/html",
                content_length=len(render.html.encode()),
                content_hash=content_hash,
                failure_kind="",
                failure_reason="",
                readiness_termination=render.readiness.termination,
                readiness_json=readiness_json,
                stage_timings_json=stage_timings_json(diagnostics),
                hook_results_json=hook_results_json(diagnostics),
                fingerprint_json=fingerprint_json(diagnostics),
                network_observations_truncated=diagnostics.network_observations_truncated,
                classifier_id=accept.classifier_id(),
                classification_decision=accept.decision(),
            ),
        )
    except Exception as error:
        _log.warning(
            "could not finish successful capture evidence for attempt %s: %s", attempt_id, error
        )


def page_classification(
    failure_kind: str, outcome: CaptureAttemptOutcome
) -> tuple[str, str]:
    """The classifier id and decision recorded for one terminal attempt
    (``cloner.rs:2170``)."""
    default_decision = outcome.value
    if failure_kind == "rate_limited":
        return (classify.RetryReason.RATE_LIMITED.classifier_id(), default_decision)
    if failure_kind == "waf_challenge":
        return (classify.ChallengeKind.WAF.classifier_id(), default_decision)
    if failure_kind == classify.ChallengeKind.CLOUDFRONT.as_str():
        return (classify.ChallengeKind.CLOUDFRONT.classifier_id(), default_decision)
    if failure_kind == "page_too_small":
        return (classify.RetryReason.TOO_SMALL.classifier_id(), default_decision)
    if failure_kind == ErrorKind.PAGE_UNREACHABLE.as_str():
        return (classify.RetryReason.BROWSER_ERROR_PAGE.classifier_id(), default_decision)
    if failure_kind == ErrorKind.PAGE_NOT_FOUND.as_str():
        return (classify.NotFound().classifier_id(), default_decision)
    if failure_kind == "platform_policy_recapture":
        return ("policy.seed_recapture", "recapture")
    if failure_kind == "platform_policy_recapture_failed":
        return ("policy.seed_recapture", "recapture_failed")
    return ("renderer.execution", default_decision)


def link_page_attempt(c: Inner, page_key: str, attempt_id: int | None) -> None:
    """``cloner.rs:2198``."""
    if attempt_id is None:
        return
    try:
        c.seen.set_manifest_latest_attempt(CaptureAttemptKind.PAGE, page_key, attempt_id)
    except Exception as error:
        _log.warning(
            "page_key=%s could not link manifest capture attempt: %s", page_key, error
        )


# ---------------------------------------------------------------------------
# Bounded evidence JSON (cloner.rs:2246-2346)
# ---------------------------------------------------------------------------

MAX_PERSISTED_HOOKS = 64
# Keep this below Seen's per-column limit. Escaping a browser-returned string
# can expand it substantially; cutting final JSON in `Seen` would turn useful
# evidence into invalid JSON.
MAX_JSON_BYTES = 128 * 1024
MAX_RESULT_BYTES = 4 * 1024


def stage_timings_json(diagnostics: Any) -> str:
    """``cloner.rs:2246``."""
    values = (
        f'{{"stage":"{timing.stage.as_str()}","elapsed_ms":{timing.elapsed_ms}}}'
        for timing in diagnostics.stage_timings
    )
    return f"[{','.join(values)}]"


def hook_results_json(diagnostics: Any) -> str:
    """``cloner.rs:2261``: at most 64 hooks, at most 128 KiB, at most 4 KiB per
    result, with a ``{"outcome":"truncated","omitted":N}`` sentinel so the
    persisted evidence is never invalid JSON."""
    values: list[str] = []
    used = 2  # opening and closing brackets
    capped_len = min(len(diagnostics.hook_results), MAX_PERSISTED_HOOKS)
    for index, hook in enumerate(diagnostics.hook_results[:capped_len]):
        result, value_truncated = truncate_utf8(hook.result, MAX_RESULT_BYTES)
        value = (
            f'{{"id":"{json_escape(hook.id)}","phase":"{hook.phase.as_str()}",'
            f'"source_hash":"{json_escape(hook.source_hash)}","elapsed_ms":{hook.elapsed_ms},'
            f'"outcome":"{json_escape(hook.outcome)}","result":"{json_escape(result)}",'
            f'"result_truncated":{_rust_bool(hook.result_truncated or value_truncated)},'
            f'"error":"{json_escape(hook.error)}"}}'
        )
        has_more = index + 1 < len(diagnostics.hook_results)
        marker = (
            f'{{"outcome":"truncated","omitted":{len(diagnostics.hook_results) - index - 1}}}'
            if has_more
            else None
        )
        separator = 0 if not values else 1
        marker_space = 0 if marker is None else 1 + len(marker.encode())
        if used + separator + len(value.encode()) + marker_space > MAX_JSON_BYTES:
            break
        used += separator + len(value.encode())
        values.append(value)

    omitted = len(diagnostics.hook_results) - len(values)
    if omitted > 0:
        values.append(f'{{"outcome":"truncated","omitted":{omitted}}}')
    return f"[{','.join(values)}]"


def truncate_utf8(value: str, limit: int) -> tuple[str, bool]:
    """Truncate on a UTF-8 character boundary (``cloner.rs:2313``)."""
    encoded = value.encode()
    if len(encoded) <= limit:
        return value, False
    # Decoding with ``ignore`` drops the incomplete trailing sequence, which is
    # exactly the char-boundary walk the Rust performs.
    return encoded[:limit].decode(errors="ignore"), True


def _rust_bool(value: bool) -> str:
    return "true" if value else "false"


def json_escape(value: str) -> str:
    """The Rust's five replacements, in this order (``cloner.rs:3559``)."""
    return (
        value.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\n", "\\n")
        .replace("\r", "\\r")
        .replace("\t", "\\t")
    )


def fingerprint_json(diagnostics: Any) -> str:
    """``cloner.rs:2324``."""
    fingerprint = diagnostics.fingerprint
    if fingerprint is None:
        return "null"
    return (
        f'{{"visible_text_sha256":"{json_escape(fingerprint.visible_text_sha256)}",'
        f'"visible_text_simhash":{fingerprint.visible_text_simhash},'
        f'"visible_text_bytes":{fingerprint.visible_text_bytes},'
        f'"visible_text_words":{fingerprint.visible_text_words},'
        f'"element_count":{fingerprint.element_count},'
        f'"link_count":{fingerprint.link_count},'
        f'"image_count":{fingerprint.image_count},'
        f'"loaded_image_count":{fingerprint.loaded_image_count},'
        f'"stylesheet_count":{fingerprint.stylesheet_count},'
        f'"control_count":{fingerprint.control_count},'
        f'"document_width":{fingerprint.document_width},'
        f'"document_height":{fingerprint.document_height},'
        f'"viewport_width":{fingerprint.viewport_width},'
        f'"viewport_height":{fingerprint.viewport_height},'
        f'"text_truncated":{_rust_bool(fingerprint.text_truncated)}}}'
    )


# ---------------------------------------------------------------------------
# Page processing (cloner.rs:2498-3557)
# ---------------------------------------------------------------------------


def rewrite_asset_reference(
    c: Inner,
    u: urlx.Url,
    file_dir: str,
    referer_url: str,
    discovered: Discovered,
) -> str:
    """The asset branch of the page sink (``cloner.rs:3400``).

    Returns ``str(u)`` — the live URL — whenever the reference must be left
    pointing at the network, and the relative mirror path otherwise. Split out
    of the sink closure so the domain and extension guards can be exercised
    without a render; `_render_page`'s sink is the only caller.
    """
    if c.cfg.asset_same_domain and not urlx.same_registrable_domain(c.seed, u):
        return str(u)
    extension = urlx.ext(u)
    if extension and c.accept_exts and extension not in c.accept_exts:
        return str(u)
    if urlx.blacklisted_asset(u):
        return str(u)
    # Preserve the browser-selected image variant as the primary resource.
    # CDN transformations can change the decoded aspect ratio or content, so
    # replacing a rendered `width=` URL with the untransformed source can
    # change the offline layout. Keep the source image as a fallback for
    # servers that reject the variant.
    original = urlx.original_image(u)
    if original is not None:
        c.asset_fallbacks[urlx.key(u)] = original
    path = urlx.rel(file_dir, urlx.local_path(c.seed_host, u, urlx.Kind.ASSET, c.cfg.reserved))
    discovered.add((u, referer_url))
    return path


async def process_page(inner: Inner, j: PageItem) -> None:
    """One page, from robots check to written file (``cloner.rs:2498``).

    The active-render counter is raised before the first render and released on
    every exit path, which is what `ActivePageGuard` is for: a 429 or a browser
    infrastructure requeue returns from deep inside the render and must still
    hand its slot back.
    """
    c = inner
    if c.cfg.respect_robots and not robots.allowed(c.robots, j.u.path):
        page_key = urlx.key(j.u)
        c.seen.mark_page_skipped(
            page_key, str(j.u), ErrorKind.ROBOTS_DENIED, "robots.txt disallowed path"
        )
        c.stats.record_skipped()
        return

    page_key = urlx.key(j.u)
    started = time.monotonic()
    c.active_pages[0] += 1
    with ActivePageGuard(c.active_pages):
        _log.debug(
            "page render start url=%s active=%d depth=%d", j.u, c.active_pages[0], j.depth
        )
        await _render_page(inner, j, page_key, started)


async def _retry_after_interaction(
    c: Inner, j: PageItem, page_key: str, render_url: str
) -> tuple[Any, int | None] | None:
    """Wait for ``resume``, then retry the challenged page in the same browser.

    Returns the accepted render, or ``None`` when a retry produced a terminal
    non-challenge outcome. While the page is still blocked it announces the
    pause again, so an operator can solve more than one interstitial.
    """
    assert c.interaction is not None
    while True:
        c.interaction.request("challenge", str(j.u))
        await c.interaction.wait_for_resume()
        attempt = await render_page_attempt(c, page_key, render_url, j.u)
        finish_page_origin_attempt(
            c,
            attempt.origin_admission,
            page_rate_limit_delay(attempt.result),
            not isinstance(attempt.result, Exception),
        )
        if isinstance(attempt.result, Exception):
            finish_page_render_attempt(
                c,
                attempt.id,
                CaptureAttemptOutcome.FAILED,
                None,
                attempt.diagnostics,
                render_error_kind(attempt.result.error).as_str(),
                str(attempt.result),
            )
            return None
        disposition = classify_page_render(attempt.result)
        if isinstance(disposition, classify.Accept):
            return (attempt.result, attempt.id)
        failure_kind = (
            disposition.challenge.as_str()
            if isinstance(disposition, classify.Blocked)
            else disposition.classifier_id()
        )
        finish_page_render_attempt(
            c,
            attempt.id,
            CaptureAttemptOutcome.RETRY,
            attempt.result,
            attempt.diagnostics,
            failure_kind,
            "interaction resume did not clear the page",
        )
        if not isinstance(disposition, classify.Blocked):
            return None


async def _render_page(inner: Inner, j: PageItem, page_key: str, started: float) -> None:
    """The body of ``process_page``: render, classify, rewrite, persist."""
    c = inner
    res: tuple[Any, int | None] | None = None
    last_render_attempt_id: int | None = None
    last_reason = "empty page"
    last_browser_error: Any | None = None
    non_html: tuple[str, str] | None = None
    render_attempts = 0

    # A paused site issues no new navigation. In-flight renders finish; this
    # check is what keeps the remaining queued pages from starting one.
    if c.interaction is not None:
        await c.interaction.wait_if_paused()

    # When http_only is set, downgrade https→http before rendering.
    render_url = (
        str(downgrade_to_http(j.u)) if (c.cfg.http_only and j.u.scheme == "https") else str(j.u)
    )

    # For http:// URLs, try https:// first. Many servers listen on 443 while
    # port 80 is firewalled, proxied, or redirect-only. A successful HTTPS
    # render saves the HTTP round-trip entirely. Skip this optimisation in
    # http_only mode.
    https_url: urlx.Url | None = None
    if not c.cfg.http_only and j.u.scheme == "http":
        try:
            https_url = urlx.Url.parse(str(j.u).replace("http://", "https://", 1))
        except urlx.UrlxError:
            https_url = None
    if https_url is not None:
        render_attempts += 1
        probe = await render_page_attempt(c, page_key, str(https_url), j.u)
        finish_page_origin_attempt(
            c,
            probe.origin_admission,
            page_rate_limit_delay(probe.result),
            not isinstance(probe.result, Exception),
        )
        last_render_attempt_id = probe.id
        if not isinstance(probe.result, Exception):
            if isinstance(classify_page_render(probe.result), classify.Accept):
                res = (probe.result, probe.id)
            else:
                finish_page_render_attempt(
                    c,
                    probe.id,
                    CaptureAttemptOutcome.REJECTED,
                    probe.result,
                    probe.diagnostics,
                    "https_upgrade_rejected",
                    "HTTPS upgrade render was not an acceptable page; falling back to HTTP",
                )
        else:
            # HTTPS attempt failed — fall through to HTTP below.
            finish_page_render_attempt(
                c,
                probe.id,
                CaptureAttemptOutcome.RETRY,
                None,
                probe.diagnostics,
                render_error_kind(probe.result.error).as_str(),
                f"HTTPS upgrade render failed: {probe.result.error}",
            )
            if c.attached and probe.result.error.kind == "browser_crashed":
                raise SiteRunError(f"attached browser crashed: {probe.result.error}")

    if res is None:
        for attempt in range(PAGE_RENDER_RETRIES + 1):
            if attempt > 0:
                await asyncio.sleep(backoff(attempt).total_seconds())
            render_attempts += 1
            page_attempt = await render_page_attempt(c, page_key, render_url, j.u)
            finish_page_origin_attempt(
                c,
                page_attempt.origin_admission,
                page_rate_limit_delay(page_attempt.result),
                not isinstance(page_attempt.result, Exception),
            )
            last_render_attempt_id = page_attempt.id
            result = page_attempt.result
            if isinstance(result, Exception):
                e = result.error
                transient = e.is_transient_render_error()
                is_rate_limited = e.kind == "http_status" and e.status == 429
                finish_page_render_attempt(
                    c,
                    page_attempt.id,
                    CaptureAttemptOutcome.RETRY
                    if transient or is_rate_limited
                    else CaptureAttemptOutcome.FAILED,
                    None,
                    page_attempt.diagnostics,
                    render_error_kind(e).as_str(),
                    str(e),
                )
                if e.kind == "not_html":
                    non_html = (e.url or "", e.message or "")
                    last_reason = str(e)
                    break
                last_reason = str(e)
                # A rate-limit window is typically 10-60 s; the standard backoff
                # at the top of the loop is tuned for transient network glitches
                # (1-8 s) and the next render waits on the shared origin gate.
                last_browser_error = e
                if c.attached and e.kind == "browser_crashed":
                    raise SiteRunError(f"attached browser crashed: {e}")
                if not transient:
                    break
            else:
                disposition = classify_page_render(result)
                if isinstance(disposition, classify.Accept):
                    res = (result, page_attempt.id)
                    break
                if (
                    isinstance(disposition, classify.Retry)
                    and disposition.reason is classify.RetryReason.RATE_LIMITED
                ):
                    finish_page_render_attempt(
                        c,
                        page_attempt.id,
                        CaptureAttemptOutcome.RETRY,
                        result,
                        page_attempt.diagnostics,
                        classify.RetryReason.RATE_LIMITED.as_str(),
                        "rate-limit page detected",
                    )
                    if attempt < PAGE_RENDER_RETRIES:
                        # The server is rate-limiting us. Sleep long enough for
                        # the rate-limit window to clear — shorter than a WAF
                        # challenge because rate limiters typically use 10-60 s
                        # sliding windows and reset after one window length
                        # without requests. Browsers make multiple sub-requests
                        # per render, so we pause the entire retry loop for this
                        # page.
                        last_reason = (
                            "rate-limited by server: "
                            f'"{_first_line(result.html)}"'
                        )
                        last_browser_error = None
                        # The next render waits on the shared origin gate.
                    else:
                        last_reason = "rate-limited by server after all retries"
                        last_browser_error = None
                        break
                elif (
                    isinstance(disposition, classify.Retry)
                    and disposition.reason is classify.RetryReason.BROWSER_ERROR_PAGE
                ):
                    finish_page_render_attempt(
                        c,
                        page_attempt.id,
                        CaptureAttemptOutcome.RETRY
                        if attempt < PAGE_RENDER_RETRIES
                        else CaptureAttemptOutcome.FAILED,
                        result,
                        page_attempt.diagnostics,
                        ErrorKind.PAGE_UNREACHABLE.as_str(),
                        "browser error page (site unreachable)",
                    )
                    last_reason = (
                        f"browser error page (site unreachable): "
                        f"{len(result.html.encode())} bytes"
                    )
                    last_browser_error = None
                elif isinstance(disposition, classify.Blocked):
                    if disposition.challenge is classify.ChallengeKind.CLOUDFRONT:
                        finish_page_render_attempt(
                            c,
                            page_attempt.id,
                            CaptureAttemptOutcome.REJECTED,
                            result,
                            page_attempt.diagnostics,
                            disposition.challenge.as_str(),
                            "CloudFront returned a generated 403 access-denied page",
                        )
                        last_reason = "CloudFront blocked the request with a generated 403 page"
                        last_browser_error = None
                        break
                    finish_page_render_attempt(
                        c,
                        page_attempt.id,
                        CaptureAttemptOutcome.RETRY
                        if attempt < PAGE_RENDER_RETRIES
                        else CaptureAttemptOutcome.REJECTED,
                        result,
                        page_attempt.diagnostics,
                        classify.ChallengeKind.WAF.as_str(),
                        "generic bot-protection challenge detected",
                    )
                    if attempt < PAGE_RENDER_RETRIES:
                        last_reason = (
                            "WAF challenge detected; waiting for JS challenge to resolve"
                        )
                        last_browser_error = None
                        # Cloudflare's JS challenge takes 3-7 seconds to compute
                        # a token and set the cf_clearance cookie. Give it time
                        # to finish before the next render attempt, which will
                        # send the cookie and get the real page.
                        await asyncio.sleep(8)
                    else:
                        if c.interaction is not None:
                            resumed = await _retry_after_interaction(c, j, page_key, render_url)
                            if resumed is not None:
                                res = resumed
                                break
                            if c.cancelled:
                                return
                        last_reason = (
                            "page is behind a bot-protection challenge (Cloudflare or "
                            "similar WAF). Try --interactive to complete login or "
                            "the challenge in the same Chromium session before crawling."
                        )
                        last_browser_error = None
                        break
                elif isinstance(disposition, classify.NotFound):
                    finish_page_render_attempt(
                        c,
                        page_attempt.id,
                        CaptureAttemptOutcome.REJECTED,
                        result,
                        page_attempt.diagnostics,
                        ErrorKind.PAGE_NOT_FOUND.as_str(),
                        "soft 404 page detected",
                    )
                    last_reason = (
                        "soft 404 page (server returned 200, content says not found): "
                        f"{len(result.html.encode())} bytes"
                    )
                    last_browser_error = None
                    break
                elif (
                    isinstance(disposition, classify.Retry)
                    and disposition.reason is classify.RetryReason.TOO_SMALL
                ):
                    finish_page_render_attempt(
                        c,
                        page_attempt.id,
                        CaptureAttemptOutcome.RETRY
                        if attempt < PAGE_RENDER_RETRIES
                        else CaptureAttemptOutcome.REJECTED,
                        result,
                        page_attempt.diagnostics,
                        classify.RetryReason.TOO_SMALL.as_str(),
                        "rendered HTML was below the minimum page size",
                    )
                    last_reason = f"rendered HTML too small: {len(result.html.encode())} bytes"
                    last_browser_error = None
            if attempt < PAGE_RENDER_RETRIES:
                _log.debug(
                    "retrying page render url=%s attempt=%d reason=%s",
                    j.u,
                    attempt + 1,
                    last_reason,
                )
            else:
                break

    render_ok = res is not None
    if not render_ok:
        if last_reason.startswith("soft 404"):
            c.seen.mark_not_found_status(page_key, str(j.u), None)
            link_page_attempt(c, page_key, last_render_attempt_id)
            c.stats.record_page_error()
            c.stats.record_failure(
                Failure(
                    kind=ErrorKind.PAGE_NOT_FOUND,
                    url=str(j.u),
                    referer="",
                    reason=last_reason,
                )
            )
            _progress_log.info("  -  %s  (soft 404)", j.u)
            return
        rate_limited_error = last_browser_error is not None and (
            last_browser_error.kind == "http_status" and last_browser_error.status == 429
        )
        if rate_limited_error or last_reason.startswith("rate-limited"):
            if rate_limit_requeue_allowed(j):
                _log.warning(
                    "rate-limited by server, requeueing url=%s attempts=%d "
                    "rate_limit_retries=%d reason=%s",
                    j.u,
                    render_attempts,
                    j.rate_limit_retries + 1,
                    last_reason,
                )
                requeue_page_after_rate_limit(inner, j, last_reason)
            else:
                error = CrawlError.new(
                    ErrorKind.RATE_LIMITED,
                    f"render: {last_reason} (per-run rate-limit retry budget "
                    f"exhausted after {RATE_LIMIT_REQUEUES} cycles)",
                )
                c.seen.mark_failed_reason(page_key, str(j.u), error.kind, error.reason)
                link_page_attempt(c, page_key, last_render_attempt_id)
                c.stats.record_page_error()
                c.stats.record_failure(
                    Failure(
                        kind=error.kind,
                        url=str(j.u),
                        referer="",
                        reason=error.reason,
                    )
                )
                _log.warning(
                    "rate-limited page deferred to a future resume url=%s attempts=%d "
                    "rate_limit_retries=%d",
                    j.u,
                    render_attempts,
                    j.rate_limit_retries,
                )
            return
        if (
            last_browser_error is not None
            and last_browser_error.is_infrastructure()
            and j.browser_retries < BROWSER_INFRA_REQUEUES
        ):
            _log.debug(
                "page render disrupted by browser failure url=%s attempts=%d reason=%s",
                j.u,
                render_attempts,
                last_reason,
            )
        else:
            _log.warning(
                "page render failed url=%s attempts=%d reason=%s",
                j.u,
                render_attempts,
                last_reason,
            )
    # `fetch_add(1) + 1` back down to the count of *other* active renders; the
    # guard itself is released by `process_page` on the way out.
    active = max(c.active_pages[0] - 1, 0)
    _log.debug(
        "page render finish url=%s active=%d elapsed_ms=%d ok=%s",
        j.u,
        active,
        int((time.monotonic() - started) * 1000),
        render_ok,
    )

    if res is None:
        http_status = (
            last_browser_error.status
            if last_browser_error is not None and last_browser_error.kind == "http_status"
            else None
        )
        if http_status in (404, 410):
            c.seen.mark_not_found_status(page_key, str(j.u), http_status)
            link_page_attempt(c, page_key, last_render_attempt_id)
            c.stats.record_page_error()
            c.stats.record_failure(
                Failure(
                    kind=ErrorKind.PAGE_NOT_FOUND,
                    url=str(j.u),
                    referer="",
                    reason=f"HTTP {http_status}",
                )
            )
            _progress_log.info("  -  %s  (HTTP %s)", j.u, http_status)
            return
        if non_html is not None:
            url_str, content_type = non_html
            c.seen.mark_visited_meta(
                page_key,
                url_str,
                ResourceMeta(
                    local_path="",
                    content_type=content_type,
                    content_length=None,
                    content_hash="",
                    etag=None,
                    last_modified=None,
                ),
            )
            link_page_attempt(c, page_key, last_render_attempt_id)
            c.stats.record_skipped()
            try:
                asset_url = urlx.Url.parse(url_str)
            except urlx.UrlxError:
                asset_url = j.u
            enqueue_asset(c, asset_url, str(j.u), "page-non-html")
            _log.debug(
                "rerouting non-HTML page candidate to asset worker url=%s content_type=%s",
                j.u,
                content_type,
            )
            return
        if (
            last_browser_error is not None
            and last_browser_error.is_infrastructure()
            and j.browser_retries < BROWSER_INFRA_REQUEUES
        ):
            requeue_page_after_browser_failure(inner, j, last_reason)
            return
        kind = (
            ErrorKind.PAGE_UNREACHABLE
            if last_reason.startswith("browser error page")
            else render_error_kind(last_browser_error)
        )
        error = CrawlError.new(kind, f"render: {last_reason}")
        c.seen.mark_failed_reason(page_key, str(j.u), error.kind, error.reason)
        link_page_attempt(c, page_key, last_render_attempt_id)
        c.stats.record_page_error()
        c.stats.record_failure(
            Failure(kind=error.kind, url=str(j.u), referer="", reason=error.reason)
        )
        return

    result, selected_attempt_id = res

    observation = observe_platform(c, page_key, j.u, result.html, j.depth)
    if observation is not None:
        try:
            policy_url = urlx.Url.parse(result.final_url)
        except urlx.UrlxError:
            policy_url = j.u
        resolved_policy, _, _, allow_seed_recapture = page_render_policy(c, policy_url)
        if should_recapture_platform_seed(
            j.depth,
            observation.newly_selected,
            allow_seed_recapture,
            result.diagnostics.render_policy_hash,
            resolved_policy.stable_hash(),
        ):
            recapture_url = result.final_url
            original_diagnostics = result.diagnostics
            recapture = await render_page_attempt(c, page_key, recapture_url, policy_url)
            finish_page_origin_attempt(
                c,
                recapture.origin_admission,
                page_rate_limit_delay(recapture.result),
                not isinstance(recapture.result, Exception),
            )
            c.seen.record_platform_detection(
                page_key,
                observation.host,
                observation.platform.as_str(),
                observation.detector_id,
                observation.evidence,
                True,
            )
            captured = recapture.result
            if isinstance(captured, Exception):
                finish_page_render_attempt(
                    c,
                    recapture.id,
                    CaptureAttemptOutcome.FAILED,
                    None,
                    recapture.diagnostics,
                    "platform_policy_recapture_failed",
                    "seed recapture under the selected platform policy failed; "
                    f"retaining the successful generic capture: {captured.error}",
                )
            elif isinstance(classify_page_render(captured), classify.Accept):
                finish_page_render_attempt(
                    c,
                    selected_attempt_id,
                    CaptureAttemptOutcome.REJECTED,
                    result,
                    original_diagnostics,
                    "platform_policy_recapture",
                    "seed rendered once under generic policy before a material "
                    "platform policy was selected",
                )
                result = captured
                selected_attempt_id = recapture.id
            else:
                finish_page_render_attempt(
                    c,
                    recapture.id,
                    CaptureAttemptOutcome.REJECTED,
                    captured,
                    recapture.diagnostics,
                    "platform_policy_recapture_failed",
                    "seed recapture under the selected platform policy was not an "
                    "acceptable page; retaining the successful generic capture",
                )

    _log_readiness(j, result)

    # Move browser-collected responses into the cache so asset workers can use
    # them instead of re-downloading. Skip HTML pages and skip-ext URLs — they
    # are never queued as assets and only waste memory.
    collected_responses = result.collected_responses
    collected_keys: list[str] = []
    for collected in collected_responses:
        if collected.content_type.startswith("text/html"):
            _cdp_log.debug(
                "CDP response discarded: HTML page=%s url=%s content_type=%s",
                j.u,
                collected.url,
                collected.content_type,
            )
            continue
        key = collected_cache_key(collected.url, c.cfg.sort_query, c.cfg.strip_www)
        if key is None:
            _cdp_log.debug(
                "CDP response discarded: URL normalization failed page=%s url=%s "
                "content_type=%s bytes=%d",
                j.u,
                collected.url,
                collected.content_type,
                len(collected.body),
            )
            continue
        pending = True
        _cdp_log.debug(
            "CDP response collected page=%s url=%s key=%s content_type=%s bytes=%d",
            j.u,
            collected.url,
            key,
            collected.content_type,
            len(collected.body),
        )
        try:
            parsed = urlx.Url.parse(collected.url)
        except urlx.UrlxError:
            parsed = None
        if parsed is not None:
            # Don't cache responses for skip-listed extensions.
            extension = urlx.ext(parsed)
            if extension and c.accept_exts and extension not in c.accept_exts:
                _cdp_log.debug(
                    "CDP response discarded: extension filtered page=%s url=%s key=%s "
                    "extension=%s",
                    j.u,
                    collected.url,
                    key,
                    extension,
                )
                pending = False
            elif c.cfg.update and not c.cfg.full_update and asset_file_exists(c, parsed):
                _cdp_log.debug(
                    "CDP response discarded: existing update asset page=%s url=%s key=%s",
                    j.u,
                    collected.url,
                    key,
                )
                pending = False
        if not pending:
            continue
        if c.dl.max_bytes > 0 and len(collected.body) > c.dl.max_bytes:
            _cdp_log.debug(
                "CDP response discarded: asset exceeds configured limit page=%s url=%s "
                "bytes=%d limit=%d",
                j.u,
                collected.url,
                len(collected.body),
                c.dl.max_bytes,
            )
            continue
        collected_keys.append(key)
        c.dl.remember_collected(key, collected.body, collected.content_type, collected.metadata)

    try:
        base_url = urlx.canonicalize(
            urlx.Url.parse(result.final_url), c.cfg.sort_query, c.cfg.strip_www
        )
    except urlx.UrlxError:
        base_url = j.u
    local_file = urlx.local_path(c.seed_host, j.u, urlx.Kind.PAGE, c.cfg.reserved)
    file_dir = urlx.dir(local_file)

    banner = f"cloned by grab from {j.u}"
    referer_url = str(j.u)

    # Collect discovered page and asset refs during HTML rewrite (sync). Sets
    # give us free dedup — the same URL can appear many times in one page.
    discovered_pages: set[tuple[urlx.Url, int, str]] = set()
    discovered_assets: Discovered = set()
    depth = j.depth + 1
    page_url = j.u

    def sink(u: urlx.Url, kind: urlx.Kind) -> str:
        if kind is urlx.Kind.PAGE:
            if not urlx.same_site(c.seed, u, c.cfg.subdomains):
                return str(u)
            if not page_in_scope(c, u):
                c.seen.record_discovery(
                    "page", urlx.key(u), str(u), depth, "html", referer_url, False, "out-of-scope"
                )
                return str(u)
            # Traversal direction check: skip pages that go in a direction the
            # user has disabled.
            direction = urlx.traversal_direction(page_url, u)
            match direction:
                case urlx.TraversalDirection.UP:
                    allowed = c.cfg.crawl_up
                case urlx.TraversalDirection.DOWN:
                    allowed = c.cfg.crawl_down
                case _:
                    allowed = c.cfg.crawl_same
            if not allowed:
                return str(u)
            path = urlx.rel(
                file_dir, urlx.local_path(c.seed_host, u, urlx.Kind.PAGE, c.cfg.reserved)
            )
            if not c.cfg.single and not urlx.disallowed_page(u) and not urlx.substack_archive_page(u):
                discovered_pages.add((u, depth, referer_url))
            return path
        return rewrite_asset_reference(c, u, file_dir, referer_url, discovered_assets)

    from grab.asset import html as asset_html

    html_opts = asset_html.HtmlOptions(
        keep_noscript=c.cfg.keep_noscript,
        preserve_hidden_states=not c.cfg.offline_reveal,
        respect_meta_robots=c.cfg.respect_robots,
        banner=banner,
        accept_exts=c.accept_exts,
        canvas_data_uris=tuple(result.canvas_data_uris),
    )

    # The Rust's `rewrite_html` returns a `Result` because lol-html can fail
    # internally; the Python rewriter cannot, so its only failure mode is an
    # unexpected exception, which is handled on the same path.
    try:
        rewritten, html_report = asset_html.rewrite_html(
            result.html, base_url, sink, html_opts, c.cfg.sort_query, c.cfg.strip_www
        )
        rewritten = asset_html.anchor_custom_property_urls(rewritten, file_dir)
    except Exception as rewrite_error:
        # Rewrite failed — no assets were enqueued. Prune all cached browser
        # responses since none were referenced.
        for key in collected_keys:
            c.dl.collected_cache.pop(key, None)
        error = CrawlError.new(ErrorKind.PAGE_REWRITE, f"rewrite: {rewrite_error}")
        c.seen.mark_failed_reason(page_key, str(j.u), error.kind, error.reason)
        finish_page_render_attempt(
            c,
            selected_attempt_id,
            CaptureAttemptOutcome.REJECTED,
            result,
            result.diagnostics,
            error.kind.as_str(),
            error.reason,
        )
        link_page_attempt(c, page_key, selected_attempt_id)
        c.stats.record_failure(
            Failure(kind=error.kind, url=str(j.u), referer="", reason=error.reason)
        )
        return
    _html_log.debug(
        "rewrote captured HTML url=%s alt_media_removed=%d shopify_checkout_web_removed=%d "
        "empty_stylesheet_links_removed=%d",
        j.u,
        html_report.alt_media_removed,
        html_report.shopify_checkout_web_removed,
        html_report.empty_stylesheet_links_removed,
    )

    if html_report.meta_robots_nofollow:
        link_set_hash = hash_link_set(())
    else:
        link_set_hash = hash_link_set(urlx.key(u) for u, _, _ in discovered_pages)

    previous_hashes = c.seen.page_hashes(page_key)
    data = rewritten.encode()
    hash_ = sha256_hex(data)
    unchanged = (
        c.cfg.update
        and hash_file(c.canon_root / local_file.replace("/", os.sep)) == hash_
    )
    try:
        deduped = (
            False
            if unchanged
            else write_page(c.canon_root, local_file, data, hash_, c.seen_content)
        )
    except PagePublicationError as publication_error:
        c.dl.prune_collected(collected_keys, c.pending_assets)
        for u, _ in discovered_assets:
            c.asset_fallbacks.pop(urlx.key(u), None)
        error = CrawlError.new(ErrorKind.PAGE_WRITE, str(publication_error))
        c.seen.mark_failed_reason(page_key, str(j.u), error.kind, error.reason)
        finish_page_render_attempt(
            c,
            selected_attempt_id,
            CaptureAttemptOutcome.REJECTED,
            result,
            result.diagnostics,
            error.kind.as_str(),
            error.reason,
        )
        link_page_attempt(c, page_key, selected_attempt_id)
        c.stats.record_page_error()
        c.stats.record_failure(
            Failure(kind=error.kind, url=str(j.u), referer="", reason=error.reason)
        )
        return

    # Drain collected refs. The set already deduplicated by URL, so each key
    # hits `offer` at most once.
    if not html_report.meta_robots_nofollow:
        # The Rust drains a hash set, so its order is arbitrary. Sorting by URL
        # makes the crawl order reproducible across runs of both
        # implementations without changing which pages are enqueued.
        for u, link_depth, referer in sorted(discovered_pages, key=lambda entry: str(entry[0])):
            enqueue_page(c, u, link_depth, referer, "html")
        discovered_pages.clear()
    queued_asset_keys: set[str] = set()
    for u, referer in discovered_assets:
        key = urlx.key(u)
        accepted = enqueue_asset(c, u, referer, "html")
        _cdp_log.debug(
            "asset discovery enqueue decision page=%s url=%s key=%s accepted=%s",
            j.u,
            u,
            key,
            accepted,
        )
        if accepted:
            queued_asset_keys.add(key)
    matched_cache_keys = sum(1 for key in collected_keys if key in queued_asset_keys)
    for key in collected_keys:
        _cdp_log.debug(
            "CDP collected-key match decision page=%s key=%s matched=%s",
            j.u,
            key,
            key in queued_asset_keys,
        )
    _log.debug(
        "CDP asset cache matching page=%s collected=%d queued_assets=%d matched_cache_keys=%d",
        j.u,
        len(collected_keys),
        len(queued_asset_keys),
        matched_cache_keys,
    )
    c.dl.prune_collected(collected_keys, c.pending_assets)

    write_policy_report(
        c.canon_root, page_key, j.u, local_file, html_report, result.readiness.policy_changes
    )
    c.seen.mark_visited_meta(
        page_key,
        result.final_url,
        ResourceMeta(
            local_path=local_file,
            content_type="text/html",
            content_length=len(data),
            content_hash=hash_,
            etag=result.document_metadata.header("etag"),
            last_modified=result.document_metadata.header("last-modified"),
        ),
    )
    c.seen.record_readiness(page_key, readiness_mapping(result.readiness))
    c.seen.set_link_set_hash(page_key, link_set_hash)
    record_body_capture(c, page_key, result)
    finish_completed_page_render_attempt(c, selected_attempt_id, result, hash_)
    link_page_attempt(c, page_key, selected_attempt_id)
    if c.cfg.update:
        _progress_log.info(
            "update comparison url=%s changed=%s",
            j.u,
            previous_hashes[0] != hash_ or previous_hashes[1] != link_set_hash,
        )
    path_key = page_path_key(c, j.u)
    c.stats.record_page(path_key, deduped)
    emit_progress(c)
    if unchanged:
        _progress_log.info("  =  %s  (unchanged)", local_file)
    elif deduped:
        _progress_log.info("  =  %s  (dedup)", local_file)
    else:
        _progress_log.info("  %s (%s)", local_file, format_size(len(data)))


def _first_line(html: str) -> str:
    """The rate-limit evidence string: control characters stripped, first line
    only, trimmed (``cloner.rs:2628``).

    ``str.lines()`` in Rust splits on ``\\n`` with a trailing ``\\r`` removed —
    not Python's wider `str.splitlines` — so the split is spelled out here.
    """
    filtered = whitespace.trim("".join(ch for ch in html if not _is_ascii_control(ch)))
    first = filtered.split("\n", 1)[0]
    first = first.removesuffix("\r")
    return whitespace.trim(first)


def _is_ascii_control(ch: str) -> bool:
    return ord(ch) < 0x20 or ord(ch) == 0x7F


def _readiness_field(readiness: Any, name: str) -> Any:
    """One snapshot field, from either shape (see `readiness_mapping`)."""
    if isinstance(readiness, Mapping):
        return readiness.get(name)
    return getattr(readiness, name, None)


# The two snapshot fields Rust stores as ``as_str()`` text rather than keeping
# the enum: `Seen` persists text, and the log line renders the enum itself.
_READINESS_TEXT_FIELDS: Final = frozenset({"termination", "termination_reason"})
# Nested snapshot arrays `Seen` reads by subscript, and the fields each one
# stores (``src/seen.rs:2627``, ``2646``, ``2665``).
_ACTIVE_NETWORK_FIELDS: Final = (
    "session_id",
    "target_type",
    "frame_id",
    "resource_type",
    "url",
)
_HIDDEN_BOUNDS_FIELDS: Final = ("selector", "x", "y", "width", "height")
_STYLESHEET_FIELDS: Final = ("url", "media", "disabled", "readable", "rule_count", "order")


def readiness_mapping(readiness: Any) -> ReadinessSnapshot:
    """``shadowdriver.ReadinessSnapshot`` → `grab.seen`'s mapping form.

    The binding exposes the snapshot as a read-only object carrying the Rust
    field names; `grab.seen` models the same 61 fields as a ``TypedDict`` and
    reads the nested arrays by subscript. This is the single place the two
    shapes meet, so the field list comes from the `TypedDict` rather than being
    repeated here.
    """
    values: dict[str, Any] = {}
    for name in ReadinessSnapshot.__annotations__:
        value = _readiness_field(readiness, name)
        if value is None:
            continue
        if name == "active_network":
            value = [
                {field: _readiness_field(item, field) for field in _ACTIVE_NETWORK_FIELDS}
                for item in value
            ]
        elif name == "hidden_content_bounds":
            value = [
                {field: _readiness_field(item, field) for field in _HIDDEN_BOUNDS_FIELDS}
                for item in value
            ]
        elif name == "stylesheet_details":
            value = [
                {field: _readiness_field(item, field) for field in _STYLESHEET_FIELDS}
                for item in value
            ]
        elif name in _READINESS_TEXT_FIELDS and hasattr(value, "as_str"):
            value = value.as_str()
        values[name] = value
    return cast("ReadinessSnapshot", values)


def _log_readiness(j: PageItem, result: Any) -> None:
    """The full 61-field readiness snapshot on one debug line
    (``cloner.rs:3028``)."""
    readiness = result.readiness
    _readiness_log.debug(
        "browser capture readiness url=%s termination=%s termination_reason=%s "
        "dom_mutations=%d pending_timers=%d pending_intervals=%d "
        "pending_idle_callbacks=%d pending_animation_frames=%d pending_network=%d "
        "pending_images=%d pending_videos=%d pending_xhr=%d pending_web_sockets=%d "
        "pending_event_sources=%d pending_custom_elements=%d pending_fonts=%d "
        "pending_microtasks=%d cdp_active_requests=%d cdp_open_streams=%d "
        "cdp_seen_requests=%d cdp_request_types=%r stylesheet_count=%d "
        "unreadable_stylesheets=%d hidden_content=%d hidden_content_samples=%r "
        "component_finalizations=%d activity_quiet_polls=%d activity_deadline_ms=%d "
        "stable_frames=%d",
        j.u,
        readiness.termination,
        readiness.termination_reason.as_str(),
        readiness.dom_mutations,
        readiness.pending_timers,
        readiness.pending_intervals,
        readiness.pending_idle_callbacks,
        readiness.pending_animation_frames,
        readiness.pending_network,
        readiness.pending_images,
        readiness.pending_videos,
        readiness.pending_xhr,
        readiness.pending_web_sockets,
        readiness.pending_event_sources,
        readiness.pending_custom_elements,
        readiness.pending_fonts,
        readiness.pending_microtasks,
        readiness.cdp_active_requests,
        readiness.cdp_open_streams,
        readiness.cdp_seen_requests,
        readiness.cdp_request_types,
        readiness.stylesheet_count,
        readiness.unreadable_stylesheets,
        readiness.hidden_content,
        readiness.hidden_content_samples,
        readiness.component_finalizations,
        readiness.activity_quiet_polls,
        readiness.activity_deadline_ms,
        readiness.stable_frames,
    )


@dataclass(slots=True)
class PlatformObservation:
    """One detected platform with the evidence that selected it
    (``cloner.rs:3433``)."""

    host: str
    platform: site_platform.Platform
    detector_id: str
    evidence: str
    newly_selected: bool


def observe_platform(
    c: Inner, page_key: str, url: urlx.Url, html: str, depth: int
) -> PlatformObservation | None:
    """Detect and cache the platform for one rendered page (``cloner.rs:3441``).

    The detection is recorded against the page either way; the observation's
    ``newly_selected`` is what the seed-recapture decision reads.
    """
    detection = site_registry.detect_platform(html)
    if detection is None:
        return None
    host = url.host or ""
    previous = c.platform_by_host.get(host)
    c.platform_by_host[host] = detection.platform
    c.seen.record_platform_detection(
        page_key,
        host,
        detection.platform.as_str(),
        detection.detector_id,
        detection.evidence,
        False,
    )
    newly_selected = previous != detection.platform
    if newly_selected:
        _log.info(
            "detected platform from rendered markup host=%s platform=%s detector=%s "
            "evidence=%s depth=%d",
            host,
            detection.platform.as_str(),
            detection.detector_id,
            detection.evidence,
            depth,
        )
    return PlatformObservation(
        host=host,
        platform=detection.platform,
        detector_id=detection.detector_id,
        evidence=detection.evidence,
        newly_selected=newly_selected,
    )


def should_recapture_platform_seed(
    depth: int,
    newly_selected: bool,
    allow_seed_recapture: bool,
    current_render_policy_hash: str,
    selected_render_policy_hash: str,
) -> bool:
    """A seed only receives a second browser render after newly selected platform
    policy changes what shadowdriver will execute (``cloner.rs:3489``).

    Contribution provenance by itself is intentionally not material, so no-op
    platform modules cannot create a hidden double-render cost: the policy hash
    is a decision input, not just evidence.
    """
    return (
        depth == 0
        and newly_selected
        and allow_seed_recapture
        and current_render_policy_hash != selected_render_policy_hash
    )


def render_error_kind(error: Any | None) -> ErrorKind:
    """``cloner.rs:3502``: a 429 is a rate limit, an infrastructure failure is
    the browser's, everything else is a page render."""
    if error is not None and error.kind == "http_status" and error.status == 429:
        return ErrorKind.RATE_LIMITED
    if error is not None and error.is_infrastructure():
        return ErrorKind.BROWSER_INFRASTRUCTURE
    return ErrorKind.PAGE_RENDER


def write_policy_report(
    root: Path,
    page_key: str,
    url: urlx.Url,
    local_file: str,
    report: Any,
    browser_changes: Sequence[str],
) -> None:
    """Persist the render-policy changes next to the page's sanitizer counters
    (``cloner.rs:3512``).

    The filename is the sha256 of the page key and the body is one JSON object
    with a trailing newline. Nothing here raises: a diagnostics write must never
    fail a page.
    """
    report_dir = root / "_grab" / "diagnostics" / "policy"
    try:
        report_dir.mkdir(parents=True, exist_ok=True)
    except OSError:
        return
    name = sha256_hex(page_key.encode())
    sanitizer_changes = (
        ("scripts_removed", report.scripts_removed),
        ("handlers_removed", report.handlers_removed),
        ("computed_hidden_removed", report.computed_hidden_removed),
        ("overlays_removed", report.overlays_removed),
        ("hidden_elements_removed", report.hidden_elements_removed),
        ("tracking_pixels_removed", report.tracking_pixels_removed),
        ("shopify_checkout_web_removed", report.shopify_checkout_web_removed),
        ("dead_links_removed", report.dead_links_removed),
        ("alt_media_removed", report.alt_media_removed),
        ("canvases_rasterized", report.canvases_rasterized),
    )
    changes = ",".join(f'"{json_escape(change)}"' for change in browser_changes)
    sanitizer = ",".join(f'"{name}":{count}' for name, count in sanitizer_changes)
    text = (
        f'{{"url":"{json_escape(str(url))}","local_file":"{json_escape(local_file)}",'
        f'"css_rules_changed":["[data-grab-reveal-finalized]{{opacity:1!important;'
        f'visibility:visible!important;transform:none!important;}}",'
        f'"recognized carousel runtime geometry is normalized by shadowdriver"],'
        f'"browser_policy_changes":[{changes}],'
        f'"sanitizer_changes":{{{sanitizer}}}}}\n'
    )
    try:
        # `std::fs::write` of a UTF-8 string: raw bytes, no newline translation.
        (report_dir / f"{name}.json").write_bytes(text.encode())
    except OSError:
        return


# ---------------------------------------------------------------------------
# Asset capture evidence (cloner.rs:2348-2496)
# ---------------------------------------------------------------------------


def _asset_classification_decision(outcome: CaptureAttemptOutcome) -> str:
    return {
        CaptureAttemptOutcome.SUCCESS: "success",
        CaptureAttemptOutcome.RETRY: "retry",
        CaptureAttemptOutcome.FAILED: "failed",
        CaptureAttemptOutcome.SKIPPED: "skipped",
        CaptureAttemptOutcome.REJECTED: "rejected",
    }[outcome]


def begin_asset_attempt(c: Inner, asset_key: str, url: urlx.Url) -> int | None:
    """``cloner.rs:2348``. Assets have no render policy of their own, so the
    capture hash is a fixed constant."""
    policy_hash = sha256_hex(b"grab-asset-capture-v1")
    try:
        return c.seen.begin_capture_attempt(
            CaptureAttemptStart(
                kind=CaptureAttemptKind.ASSET,
                key=asset_key,
                url=str(url),
                browser_session_id=None,
                capture_policy_hash=policy_hash,
                site_policy_hash="",
                policy_contributors_json="[]",
            )
        )
    except Exception as error:
        _log.warning("asset=%s could not begin asset capture evidence: %s", url, error)
        return None


def finish_asset_attempt_from_manifest(c: Inner, attempt_id: int | None, asset_key: str) -> None:
    """Close an asset attempt from the manifest row the writer produced
    (``cloner.rs:2367``)."""
    if attempt_id is None:
        return
    evidence = c.seen.asset_attempt_evidence(asset_key)
    if evidence is None:
        try:
            c.seen.finish_capture_attempt(
                attempt_id,
                CaptureAttemptFinish(
                    outcome=CaptureAttemptOutcome.FAILED,
                    final_url="",
                    http_status=None,
                    content_type="",
                    content_length=None,
                    content_hash="",
                    failure_kind=ErrorKind.ASSET_WRITE.as_str(),
                    failure_reason="asset writer did not materialize a manifest row",
                    readiness_termination="",
                    readiness_json="",
                    stage_timings_json="",
                    hook_results_json="",
                    fingerprint_json="",
                    network_observations_truncated=False,
                    classifier_id="asset.capture",
                    classification_decision="failed",
                ),
            )
        except Exception as error:
            _log.warning(
                "could not finish missing asset evidence attempt_id=%s: %s", attempt_id, error
            )
        return
    outcome = {
        "done": CaptureAttemptOutcome.SUCCESS,
        "skipped": CaptureAttemptOutcome.SKIPPED,
    }.get(evidence.status, CaptureAttemptOutcome.FAILED)
    try:
        c.seen.finish_capture_attempt(
            attempt_id,
            CaptureAttemptFinish(
                outcome=outcome,
                final_url=evidence.final_url,
                http_status=evidence.http_status,
                content_type=evidence.content_type,
                content_length=evidence.content_length,
                content_hash=evidence.content_hash,
                failure_kind=evidence.failure_kind,
                failure_reason=evidence.failure_reason,
                readiness_termination="",
                readiness_json="",
                stage_timings_json="",
                hook_results_json="",
                fingerprint_json="",
                network_observations_truncated=False,
                classifier_id="asset.capture",
                classification_decision=_asset_classification_decision(outcome),
            ),
        )
    except Exception as error:
        _log.warning("could not finish asset evidence attempt_id=%s: %s", attempt_id, error)
    try:
        c.seen.set_manifest_latest_attempt(CaptureAttemptKind.ASSET, asset_key, attempt_id)
    except Exception as error:
        _log.warning(
            "asset_key=%s could not link asset attempt to manifest: %s", asset_key, error
        )


def finish_asset_attempt_failure(
    c: Inner,
    attempt_id: int | None,
    asset_key: str,
    outcome: CaptureAttemptOutcome,
    error: CrawlError,
) -> None:
    """``cloner.rs:2445``."""
    if attempt_id is None:
        return
    try:
        c.seen.finish_capture_attempt(
            attempt_id,
            CaptureAttemptFinish(
                outcome=outcome,
                final_url="",
                http_status=error.http_status,
                content_type="",
                content_length=None,
                content_hash="",
                failure_kind=error.kind.as_str(),
                failure_reason=error.reason,
                readiness_termination="",
                readiness_json="",
                stage_timings_json="",
                hook_results_json="",
                fingerprint_json="",
                network_observations_truncated=False,
                classifier_id="asset.capture",
                classification_decision=_asset_classification_decision(outcome),
            ),
        )
    except Exception as write_error:
        _log.warning(
            "could not finish failed asset evidence attempt_id=%s: %s", attempt_id, write_error
        )
    try:
        c.seen.set_manifest_latest_attempt(CaptureAttemptKind.ASSET, asset_key, attempt_id)
    except Exception as write_error:
        _log.warning(
            "asset_key=%s could not link failed asset attempt to manifest: %s",
            asset_key,
            write_error,
        )


# ---------------------------------------------------------------------------
# Asset processing (cloner.rs:3568-3781, 4506-4630)
# ---------------------------------------------------------------------------


@dataclass(slots=True)
class AssetCtx:
    """Everything `finish_asset` needs to place and record one asset
    (``cloner.rs:4506``)."""

    u: urlx.Url
    referer: str
    asset_key: str
    content_type: str
    log_suffix: str
    etag: str | None = None
    last_modified: str | None = None


async def try_asset_fallback(
    inner: Inner, item: AssetItem, source: urlx.Url
) -> DownloadError | None:
    """Retry a failed asset from the browser-selected source URL
    (``cloner.rs:3568``).

    A PDF source always forces the HTTP fallback: PDFs are never opened by the
    browser, so their bytes cannot be in the collected cache.
    """
    c = inner
    asset_key = urlx.key(item.u)
    collected = (
        None if force_fallback(source) else c.dl.collected_cache.pop(urlx.key(source), None)
    )
    if collected is not None:
        await finish_asset(
            inner,
            AssetCtx(
                u=item.u,
                referer=item.referer,
                asset_key=asset_key,
                content_type=collected.content_type,
                log_suffix=" (srcset fallback)",
                etag=collected.metadata.header("etag"),
                last_modified=collected.metadata.header("last-modified"),
            ),
            MemoryBody(collected.body),
            collected.content_type.startswith("text/css") or source.path.endswith(".css"),
        )
        return None
    try:
        result = await c.dl.get(source, item.referer, item.retries > 0)
    except DownloadError as error:
        return error
    await finish_asset(
        inner,
        AssetCtx(
            u=item.u,
            referer=item.referer,
            asset_key=asset_key,
            content_type=result.content_type,
            log_suffix=" (srcset fallback)",
            etag=result.metadata.header("etag"),
            last_modified=result.metadata.header("last-modified"),
        ),
        result.body,
        result.is_css,
    )
    return None


def discard_asset_fallback_cache(c: Inner, item: AssetItem) -> None:
    """``cloner.rs:3622``: the fallback body was consumed or is no longer
    needed, so it must not be reused for a different asset."""
    if item.fallback is not None:
        c.dl.collected_cache.pop(urlx.key(item.fallback), None)


async def process_asset(inner: Inner, j: AssetItem) -> None:
    """Own the cached body until publication, terminal failure, or cancellation."""
    key = urlx.key(j.u)
    retrying = False
    try:
        retrying = await _process_asset(inner, j)
    finally:
        if not retrying:
            inner.pending_assets.discard(key)
            inner.dl.collected_cache.pop(key, None)


async def _process_asset(inner: Inner, j: AssetItem) -> bool | None:
    """One asset, from the collected cache or a network fetch
    (``cloner.rs:3631``)."""
    c = inner
    asset_key = urlx.key(j.u)
    asset_attempt_id = begin_asset_attempt(c, asset_key, j.u)

    # PDFs must never be opened by the browser — always use the HTTP fallback
    # downloader even if the browser's preload script already fetched the bytes
    # into the collected cache.
    collected = None if force_fallback(j.u) else c.dl.take_collected(j.u)

    if collected is not None:
        is_css = collected.content_type.startswith("text/css") or j.u.path.endswith(".css")
        await finish_asset(
            inner,
            AssetCtx(
                u=j.u,
                referer=j.referer,
                asset_key=asset_key,
                content_type=collected.content_type,
                log_suffix="",
                etag=collected.metadata.header("etag"),
                last_modified=collected.metadata.header("last-modified"),
            ),
            MemoryBody(collected.body),
            is_css,
        )
        finish_asset_attempt_from_manifest(c, asset_attempt_id, asset_key)
        discard_asset_fallback_cache(c, j)
        return

    # Fall back to HTTP download.
    try:
        result = await c.dl.get(j.u, j.referer, j.retries > 0)
    except TooLargeError:
        c.seen.mark_asset_skipped(asset_key, ErrorKind.ASSET_TOO_LARGE, "asset too large")
        error = CrawlError.new(ErrorKind.ASSET_TOO_LARGE, "asset too large")
        finish_asset_attempt_failure(
            c, asset_attempt_id, asset_key, CaptureAttemptOutcome.SKIPPED, error
        )
        c.stats.record_asset_skipped()
        return
    except TooSmallError:
        c.seen.mark_asset_skipped(asset_key, ErrorKind.ASSET_TOO_SMALL, "asset too small")
        error = CrawlError.new(ErrorKind.ASSET_TOO_SMALL, "asset too small")
        finish_asset_attempt_failure(
            c, asset_attempt_id, asset_key, CaptureAttemptOutcome.SKIPPED, error
        )
        c.stats.record_asset_skipped()
        _progress_log.warning("  %s (too small, skipped)", j.u)
        return
    except DownloadError as download_error:
        if (
            j.fallback is not None
            and (not is_transient(download_error) or j.retries >= MAX_ASSET_RETRIES)
            and await try_asset_fallback(inner, j, j.fallback) is None
        ):
            finish_asset_attempt_from_manifest(c, asset_attempt_id, asset_key)
            return
        error = CrawlError.from_download_error(download_error)
        if is_transient(download_error) and j.retries < MAX_ASSET_RETRIES:
            # Requeue with exponential backoff so the worker is never blocked
            # sleeping on a retry loop.
            c.seen.mark_asset_failed_reason(
                asset_key, j.referer, error.kind, error.reason, error.http_status
            )
            finish_asset_attempt_failure(
                c, asset_attempt_id, asset_key, CaptureAttemptOutcome.RETRY, error
            )
            requeue_asset_after_failure(inner, j)
            return True
        c.seen.mark_asset_failed_reason(
            asset_key, j.referer, error.kind, error.reason, error.http_status
        )
        finish_asset_attempt_failure(
            c, asset_attempt_id, asset_key, CaptureAttemptOutcome.FAILED, error
        )
        c.stats.record_asset_error()
        c.stats.record_failure(
            Failure(kind=error.kind, url=str(j.u), referer=j.referer, reason=error.reason)
        )
        _log.warning("asset error: %s\n    %s", error.reason, j.u)
        return

    log_suffix = " (fallback original)" if j.fallback is not None else " (fallback)"
    await finish_asset(
        inner,
        AssetCtx(
            u=j.u,
            referer=j.referer,
            asset_key=asset_key,
            content_type=result.content_type,
            log_suffix=log_suffix,
            etag=result.metadata.header("etag"),
            last_modified=result.metadata.header("last-modified"),
        ),
        result.body,
        result.is_css,
    )
    finish_asset_attempt_from_manifest(c, asset_attempt_id, asset_key)
    discard_asset_fallback_cache(c, j)


def make_css_sink(inner: Inner, file_dir: str, referer: str) -> tuple[RefSink, Discovered]:
    """The reference sink CSS rewriting reports through (``cloner.rs:4656``).

    Assets referenced from CSS are downloaded but never crawled as pages, and an
    out-of-scope or filtered URL keeps its original reference so the document
    still points at the CDN copy.
    """
    c = inner
    discovered: Discovered = set()

    def sink(u: urlx.Url, _kind: urlx.Kind) -> str:
        if c.cfg.asset_same_domain and not urlx.same_registrable_domain(c.seed, u):
            return str(u)
        extension = urlx.ext(u)
        if extension and c.accept_exts and extension not in c.accept_exts:
            return str(u)
        if urlx.blacklisted_asset(u):
            return str(u)
        path = urlx.rel(
            file_dir, urlx.local_path(c.seed_host, u, urlx.Kind.ASSET, c.cfg.reserved)
        )
        discovered.add((u, referer))
        return path

    return sink, discovered


async def finish_asset(inner: Inner, ctx: AssetCtx, body: Any, is_css: bool) -> None:
    """Place one asset's bytes and record it (``cloner.rs:4516``).

    CSS is always in memory because it needs rewriting; a non-CSS body that was
    streamed to a temp file is copied in chunks into a staged file under its
    destination parent before the atomic publish.
    """
    from grab.asset import css as asset_css

    c = inner
    local_file = urlx.local_path(c.seed_host, ctx.u, urlx.Kind.ASSET, c.cfg.reserved)

    if isinstance(body, FileBody):
        try:
            size = body.path.stat().st_size
        except OSError as error:
            _discard_temp_body(body.path)
            _record_asset_write_failure(c, ctx, local_file, error)
            return
        if c.dl.max_bytes > 0 and size > c.dl.max_bytes:
            _discard_temp_body(body.path)
            _mark_asset_too_large(c, ctx)
            _progress_log.warning("  %s (too large, skipped)", ctx.u)
            return
        try:
            size, hash_ = mirror.atomic_copy(
                c.canon_root, local_file, body.path, max_bytes=c.dl.max_bytes
            )
        except mirror.CopyLimitExceededError:
            _mark_asset_too_large(c, ctx)
            _progress_log.warning("  %s (too large, skipped)", ctx.u)
            return
        except (OSError, ValueError) as error:
            _record_asset_write_failure(c, ctx, local_file, error)
            return
        finally:
            _discard_temp_body(body.path)
        c.seen.mark_asset_done_meta(
            ctx.asset_key,
            ResourceMeta(
                local_path=local_file,
                content_type=ctx.content_type,
                content_length=size,
                content_hash=hash_,
                etag=ctx.etag,
                last_modified=ctx.last_modified,
            ),
        )
        c.stats.record_asset()
        emit_progress(c)
        _progress_log.info("  %s (%s)%s", local_file, format_size(size), ctx.log_suffix)
        return

    data = body.data
    if c.dl.max_bytes > 0 and len(data) > c.dl.max_bytes:
        _mark_asset_too_large(c, ctx)
        _progress_log.warning("  %s (too large, skipped)", ctx.u)
        return
    css_discovered: Discovered | None = None
    if is_css:
        css_sink, discovered = make_css_sink(inner, urlx.dir(local_file), str(ctx.u))
        data = asset_css.rewrite_css(
            data, ctx.u, css_sink, c.cfg.sort_query, c.cfg.strip_www
        )
        data = asset_css.anchor_custom_property_urls(data.decode("utf-8"), urlx.dir(local_file)).encode("utf-8")
        css_discovered = discovered

    if c.dl.max_bytes > 0 and len(data) > c.dl.max_bytes:
        _mark_asset_too_large(c, ctx)
        _progress_log.warning("  %s (too large after rewriting, skipped)", ctx.u)
        return

    # Drain CSS-discovered assets. The set already deduplicated by URL.
    if css_discovered is not None:
        for u, referer in sorted(css_discovered, key=lambda entry: str(entry[0])):
            enqueue_asset(c, u, referer, "css")

    write_error = write_file(c.canon_root, local_file, data)
    if write_error is not None:
        error = CrawlError.new(ErrorKind.ASSET_WRITE, f"write: {write_error}")
        c.seen.mark_asset_failed_reason(
            ctx.asset_key, ctx.referer, error.kind, error.reason, None
        )
        c.stats.record_asset_error()
        _log.warning("write %s: %s", local_file, write_error)
        return
    hash_ = sha256_hex(data)
    c.seen.mark_asset_done_meta(
        ctx.asset_key,
        ResourceMeta(
            local_path=local_file,
            content_type=ctx.content_type,
            content_length=len(data),
            content_hash=hash_,
            etag=ctx.etag,
            last_modified=ctx.last_modified,
        ),
    )
    c.stats.record_asset()
    emit_progress(c)
    _progress_log.info("  %s (%s)%s", local_file, format_size(len(data)), ctx.log_suffix)


def _mark_asset_too_large(c: Inner, ctx: AssetCtx) -> None:
    c.seen.mark_asset_skipped(ctx.asset_key, ErrorKind.ASSET_TOO_LARGE, "asset too large")
    c.stats.record_asset_skipped()


def _record_asset_write_failure(
    c: Inner,
    ctx: AssetCtx,
    local_file: str,
    error: OSError | ValueError,
) -> None:
    failure = CrawlError.new(ErrorKind.ASSET_WRITE, f"write: {error}")
    c.seen.mark_asset_failed_reason(ctx.asset_key, ctx.referer, failure.kind, failure.reason, None)
    c.stats.record_asset_error()
    _log.warning("write %s: %s", local_file, error)


def _discard_temp_body(path: Path) -> None:
    try:
        path.unlink(missing_ok=True)
    except OSError as error:
        _log.warning("could not remove streamed asset body %s: %s", path, error)


def asset_file_exists(c: Inner, u: urlx.Url) -> bool:
    """``cloner.rs:4491``: the persisted artifact location is the one that
    counts, so this goes through `asset_local_path`."""
    path = asset_local_path(c, u)
    return mirror.is_file(c.canon_root, path)


def asset_local_path(c: Inner, u: urlx.Url) -> str:
    """Use the persisted artifact location after finalization; `urlx` remains the
    initial write contract for a resource that has never completed
    (``cloner.rs:4500``)."""
    persisted = c.seen.asset_local_path(urlx.key(u))
    if persisted is not None:
        return persisted
    return urlx.local_path(c.seed_host, u, urlx.Kind.ASSET, c.cfg.reserved)


def page_path_key(c: Inner, u: urlx.Url) -> str:
    """``cloner.rs:4322``: the stats key for one page — the mirror path with the
    query stripped, so `?page=2` does not create a second bucket."""
    return urlx.local_path(
        c.seed_host,
        dataclasses.replace(u, query=None),
        urlx.Kind.PAGE,
        c.cfg.reserved,
    )


def page_in_scope(c: Inner, u: urlx.Url) -> bool:
    """Apply one page boundary while preserving the user's explicit seed."""
    return urlx.key(u) == urlx.key(c.seed) or urlx.in_scope(c.seed, u, c.cfg.scope())


# ---------------------------------------------------------------------------
# Enqueue and requeue (cloner.rs:3783-4272, 4328-4489)
# ---------------------------------------------------------------------------


def enqueue_page(c: Inner, u: urlx.Url, depth: int, referer: str, discovery_source: str) -> bool:
    """``cloner.rs:3783``."""
    return enqueue_page_with_source(c, u, depth, referer, discovery_source, referer)


def enqueue_restored_page(c: Inner, u: urlx.Url, depth: int) -> None:
    """Re-enqueue one page recovered from the scheduler database
    (``cloner.rs:3787``).

    Unlike a discovery, a restored page has already been offered, so it is not
    offered again — it is only counted and queued.
    """
    if c.cancelled:
        return
    if not page_in_scope(c, u):
        c.seen.record_discovery(
            "page", urlx.key(u), str(u), depth, "resume", "", False, "out-of-scope"
        )
        c.seen.mark_page_skipped(urlx.key(u), str(u), "out-of-scope", "outside configured page scope")
        return
    key = urlx.key(u)
    if key in c.admitted_pages or c.seen.is_visited(key):
        return
    if c.cfg.max_pages > 0 and c.enqueued >= c.cfg.max_pages:
        return
    c.admitted_pages.add(key)
    c.wg.add(1)
    c.enqueued += 1
    item = PageItem(u=u, depth=depth)
    queued = (
        c.page_queue.push_back(item)
        if c.cfg.traversal is Traversal.BFS
        else c.page_queue.push_front(item)
    )
    if not queued:
        c.wg.done()
        _log.warning("resume: page queue closed while restoring a page")


def enqueue_page_with_source(
    c: Inner,
    u: urlx.Url,
    depth: int,
    referer: str,
    discovery_source: str,
    source_url: str,
) -> bool:
    """Offer one page and queue it when accepted (``cloner.rs:3812``).

    Every rejection is recorded as a discovery decision with its reason, which
    is what makes `--explain` able to answer "why was this URL not crawled?".
    """
    key = urlx.key(u)
    if c.cancelled:
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "runtime-budget"
        )
        return False
    if c.cfg.max_depth > 0 and depth > c.cfg.max_depth:
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "max-depth"
        )
        return False
    if urlx.disallowed_page(u) or urlx.substack_archive_page(u):
        _progress_log.info("  ✗  disallowed: %s", u)
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "disallowed"
        )
        return False
    if not urlx.likely_page(u):
        enqueue_asset_with_source(c, u, referer, discovery_source, source_url)
        return False
    if not page_in_scope(c, u):
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "out-of-scope"
        )
        if discovery_source in {"resume", "retry"}:
            c.seen.mark_page_skipped(
                key, str(u), "out-of-scope", "outside configured page scope"
            )
        return False
    if c.seen.is_visited(key):
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "already-visited"
        )
        return False
    if c.cfg.max_pages > 0 and c.enqueued >= c.cfg.max_pages:
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "max-pages"
        )
        return False
    if not c.seen.offer_page(key, str(u), depth, referer, discovery_source):
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "duplicate"
        )
        return False
    c.admitted_pages.add(key)
    c.enqueued += 1
    c.wg.add(1)
    item = PageItem(u=u, depth=depth)
    queued = (
        c.page_queue.push_back(item)
        if c.cfg.traversal is Traversal.BFS
        else c.page_queue.push_front(item)
    )
    if not queued:
        c.wg.done()
        c.seen.record_discovery(
            "page", key, str(u), depth, discovery_source, source_url, False, "queue-closed"
        )
        return False
    c.seen.record_discovery(
        "page", key, str(u), depth, discovery_source, source_url, True, "queued"
    )
    return True


def enqueue_existing_page(c: Inner, u: urlx.Url, depth: int, referer: str) -> bool:
    """Re-queue a page the scheduler already knows (`--update`, ``cloner.rs:3949``)."""
    if not page_in_scope(c, u):
        c.seen.record_discovery(
            "page", urlx.key(u), str(u), depth, "update", referer, False, "out-of-scope"
        )
        c.seen.restore_page_after_update_scope_rejection(urlx.key(u))
        return False
    if c.cfg.max_depth > 0 and depth > c.cfg.max_depth:
        return False
    c.wg.add(1)
    item = PageItem(u=u, depth=depth)
    queued = (
        c.page_queue.push_back(item)
        if c.cfg.traversal is Traversal.BFS
        else c.page_queue.push_front(item)
    )
    if not queued:
        c.wg.done()
        c.seen.record_discovery(
            "page", urlx.key(u), str(u), depth, "update", referer, False, "queue-closed"
        )
        return False
    c.seen.record_discovery(
        "page", urlx.key(u), str(u), depth, "update", referer, True, "queued"
    )
    return True


def enqueue_existing_asset(c: Inner, u: urlx.Url, referer: str) -> bool:
    """Re-queue an asset for a full update (``cloner.rs:3991``)."""
    c.wg.add(1)
    queued = c.asset_queue.push_back(AssetItem(u=u, referer=referer))
    if not queued:
        c.wg.done()
        c.seen.record_discovery(
            "asset", urlx.key(u), str(u), None, "full-update", referer, False, "queue-closed"
        )
        return False
    c.pending_assets.add(urlx.key(u))
    c.seen.record_discovery(
        "asset", urlx.key(u), str(u), None, "full-update", referer, True, "queued"
    )
    return True


def enqueue_asset(c: Inner, u: urlx.Url, referer: str, discovery_source: str, *, pending: bool = False) -> bool:
    """``cloner.rs:4328``."""
    return enqueue_asset_with_source(c, u, referer, discovery_source, referer, pending=pending)


def enqueue_asset_with_source(
    c: Inner,
    u: urlx.Url,
    referer: str,
    discovery_source: str,
    source_url: str,
    *,
    pending: bool = False,
) -> bool:
    """Offer one asset and queue it when accepted (``cloner.rs:4332``)."""
    key = urlx.key(u)
    if c.cancelled:
        c.seen.record_discovery(
            "asset", key, str(u), None, discovery_source, source_url, False, "runtime-budget"
        )
        return False
    # Skip known tracking pixel hosts — subdomains literally named "pixel" are
    # overwhelmingly tracking/analytics endpoints with no real content.
    if urlx.is_tracking_subdomain(u.host or ""):
        _progress_log.info("  ✗  tracking pixel skipped: %s", u)
        c.seen.record_discovery(
            "asset", key, str(u), None, discovery_source, source_url, False, "tracking-subdomain"
        )
        return False
    # Skip browser auto-fetch paths (e.g. /favicon.ico) — they waste a request
    # and have no value in an offline copy.
    if urlx.blacklisted_asset(u):
        reason = "shopify-checkout-web" if urlx.is_shopify_checkout_web(u) else "blacklisted"
        c.seen.record_discovery(
            "asset", key, str(u), None, discovery_source, source_url, False, reason
        )
        return False
    if key in c.admitted_assets:
        return False
    if pending:
        pass
    elif c.cfg.update:
        existing = c.seen.asset_is_done(key)
        file_exists = asset_file_exists(c, u)
        if not c.cfg.full_update and file_exists:
            local_path = asset_local_path(c, u)
            c.seen.mark_asset_reused(key, str(u), referer, local_path)
            c.seen.record_discovery(
                "asset", key, str(u), None, discovery_source, source_url, True, "reused-existing"
            )
            return False
        if existing and (c.cfg.full_update or not file_exists):
            if not c.seen.prepare_asset_for_update(key, str(u), referer, discovery_source):
                c.seen.record_discovery(
                    "asset", key, str(u), None, discovery_source, source_url, False, "duplicate"
                )
                return False
        elif not c.seen.offer_asset_url(key, str(u), referer, discovery_source):
            c.seen.record_discovery(
                "asset", key, str(u), None, discovery_source, source_url, False, "duplicate"
            )
            return False
    elif not c.seen.offer_asset_url(key, str(u), referer, discovery_source):
        c.seen.record_discovery(
            "asset", key, str(u), None, discovery_source, source_url, False, "duplicate"
        )
        return False
    c.admitted_assets.add(key)
    c.pending_assets.add(key)
    c.wg.add(1)
    fallback = c.asset_fallbacks.get(key)
    if not c.asset_queue.push_back(
        AssetItem(u=u, referer=referer, fallback=fallback)
    ):
        c.pending_assets.discard(key)
        c.dl.collected_cache.pop(key, None)
        c.wg.done()
        c.seen.record_discovery(
            "asset", key, str(u), None, discovery_source, source_url, False, "queue-closed"
        )
        return False
    c.seen.record_discovery(
        "asset", key, str(u), None, discovery_source, source_url, True, "queued"
    )
    return True


def browser_requeue_delay(attempt: int) -> float:
    """1s, 2s, 4s … capped at `BROWSER_REQUEUE_BACKOFF_CAP` (``cloner.rs:4269``).

    Returns seconds: the Rust returns a ``Duration``.
    """
    exponent = min(max(attempt - 1, 0), BROWSER_REQUEUE_EXPONENT_CAP)
    seconds = 1 << exponent
    return float(min(seconds, int(BROWSER_REQUEUE_BACKOFF_CAP.total_seconds())))


def rate_limit_requeue_allowed(j: PageItem) -> bool:
    """``cloner.rs:4081``: a separate per-run budget from browser failures."""
    return j.rate_limit_retries < RATE_LIMIT_REQUEUES


async def _delayed_page_requeue(c: Inner, item: PageItem, delay: float) -> None:
    """Sleep out a requeue delay, then hand the item back to the page queue
    (``cloner.rs:4042``, ``cloner.rs:4101``).

    The wait is raced against site cancellation so a cancelled crawl does not
    hold its Workers open for the whole backoff. The wait group claim was taken
    by the caller and is released here on every path that does not enqueue.
    """
    if c.cancelled or not await race((_slept_for(delay), _site_cancelled_flag(c))):
        c.wg.done()
        return
    queued = (
        c.page_queue.push_back(item)
        if c.cfg.traversal is Traversal.BFS
        else c.page_queue.push_front(item)
    )
    if not queued:
        c.wg.done()


async def _slept_for(delay: float) -> bool:
    await asyncio.sleep(delay)
    return True


def requeue_page_after_browser_failure(inner: Inner, j: PageItem, reason: str) -> None:
    """Requeue a page the browser could not render (``cloner.rs:4026``)."""
    c = inner
    delay = browser_requeue_delay(j.browser_retries + 1)
    _log.warning(
        "requeueing page after browser failure url=%s browser_retries=%d delay_ms=%d reason=%s",
        j.u,
        j.browser_retries + 1,
        int(delay * 1000),
        reason,
    )
    item = PageItem(
        u=j.u,
        depth=j.depth,
        browser_retries=j.browser_retries + 1,
        rate_limit_retries=j.rate_limit_retries,
    )
    c.wg.add(1)
    track_background_task(c, runtime.spawn(_delayed_page_requeue(c, item, delay)))


def requeue_page_after_rate_limit(inner: Inner, j: PageItem, reason: str) -> None:
    """Defer a rate-limited page to a later attempt (``cloner.rs:4085``).

    Rate-limit cycles draw on their own budget, so a server that throttles every
    page cannot consume the browser-failure budget that exists for crashes.
    """
    c = inner
    delay = browser_requeue_delay(j.rate_limit_retries + 1)
    _log.warning(
        "deferring rate-limited page url=%s rate_limit_retries=%d delay_ms=%d reason=%s",
        j.u,
        j.rate_limit_retries + 1,
        int(delay * 1000),
        reason,
    )
    item = PageItem(
        u=j.u,
        depth=j.depth,
        browser_retries=j.browser_retries,
        rate_limit_retries=j.rate_limit_retries + 1,
    )
    c.wg.add(1)
    track_background_task(c, runtime.spawn(_delayed_page_requeue(c, item, delay)))


def requeue_asset_after_failure(inner: Inner, j: AssetItem) -> None:
    """Batch a transient asset failure for a per-host retry (``cloner.rs:4140``).

    One coordinator per host drains the batch when its backoff elapses, so
    retries for the same host wake together instead of scattering across
    independently sleeping workers.
    """
    c = inner
    host = j.u.host or ""
    delay = backoff(j.retries + 1).total_seconds()
    until = time.monotonic() + delay
    _log.debug(
        "batching asset for retry url=%s host=%s retries=%d delay_ms=%d",
        j.u,
        host,
        j.retries + 1,
        int(delay * 1000),
    )

    # Account for this retry in the WaitGroup — the coordinator (or worker, on
    # queue failure) will call `done`.
    c.wg.add(1)
    entry = c.retry_batcher.get(host)
    if entry is None:
        entry = HostRetryState()
        c.retry_batcher[host] = entry
    entry.pending.append(
        AssetItem(u=j.u, referer=j.referer, retries=j.retries + 1, fallback=j.fallback)
    )
    if until > entry.next_flush:
        entry.next_flush = until
    spawn_coordinator = False
    if not entry.coordinator_active:
        entry.coordinator_active = True
        spawn_coordinator = True
    if spawn_coordinator:
        track_background_task(c, runtime.spawn(_asset_retry_coordinator(c, host)))


async def _asset_retry_coordinator(c: Inner, host: str) -> None:
    """``cloner.rs:4185``: sleep, drain, re-enqueue, repeat while items land."""
    while True:
        entry = c.retry_batcher.get(host)
        if entry is None:
            return
        until = entry.next_flush
        if c.cancelled or not await race((_slept_until(until), _site_cancelled_flag(c))):
            return

        # Drain items whose backoff has elapsed.
        entry = c.retry_batcher.get(host)
        if entry is None:
            return
        now = time.monotonic()
        if entry.next_flush > now:
            # A newer item extended the backoff while we slept.
            continue
        items = entry.pending
        entry.pending = []
        if not items:
            entry.coordinator_active = False
            return
        # Reset flush so newly-added items pick a fresh deadline.
        entry.next_flush = now

        failed = 0
        for item in items:
            key = urlx.key(item.u)
            c.seen.retry_asset(key)
            if not c.asset_queue.push_back(item):
                c.pending_assets.discard(key)
                c.dl.collected_cache.pop(key, None)
                failed += 1
        if failed:
            c.wg.done_n(failed)

        # If more items landed while we were enqueueing, keep going.
        entry = c.retry_batcher.get(host)
        if entry is None:
            return
        if not entry.pending:
            entry.coordinator_active = False
            return


def looks_like_browser_error_page(html: str) -> bool:
    """``cloner.rs:4280``."""
    return classify.looks_like_browser_error_page(html)


def looks_like_waf_challenge(html: str) -> bool:
    """``cloner.rs:4296``."""
    return classify.looks_like_waf_challenge(html)


def looks_like_not_found_page(html: str) -> bool:
    """``cloner.rs:4308``."""
    return classify.looks_like_not_found_page(html)


def looks_like_rate_limit_page(html: str) -> bool:
    """``cloner.rs:4318``."""
    return classify.looks_like_rate_limit_page(html)


# ---------------------------------------------------------------------------
# Robots and sitemaps (cloner.rs:4690-4861)
# ---------------------------------------------------------------------------


async def load_robots(c: Inner) -> None:
    """Fetch and install ``robots.txt`` for the seed origin (``cloner.rs:4690``).

    An unavailable or absent file leaves the matcher permissive. An oversized
    policy document raises its typed body-limit error so crawling cannot
    silently proceed without applying the policy.
    """
    if c.seed.port is not None:
        robots_url = f"{c.seed.scheme}://{c.seed.host or ''}:{c.seed.port}/robots.txt"
    else:
        robots_url = f"{c.seed.scheme}://{c.seed.host or ''}/robots.txt"
    try:
        u = urlx.Url.parse(robots_url)
    except urlx.UrlxError as error:
        _log.debug("robots.txt URL parse error %r: %s", robots_url, error)
        return
    from grab import http as grab_http

    if c.cfg.http_only:
        u = downgrade_to_http(u) or u
        candidates = [u]
    elif u.scheme == "http":
        candidates = []
        try:
            candidates.append(urlx.Url.parse(str(u).replace("http://", "https://", 1)))
        except urlx.UrlxError:
            pass
        candidates.append(u)
    else:
        candidates = [u]

    timeout = c.cfg.timeout.total_seconds()
    raw: bytes | None = None
    try:
        async with grab_http.HttpClient(timeout) as client:
            for candidate in candidates:
                try:
                    async with asyncio.timeout(timeout):
                        response = await client.send(
                            "GET",
                            str(candidate),
                            headers={"user-agent": c.cfg.user_agent, "referer": ""},
                        )
                        async with response:
                            if response.status >= 400:
                                _log.debug(
                                    "robots.txt fetch returned HTTP %d (%s)",
                                    response.status,
                                    candidate,
                                )
                                continue
                            raw = await response.read_limited(
                                robots.MAX_ROBOTS_BODY_BYTES, "robots.txt"
                            )
                except grab_http.BodyTooLargeError:
                    raise
                except (grab_http.HttpError, TimeoutError) as error:
                    _log.debug("robots.txt fetch failed (%s): %s", candidate, error)
                if raw is not None:
                    break
    except grab_http.BodyTooLargeError:
        raise
    except (grab_http.HttpError, TimeoutError) as error:
        _log.debug("robots.txt client failed (%s): %s", u, error)
        return
    if raw is None:
        return
    matcher = robots.parse(raw.decode("utf-8", errors="replace"), "grab")
    _log.debug(
        "robots.txt: %d sitemaps, crawl_delay %r", len(matcher.sitemaps), matcher.crawl_delay
    )
    c.robots = matcher


class _UrlxSitemapPolicy:
    """``grab.sitemap.SitemapUrlPolicy`` over `grab.urlx` (``sitemap.rs:340``).

    The sitemap adapter filters site ownership and page type. The cloner applies
    configured path scope at admission so sitemap entries and linked pages
    share the same decision and discovery evidence.
    """

    __slots__ = ("_scope", "_seed", "_sort_query", "_strip_www")

    def __init__(self, seed: urlx.Url, cfg: Config) -> None:
        self._seed = seed
        self._scope = urlx.ScopeConfig(subdomains=cfg.subdomains)
        self._sort_query = cfg.sort_query
        self._strip_www = cfg.strip_www

    def canonicalize(self, raw: str) -> str:
        try:
            u = urlx.Url.parse(raw)
        except urlx.UrlxError:
            return raw
        return str(urlx.canonicalize(u, self._sort_query, self._strip_www))

    def resolve_page(self, raw: str) -> SplitResult | None:
        try:
            u = urlx.Url.parse(raw)
        except urlx.UrlxError:
            return None
        if not urlx.in_scope(self._seed, u, self._scope):
            return None
        if not urlx.likely_page(u):
            return None
        return urlsplit(str(u))


async def seed_sitemaps(c: Inner) -> None:
    """Discover pages from robots-declared and well-known sitemaps
    (``cloner.rs:4732``).

    Seeds keep depth 1: a sitemap URL was not linked from the seed page, so it
    must not be treated as a depth-0 seed.
    """
    from grab import http as grab_http, sitemap

    sitemap_urls = list(c.robots.sitemaps)

    # Use proven probe+collect to discover all sitemap seeds and walk them
    # recursively. This handles the common WordPress sitemap index pattern and
    # falls back to probing well-known paths. When http_only is set, probe
    # sitemaps over plain HTTP.
    seed_for_sitemap = c.seed
    if c.cfg.http_only and c.seed.scheme == "https":
        try:
            seed_for_sitemap = urlx.Url.parse(str(c.seed).replace("https://", "http://", 1))
        except urlx.UrlxError:
            seed_for_sitemap = c.seed
    timeout_seconds = c.cfg.timeout.total_seconds()
    sitemap_started = time.monotonic()
    try:
        async with runtime.timeout(timeout_seconds * 3), grab_http.HttpClient(timeout_seconds) as client:
            discovered = await sitemap.seed_from_sitemaps(
                grab_http.HttpFetcher(client, c.cfg.user_agent),
                urlsplit(str(seed_for_sitemap)),
                sitemap_urls,
                timeout_seconds,
                _UrlxSitemapPolicy(c.seed, c.cfg),
                c.cfg.strip_www,
            )
    except TimeoutError:
        _log.info(
            "sitemap: timed out after %.3fs before URLs were collected",
            time.monotonic() - sitemap_started,
        )
        _log.info("sitemap: 0 URLs collected")
        _log.warning("sitemap discovery timed out before URLs were collected")
        return

    _log.info("sitemap: discovery finished in %.3fs", time.monotonic() - sitemap_started)
    count = len(discovered)
    if count == 0:
        _log.warning(
            "sitemap discovery returned no crawlable URLs; crawl completion cannot "
            "establish sitemap coverage"
        )
        return

    total_enqueued = 0
    # 256 per bulk offer, as in the Rust.
    for start in range(0, count, 256):
        chunk = discovered[start : start + 256]
        offers: list[PageOffer] = []
        for entry in chunk:
            try:
                u = urlx.Url.parse(entry.url.geturl())
            except urlx.UrlxError:
                continue
            u = urlx.canonicalize(u, c.cfg.sort_query, c.cfg.strip_www)
            # Dead in the Rust too (`cloner.rs:4794` wrote `max_depth > 0 && 1 >
            # max_depth`), and kept because the port reproduces the oracle. An
            # int is never both positive and below one, so a sitemap seed is
            # bounded only by `max_depth` at the page worker, where every other
            # discovery source is bounded.
            if c.cfg.max_depth > 0 and c.cfg.max_depth < 1:
                continue
            if urlx.disallowed_page(u) or urlx.substack_archive_page(u) or not urlx.likely_page(u):
                continue
            if not page_in_scope(c, u):
                c.seen.record_discovery(
                    "page", urlx.key(u), str(u), 1, "sitemap", "", False, "out-of-scope"
                )
                continue
            offers.append(
                PageOffer(
                    key=urlx.key(u),
                    url=str(u),
                    depth=1,
                    referer="",
                    discovery_source="sitemap",
                )
            )
        if c.cfg.max_pages > 0:
            offers = offers[: max(c.cfg.max_pages - c.enqueued, 0)]
        try:
            accepted = c.seen.offer_pages_bulk(offers)
        except Exception as error:
            _log.warning("sitemap: bulk enqueue failed: %s", error)
            return
        total_enqueued += len(accepted)
        c.enqueued += len(accepted)
        for index in accepted:
            entry = offers[index]
            c.wg.add(1)
            queued = await c.page_queue.push_back_wait(
                PageItem(u=urlx.Url.parse(entry.url), depth=entry.depth)
            )
            if not queued:
                c.wg.done()
                break
        if c.cfg.max_pages > 0 and c.enqueued >= c.cfg.max_pages:
            break

    total_skipped = count - total_enqueued
    if total_skipped > 0:
        _log.info(
            "sitemap: %d URLs collected, %d already done, %d enqueued",
            count,
            total_skipped,
            total_enqueued,
        )
    else:
        _log.info("sitemap: %d URLs collected, all enqueued", count)

    by_sitemap: dict[str, int] = {}
    for entry in discovered:
        by_sitemap[entry.sitemap] = by_sitemap.get(entry.sitemap, 0) + 1
    for url, n in by_sitemap.items():
        _log.info("sitemap %s collected %d URLs", url, n)


# ---------------------------------------------------------------------------
# File I/O (cloner.rs:4863-4958)
# ---------------------------------------------------------------------------


class PagePublicationError(Exception):
    """A page could not be atomically published beneath its mirror root."""

    def __init__(self, path: Path, operation: str, cause: OSError | ValueError) -> None:
        self.path = path
        self.operation = operation
        self.cause = cause
        super().__init__(f"{operation} {path}: {cause}")


def write_page(
    out_root: Path,
    rel_slash: str,
    data: bytes,
    hash_: str,
    seen_content: dict[str, Path],
) -> bool:
    """Write one page, hard-linking to an already-written copy when the content
    hash matches (``cloner.rs:4865``).

    Returns whether the page was deduplicated. A link failure falls back to an
    atomic byte write, so hard-link support is optional.
    """
    existing = seen_content.get(hash_)
    if (
        existing is not None
        and str(existing) != rel_slash
        and link_file(out_root, str(existing), rel_slash) is None
    ):
        return True
    _write_page_atomically(out_root, rel_slash, data)
    seen_content[hash_] = Path(rel_slash)
    return False


def _write_page_atomically(out_root: Path, rel_slash: str, data: bytes) -> None:
    """Stage, sync and replace one page without following a destination link."""
    full = out_root / rel_slash.replace("/", os.sep)
    try:
        mirror.atomic_write(out_root, rel_slash, data)
    except mirror.MirrorPublicationError as error:
        raise PagePublicationError(full, error.operation, error.cause) from error
    except ValueError as cause:
        raise PagePublicationError(full, "path check", cause) from cause
    except OSError as cause:
        raise PagePublicationError(full, "publish", cause) from cause


def _open_mirror_parent(out_root: Path, rel_slash: str, *, create: bool) -> tuple[int, str]:
    """Open a page parent beneath the root without traversing child symlinks."""
    return mirror._open_parent(out_root, rel_slash, create=create)


def sha256_hex(data: bytes) -> str:
    """``cloner.rs:4891``."""
    return hashlib.sha256(data).hexdigest()


def hash_link_set(links: Iterable[str]) -> str:
    """The link-set fingerprint stored with each page (``cloner.rs:4897``):
    sorted, deduplicated, newline-joined, hashed."""
    unique = sorted(set(links))
    return sha256_hex("\n".join(unique).encode())


def hash_file(path: Path) -> str | None:
    """``cloner.rs:4907``: ``None`` where the Rust returns ``Err``."""
    try:
        with path.open("rb") as handle:
            digest = hashlib.sha256()
            while chunk := handle.read(64 * 1024):
                digest.update(chunk)
    except OSError:
        return None
    return digest.hexdigest()


def write_file(out_root: Path, rel_slash: str, data: bytes) -> str | None:
    """Atomically write one file beneath the mirror root, returning an error."""
    try:
        mirror.atomic_write(out_root, rel_slash, data)
    except ValueError as error:
        return str(error)
    except OSError as error:
        return f"write: {error}"
    return None


def link_file(out_root: Path, canon_slash: str, target_slash: str) -> str | None:
    """Publish a hard link atomically, returning the error for byte-write fallback."""
    source_fd: int | None = None
    target_fd: int | None = None
    staged_name: str | None = None
    try:
        source_fd, source_name = _open_mirror_parent(out_root, canon_slash, create=False)
        target_fd, target_name = _open_mirror_parent(out_root, target_slash, create=True)
        source_mode = os.stat(source_name, dir_fd=source_fd, follow_symlinks=False).st_mode
        if not stat.S_ISREG(source_mode):
            raise OSError("hard link source is not a regular file")
        staged_name = f".{target_name}.{secrets.token_hex(8)}.link"
        os.link(
            source_name,
            staged_name,
            src_dir_fd=source_fd,
            dst_dir_fd=target_fd,
            follow_symlinks=False,
        )
        os.replace(staged_name, target_name, src_dir_fd=target_fd, dst_dir_fd=target_fd)
        staged_name = None
        os.fsync(target_fd)
    except OSError as error:
        return f"hard link: {error}"
    except ValueError:
        return "refusing to link outside mirror root"
    finally:
        if staged_name is not None and target_fd is not None:
            try:
                os.unlink(staged_name, dir_fd=target_fd)
            except OSError:
                pass
        if source_fd is not None:
            os.close(source_fd)
        if target_fd is not None:
            os.close(target_fd)
    return None


def format_size(n: int) -> str:
    """``cloner.rs:4950``: bytes below 1 KiB, else one decimal of KB or MB."""
    if n < 1024:
        return f"{n} B"
    if n < 1_048_576:
        return f"{n / 1024.0:.1f} KB"
    return f"{n / 1_048_576.0:.1f} MB"


def save_state(c: Inner, state_path: Path) -> None:
    """``cloner.rs:4652``. Raises on failure; every caller logs and continues,
    which is the Rust's ``if let Err(e) = save_state(...)``."""
    c.seen.save(state_path)
