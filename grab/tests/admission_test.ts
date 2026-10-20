import {
  BROWSER_CIRCUIT_MAX_BACKOFF,
  BROWSER_CIRCUIT_THRESHOLD,
  BrowserAdmission,
  BrowserCircuit,
  MAX_PAGE_ORIGIN_QUIET_PERIOD,
  PageOriginBackoff,
  RuntimeBudget,
  WaitGroup,
  WorkClaim,
  WorkQueue,
  race,
  wait_for_work_or_site_cancellation,
} from "../src/admission.ts";
import { assert, equal } from "./support.ts";

const tick = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

Deno.test("test_runtime_budget_is_first_writer_wins", () => {
  const budget = new RuntimeBudget();
  equal([budget.is_cancelled, budget.termination_reason], [false, null]);
  budget.cancel();
  budget.interrupt();
  equal([budget.is_cancelled, budget.termination_reason], [true, "runtime-budget"]);
});

Deno.test("test_runtime_budget_interrupt_is_a_distinct_reason", () => {
  const budget = new RuntimeBudget();
  budget.interrupt();
  equal(budget.termination_reason, "interrupted");
});

Deno.test("test_runtime_budget_wakes_waiters", async () => {
  const budget = new RuntimeBudget();
  const waiter = budget.cancelled();
  await tick();
  budget.cancel();
  await waiter;
});

Deno.test("test_runtime_budget_cancelled_is_a_noop_when_already_active", () => {
  const budget = new RuntimeBudget();
  budget.cancel();
  budget.cancel();
  budget.interrupt();
  equal(budget.termination_reason, "runtime-budget");
});

Deno.test("test_wait_group_returns_immediately_at_zero", async () => {
  await new WaitGroup().wait();
});

Deno.test("test_wait_group_waits_for_every_claim", async () => {
  const group = new WaitGroup();
  group.add(3);
  let resolved = false;
  const waiter = group.wait().then(() => { resolved = true; });
  await tick();
  assert(!resolved);
  group.done(); group.done();
  await tick();
  assert(!resolved);
  group.done();
  await waiter;
});

Deno.test("test_wait_group_done_n_releases_several_claims", async () => {
  const group = new WaitGroup();
  group.add(4);
  group.done_n(4);
  await group.wait();
});

Deno.test("test_work_claim_releases_even_when_the_body_raises", async () => {
  const group = new WaitGroup();
  group.add(1);
  const claim = new WorkClaim(group);
  try { throw new Error("worker panicked"); }
  catch (error) { assert(error instanceof Error && error.message === "worker panicked"); }
  finally { claim.release(); }
  await group.wait();
});

Deno.test("test_wait_for_work_reports_drain_when_no_work_remains", async () => {
  equal(await wait_for_work_or_site_cancellation(new WaitGroup(), new AbortController().signal), true);
});

Deno.test("test_wait_for_work_reports_cancellation_over_a_stale_claim", async () => {
  const group = new WaitGroup();
  group.add(1);
  const controller = new AbortController();
  const waiter = wait_for_work_or_site_cancellation(group, controller.signal);
  await tick();
  controller.abort();
  equal(await waiter, false);
});

Deno.test("test_work_queue_preserves_fifo_and_lifo_ordering", async () => {
  const queue = new WorkQueue<string>(8);
  queue.push_back("a"); queue.push_back("b"); queue.push_front("front");
  equal([await queue.recv(), await queue.recv(), await queue.recv()], ["front", "a", "b"]);
});

Deno.test("test_work_queue_recv_returns_none_once_closed_and_drained", async () => {
  const queue = new WorkQueue<string>(8);
  queue.push_back("a"); queue.close();
  equal([await queue.recv(), await queue.recv()], ["a", undefined]);
});

Deno.test("test_work_queue_rejects_pushes_after_close", () => {
  const queue = new WorkQueue<string>(8);
  queue.close();
  equal([queue.push_back("a"), queue.push_front("a")], [false, false]);
});

Deno.test("test_work_queue_cancel_discards_unclaimed_and_reports_the_count", async () => {
  const queue = new WorkQueue<string>(8);
  queue.push_back("a"); queue.push_back("b");
  equal(await queue.recv(), "a");
  equal(queue.cancel(), 1);
  equal(await queue.recv(), undefined);
});

Deno.test("test_work_queue_push_back_wait_blocks_at_capacity_and_resumes", async () => {
  const queue = new WorkQueue<string>(1);
  assert(await queue.push_back_wait("first"));
  let settled = false;
  const blocked = queue.push_back_wait("second").then((value) => { settled = true; return value; });
  await tick();
  assert(!settled);
  equal(await queue.recv(), "first");
  assert(await blocked);
  equal(await queue.recv(), "second");
});

Deno.test("test_work_queue_push_back_wait_returns_false_when_cancelled_first", async () => {
  const queue = new WorkQueue<string>(1);
  await queue.push_back_wait("first");
  const blocked = queue.push_back_wait("second");
  await tick();
  queue.cancel();
  equal(await blocked, false);
});

