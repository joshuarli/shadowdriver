"""Concurrency admission primitives for the crawl engine.

Port of the admission machinery inside ``src/cloner.rs``: ``RuntimeBudget``,
``WaitGroup``, ``WorkQueue``, ``PageOriginBackoff``, ``BrowserAdmission``, and
``BrowserCircuit``. They live in their own module rather than inside
``cloner.py`` because they are pure, deterministic policy that can be tested
without Chromium — which is exactly what the origin rate-limit behaviour needs.

Two porting notes that apply throughout:

* The Rust versions use atomics and a ``Mutex`` because their workers run on a
  multi-threaded executor. Every mutation here happens on one event loop, so
  plain attributes are equivalent; the *logic* (first-writer-wins, saturating
  arithmetic, ordering of state changes) is preserved exactly.
* The recurring ``race(notified, sleep(25ms))`` is not an accident. A notify is
  edge-triggered, so a waiter that registers after the event misses it, and a
  browser future can be descheduled across that instant. The bounded poll
  closes the registration race and keeps a batch deadline authoritative. Do not
  "simplify" it away.
"""

from __future__ import annotations

import asyncio
import enum
import logging
from collections.abc import Awaitable, Coroutine
from typing import Any

from grab import runtime

__all__ = [
    "BROWSER_CIRCUIT_MAX_BACKOFF",
    "BROWSER_CIRCUIT_THRESHOLD",
    "INITIAL_PAGE_ORIGIN_CONCURRENCY",
    "MAX_PAGE_ORIGIN_QUIET_PERIOD",
    "BrowserAdmission",
    "BrowserAdmissionPermit",
    "BrowserCircuit",
    "PageOriginAdmission",
    "PageOriginBackoff",
    "RuntimeBudget",
    "WaitGroup",
    "WorkQueue",
]


# Emitted under the Rust target `grab::cloner`: the browser circuit lives in
# this module only because the port split the admission primitives out of
# cloner.rs, and the log line is observable output.
_log = logging.getLogger("grab.cloner")

# Bounded poll interval used wherever a notification could be missed. See the
# module docstring.
_POLL_SECONDS = 0.025


async def race[T](coros: tuple[Coroutine[Any, Any, T], ...]) -> T:
    """Await the first of ``coros`` to finish and cancel the rest.

    Cancellation-safe: if the waiter itself is cancelled while blocked, the
    inner tasks are still cancelled and drained before the cancellation
    propagates. An abandoned loser that later fails would otherwise surface
    as "Task exception was never retrieved" on a channel the site log never
    sees — a lost render failure with no evidence row.
    """
    tasks = [asyncio.ensure_future(coro) for coro in coros]
    try:
        done, pending = await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
    except BaseException:
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        raise
    for task in pending:
        task.cancel()
    if pending:
        await asyncio.gather(*pending, return_exceptions=True)
    return done.pop().result()


async def _sleep_then[T](value: T, seconds: float = _POLL_SECONDS) -> T:
    await asyncio.sleep(seconds)
    return value


class StopReason(enum.Enum):
    """Why the invocation-wide budget stopped."""

    ACTIVE = "active"
    RUNTIME_BUDGET = "runtime-budget"
    INTERRUPTED = "interrupted"
    CANCELLED = "cancelled"


