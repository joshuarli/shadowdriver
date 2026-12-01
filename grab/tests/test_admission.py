"""Deterministic tests for the crawl admission primitives.

These cover per-origin rate-limit and browser-circuit behaviour *without*
Chromium: no browser, no network, and no sleeping longer than a poll interval.
"""

from __future__ import annotations

import asyncio
import logging

import pytest

from grab import admission
from grab.admission import (
    BROWSER_CIRCUIT_MAX_BACKOFF,
    BROWSER_CIRCUIT_THRESHOLD,
    MAX_PAGE_ORIGIN_QUIET_PERIOD,
    BrowserAdmission,
    BrowserCircuit,
    PageOriginBackoff,
    RuntimeBudget,
    WaitGroup,
    WorkQueue,
    race,
    wait_for_work_or_site_cancellation,
)


def loop_time() -> float:
    return asyncio.get_running_loop().time()


# --------------------------------------------------------------------------
# RuntimeBudget
# --------------------------------------------------------------------------


async def test_runtime_budget_is_first_writer_wins() -> None:
    budget = RuntimeBudget()
    assert not budget.is_cancelled
    assert budget.termination_reason is None

    budget.cancel()
    assert budget.is_cancelled
    assert budget.termination_reason == "runtime-budget"

    # A later interrupt must not relabel an already-published deadline.
    budget.interrupt()
    assert budget.termination_reason == "runtime-budget"


async def test_runtime_budget_interrupt_is_a_distinct_reason() -> None:
    budget = RuntimeBudget()
    budget.interrupt()
    assert budget.termination_reason == "interrupted"


async def test_runtime_budget_wakes_waiters() -> None:
    budget = RuntimeBudget()
    waiter = asyncio.ensure_future(budget.cancelled())
    await asyncio.sleep(0)

    budget.cancel()

    await asyncio.wait_for(waiter, timeout=1.0)


async def test_runtime_budget_cancelled_is_a_noop_when_already_active() -> None:
    budget = RuntimeBudget()
    # Calling cancel twice, or interrupt after cancel, stays cheap and idempotent.
    budget.cancel()
    budget.cancel()
    assert budget.termination_reason == "runtime-budget"


# --------------------------------------------------------------------------
# WaitGroup
# --------------------------------------------------------------------------


async def test_wait_group_returns_immediately_at_zero() -> None:
    wg = WaitGroup()
    await asyncio.wait_for(wg.wait(), timeout=0.5)


async def test_wait_group_waits_for_every_claim() -> None:
    wg = WaitGroup()
    wg.add(3)

    waiter = asyncio.ensure_future(wg.wait())
    await asyncio.sleep(0)
    assert not waiter.done()

    wg.done()
    wg.done()
    await asyncio.sleep(0)
    assert not waiter.done()

    wg.done()
    await asyncio.wait_for(waiter, timeout=1.0)


async def test_wait_group_done_n_releases_several_claims() -> None:
    wg = WaitGroup()
    wg.add(4)
    wg.done_n(4)
    await asyncio.wait_for(wg.wait(), timeout=0.5)


async def test_work_claim_releases_even_when_the_body_raises() -> None:
    wg = WaitGroup()
    wg.add(1)

    with pytest.raises(ValueError, match="worker panicked"), admission.WorkClaim(wg):
        raise ValueError("worker panicked")

    await asyncio.wait_for(wg.wait(), timeout=0.5)


async def test_wait_for_work_reports_drain_when_no_work_remains() -> None:
    wg = WaitGroup()
    cancelled = asyncio.Event()
    assert await asyncio.wait_for(wait_for_work_or_site_cancellation(wg, cancelled), timeout=1.0) is True


async def test_wait_for_work_reports_cancellation_over_a_stale_claim() -> None:
    wg = WaitGroup()
    # A stale claim left by an abandoned retry/render future must not stall
    # shutdown once the site is cancelled.
    wg.add(1)
    cancelled = asyncio.Event()
    waiter = asyncio.ensure_future(wait_for_work_or_site_cancellation(wg, cancelled))
    await asyncio.sleep(0)

    cancelled.set()

    assert await asyncio.wait_for(waiter, timeout=1.0) is False


# --------------------------------------------------------------------------
# WorkQueue
# --------------------------------------------------------------------------


async def test_work_queue_preserves_fifo_and_lifo_ordering() -> None:
    queue: WorkQueue[str] = WorkQueue(8)
    queue.push_back("a")
    queue.push_back("b")
    queue.push_front("front")

    assert await queue.recv() == "front"
    assert await queue.recv() == "a"
    assert await queue.recv() == "b"