Deno.test("test_adaptive_quiet_period_doubles_then_caps", () => {
  equal([1, 2, 3, 5, 6, 99].map((count) => PageOriginBackoff.adaptive_quiet_period(1, count)), [1, 2, 4, 16, 16, 16]);
  equal(PageOriginBackoff.adaptive_quiet_period(60, 4), MAX_PAGE_ORIGIN_QUIET_PERIOD);
});

Deno.test("test_origin_starts_at_one_document_and_grows_after_four_successes", () => {
  const origin = new PageOriginBackoff();
  equal(origin.concurrency, 1);
  equal(origin.wait_until_or_claim_admission(10), null);
  assert(origin.wait_until_or_claim_admission(10) !== null);
  origin.finish(false, null, true, 8, 10);
  equal(origin.concurrency, 1);
  equal(origin.wait_until_or_claim_admission(10), null);
  origin.finish(false, null, true, 8, 10);
  equal(origin.concurrency, 1);
  equal(origin.wait_until_or_claim_admission(10), null);
  origin.finish(false, null, true, 8, 10);
  equal(origin.concurrency, 1);
  equal(origin.wait_until_or_claim_admission(10), null);
  origin.finish(false, null, true, 8, 10);
  equal(origin.concurrency, 2);
});

Deno.test("test_origin_concurrency_never_exceeds_the_configured_maximum", () => {
  const origin = new PageOriginBackoff();
  for (let index = 0; index < 10; index += 1) {
    equal(origin.wait_until_or_claim_admission(index), null);
    origin.finish(false, null, true, 2, index);
  }
  equal(origin.concurrency, 2);
});

Deno.test("test_rate_limit_collapses_concurrency_and_arms_a_quiet_period", () => {
  const origin = new PageOriginBackoff();
  equal(origin.wait_until_or_claim_admission(10), null);
  equal(origin.finish(false, 2, false, 8, 10), 2);
  equal([origin.concurrency, origin.recovering, origin.consecutive_rate_limits], [1, true, 1]);
  assert(origin.wait_until_or_claim_admission(10) !== null);
});

Deno.test("test_consecutive_rate_limits_extend_the_quiet_period", () => {
  const origin = new PageOriginBackoff();
  equal(origin.wait_until_or_claim_admission(10), null);
  equal(origin.finish(false, 1, false, 8, 10), 1);
  origin.until = 0;
  equal(origin.wait_until_or_claim_admission(12), null);
  equal(origin.finish(true, 1, false, 8, 12), 2);
  origin.until = 0;
  equal(origin.wait_until_or_claim_admission(15), null);
  equal(origin.finish(true, 1, false, 8, 15), 4);
});

Deno.test("test_recovering_origin_admits_exactly_one_probe_at_a_time", () => {
  const origin = new PageOriginBackoff();
  origin.wait_until_or_claim_admission(10);
  origin.finish(false, 1, false, 8, 10);
  origin.until = 0;
  equal(origin.wait_until_or_claim_admission(12), null);
  assert(origin.wait_until_or_claim_admission(12) !== null);
});

Deno.test("test_successful_probe_requires_four_stable_successes_to_expand", () => {
  const origin = new PageOriginBackoff();
  origin.wait_until_or_claim_admission(10);
  origin.finish(false, 1, false, 8, 10);
  origin.until = 0;
  origin.wait_until_or_claim_admission(12);
  origin.finish(true, null, true, 8, 12);
  equal([origin.recovering, origin.concurrency], [false, 1]);
  equal(origin.wait_until_or_claim_admission(12), null);
  origin.finish(false, null, true, 8, 12);
  equal(origin.concurrency, 1);
  equal(origin.wait_until_or_claim_admission(12), null);
  origin.finish(false, null, true, 8, 12);
  equal(origin.concurrency, 1);
  equal(origin.wait_until_or_claim_admission(12), null);
  origin.finish(false, null, true, 8, 12);
  equal(origin.concurrency, 1);
  equal(origin.wait_until_or_claim_admission(12), null);
  origin.finish(false, null, true, 8, 12);
  equal(origin.concurrency, 2);
});

Deno.test("test_failed_probe_keeps_the_one_at_a_time_gate", () => {
  const origin = new PageOriginBackoff();
  origin.wait_until_or_claim_admission(10);
  origin.finish(false, 1, false, 8, 10);
  origin.until = 0;
  origin.wait_until_or_claim_admission(12);
  origin.finish(true, null, false, 8, 12);
  equal([origin.recovering, origin.probe_active], [true, false]);
  equal(origin.wait_until_or_claim_admission(12), null);
  assert(origin.wait_until_or_claim_admission(12) !== null);
});

Deno.test("test_browser_admission_rejects_zero_capacity", () => {
  let error: unknown;
  try { new BrowserAdmission(0); } catch (caught) { error = caught; }
  assert(error instanceof RangeError && error.message.includes("capacity must be nonzero"));
});

Deno.test("test_browser_admission_grants_up_to_capacity_immediately", async () => {
  const gate = new BrowserAdmission(2);
  const signal = new AbortController().signal;
  const first = await gate.acquire(0, signal);
  const second = await gate.acquire(1, signal);
  assert(first !== null && second !== null);
  equal([...gate.waiting_count], []);
  first.release(); second.release();
});