class RuntimeBudget:
    """Invocation-wide cooperative stop signal owned by the coordinator.

    Deliberately independent from a site's local cancellation state: a deadline
    or operator interrupt ends every active site while preserving the one
    shared browser process and each site's own scheduler/database.
    """

    __slots__ = ("_notification", "_reason")

    def __init__(self) -> None:
        self._reason = StopReason.ACTIVE
        self._notification = runtime.Notify()

    def cancel(self) -> None:
        """A batch deadline (`--max-runtime`) expired."""
        self._stop(StopReason.RUNTIME_BUDGET)

    def interrupt(self) -> None:
        """Ctrl-C is an operator-directed resumable interruption, not a deadline."""
        self._stop(StopReason.INTERRUPTED)

    def operator_cancel(self) -> None:
        """A ``cancel`` command on the control channel stops new page scheduling."""
        self._stop(StopReason.CANCELLED)

    def _stop(self, reason: StopReason) -> None:
        # First writer wins: an interrupt after a deadline does not relabel it.
        if self._reason is StopReason.ACTIVE:
            self._reason = reason
            self._notification.notify_waiters()

    @property
    def is_cancelled(self) -> bool:
        return self._reason is not StopReason.ACTIVE

    @property
    def termination_reason(self) -> str | None:
        match self._reason:
            case StopReason.ACTIVE:
                return None
            case StopReason.RUNTIME_BUDGET:
                return "runtime-budget"
            case StopReason.INTERRUPTED:
                return "interrupted"
            case StopReason.CANCELLED:
                return "cancelled"

    async def cancelled(self) -> None:
        """Wait until the budget stops."""
        while not self.is_cancelled:
            await race(
                (
                    self._notification.wait(),
                    _sleep_then(None),
                )
            )


async def wait_for_site_cancellation(cancelled: asyncio.Event) -> None:
    """Wait for a site-local cancellation without relying on a Notify listener.

    Browser futures can be descheduled around the publication instant; the
    bounded poll keeps a batch runtime deadline authoritative for
    already-running renders.
    """
    while not cancelled.is_set():
        await asyncio.sleep(_POLL_SECONDS)


class WaitGroup:
    """Tracks in-flight work and signals when the count reaches zero."""

    __slots__ = ("_count", "_done")

    def __init__(self) -> None:
        self._count = 0
        self._done = runtime.Notify()

    def add(self, n: int) -> None:
        self._count += n

    def done(self) -> None:
        self._count -= 1
        if self._count == 0:
            self._done.notify_waiters()

    def done_n(self, count: int) -> None:
        for _ in range(count):
            self.done()

    @property
    def count(self) -> int:
        return self._count

    async def wait(self) -> None:
        """Wait for the count to reach zero.

        ``Notify`` is edge-triggered and a worker can release the last claim
        between the zero-count check and the subscription, so shutdown never
        depends on receiving that one notification.
        """
        while self._count != 0:
            await race((self._done.wait(), _sleep_then(None)))


async def wait_for_work_or_site_cancellation(wg: WaitGroup, cancelled: asyncio.Event) -> bool:
    """Return ``True`` when work drained, ``False`` when the site was cancelled.

    Normal completion requires all work claims to drain. An explicit site
    cancellation instead owns queue closure, so it must be able to break a
    stale claim left by an abandoned retry/render future.
    """
    return await race((_drains(wg), _cancels(cancelled)))


async def _drains(wg: WaitGroup) -> bool:
    await wg.wait()
    return True


async def _cancels(cancelled: asyncio.Event) -> bool:
    await wait_for_site_cancellation(cancelled)
    return False


class WorkClaim:
    """Completes a queued-work claim even while unwinding from a worker error.

    Prevents a failed worker from permanently stranding the close watcher. Use
    as a context manager so the release happens on every exit path.
    """

    __slots__ = ("_wg",)

    def __init__(self, wg: WaitGroup) -> None:
        self._wg = wg

    def __enter__(self) -> WorkClaim:
        return self

    def __exit__(self, *exc: object) -> None:
        self.release()

    def release(self) -> None:
        self._wg.done()