async def test_work_queue_recv_returns_none_once_closed_and_drained() -> None:
    queue: WorkQueue[str] = WorkQueue(8)
    queue.push_back("a")
    queue.close()

    assert await queue.recv() == "a"
    assert await queue.recv() is None


async def test_work_queue_rejects_pushes_after_close() -> None:
    queue: WorkQueue[str] = WorkQueue(8)
    queue.close()
    assert queue.push_back("a") is False
    assert queue.push_front("a") is False


async def test_work_queue_cancel_discards_unclaimed_and_reports_the_count() -> None:
    queue: WorkQueue[str] = WorkQueue(8)
    queue.push_back("a")
    queue.push_back("b")
    assert await queue.recv() == "a"

    assert queue.cancel() == 1
    assert await queue.recv() is None


async def test_work_queue_push_back_wait_blocks_at_capacity_and_resumes() -> None:
    queue: WorkQueue[str] = WorkQueue(1)
    assert await queue.push_back_wait("first") is True

    blocked = asyncio.ensure_future(queue.push_back_wait("second"))
    await asyncio.sleep(0)
    assert not blocked.done()

    assert await queue.recv() == "first"
    assert await asyncio.wait_for(blocked, timeout=1.0) is True
    assert await queue.recv() == "second"


async def test_work_queue_push_back_wait_returns_false_when_cancelled_first() -> None:
    queue: WorkQueue[str] = WorkQueue(1)
    await queue.push_back_wait("first")

    blocked = asyncio.ensure_future(queue.push_back_wait("second"))
    await asyncio.sleep(0)
    queue.cancel()

    assert await asyncio.wait_for(blocked, timeout=1.0) is False


# --------------------------------------------------------------------------
# PageOriginBackoff
# --------------------------------------------------------------------------


def test_adaptive_quiet_period_doubles_then_caps() -> None:
    base = 1.0
    assert PageOriginBackoff.adaptive_quiet_period(base, 1) == 1.0
    assert PageOriginBackoff.adaptive_quiet_period(base, 2) == 2.0
    assert PageOriginBackoff.adaptive_quiet_period(base, 3) == 4.0
    assert PageOriginBackoff.adaptive_quiet_period(base, 5) == 16.0
    # The exponent is capped, so further throttles stop doubling the exponent.
    assert PageOriginBackoff.adaptive_quiet_period(base, 6) == 16.0
    assert PageOriginBackoff.adaptive_quiet_period(base, 99) == 16.0
    # ...and the period itself is capped absolutely.
    assert PageOriginBackoff.adaptive_quiet_period(60.0, 4) == MAX_PAGE_ORIGIN_QUIET_PERIOD


async def test_origin_starts_at_one_document_and_grows_after_two_successes() -> None:
    backoff = PageOriginBackoff()
    assert backoff.concurrency == admission.INITIAL_PAGE_ORIGIN_CONCURRENCY
    now = loop_time()

    # One in-flight document only.
    assert backoff.wait_until_or_claim_admission(now) is None
    assert backoff.wait_until_or_claim_admission(now) is not None

    # A single success does NOT expand the window.
    backoff.finish(recovery_probe=False, rate_limit_delay=None, render_succeeded=True, maximum=8)
    assert backoff.concurrency == 1

    # The second success does.
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    backoff.finish(recovery_probe=False, rate_limit_delay=None, render_succeeded=True, maximum=8)
    assert backoff.concurrency == 2


async def test_origin_concurrency_never_exceeds_the_configured_maximum() -> None:
    backoff = PageOriginBackoff()
    for _ in range(10):
        assert backoff.wait_until_or_claim_admission(loop_time()) is None
        backoff.finish(recovery_probe=False, rate_limit_delay=None, render_succeeded=True, maximum=2)
    assert backoff.concurrency == 2


async def test_rate_limit_collapses_concurrency_and_arms_a_quiet_period() -> None:
    backoff = PageOriginBackoff()
    assert backoff.wait_until_or_claim_admission(loop_time()) is None

    quiet = backoff.finish(recovery_probe=False, rate_limit_delay=2.0, render_succeeded=False, maximum=8)

    assert quiet == 2.0
    assert backoff.concurrency == 1
    assert backoff.recovering is True
    assert backoff.consecutive_rate_limits == 1
    # The origin is now closed until the quiet period elapses.
    assert backoff.wait_until_or_claim_admission(loop_time()) is not None


async def test_consecutive_rate_limits_extend_the_quiet_period() -> None:
    backoff = PageOriginBackoff()
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    assert backoff.finish(False, 1.0, False, 8) == 1.0

    backoff.until = 0.0  # pretend the window elapsed
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    assert backoff.finish(True, 1.0, False, 8) == 2.0

    backoff.until = 0.0
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    assert backoff.finish(True, 1.0, False, 8) == 4.0


