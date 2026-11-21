"""Process-level orchestration for one or more independent website crawls.

Port of ``src/coordinator.rs``. A :class:`~grab.cloner.Cloner` remains
deliberately site-local: it owns one output tree, one scheduler/state database,
and one set of workers. This module is the small boundary that shares the one
Chromium pool without merging that state.

The order of operations here is load-bearing, not incidental:

1. preflight validates every site *before* Chromium starts or ``--force`` can
   remove anything, so a later invalid site cannot partially delete an earlier
   one;
2. ``GRAB_THREADS`` is exported before the pool or any site task exists, because
   the runtime reads it lazily on first use;
3. the shutdown signal handlers (SIGINT and SIGTERM) are installed before
   site tasks start, so a registration conflict is an actionable startup
   error rather than a detached-task failure;
4. the runtime-budget watchdog is armed only after every site is dispatched;
5. teardown order is telemetry → pool → logs, and no cloner owns that
   transition: a fast site must not close the browser while a slow site still
   holds the shared pool.
"""

from __future__ import annotations

import asyncio
import logging
import os
import shutil
import signal
import sys
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Protocol

from grab import logging as grab_logging
from grab.admission import BrowserAdmission, RuntimeBudget
from grab.auth import BrowserCookieSource
from grab.chromium_telemetry import ChromiumTelemetry, TelemetryDestination
from grab.config import TAB_START_JITTER, Config, resolve_browser_cache_root
from grab.control import ControlError, ControlReader, InteractionGate
from grab.events import EventWriter, Outcome
from grab.runtime import install_shutdown_with
from grab.stats import RunResult

if TYPE_CHECKING:
    from grab.cli import BrowserFlags
    from grab.urlx import Url

__all__ = [
    "AggregateConcurrency",
    "BatchPlan",
    "CoordinatorError",
    "SitePlan",
    "is_helium_binary",
    "run",
]

_log = logging.getLogger("grab.coordinator")

# Python integers are unbounded, but the Rust coordinator counts in `usize` and
# `i64` and reports overflow rather than wrapping. Reproduce that boundary so a
# nonsensical option value fails the same way on both implementations.
_USIZE_MAX = 2**64 - 1
_I64_MAX = 2**63 - 1


class CoordinatorError(Exception):
    """A batch-level failure; the message is user-facing and mirrors Rust's."""


def is_helium_binary(binary: Path | None) -> bool:
    """Recognize the standard Helium app executable for native extensions.

    Helium ships browser-owned extensions, notably uBlock Origin. The
    executable check is intentionally narrow: Chromium keeps grab's existing
    clean-profile extension policy unless the operator explicitly opts into
    ``--preserve-native-extensions`` or selects the standard Helium app path.
    """
    if binary is None:
        return False
    return binary.name.casefold() == "helium" or any(
        part.casefold() == "helium.app" for part in binary.parts
    )


def preserve_native_extensions(flags: BrowserFlags) -> bool:
    """Resolve whether the selected browser owns the extension policy."""
    return flags.ublock and (
        flags.preserve_native_extensions or is_helium_binary(flags.binary)
    )


@dataclass(slots=True)
class SitePlan:
    """One preflighted site in input order."""

    input_index: int
    seed: Url
    display_label: str
    out_root: Path
    cfg: Config


@dataclass(frozen=True, slots=True)
class AggregateConcurrency:
    """Checked process totals. Per-site configuration remains unchanged."""

    page_workers: int
    asset_workers: int
    browser_pages: int