class WorkQueue[T]:
    """Work queue with capacity-aware async insertion and explicit cancellation.

    ``push_front`` is how ``--traversal dfs`` is expressed; ``cancel`` discards
    entries no worker has claimed and reports how many, so the caller can
    release exactly that many wait-group claims.
    Synchronous insertion bypasses capacity so workers can offer discoveries
    without waiting for another worker to drain their own queue.
    """

    __slots__ = ("_capacity", "_closed", "_items", "_notify", "_space")

    def __init__(self, capacity: int) -> None:
        self._items: list[T] = []
        self._closed = False
        self._notify = runtime.Notify()
        self._space = runtime.Notify()
        self._capacity = capacity

    def __len__(self) -> int:
        return len(self._items)

    def push_back(self, item: T) -> bool:
        if self._closed:
            return False
        self._items.append(item)
        self._notify.notify_one()
        return True

    async def push_back_wait(self, item: T) -> bool:
        """Push, waiting for space when the queue is at capacity."""
        while True:
            if self._closed:
                return False
            if len(self._items) < self._capacity:
                self._items.append(item)
                self._notify.notify_one()
                return True
            # Register only once we know we must wait: `notified` registers
            # eagerly, so an unused registration would swallow a real wakeup.
            await self._space.notified()

    def push_front(self, item: T) -> bool:
        if self._closed:
            return False
        self._items.insert(0, item)
        self._notify.notify_one()
        return True

    async def recv(self) -> T | None:
        """Pop the next item, or ``None`` once the queue is closed and drained."""
        while True:
            if self._items:
                item = self._items.pop(0)
                self._space.notify_one()
                return item
            if self._closed:
                return None
            # Registration happens here, after the checks above and with no
            # scheduling point in between.
            await self._notify.notified()

    def close(self) -> None:
        """Stop accepting work; let workers drain what is already queued."""
        self._closed = True
        self._notify.notify_waiters()

    def cancel(self) -> int:
        """Stop accepting work and discard unclaimed entries.

        Returns the number of discarded entries; the caller releases that many
        wait-group claims itself.
        """
        self._closed = True
        discarded = len(self._items)
        self._items.clear()
        self._notify.notify_waiters()
        self._space.notify_waiters()
        return discarded


# An unknown origin starts with one document. Two ordinary successes, or one
# successful recovery probe after a throttle, are enough evidence to expand
# toward the configured per-site browser-page maximum. This avoids treating a
# seed response as proof that a host can absorb a worker fan-out.
INITIAL_PAGE_ORIGIN_CONCURRENCY = 1

# A server can return `Retry-After` at the edge of a longer sliding window.
# Consecutive throttles therefore need a real quiet period, not a perpetual
# fixed-rate probe. The cap preserves resumability without letting one
# unavailable origin sleep a crawl forever.
MAX_PAGE_ORIGIN_QUIET_PERIOD = 5 * 60.0
PAGE_ORIGIN_QUIET_EXPONENT_CAP = 4


class PageOriginAdmission:
    """Evidence that one page navigation was permitted for an origin."""

    __slots__ = ("origin", "recovery_probe")

    def __init__(self, origin: str, recovery_probe: bool) -> None:
        self.origin = origin
        self.recovery_probe = recovery_probe


class PageOriginBackoff:
    """Page-render throttling scoped to one origin rather than one worker.

    One 429 pauses every page from that origin before it creates another tab,
    while unrelated sites keep using their own configured browser slots.
    """

    __slots__ = (
        "concurrency",
        "consecutive_rate_limits",
        "in_flight",
        "probe_active",
        "recovering",
        "successful_documents",
        "until",
    )

    def __init__(self, initial_concurrency: int = INITIAL_PAGE_ORIGIN_CONCURRENCY) -> None:
        self.until = 0.0
        self.in_flight = 0
        self.concurrency = initial_concurrency
        self.recovering = False
        self.consecutive_rate_limits = 0
        self.successful_documents = 0
        # After a rate-limit window expires, exactly one render may test whether
        # the origin has recovered. Without this lease, every waiting worker
        # wakes on the same timestamp and recreates the 429 burst immediately.
        self.probe_active = False

    def wait_until_or_claim_admission(self, now: float) -> float | None:
        """Claim one permitted navigation.

        Returns ``None`` when a navigation was claimed, otherwise the monotonic
        time to wait until. A rate-limited origin collapses to one cautious
        probe; ordinary successful documents grow the window back toward the
        site's configured browser-page capacity.
        """
        if self.until > now:
            return self.until
        if self.recovering:
            if not self.probe_active and self.in_flight == 0:
                self.probe_active = True
                self.in_flight += 1
                return None
            return now + _POLL_SECONDS
        if self.in_flight < self.concurrency:
            self.in_flight += 1
            return None
        # Window changes are short-lived and do not need a separate notifier:
        # this bounded poll also observes cancellation.
        return now + _POLL_SECONDS

    @staticmethod
    def adaptive_quiet_period(base: float, consecutive_rate_limits: int) -> float:
        exponent = min(max(consecutive_rate_limits - 1, 0), PAGE_ORIGIN_QUIET_EXPONENT_CAP)
        return min(base * (1 << exponent), MAX_PAGE_ORIGIN_QUIET_PERIOD)

    def finish(
        self,
        recovery_probe: bool,
        rate_limit_delay: float | None,
        render_succeeded: bool,
        maximum: int,
    ) -> float | None:
        """Release an admission slot. Returns the quiet period when throttled."""
        self.in_flight = max(self.in_flight - 1, 0)

        if rate_limit_delay is not None:
            self.consecutive_rate_limits += 1
            self.successful_documents = 0
            quiet_period = self.adaptive_quiet_period(rate_limit_delay, self.consecutive_rate_limits)
            until = asyncio.get_running_loop().time() + quiet_period
            if until > self.until:
                self.until = until
            self.concurrency = 1
            self.recovering = True
            self.probe_active = False
            return quiet_period

        if recovery_probe:
            self.probe_active = False
            # A cancelled or otherwise failed probe says nothing about whether
            # the origin recovered. Keep the one-at-a-time gate until a
            # document actually completes successfully.
            if render_succeeded:
                self.recovering = False

        if render_succeeded:
            self.consecutive_rate_limits = 0
            self.successful_documents += 1
            # A normal origin reaches useful parallelism after two stable
            # documents. A recovered origin is safe to expand immediately: its
            # successful probe was already deliberately serialized.
            if recovery_probe or self.successful_documents >= 2:
                self.concurrency = min(self.concurrency + 1, max(maximum, 1))
        return None