async def test_recovering_origin_admits_exactly_one_probe_at_a_time() -> None:
    backoff = PageOriginBackoff()
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    backoff.finish(False, 1.0, False, 8)
    backoff.until = 0.0

    # The first waiter takes the single probe lease.
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    # Every other waiter is told to wait rather than joining the probe.
    assert backoff.wait_until_or_claim_admission(loop_time()) is not None


async def test_successful_probe_leaves_recovery_and_expands_immediately() -> None:
    backoff = PageOriginBackoff()
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    backoff.finish(False, 1.0, False, 8)
    backoff.until = 0.0

    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    backoff.finish(recovery_probe=True, rate_limit_delay=None, render_succeeded=True, maximum=8)

    assert backoff.recovering is False
    assert backoff.concurrency == 2


async def test_failed_probe_keeps_the_one_at_a_time_gate() -> None:
    backoff = PageOriginBackoff()
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    backoff.finish(False, 1.0, False, 8)
    backoff.until = 0.0

    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    # A cancelled or failed probe says nothing about recovery.
    backoff.finish(recovery_probe=True, rate_limit_delay=None, render_succeeded=False, maximum=8)

    assert backoff.recovering is True
    assert backoff.probe_active is False
    # Still serialized: the next waiter becomes the next probe...
    assert backoff.wait_until_or_claim_admission(loop_time()) is None
    # ...and a concurrent one is refused.
    assert backoff.wait_until_or_claim_admission(loop_time()) is not None


# --------------------------------------------------------------------------
# BrowserAdmission
# --------------------------------------------------------------------------


def test_browser_admission_rejects_zero_capacity() -> None:
    with pytest.raises(ValueError, match="capacity must be nonzero"):
        BrowserAdmission(0)


async def test_browser_admission_grants_up_to_capacity_immediately() -> None:
    admission_gate = BrowserAdmission(2)
    cancelled = asyncio.Event()

    first = await admission_gate.acquire(0, cancelled)
    second = await admission_gate.acquire(1, cancelled)
    assert first is not None
    assert second is not None
    assert admission_gate.waiting_count == {}

    first.release()
    second.release()


async def test_browser_admission_waits_when_capacity_is_exhausted() -> None:
    admission_gate = BrowserAdmission(1)
    cancelled = asyncio.Event()

    permit = await admission_gate.acquire(0, cancelled)
    assert permit is not None

    waiter = asyncio.ensure_future(admission_gate.acquire(1, cancelled))
    await asyncio.sleep(0)
    assert not waiter.done()

    permit.release()
    second = await asyncio.wait_for(waiter, timeout=1.0)
    assert second is not None
    second.release()


async def test_browser_admission_grant_rotates_round_robin_between_sites() -> None:
    admission_gate = BrowserAdmission(1)
    cancelled = asyncio.Event()

    first = await admission_gate.acquire(0, cancelled)
    assert first is not None

    # Two sites become ready while site 0 holds the only slot.
    one = asyncio.ensure_future(admission_gate.acquire(1, cancelled))
    two = asyncio.ensure_future(admission_gate.acquire(2, cancelled))
    await asyncio.sleep(0)

    first.release()
    # Site 1 is the round-robin successor of site 0.
    granted_one = await asyncio.wait_for(one, timeout=1.0)
    assert granted_one is not None
    await asyncio.sleep(0)
    assert not two.done()

    granted_one.release()
    granted_two = await asyncio.wait_for(two, timeout=1.0)
    assert granted_two is not None
    granted_two.release()


async def test_browser_admission_returns_none_when_cancelled() -> None:
    admission_gate = BrowserAdmission(1)
    cancelled = asyncio.Event()

    permit = await admission_gate.acquire(0, cancelled)
    assert permit is not None

    waiter = asyncio.ensure_future(admission_gate.acquire(1, cancelled))
    await asyncio.sleep(0)
    cancelled.set()

    assert await asyncio.wait_for(waiter, timeout=1.0) is None
    # The cancelled waiter must not leak into the round-robin bookkeeping.
    assert admission_gate.waiting_count == {}

    permit.release()


async def test_browser_admission_permit_release_is_idempotent() -> None:
    admission_gate = BrowserAdmission(1)
    cancelled = asyncio.Event()

    permit = await admission_gate.acquire(0, cancelled)
    assert permit is not None
    permit.release()
    permit.release()

    # Capacity is still exactly one: a second acquire succeeds and a third waits.
    second = await admission_gate.acquire(0, cancelled)
    assert second is not None
    third = asyncio.ensure_future(admission_gate.acquire(0, cancelled))
    await asyncio.sleep(0)
    assert not third.done()
    third.cancel()
    second.release()