@dataclass(slots=True)
class BatchPlan:
    """Immutable execution plan built before Chromium starts or ``--force`` can
    remove any site directory."""

    sites: list[SitePlan]
    totals: AggregateConcurrency

    @classmethod
    def build(cls, seeds: Sequence[Url], cfg: Config) -> BatchPlan:
        if not seeds:
            raise CoordinatorError("at least one WEBSITE is required (try 'grab --help')")

        count = len(seeds)
        totals = AggregateConcurrency(
            page_workers=_checked_total(count, cfg.workers, "page workers"),
            asset_workers=_checked_total(count, cfg.asset_workers, "asset workers"),
            browser_pages=_checked_total(count, cfg.browser_pages, "browser pages"),
        )

        out_to_input: dict[Path, tuple[int, str]] = {}
        sites: list[SitePlan] = []
        for input_index, seed in enumerate(seeds):
            host = seed.host or "unknown"
            out_root = cfg.host_dir(host)
            if out_root in out_to_input:
                other_index, other_seed = out_to_input[out_root]
                raise CoordinatorError(
                    f"website arguments {other_index + 1} ({other_seed}) and "
                    f"{input_index + 1} ({seed}) map to the same output directory {out_root}"
                )
            out_to_input[out_root] = (input_index, str(seed))
            sites.append(
                SitePlan(
                    input_index=input_index,
                    seed=seed,
                    display_label=host,
                    out_root=out_root,
                    cfg=cfg,
                )
            )
        return cls(sites=sites, totals=totals)

    def preflight(self) -> None:
        """Validate every update target together, so no valid site starts while
        a later site is rejected. Runs before browser startup and force
        deletion."""
        missing = [
            f"{site.seed} ({state})"
            for site in self.sites
            if site.cfg.update
            for state in [site.out_root / "_grab" / "state.db"]
            if not state.is_file()
        ]
        if missing:
            joined = "\n  ".join(missing)
            raise CoordinatorError(
                f"--update requires an existing state database for every website:\n  {joined}"
            )
        self._prepare_output_root()
        self._remove_forced_roots()

    def _prepare_output_root(self) -> None:
        root = self.sites[0].cfg.out_dir
        if root.exists():
            if not root.is_dir():
                raise CoordinatorError(f"output root {root} exists but is not a directory")
        else:
            try:
                root.mkdir(parents=True, exist_ok=True)
            except OSError as error:
                raise CoordinatorError(f"could not create output root {root}: {error}") from error

    def _remove_forced_roots(self) -> None:
        for site in self.sites:
            if not site.cfg.force:
                continue
            try:
                shutil.rmtree(site.out_root)
            except FileNotFoundError:
                continue
            except OSError as error:
                raise CoordinatorError(
                    f"could not remove forced output for {site.seed} at {site.out_root}: {error}"
                ) from error


def _checked_total(sites: int, per_site: int, name: str) -> int:
    total = sites * per_site
    if total > _USIZE_MAX:
        # The message is asserted against the Rust coordinator's, which spells
        # this with a real multiplication sign rather than an ASCII "x".
        raise CoordinatorError(
            f"aggregate {name} overflow: {sites} websites × {per_site} per website does not fit usize"  # noqa: RUF001
        )
    return total


def _checked_add(total: int, value: int, label: str) -> int:
    total += value
    if total > _I64_MAX:
        raise CoordinatorError(f"aggregate {label} overflow")
    return total


async def _await_cleanup(task: asyncio.Task[None]) -> list[asyncio.CancelledError]:
    """Join shielded teardown even when the coordinator is cancelled again."""
    cancellations: list[asyncio.CancelledError] = []
    while not task.done():
        try:
            await asyncio.shield(task)
        except asyncio.CancelledError as error:
            if task.cancelled():
                raise
            cancellations.append(error)
    task.result()
    return cancellations


class _Cloner(Protocol):
    """The subset of the crawl engine the coordinator drives.

    Isolated here so that if the engine's constructor is renamed, exactly one
    place needs to change.
    """

    @classmethod
    def with_runtime_budget_and_admission(
        cls,
        seed: Url,
        cfg: Config,
        pool: object,
        runtime_budget: RuntimeBudget,
        browser_admission: BrowserAdmission,
        site_index: int,
        auth_cookies: BrowserCookieSource | None = None,
        events: EventWriter | None = None,
        interaction: InteractionGate | None = None,
        attached: bool = False,
    ) -> _Cloner: ...

    async def run(self) -> RunResult: ...


def _make_cloner(
    seed: Url,
    cfg: Config,
    pool: object,
    budget: RuntimeBudget,
    admission: BrowserAdmission,
    site_index: int,
    auth_cookies: BrowserCookieSource | None = None,
    events: EventWriter | None = None,
    interaction: InteractionGate | None = None,
    attached: bool = False,
) -> _Cloner:
    from grab.cloner import Cloner

    return Cloner.with_runtime_budget_and_admission(
        seed,
        cfg,
        pool,
        budget,
        admission,
        site_index,
        auth_cookies,
        events,
        interaction,
        attached,
    )