BROWSER_CIRCUIT_THRESHOLD = 2
BROWSER_CIRCUIT_MAX_BACKOFF = 30.0


class BrowserAdmissionPermit:
    """Releases one aggregate admission slot when the associated render returns."""

    __slots__ = ("_admission", "_released")

    def __init__(self, admission: BrowserAdmission) -> None:
        self._admission = admission
        self._released = False

    def release(self) -> None:
        if self._released:
            return
        self._released = True
        self._admission._release()

    def __enter__(self) -> BrowserAdmissionPermit:
        return self

    def __exit__(self, *exc: object) -> None:
        self.release()


class BrowserAdmission:
    """Coordinator-owned admission in front of target creation.

    Capacity is always the configured aggregate browser capacity; this layer
    orders contenders fairly, it does not turn a per-site ``-j`` value into a
    smaller global limit.
    """

    __slots__ = ("_available", "_changed", "_next_site", "_waiting")

    def __init__(self, capacity: int) -> None:
        if capacity <= 0:
            raise ValueError("browser admission capacity must be nonzero")
        self._available = capacity
        self._waiting: dict[int, int] = {}
        self._next_site: int | None = None
        self._changed = runtime.Notify()

    def _release(self) -> None:
        self._available += 1
        self._changed.notify_waiters()

    async def acquire(
        self,
        site_index: int,
        cancelled: asyncio.Event,
        cancellation: runtime.Notify | None = None,
    ) -> BrowserAdmissionPermit | None:
        """Wait for an aggregate slot for ``site_index``.

        Waiting sites are selected in round-robin order, which prevents one
        site's newly-ready worker burst from repeatedly taking every slot while
        another site is also ready.
        """
        registered = False
        while True:
            granted = False
            if not registered:
                self._waiting[site_index] = self._waiting.get(site_index, 0) + 1
                registered = True
            selected = _next_waiting_site(self._waiting, self._next_site)
            if self._available > 0 and selected == site_index:
                self._available -= 1
                remaining = self._waiting[site_index] - 1
                if remaining == 0:
                    del self._waiting[site_index]
                else:
                    self._waiting[site_index] = remaining
                self._next_site = site_index
                granted = True

            if granted:
                self._changed.notify_waiters()
                return BrowserAdmissionPermit(self)

            # Check for an early exit BEFORE registering: `notified` registers
            # eagerly, and an abandoned registration would consume a grant
            # meant for another waiter.
            if cancelled.is_set():
                self._remove_waiter(site_index)
                return None
            changed = self._changed.notified()
            # Either the gate changed (loop and re-check the round-robin
            # selection) or the site was cancelled.
            outcome = await race((_await_then(changed, "changed"), _cancelled_then(cancelled)))
            if outcome == "cancelled":
                self._remove_waiter(site_index)
                return None

    def _remove_waiter(self, site_index: int) -> None:
        entry = self._waiting.get(site_index)
        if entry is None:
            return
        if entry <= 1:
            del self._waiting[site_index]
        else:
            self._waiting[site_index] = entry - 1
        self._changed.notify_waiters()

    @property
    def waiting_count(self) -> dict[int, int]:
        return dict(self._waiting)