# --------------------------------------------------------------------------
# BrowserCircuit
# --------------------------------------------------------------------------


async def test_browser_circuit_stays_closed_below_the_threshold() -> None:
    circuit = BrowserCircuit()
    circuit.observe(infrastructure_failure=True)
    assert circuit.is_open is False


async def test_browser_circuit_opens_at_the_threshold() -> None:
    circuit = BrowserCircuit()
    for _ in range(BROWSER_CIRCUIT_THRESHOLD):
        circuit.observe(infrastructure_failure=True)
    assert circuit.is_open is True


async def test_browser_circuit_logs_the_failure_that_opened_it(caplog: pytest.LogCaptureFixture) -> None:
    circuit = BrowserCircuit()
    with caplog.at_level(logging.WARNING, logger="grab.cloner"):
        for _ in range(BROWSER_CIRCUIT_THRESHOLD):
            circuit.observe(True, "render timed out url=https://example.test/a")
    assert "reason=render timed out url=https://example.test/a" in caplog.text


async def test_browser_circuit_open_delays_acquire() -> None:
    circuit = BrowserCircuit()
    for _ in range(BROWSER_CIRCUIT_THRESHOLD):
        circuit.observe(infrastructure_failure=True)

    cancelled = asyncio.Event()
    waiter = asyncio.ensure_future(circuit.acquire(cancelled))
    await asyncio.sleep(0)
    assert not waiter.done()

    # A success closes the circuit and releases the waiter.
    circuit.observe(infrastructure_failure=False)
    await asyncio.wait_for(waiter, timeout=1.0)
    assert circuit.is_open is False


async def test_browser_circuit_backoff_is_bounded(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(asyncio.get_running_loop(), "time", lambda: 246.129)
    circuit = BrowserCircuit()
    # Drive many consecutive failures; the delay must saturate, not run away.
    for _ in range(20):
        circuit.observe(infrastructure_failure=True)

    assert circuit.is_open is True
    # 20 failures would be 2**18 seconds uncapped; the cap must hold.
    assert BROWSER_CIRCUIT_MAX_BACKOFF == 30.0
    opened_at = circuit._open_until
    assert opened_at is not None
    assert opened_at == loop_time() + BROWSER_CIRCUIT_MAX_BACKOFF


async def test_browser_circuit_success_resets_the_failure_count() -> None:
    circuit = BrowserCircuit()
    circuit.observe(infrastructure_failure=True)
    circuit.observe(infrastructure_failure=False)
    circuit.observe(infrastructure_failure=True)
    # Without the reset, this second failure would now trip the breaker.
    assert circuit.is_open is False


async def test_browser_circuit_cancellation_releases_a_waiting_acquire() -> None:
    circuit = BrowserCircuit()
    for _ in range(BROWSER_CIRCUIT_THRESHOLD):
        circuit.observe(infrastructure_failure=True)

    cancelled = asyncio.Event()
    waiter = asyncio.ensure_future(circuit.acquire(cancelled))
    await asyncio.sleep(0)
    assert not waiter.done()

    cancelled.set()
    await asyncio.wait_for(waiter, timeout=1.0)


# --------------------------------------------------------------------------
# race
# --------------------------------------------------------------------------


async def test_race_returns_the_first_result_and_cancels_the_rest() -> None:
    async def fast() -> str:
        return "fast"

    async def slow() -> str:
        await asyncio.sleep(30)
        raise AssertionError("cancelled loser ran on")  # pragma: no cover

    assert await race((slow(), fast())) == "fast"


async def test_cancelled_race_drains_its_inner_tasks() -> None:
    """Cancelling a race must not abandon inner tasks.

    A site abort cancels the worker while it sits in ``race``; an abandoned
    loser that later fails surfaces as "Task exception was never retrieved"
    on a channel the site log never sees. The inner tasks must be cancelled
    and drained instead.
    """

    async def loser() -> None:
        await asyncio.sleep(30)
        raise AssertionError("abandoned loser ran on")  # pragma: no cover

    async def never() -> None:
        await asyncio.sleep(30)

    before = {task for task in asyncio.all_tasks() if task is not asyncio.current_task()}
    outer = asyncio.ensure_future(race((loser(), never())))
    await asyncio.sleep(0)  # let both inner tasks start
    outer.cancel()
    with pytest.raises(asyncio.CancelledError):
        await outer

    after = {task for task in asyncio.all_tasks() if task is not asyncio.current_task()}
    assert after <= before