async def _dispatch_control(
    reader: ControlReader, budget: RuntimeBudget, gates: Sequence[InteractionGate | None]
) -> None:
    """Apply operator commands while the crawl runs.

    ``resume`` releases every paused site so one command covers a multi-site
    invocation; ``cancel`` stops new page scheduling through the shared budget.
    """
    while True:
        command = await reader.next_command()
        match command:
            case "resume":
                resumed = False
                for gate in gates:
                    if gate is not None and gate.resume():
                        resumed = True
                if not resumed:
                    _log.info("control: resume ignored; no crawl is paused")
            case "cancel":
                _log.info("control: cancel requested")
                budget.operator_cancel()
            case _:
                _log.warning("control: unknown command %r; ignoring", command)


@dataclass(slots=True)
class _SiteCompletion:
    input_index: int
    label: str
    log_path: Path
    result: RunResult | None
    error: str | None


async def run(plan: BatchPlan, flags: BrowserFlags, quiet: bool) -> None:
    """Start one shared browser and every preflighted site task.

    This is the only crawl path, including the one-site case, so lifecycle
    semantics cannot diverge between single and multi-site invocations. Raises
    :class:`CoordinatorError` on failure; ``SystemExit(130)`` after an
    interrupt, matching the Rust ``std::process::exit(130)``.
    """
    import shadowdriver

    use_bctl = flags.control_url is None and flags.binary is None and not os.environ.get("SHADOWDRIVER_CHROMIUM_BINARY")
    if use_bctl:
        unsupported = []
        if os.environ.get("SHADOWDRIVER_RENDERER_PROCESS_LIMIT"):
            unsupported.append("SHADOWDRIVER_RENDERER_PROCESS_LIMIT")
        if flags.interactive:
            unsupported.append("--interactive")
        if flags.extensions:
            unsupported.append("--extension")
        if flags.profile_root is not None:
            unsupported.append("--profile-root")
        if flags.preserve_native_extensions:
            unsupported.append("--preserve-native-extensions")
        if not flags.ublock:
            unsupported.append("--no-ublock")
        if plan.sites[0].cfg.http_only:
            unsupported.append("--http-only")
        if unsupported:
            raise CoordinatorError(
                f"bctl cannot use {', '.join(unsupported)}; set SHADOWDRIVER_CHROMIUM_BINARY or --binary to use native Chromium"
            )
    if flags.interactive and not sys.stdin.isatty():
        raise CoordinatorError("--interactive requires a terminal on standard input")
    common_cfg = plan.sites[0].cfg
    events: EventWriter | None = None
    if flags.events is not None:
        try:
            events = EventWriter.open(flags.events)
        except OSError as error:
            raise CoordinatorError(
                f"could not open events file {flags.events}: {error}"
            ) from error

    finished = False

    def _finish(outcome: Outcome, detail: str) -> None:
        nonlocal finished
        if events is None or finished:
            return
        finished = True
        try:
            events.finished(outcome, detail)
        except OSError as error:
            _log.warning("could not write final event: %s", error)
        finally:
            try:
                events.close()
            except OSError as error:
                _log.warning("could not close events file: %s", error)

    if events is not None:
        try:
            events.started([str(site.seed) for site in plan.sites], common_cfg.out_dir)
        except OSError as error:
            raise CoordinatorError(
                f"could not write events file {flags.events}: {error}"
            ) from error

    try:
        plan.preflight()
    except BaseException as error:
        _finish("failed", str(error))
        raise
    grab_logging.init_process(common_cfg, quiet)

    _log.info(
        "batch crawl concurrency: websites=%d page_workers_per_website=%d "
        "page_workers_total=%d asset_workers_per_website=%d asset_workers_total=%d "
        "browser_pages_per_website=%d browser_pages_total=%d",
        len(plan.sites),
        common_cfg.workers,
        plan.totals.page_workers,
        common_cfg.asset_workers,
        plan.totals.asset_workers,
        common_cfg.browser_pages,
        plan.totals.browser_pages,
    )
    print(
        f"Crawling {len(plan.sites)} website(s): {common_cfg.workers} page workers/site "
        f"({plan.totals.page_workers} total), {common_cfg.asset_workers} asset workers/site "
        f"({plan.totals.asset_workers} total), {common_cfg.browser_pages} browser pages/site "
        f"({plan.totals.browser_pages} total)",
        file=sys.stderr,
    )

    # The executor must be sized before either the pool or any site task is
    # created. A user-provided value remains an intentional operator override.
    if "GRAB_THREADS" not in os.environ:
        os.environ["GRAB_THREADS"] = str(plan.totals.page_workers)

    cache_dir = resolve_browser_cache_root(os.environ.get("HOME"), os.getcwd())
    profile_root = flags.profile_root or cache_dir / "profile-chromium"
    keep_browser_extensions = preserve_native_extensions(flags)

    chromium_startup = None
    if flags.control_url is None and not use_bctl:
        extensions = [str(path) for path in flags.extensions]
        chromium_startup = await shadowdriver.chromium_startup_environment(
            profile_root=str(profile_root),
            binary=str(flags.binary) if flags.binary else None,
            headless=common_cfg.headless,
            http_only=common_cfg.http_only,
            ublock=flags.ublock and not keep_browser_extensions,
            keep_browser_extensions=keep_browser_extensions,
            extensions=extensions,
        )

    backend_binary = (
        chromium_startup.binary
        if chromium_startup is not None
        else ("" if use_bctl else (flags.binary or await shadowdriver.default_chromium_binary()))
    )
    backend_profile = (
        chromium_startup.profile_dir
        if chromium_startup is not None
        else ("" if use_bctl else profile_root)
    )
    backend_extensions = (
        [str(path) for path in chromium_startup.extensions]
        if chromium_startup is not None
        else []
    )

    browser_opts = shadowdriver.BrowserOptions(
        common=shadowdriver.BrowserCommonOptions(
            headless=common_cfg.headless,
            workers=plan.totals.browser_pages,
            settle=common_cfg.settle.total_seconds(),
            render_timeout=common_cfg.render_timeout.total_seconds(),
            scroll=common_cfg.scroll,
            locale=common_cfg.browser_locale,
            timezone_id=common_cfg.browser_timezone,
            load_deferred_before_frames=True,
            document_start_hooks=[],
            pre_capture_hooks=[],
            http_only=common_cfg.http_only,
            collect_assets=not common_cfg.no_cdp_assets,
            body_concurrency_per_tab=1,
            ignored_target_url_prefixes=list(common_cfg.ignored_target_url_prefixes),
            tab_jitter=TAB_START_JITTER.total_seconds(),
            visual_stability=shadowdriver.VisualStabilityMode.LAYOUT_ONLY,
            visual_stability_tolerance_bytes=0,
        ),
        backend=shadowdriver.ChromiumBackendOptions(
            binary=str(backend_binary),
            profile_dir=str(backend_profile),
            control_url=flags.control_url,
            fresh_browser=True,
            extensions=backend_extensions,
            stealth=flags.stealth,
            debug_trace_dir=str(flags.debug_trace_dir) if flags.debug_trace_dir else None,
            user_agent=common_cfg.user_agent,
            startup_environment=chromium_startup,
            backend="bctl" if use_bctl else "native",
        ),
    )

    try:
        pool = await shadowdriver.Pool.create(browser_opts)
    except Exception as error:
        _finish("failed", f"failed to start browser: {error}")
        raise CoordinatorError(f"failed to start browser: {error}") from error

    runtime_budget = RuntimeBudget()
    interrupted = asyncio.Event()
    received_signum: int | None = None

    # Interaction pauses need the browser grab attached to, a command channel
    # to receive `resume`, and an event file to announce the pause.
    interaction_enabled = (
        events is not None and flags.control_url is not None and flags.control is not None
    )
    gates: list[InteractionGate | None] = [
        InteractionGate(events) if interaction_enabled and events is not None else None
        for _ in plan.sites
    ]

    control: ControlReader | None = None
    control_task: asyncio.Task[None] | None = None
    if flags.control is not None:
        try:
            control = ControlReader(flags.control)
            control.start()
        except (OSError, ControlError) as error:
            _finish("failed", f"could not open control channel {flags.control}: {error}")
            raise CoordinatorError(
                f"could not open control channel {flags.control}: {error}"
            ) from error
        control_task = asyncio.create_task(
            _dispatch_control(control, runtime_budget, gates), name="control"
        )

    def _on_interrupt(signum: int) -> None:
        nonlocal received_signum
        # Publish cancellation before closing Chromium so every Cloner can
        # finish capture attempts and persist resumable state. The shared
        # process still stops promptly enough to break live navigations.
        # First signal wins: a SIGTERM during Ctrl-C shutdown changes neither
        # the bookkeeping nor the reported status.
        if received_signum is None:
            received_signum = signum
        interrupted.set()
        runtime_budget.interrupt()
        pool.force_terminate()

    mux: grab_logging.LogMultiplexer | None = None
    telemetry: ChromiumTelemetry | None = None

    async def _unwind_startup() -> None:
        if control_task is not None:
            control_task.cancel()
            await asyncio.gather(control_task, return_exceptions=True)
        if control is not None:
            control.stop()
        if telemetry is not None:
            try:
                await telemetry.shutdown()
            except BaseException as error:
                _log.error("coordinator startup cleanup failed owner=telemetry: %s", error)
        try:
            await pool.terminate()
        except BaseException as error:
            _log.error("coordinator startup cleanup failed owner=browser pool: %s", error)
        if mux is not None:
            try:
                await mux.shutdown()
            except BaseException as error:
                _log.error("coordinator startup cleanup failed owner=log multiplexer: %s", error)

    auth_cookie_source: BrowserCookieSource | None = None
    try:
        if common_cfg.cookies is not None:
            try:
                await pool.set_cookies_file(str(common_cfg.cookies))
            except Exception as error:
                raise CoordinatorError(
                    f"failed to install cookies from {common_cfg.cookies}: {error}"
                ) from error

        if flags.interactive:
            # Keep the same browser process and default context for the crawl.
            # Browser tab state (including clearance) remains live throughout.
            for site in plan.sites:
                try:
                    await pool.open_interactive_tab(str(site.seed))
                except Exception as error:
                    raise CoordinatorError(
                        f"failed to open interactive tab for {site.display_label}: {error}"
                    ) from error
                print(
                    f"[{site.display_label}] Log in or complete any browser challenge, "
                    "then press Enter here to start crawling.",
                    file=sys.stderr,
                    flush=True,
                )
                if not await asyncio.to_thread(sys.stdin.readline):
                    raise CoordinatorError("interactive authentication cancelled (stdin closed)")

        if flags.interactive or common_cfg.cookies is not None:
            auth_cookie_source = BrowserCookieSource(pool)

        # No site dispatch exists before browser/cookie startup succeeds, so
        # the multiplexer owns only registered site logs during setup.
        mux = grab_logging.LogMultiplexer()
        for site in plan.sites:
            try:
                await mux.register_site(site.out_root / "_grab" / "grab.log")
            except Exception as error:
                raise CoordinatorError(str(error)) from error

        # Chromium telemetry belongs to the shared browser process. It is the
        # only component that samples or writes Chromium resource evidence.
        telemetry = ChromiumTelemetry.start(
            pool,
            [
                TelemetryDestination(
                    site_index=site.input_index,
                    state_path=site.out_root / "_grab" / "state.db",
                )
                for site in plan.sites
                if site.cfg.persist
            ],
        )

        # The handlers are process-global; install them before site tasks start
        # so a registration conflict is an actionable startup error.
        try:
            shutdown_future = install_shutdown_with(_on_interrupt)
        except Exception as error:
            raise CoordinatorError("failed to install shutdown signal handlers") from error
    except BaseException as error:
        _finish("failed", str(error))
        cleanup_task = asyncio.create_task(_unwind_startup(), name="coordinator-startup-shutdown")
        await _await_cleanup(cleanup_task)
        raise

    assert mux is not None
    assert telemetry is not None

    completions: asyncio.Queue[_SiteCompletion] = asyncio.Queue()
    browser_admission = BrowserAdmission(plan.totals.browser_pages)
    tasks: list[asyncio.Task[None]] = []
    budget_task: asyncio.Task[None] | None = None
    results: list[tuple[int, str, RunResult]] = []
    task_failures: list[str] = []

    def _record_cleanup_failure(owner: str, error: BaseException) -> None:
        task_failures.append(f"{owner}: {error}")
        _log.error("coordinator cleanup failed owner=%s: %s", owner, error)

    async def _shutdown_owned_resources() -> None:
        if not shutdown_future.done():
            shutdown_future.cancel()

        for task in tasks:
            task.cancel()
        outcomes = await asyncio.gather(*tasks, return_exceptions=True)
        for outcome in outcomes:
            if isinstance(outcome, BaseException) and not isinstance(outcome, asyncio.CancelledError):
                _record_cleanup_failure("site task", outcome)

        if budget_task is not None:
            budget_task.cancel()
            await asyncio.gather(budget_task, return_exceptions=True)

        if control_task is not None:
            control_task.cancel()
            await asyncio.gather(control_task, return_exceptions=True)
        if control is not None:
            control.stop()

        # Stop all site writers after their workers have joined. Doing this in
        # one owner keeps each registered writer's close and flush single-shot.
        for site in plan.sites:
            path = site.out_root / "_grab" / "grab.log"
            try:
                await mux.close_site(path)
            except BaseException as error:
                _record_cleanup_failure(site.display_label, error)

        try:
            await telemetry.shutdown()
        except BaseException as error:
            _record_cleanup_failure("telemetry", error)

        # The shared browser is last among crawl resources because telemetry
        # can still sample it until its owner has stopped.
        try:
            await pool.terminate()
        except BaseException as error:
            _record_cleanup_failure("browser pool", error)

        try:
            await mux.shutdown()
        except BaseException as error:
            _record_cleanup_failure("log multiplexer", error)

    try:
        for site in plan.sites:
            if not quiet:
                print(f"[{site.display_label}] Starting: {site.seed}", file=sys.stderr)
            log_path = site.out_root / "_grab" / "grab.log"
            dispatch = grab_logging.site_dispatch(site.cfg, site.display_label, log_path, mux, quiet)
            persist_stats = site.cfg.persist

            async def _crawl(
                site: SitePlan = site,
                log_path: Path = log_path,
                persist_stats: bool = persist_stats,
            ) -> None:
                # The Rust emits the site as a structured tracing field; the port
                # renders it inline so the line stays byte-comparable.
                _log.info("site crawl started site=%s", site.display_label)
                completion = _SiteCompletion(
                    input_index=site.input_index,
                    label=site.display_label,
                    log_path=log_path,
                    result=None,
                    error=None,
                )
                try:
                    cloner = _make_cloner(
                        site.seed,
                        site.cfg,
                        pool,
                        runtime_budget,
                        browser_admission,
                        site.input_index,
                        auth_cookie_source,
                        events,
                        gates[site.input_index],
                        flags.control_url is not None,
                    )
                    completion.result = await cloner.run()
                except Exception as error:
                    completion.error = str(error)

                if persist_stats:
                    try:
                        await telemetry.complete_site(site.input_index)
                    except Exception as error:
                        completion.error = (
                            str(error)
                            if completion.error is None
                            else f"{completion.error}; telemetry: {error}"
                        )
                await completions.put(completion)

            with dispatch:
                tasks.append(asyncio.create_task(_crawl(), name=f"crawl:{site.display_label}"))

        # Armed only after Chromium/cookie startup and after every site task
        # has been dispatched. Intentionally batch-wide: per-site limits stay
        # unchanged, while a bounded experiment ends as one coherent run.
        max_runtime = common_cfg.max_runtime.total_seconds()
        if max_runtime > 0:

            async def _watch_budget() -> None:
                await asyncio.sleep(max_runtime)
                _log.warning(
                    "runtime budget expired (%s seconds); stopping batch cooperatively", max_runtime
                )
                runtime_budget.cancel()
                # A live navigation may not yield to its site task promptly,
                # so stop the shared process after publishing cancellation.
                pool.force_terminate()

            budget_task = asyncio.create_task(_watch_budget(), name="runtime-budget")

        for _ in range(len(plan.sites)):
            completion = await completions.get()
            if completion.result is not None:
                results.append((completion.input_index, completion.label, completion.result))
            elif completion.error is not None:
                task_failures.append(f"{completion.label}: {completion.error}")
    except BaseException as error:
        _finish("failed", str(error))
        cleanup_task = asyncio.create_task(
            _shutdown_owned_resources(), name="coordinator-shutdown"
        )
        await _await_cleanup(cleanup_task)
        raise
    else:
        cleanup_task = asyncio.create_task(
            _shutdown_owned_resources(), name="coordinator-shutdown"
        )
        cleanup_cancellations = await _await_cleanup(cleanup_task)
        if cleanup_cancellations:
            raise cleanup_cancellations[0]

    results.sort(key=lambda entry: entry[0])
    aggregate_error: CoordinatorError | None = None
    try:
        aggregate = _print_results(results)
    except CoordinatorError as error:
        aggregate = None
        aggregate_error = error

    if interrupted.is_set():
        _finish("interrupted", f"signal {received_signum}")
    elif runtime_budget.termination_reason == "cancelled":
        _finish("cancelled", "cancel requested on the control channel")
    elif aggregate_error is not None:
        _finish("failed", str(aggregate_error))
    elif task_failures:
        _finish("failed", "; ".join(task_failures))
    else:
        _finish("succeeded", "crawl completed")

    if aggregate is None:
        assert aggregate_error is not None
        print(
            f"Batch: {len(plan.sites)} requested, {len(results)} successful, "
            f"{len(task_failures)} infrastructure-failed; aggregate totals unavailable: "
            f"{aggregate_error}",
            file=sys.stderr,
        )
        raise aggregate_error

    print(
        f"Batch: {len(plan.sites)} requested, {len(results)} successful, "
        f"{len(task_failures)} infrastructure-failed, {aggregate.pages} pages, "
        f"{aggregate.assets} assets, {aggregate.asset_skipped} skipped, "
        f"{aggregate.page_errors} page errors, {aggregate.asset_errors} asset errors, "
        f"{aggregate.integrity_clean} clean integrity report(s), "
        f"{aggregate.integrity_incomplete} incomplete",
        file=sys.stderr,
    )

    if interrupted.is_set():
        if received_signum == signal.SIGTERM:
            print("Batch terminated by SIGTERM after durable shutdown", file=sys.stderr)
            raise SystemExit(143)
        print("Batch interrupted by Ctrl-C after durable shutdown", file=sys.stderr)
        raise SystemExit(130)

    if task_failures:
        joined = "\n  ".join(task_failures)
        raise CoordinatorError(f"site task failures:\n  {joined}")


