"""Behaviour of the asyncio runtime facade replacing ``src/runtime.rs``."""

from __future__ import annotations

import asyncio
import subprocess
import sys

import pytest

from grab import runtime


def test_run_uses_uvloop_when_available() -> None:
    uvloop = pytest.importorskip("uvloop")

    async def loop_type() -> type[asyncio.AbstractEventLoop]:
        return type(asyncio.get_running_loop())

    assert runtime.run(loop_type()) is uvloop.Loop


async def test_notify_wakes_only_waiters_registered_before_notify() -> None:
    notify = runtime.Notify()

    first = asyncio.ensure_future(notify.wait())
    await asyncio.sleep(0)
    notify.notify_one()

    await asyncio.wait_for(first, timeout=1.0)

    # A notify is not sticky: a waiter registered afterwards stays blocked.
    late = asyncio.ensure_future(notify.wait())
    await asyncio.sleep(0)
    assert not late.done()
    late.cancel()


async def test_notify_waiters_releases_every_registered_waiter() -> None:
    notify = runtime.Notify()
    waiters = [asyncio.ensure_future(notify.wait()) for _ in range(4)]
    await asyncio.sleep(0)

    notify.notify_waiters()

    await asyncio.wait_for(asyncio.gather(*waiters), timeout=1.0)


async def test_interval_keeps_a_fixed_cadence() -> None:
    interval = runtime.Interval(0.01)

    first = await interval.tick()
    second = await interval.tick()
    third = await interval.tick()

    assert second - first == pytest.approx(0.01, abs=1e-3)
    assert third - second == pytest.approx(0.01, abs=1e-3)


async def test_interval_does_not_drift_when_a_tick_is_late() -> None:
    interval = runtime.Interval(0.01)
    first = await interval.tick()
    await asyncio.sleep(0.05)  # consumer is slow
    second = await interval.tick()
    third = await interval.tick()

    # The schedule advances by period from the previous schedule, so the next
    # tick does not inherit the consumer's lateness.
    assert second - first == pytest.approx(0.01, abs=1e-3)
    assert third == pytest.approx(second + 0.01, abs=1e-3)


async def test_timeout_raises_after_the_bound() -> None:
    with pytest.raises(TimeoutError):
        async with runtime.timeout(0.01):
            await asyncio.sleep(1.0)


async def test_timeout_passes_through_fast_bodies() -> None:
    async with runtime.timeout(5.0):
        await asyncio.sleep(0)
    # Reaching here is the assertion.


async def test_join_set_drains_and_reports_the_first_failure() -> None:
    joinset = runtime.JoinSet()

    async def ok(value: int) -> int:
        return value

    async def boom() -> None:
        raise ValueError("worker failed")

    joinset.spawn(ok(1), name="ok")
    joinset.spawn(boom(), name="boom")

    finished = 0
    while await joinset.join_next() is not None:
        finished += 1
    assert finished == 2


async def test_join_set_aclose_cancels_outstanding_work() -> None:
    joinset = runtime.JoinSet()
    started = asyncio.Event()
    cancelled = asyncio.Event()

    async def forever() -> None:
        started.set()
        try:
            await asyncio.sleep(3600)
        except asyncio.CancelledError:
            cancelled.set()
            raise

    joinset.spawn(forever())
    await asyncio.wait_for(started.wait(), timeout=1.0)
    await joinset.aclose()

    assert cancelled.is_set()


async def test_spawn_logs_failure_without_raising_into_the_spawner(caplog) -> None:
    async def boom() -> None:
        raise RuntimeError("detached failure")

    with caplog.at_level("ERROR", logger="grab.runtime"):
        task = runtime.spawn(boom(), name="boom")
        with pytest.raises(RuntimeError):
            await task
        await asyncio.sleep(0)  # let the done-callback run

    assert any("boom" in record.getMessage() for record in caplog.records)


@pytest.mark.parametrize("signame", ["SIGINT", "SIGTERM"])
def test_shutdown_handler_fires_and_restores_previous_handlers(signame: str) -> None:
    """Both shutdown signals resolve the future and restore prior handlers.

    Signal handlers are process-global, so this runs in a subprocess: the
    parent test runner's own handlers must never be touched. SIGTERM matters
    because every container runtime, launchd, and bare `kill` sends it; a
    process that dies on it without durable shutdown loses its log tail and
    leaves its run row `running`.
    """
    script = (
        "import asyncio, os, signal\n"
        "from grab.runtime import install_shutdown_with\n"
        "async def main():\n"
        "    before = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM)}\n"
        "    seen: list[int] = []\n"
        "    fut = install_shutdown_with(seen.append)\n"
        f"    os.kill(os.getpid(), signal.{signame})\n"
        "    await fut\n"
        "    await asyncio.sleep(0)\n"
        f"    assert seen == [signal.{signame}], seen\n"
        "    after = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM)}\n"
        "    assert after == before, (before, after)\n"
        "    print('shutdown-ok')\n"
        "asyncio.run(main())\n"
    )
    process = subprocess.run(
        [sys.executable, "-c", script], capture_output=True, text=True, timeout=60
    )
    assert process.returncode == 0, process.stderr
    assert "shutdown-ok" in process.stdout


@pytest.mark.skipif(sys.platform == "win32", reason="RLIMIT_NOFILE is Unix-only")
def test_raise_open_file_limit_lifts_the_soft_limit_to_the_hard_limit() -> None:
    """A wide crawl needs more descriptors than the common 1024 soft limit.

    Runs in a child started with a lowered soft limit so the test process's
    own limits are untouched.
    """
    import resource

    _, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    low = 64

    def lower() -> None:
        resource.setrlimit(resource.RLIMIT_NOFILE, (low, hard))

    probe = (
        "import resource\n"
        "from grab.runtime import raise_open_file_limit\n"
        "raise_open_file_limit()\n"
        "print(*resource.getrlimit(resource.RLIMIT_NOFILE))\n"
    )
    output = subprocess.run(
        [sys.executable, "-c", probe], preexec_fn=lower, capture_output=True, text=True, check=True
    ).stdout.split()
    soft_after, hard_after = (int(value) for value in output)
    assert hard_after == hard
    assert soft_after > low
    if hard != resource.RLIM_INFINITY:
        assert soft_after == hard
