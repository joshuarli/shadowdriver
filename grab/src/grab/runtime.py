"""grab's async-runtime facade.

Port of ``src/runtime.rs``, but deliberately *not* a one-for-one translation of
the Rust task machinery: the Rust version wraps a bespoke executor, while here
the standard library's :mod:`asyncio` already provides structured concurrency.

Two correspondences are worth spelling out because they replace Rust-only
mechanisms:

* ``tracing::dispatcher`` scoped per site becomes :mod:`contextvars`. asyncio
  copies the current context into every task it creates, so a per-site logging
  context set before spawning is automatically inherited by nested page, asset,
  retry, and checkpoint tasks — the same guarantee the Rust dispatch wrapper
  existed to provide.
* ``shadowdriver::rt::{spawn, sleep, timeout, Semaphore, mpsc, oneshot}`` become
  the asyncio equivalents below, so grab no longer depends on shadowdriver for
  scheduling.
"""

from __future__ import annotations

import asyncio
import contextlib
import logging
import signal
from collections.abc import Awaitable, Callable, Coroutine
from typing import Any

__all__ = [
    "SHUTDOWN_SIGNALS",
    "Interval",
    "JoinSet",
    "Notify",
    "install_shutdown_with",
    "raise_open_file_limit",
    "run",
    "spawn",
    "timeout",
]

_log = logging.getLogger("grab.runtime")

#: Signals that end a batch through the durable shutdown path: the operator
#: interrupt, and the termination request every container runtime, launchd,
#: and bare `kill` sends. SIGKILL remains uncatchable by design — nothing can
#: persist state for it, which is why resume treats a `running` run row as
#: abandoned work rather than as truth.
SHUTDOWN_SIGNALS: tuple[int, ...] = (signal.SIGINT, signal.SIGTERM)


def run[T](coro: Coroutine[Any, Any, T]) -> T:
    """Run one top-level coroutine with uvloop when it is available."""
    try:
        import uvloop
    except ImportError:
        return asyncio.run(coro)

    return uvloop.run(coro)


#: Used when the hard limit is unlimited, then as a fallback for macOS, which
#: rejects a soft limit above ``OPEN_MAX`` (10240) even when the hard limit is
#: unlimited.
_UNLIMITED_OPEN_FILE_TARGETS = (1 << 20, 10240)


def raise_open_file_limit() -> None:
    """Raise the soft open-file limit to the hard limit, if it is lower.

    Every browser tab holds its own CDP socket next to the asset workers'
    connections, so a wide crawl outgrows the common 1024 soft limit (a
    256-tab crawl failed with ``EMFILE`` at about 250 tabs). The hard limit is
    the ceiling the administrator granted, so this never exceeds it; the
    limit is only ever raised, and any refusal leaves it unchanged.
    """
    try:
        import resource
    except ImportError:  # not a Unix platform
        return
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    targets = _UNLIMITED_OPEN_FILE_TARGETS if hard == resource.RLIM_INFINITY else (hard,)
    for target in targets:
        if soft != resource.RLIM_INFINITY and soft >= target:
            return
        try:
            resource.setrlimit(resource.RLIMIT_NOFILE, (target, hard))
        except (ValueError, OSError):
            continue
        return


async def sleep(seconds: float) -> None:
    """Sleep for ``seconds``. Named for parity with the Rust facade."""
    await asyncio.sleep(seconds)


@contextlib.asynccontextmanager
async def timeout(seconds: float):
    """Bound the enclosed block, raising :class:`TimeoutError` on expiry."""
    async with asyncio.timeout(seconds):
        yield


class _Waiter:
    """A single registration with a :class:`Notify`.

    Registration happens at creation, not at ``await``. Callers follow the
    "check the condition, then register, then wait" shape, and asyncio is
    single-threaded, so there is no scheduling point between the check and the
    registration for a notify to slip through. Registering eagerly keeps that
    window empty even when the caller reaches the wait through a nested
    coroutine chain that will not run for another loop iteration.

    The cost is that a caller which creates a waiter and then does NOT await it
    would leave it behind to swallow a later notification, so callers must
    check any early-exit condition BEFORE calling :meth:`Notify.notified`.
    """

    __slots__ = ("_future",)

    def __init__(self, notify: Notify) -> None:
        future: asyncio.Future[None] = asyncio.get_running_loop().create_future()
        self._future = future
        notify._waiters.append(future)
        future.add_done_callback(
            lambda done: notify._waiters.remove(done) if done in notify._waiters else None
        )

    def __await__(self):
        return self._future.__await__()