@dataclass(slots=True)
class _AggregateResult:
    pages: int = 0
    assets: int = 0
    asset_skipped: int = 0
    page_errors: int = 0
    asset_errors: int = 0
    integrity_clean: int = 0
    integrity_incomplete: int = 0


def _print_results(results: Sequence[tuple[int, str, RunResult]]) -> _AggregateResult:
    aggregate = _AggregateResult()
    for _, label, result in results:
        _print_site_result(label, result)
        progress = result.progress
        aggregate.pages = _checked_add(aggregate.pages, progress.pages, "pages")
        aggregate.assets = _checked_add(aggregate.assets, progress.assets, "assets")
        aggregate.asset_skipped = _checked_add(
            aggregate.asset_skipped, progress.asset_skipped, "skipped assets"
        )
        aggregate.page_errors = _checked_add(aggregate.page_errors, progress.page_errors, "page errors")
        aggregate.asset_errors = _checked_add(
            aggregate.asset_errors, progress.asset_errors, "asset errors"
        )
        if result.finalization is not None and result.finalization.integrity_clean:
            aggregate.integrity_clean += 1
        else:
            aggregate.integrity_incomplete += 1
    return aggregate


def _print_site_result(label: str, result: RunResult) -> None:
    progress = result.progress
    print(
        f"[{label}] Done: {progress.pages} pages ({progress.page_paths} paths, "
        f"{progress.pages_linked} linked), {progress.assets} assets, "
        f"{progress.asset_skipped} skipped, {progress.page_errors} page errors, "
        f"{progress.asset_errors} asset errors",
        file=sys.stderr,
    )

    finalization = result.finalization
    if finalization is not None:
        print(
            f"[{label}] Images: {finalization.images_converted} converted, "
            f"{finalization.images_kept_original} kept, {finalization.images_skipped} skipped, "
            f"{finalization.bytes_before} → {finalization.bytes_after} bytes "
            f"({finalization.percent_saved():.1f}% saved)",
            file=sys.stderr,
        )
        if finalization.integrity_clean:
            print(
                f"[{label}] Integrity: clean — 0 broken local refs, "
                f"0 remote resource dependencies",
                file=sys.stderr,
            )
        else:
            print(
                f"[{label}] Integrity: incomplete — {finalization.broken_local_references} "
                f"broken local refs, {finalization.remote_resource_dependencies} "
                f"remote resource dependencies",
                file=sys.stderr,
            )
            if finalization.report_path:
                print(f"[{label}] Integrity report: {finalization.report_path}", file=sys.stderr)

    required_resources = result.required_resources
    if required_resources is not None:
        print(f"[{label}] Required resources: {required_resources.describe()}", file=sys.stderr)
        for url in required_resources.missing_samples:
            print(f"[{label}]   missing: {url}", file=sys.stderr)

    if result.failures:
        print(f"[{label}] Failures:", file=sys.stderr)
        for failure in result.failures:
            print(f"  {failure.kind}: {failure.url} — {failure.reason}", file=sys.stderr)