Deno.test("test_browser_admission_waits_when_capacity_is_exhausted", async () => {
  const gate = new BrowserAdmission(1);
  const first = await gate.acquire(0, new AbortController().signal);
  assert(first !== null);
  let resolved = false;
  const next = gate.acquire(1, new AbortController().signal).then((permit) => { resolved = true; return permit; });
  await tick(); assert(!resolved);
  first.release();
  const second = await next;
  assert(second !== null); second.release();
});

Deno.test("test_browser_admission_grant_rotates_round_robin_between_sites", async () => {
  const gate = new BrowserAdmission(1);
  const first = await gate.acquire(0, new AbortController().signal);
  assert(first !== null);
  let siteOneGranted = false;
  let siteTwoGranted = false;
  const one = gate.acquire(1, new AbortController().signal).then((permit) => { siteOneGranted = true; return permit; });
  const two = gate.acquire(2, new AbortController().signal).then((permit) => { siteTwoGranted = true; return permit; });
  await tick(); first.release();
  const permitOne = await one;
  assert(permitOne !== null && siteOneGranted);
  await tick(); assert(!siteTwoGranted);
  permitOne.release();
  const permitTwo = await two;
  assert(permitTwo !== null); permitTwo.release();
});

Deno.test("test_browser_admission_returns_none_when_cancelled", async () => {
  const gate = new BrowserAdmission(1);
  const permit = await gate.acquire(0, new AbortController().signal);
  assert(permit !== null);
  const controller = new AbortController();
  const waiting = gate.acquire(1, controller.signal);
  await tick(); controller.abort();
  equal(await waiting, null);
  equal([...gate.waiting_count], []);
  permit.release();
});

Deno.test("test_browser_admission_permit_release_is_idempotent", async () => {
  const gate = new BrowserAdmission(1);
  const signal = new AbortController().signal;
  const permit = await gate.acquire(0, signal);
  assert(permit !== null);
  permit.release(); permit.release();
  const second = await gate.acquire(0, signal);
  assert(second !== null);
  let thirdGranted = false;
  const third = gate.acquire(0, signal).then((value) => { thirdGranted = true; return value; });
  await tick(); assert(!thirdGranted);
  second.release(); (await third)?.release();
});

Deno.test("test_browser_circuit_stays_closed_below_the_threshold", () => {
  const circuit = new BrowserCircuit();
  circuit.observe(true, 10);
  equal(circuit.is_open, false);
});

Deno.test("test_browser_circuit_opens_at_the_threshold", () => {
  const circuit = new BrowserCircuit();
  for (let index = 0; index < BROWSER_CIRCUIT_THRESHOLD; index += 1) circuit.observe(true, 10);
  equal(circuit.is_open, true);
});

Deno.test("test_browser_circuit_open_delays_acquire", async () => {
  const circuit = new BrowserCircuit();
  circuit.observe(true); circuit.observe(true);
  const waiter = circuit.acquire(new AbortController().signal);
  await tick();
  circuit.observe(false);
  await waiter;
  equal(circuit.is_open, false);
});

Deno.test("test_browser_circuit_backoff_is_bounded", () => {
  const circuit = new BrowserCircuit();
  for (let index = 0; index < 20; index += 1) circuit.observe(true, 10);
  equal(BROWSER_CIRCUIT_MAX_BACKOFF, 30);
  assert(circuit.open_until !== null && circuit.open_until - 10 <= BROWSER_CIRCUIT_MAX_BACKOFF);
});

Deno.test("test_browser_circuit_success_resets_the_failure_count", () => {
  const circuit = new BrowserCircuit();
  circuit.observe(true, 10); circuit.observe(false, 10); circuit.observe(true, 10);
  equal(circuit.is_open, false);
});

Deno.test("test_browser_circuit_cancellation_releases_a_waiting_acquire", async () => {
  const circuit = new BrowserCircuit();
  circuit.observe(true); circuit.observe(true);
  const controller = new AbortController();
  const waiter = circuit.acquire(controller.signal);
  await tick(); controller.abort();
  await waiter;
});

Deno.test("test_race_returns_the_first_result_and_cancels_the_rest", async () => {
  let loserAborted = false;
  const result = await race<string>([
    (signal) => new Promise((_resolve, reject) => signal.addEventListener("abort", () => { loserAborted = true; reject(new DOMException("cancelled", "AbortError")); }, { once: true })),
    async () => "fast",
  ]);
  equal(result, "fast");
  assert(loserAborted);
});

Deno.test("test_cancelled_race_drains_its_inner_tasks", async () => {
  const outer = new AbortController();
  let drained = false;
  const task = race<void>([
    (signal) => new Promise<void>((_resolve, reject) => signal.addEventListener("abort", () => { drained = true; reject(new DOMException("cancelled", "AbortError")); }, { once: true })),
    (signal) => new Promise<void>((_resolve, reject) => signal.addEventListener("abort", () => reject(new DOMException("cancelled", "AbortError")), { once: true })),
  ], outer.signal);
  await tick();
  outer.abort();
  await task.catch(() => undefined);
  assert(drained);
});