class Notify:
    """Fan-out wakeup, the asyncio analogue of ``event_listener::Event``.

    Unlike :class:`asyncio.Event` a notify is not sticky: waiters registered
    *before* :meth:`notify_one` are woken, later ones are not. That matches the
    Rust semantics callers rely on for "one waiter takes the next unit of work".
    """

    __slots__ = ("_waiters",)

    def __init__(self) -> None:
        self._waiters: list[asyncio.Future[None]] = []

    def notified(self) -> Awaitable[None]:
        return _Waiter(self)

    async def wait(self) -> None:
        await self.notified()

    def notify_one(self) -> None:
        self._wake(1)

    def notify_waiters(self) -> None:
        self._wake(len(self._waiters))

    def _wake(self, count: int) -> None:
        for _ in range(count):
            if not self._waiters:
                return
            waiter = self._waiters.pop(0)
            if not waiter.done():
                waiter.set_result(None)


class Interval:
    """Periodic ticker that keeps a fixed cadence.

    Port of ``time::Interval``: the next tick advances by exactly ``period``
    from the *previous schedule*, not from the moment the caller got around to
    ticking, so a slow consumer does not silently drift.
    """

    __slots__ = ("_next", "_period")

    def __init__(self, period: float) -> None:
        self._period = period
        self._next = asyncio.get_running_loop().time()

    async def tick(self) -> float:
        now = asyncio.get_running_loop().time()
        if self._next > now:
            await asyncio.sleep(self._next - now)
        tick = self._next
        self._next += self._period
        return tick


def spawn[T](coro: Coroutine[Any, Any, T], *, name: str | None = None) -> asyncio.Task[T]:
    """Start ``coro`` as a task whose failure is logged rather than swallowed.

    A bare ``create_task`` drops exceptions on the floor when nobody awaits the
    task; grab's workers are detached from their spawner, so this wrapper
    records the failure where the end-of-run report can see it.
    """
    task = asyncio.create_task(coro, name=name)

    def _report(t: asyncio.Task[T]) -> None:
        if t.cancelled():
            return
        error = t.exception()
        if error is not None:
            _log.error("background task %s failed", t.get_name(), exc_info=error)

    task.add_done_callback(_report)
    return task


class JoinSet:
    """Collects tasks so shutdown has one owner.

    Port of ``task::JoinSet``. Structured concurrency is preferred, but grab
    needs to start workers incrementally and drain them before finalization,
    which :class:`asyncio.TaskGroup` cannot express.
    """

    __slots__ = ("_queue", "_tasks")

    def __init__(self) -> None:
        self._tasks: set[asyncio.Task[Any]] = set()
        self._queue: asyncio.Queue[Any] = asyncio.Queue()

    def spawn[T](self, coro: Coroutine[Any, Any, T], *, name: str | None = None) -> None:
        task = asyncio.create_task(coro, name=name)
        self._tasks.add(task)

        def _finish(t: asyncio.Task[Any]) -> None:
            self._tasks.discard(t)
            self._queue.put_nowait(t)

        task.add_done_callback(_finish)

    async def join_next(self) -> asyncio.Task[Any] | None:
        """Await one finished task, or ``None`` once none remain."""
        if not self._tasks and self._queue.empty():
            return None
        return await self._queue.get()

    async def drain(self) -> None:
        """Await every task, then re-raise the first failure."""
        while await self.join_next() is not None:
            pass

    def cancel_all(self) -> None:
        for task in self._tasks:
            task.cancel()

    async def aclose(self) -> None:
        """Cancel outstanding work and wait for it to unwind."""
        self.cancel_all()
        if self._tasks:
            await asyncio.gather(*self._tasks, return_exceptions=True)


def install_shutdown_with(on_interrupt: Callable[[int], None]) -> asyncio.Future[None]:
    """Register the process-global shutdown handlers immediately.

    Coordinators call this before beginning work so registration failure is not
    silently deferred inside a detached task — the same reasoning as the Rust
    ``install_ctrl_c_with``. Returns a future that resolves on the first
    signal. The previous handlers are restored when that future completes.

    The callback receives the signal number, so the coordinator can report the
    conventional exit status (130 for SIGINT, 143 for SIGTERM).

    Must be called from the event loop thread.
    """
    loop = asyncio.get_running_loop()
    future: asyncio.Future[None] = loop.create_future()

    def _handle(signum: int) -> None:
        # Run the caller's bookkeeping first: it publishes cancellation so that
        # persisted evidence stays resumable even if the loop is about to stop.
        on_interrupt(signum)
        if not future.done():
            future.set_result(None)

    previous: dict[int, Any] = {}
    try:
        for signum in SHUTDOWN_SIGNALS:
            previous[signum] = signal.getsignal(signum)
            loop.add_signal_handler(signum, _handle, signum)
    except Exception:
        _restore(loop, previous)
        raise
    future.add_done_callback(lambda _: _restore(loop, previous))
    return future


def _restore(loop: asyncio.AbstractEventLoop, previous: dict[int, Any]) -> None:
    for signum, handler in previous.items():
        with contextlib.suppress(NotImplementedError, ValueError, RuntimeError):
            loop.remove_signal_handler(signum)
            if handler is not None:
                signal.signal(signum, handler)