async def _await_then[T, V](awaitable: Awaitable[T], value: V) -> V:
    await awaitable
    return value


async def _cancelled_then(cancelled: asyncio.Event) -> str:
    """Wait for site cancellation, then name that outcome."""
    await wait_for_site_cancellation(cancelled)
    return "cancelled"


async def _sleep_or_change_then[T](until: float, changed: Awaitable[T]) -> str:
    """Wait until the backoff expires or the gate changes, then re-check."""
    await race((_sleep_until_then(until, "ready"), _await_then(changed, "ready")))
    return "ready"


def _next_waiting_site(waiting: dict[int, int], after: int | None) -> int | None:
    """Round-robin successor: the next site after ``after``, else the first."""
    if not waiting:
        return None
    keys = sorted(waiting)
    if after is None:
        return keys[0]
    for site in keys:
        if site > after:
            return site
    return keys[0]


class BrowserCircuit:
    """Site-local circuit breaker for correlated browser transport failures.

    It deliberately sits above the per-site tab semaphore: an open circuit
    waits without consuming a browser slot, and a half-open circuit permits
    exactly one probe before the site resumes normal rendering.
    """

    __slots__ = ("_changed", "_consecutive_failures", "_open_until", "_probe_active")

    def __init__(self) -> None:
        self._consecutive_failures = 0
        self._open_until: float | None = None
        self._probe_active = False
        self._changed = runtime.Notify()

    @property
    def is_open(self) -> bool:
        return self._open_until is not None

    async def acquire(self, cancelled: asyncio.Event) -> None:
        """Block until the circuit permits a render attempt."""
        while True:
            now = asyncio.get_running_loop().time()
            if self._open_until is None:
                return
            if self._open_until > now:
                until = self._open_until
            elif not self._probe_active:
                self._probe_active = True
                return
            else:
                until = now + _POLL_SECONDS

            # Register only after the early exit, so an abandoned registration
            # cannot swallow the wakeup that closes the circuit.
            if cancelled.is_set():
                return
            changed = self._changed.notified()
            # Either the backoff window elapsed or the circuit state changed.
            # Cancellation is raced directly so a stopping batch does not wait
            # out the remaining backoff.
            outcome = await race((_sleep_or_change_then(until, changed), _cancelled_then(cancelled)))
            if outcome == "cancelled":
                return

    def observe(self, infrastructure_failure: bool, reason: str = "") -> None:
        """Record the outcome of one render attempt; `reason` names a failure in the log."""
        if infrastructure_failure:
            self._consecutive_failures += 1
            if self._consecutive_failures >= BROWSER_CIRCUIT_THRESHOLD:
                exponent = min(self._consecutive_failures - BROWSER_CIRCUIT_THRESHOLD, 5)
                delay = min(float(1 << exponent), BROWSER_CIRCUIT_MAX_BACKOFF)
                self._open_until = asyncio.get_running_loop().time() + delay
                _log.warning(
                    "site browser circuit opened (failures=%d, delay_ms=%d) reason=%s",
                    self._consecutive_failures,
                    int(delay * 1000),
                    reason or "unknown",
                )
        else:
            if self._open_until is not None or self._consecutive_failures > 0:
                _log.info("site browser circuit recovered")
            self._consecutive_failures = 0
            self._open_until = None
        self._probe_active = False
        self._changed.notify_waiters()


async def _sleep_until_then[V](until: float, value: V) -> V:
    loop = asyncio.get_running_loop()
    delay = until - loop.time()
    if delay > 0:
        await asyncio.sleep(delay)
    return value
