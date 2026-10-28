# Long Crawl Reliability — Iterative Agent Protocol

> Superseded historical plan. Its experiment notes end in 2026-08; use [current architecture](docs/architecture.md) and [development commands](docs/development.md) for present behavior and verification.

## Mission

Make long, multi-website crawls reliable without using hour-long real-world crawls
as the development feedback loop.

The production target remains the same: one `grab` invocation, one Chromium
process, independent site-local crawl state, and useful per-site concurrency.
The specific acceptance workload is still:

```sh
grab -j16 https://digitalfire.com https://shopstoriedobjects.com
```

Both sites must eventually finish normally. Shop must remain close to its
standalone behavior, DigitalFire must retain recoverable pages without a retry
storm, and a pathological site must not poison another site sharing Chromium.

**Do not use the full crawl as the inner development loop.** The agent should be
able to make one hypothesis, test it, inspect durable evidence, keep or revert
the change, and start the next iteration in minutes.

## Known baseline

The 2026-08-30 evidence already establishes the failure shape well enough that
we do not need to rediscover it on every edit.

### DigitalFire

The old permanent-loss bug is fixed: 81-byte `Too many requests` pages are now
classified as transient rate limits rather than being saved or permanently
failed. The remaining failure is liveness.

In the bad paired run:

- 674 pages were visited over about 8h13m;
- 8,935 pages remained queued;
- 19,252 page retry attempts were recorded;
- 19,149 of those retries were HTTP 429;
- the first 429 appeared around +177s and 429s were still occurring more than
  eight hours later;
- the ten terminal page failures were render timeouts, not the old 81-byte
  response.

`max_attempts=0` is unlimited, so making rate limiting recoverable turned the
old data-loss bug into an effectively unbounded retry/livelock problem.

### Shop

An earlier standalone completion captured roughly 995 pages and 2,390 assets,
but it is historical evidence and does not establish current high-concurrency
health. The current-source standalone control at `-j16 -p512` with
`--max-runtime 60` first reproduced a 17-attempt `browser-infrastructure`
storm with no HTML progress. Debug traces showed that a successful root
response could be followed by unrelated aborted/blocked document events, and
the renderer incorrectly treated the tab as dead before confirming the root
request's `Network.loadingFinished`.

After that generic document-completion fix, the same fresh 60-second control
captured 14 rendered pages and 163 assets (177 successful capture attempts),
with no `browser-infrastructure` attempt outcome. It exited normally as
`crawl_runs.status='interrupted'` with
`termination_reason='runtime-budget'`, no active run, 252 resumable page rows,
and no integrity claim. Peak Chromium RSS was 5.1 GiB, so progress is restored
but capacity remains an explicit follow-up. The immediate failure is therefore
not solely cross-site interference; paired controls remain required after a
same-build standalone capacity control.

### Shared browser

The coordinator itself is mechanically concurrent: the bad run reached 32
active tabs, matching 16 configured browser pages per site. The shared process
also showed heavy target/CDP churn and hundreds of command timeouts while CPU
was mostly idle. Raising aggregate concurrency is not the answer.

A fresh `-j16 -p512` paired canary on the current document-completion build
was deliberately stopped at +156 seconds after exposing two reject signals.
Shop reached 17 rendered pages and 242 assets while DigitalFire retained one
visited page and 143 pending pages, so the sites did not starve each other;
however, each origin emitted a simultaneous wave of 429s whenever its shared
backoff expired. DigitalFire used 30-second windows and Shop used 10-second
windows, but all workers waiting on a window woke together. This was a
thundering-herd failure, not acceptable adaptive recovery. The manual Ctrl-C
also left both `crawl_runs` rows `running` (and 15 open Shop attempts), which
proved its handler had bypassed durable shutdown. Neither result is an
acceptance control. The source now serializes recovery probes per origin and
uses the cooperative interruption path; both behaviors require a fresh public
canary after the rate-limit window has recovered.

That fresh six-minute `-j16 -p512` canary did confirm the recovery-probe
shape: Shop reached 20 pages and 305 assets, while DigitalFire retained one
page, 30 assets, and 143 pending pages. Shop's 20 rate-limited page attempts
arrived at roughly ten-second intervals, and DigitalFire's 25 arrived at
roughly thirty-second intervals; the old synchronized worker burst did not
recur. There was no sustained Shop connection-dead storm. However, the batch
also found a closeout liveness bug: at deadline DigitalFire closed its run as
`interrupted`/`runtime-budget` with zero open attempts, but Shop remained
`running` with one open attempt after over two extra minutes. The experiment
was terminated and is rejected as a promotion control. The close watcher now
breaks on an explicit site cancellation instead of waiting forever for a stale
normal-work claim; this has focused regression coverage but still needs a
fresh canary after a suitable external cooldown.

A subsequent 68-second canary verified that Ctrl-C now closes both sites
durably, but rejected the timestamp-only origin gate for a different reason:
DigitalFire emitted an initial clustered wave of 429s at +57 seconds before
the first backoff entry existed. This showed that serializing only expired
windows cannot protect an unknown origin from the first worker fan-out. The
current source therefore starts each origin with a cautious two-document
admission window, collapses it to one on 429, admits exactly one post-window
recovery probe, and grows only after successful renders. The revised
state-machine and real-Chromium regressions pass locally; the next public
canary must confirm that the initial 429 wave is bounded as well.

That next fresh six-minute canary did confirm it. DigitalFire captured its
seed, then received exactly three initial 429s (the two-document starting
window plus one expansion after the successful seed) and only one further 429
per 30–31-second recovery interval. It retained one visited page and 143
resumable pending pages without accepting or permanently losing a rate-limit
body. Shop concurrently captured 16 pages and 178 assets with no
browser-infrastructure attempt outcome. Both budgeted run rows closed
durably with zero open attempts and no integrity report. This keeps the
initial-window change, but it is still only a level-2 canary: same-build
standalone/paired throughput controls are required before the uncapped gate.

The immediate same-build Shop standalone control then captured 14 pages and
188 assets in the same six-minute `-j16 -p512` window, with no
browser-infrastructure outcome and clean budget shutdown. The accepted pair
captured 16 Shop pages and 178 assets, for a page-throughput ratio of 16/14
(1.14). Asset totals differ slightly with the rendered page mix, so the
comparison uses successful page completion as the stated fairness metric. The
pair is well above the initial 50% promotion floor; a longer cooldown-safe
paired control remains required before the uncapped gate.

That fresh ten-minute paired promotion control was also stable. DigitalFire
recorded 21 rate-limited attempts across 12 unique keys after its three
initial throttles, preserving the one-per-window cadence rather than a retry
fan-out. Shop captured 18 pages and 270 assets with no browser-infrastructure
attempt outcome. Both sites closed `interrupted`/`runtime-budget` with zero
open capture attempts and no partial-mirror integrity report. The bounded
promotion controls are now satisfied; the remaining release gate is one fresh
uncapped pair after a cooldown, with normal completion and integrity evidence
required for both sites.

The first uncapped attempt then rejected one remaining liveness assumption.
Its initial coordinator was externally lost after about twenty minutes, but
the persisted queue resumed correctly after managed-profile cleanup. In the
next 19m18s, DigitalFire made only 3 successful pages for 37 rate-limited
retries, and Shop made 23 successful pages for 78 rate-limited retries. The
attempts were serialized, not a worker herd, and both sites still closed
durably when interrupted; nevertheless, re-probing exactly at every
`Retry-After` kept both origins at the edge of their rate windows. That run is
rejected as the final gate. The current source exponentially lengthens an
origin's quiet period after consecutive 429s (capped at five minutes) and
resets it only after a successful document. The state-machine and real
Chromium regressions pass; the next bounded canary must show that longer quiet
periods improve recovery before another uncapped run.

That adaptive six-minute canary closed both runs cleanly and showed that the
longer quiet period can recover Shop: it completed 12 pages and 176 assets,
with successful post-quiet probes at roughly +147s and +310s. DigitalFire
captured its seed and 30 assets, then recorded three simultaneous 429s after
the seed had expanded the still-unknown origin window from two to three. Its
first serialized recovery probe at roughly +164s was also limited, extending
the next quiet period to four minutes beyond the bounded run. No document was
lost and both run rows were durable `interrupted`/`runtime-budget` records
with zero open attempts, but this is not a liveness improvement sufficient for
the uncapped gate. The experiment isolates the remaining bootstrap flaw: one
successful seed does not establish capacity for a document fan-out. The source
now keeps an origin serial until it has completed two ordinary documents, or a
successful serialized recovery probe; only then does it grow toward the
configured per-site concurrency. Focused state-machine and shared-Chromium
regressions pass. A new cooldown-safe bounded canary is required before the
final uncapped pair.

That serial-bootstrap six-minute canary preserved its intended invariant:
DigitalFire recorded exactly one post-seed 429, then single 429 recovery probes
at approximately +71s, +131s, and +252s, with quiet periods of 30, 60, 120,
and 240 seconds and no worker fan-out. Shop independently completed 10 pages
and 190 assets. Both budgeted records closed with zero open attempts and no
integrity claim. DigitalFire's next probe necessarily fell outside six minutes,
so this accepts the bootstrap change as a burst-prevention improvement but is
not yet liveness evidence. The next smallest public experiment is a fresh
ten-minute paired canary after cooldown, which can observe that probe without
turning the release gate into the development loop.

That extended ten-minute canary rejects the capped adaptive policy as a
DigitalFire liveness solution. It kept the origin strictly serial and protected
Shop, which completed 19 pages and 282 assets, but DigitalFire completed only
its seed and 30 assets. Its recovery probes at approximately +40s, +70s,
+131s, +252s, and +493s all received 429, even after a four-minute quiet
period; the fifth response selected the five-minute cap. Both runs closed
durably as `interrupted`/`runtime-budget` with zero open attempts and no
integrity claim. This is decisive evidence that retrying at or below a
five-minute quiet period does not re-establish DigitalFire capacity from this
network identity. Keep the burst-prevention and durable-shutdown work, but do
not promote this policy to the uncapped gate. Further completion testing now
requires an external-state change (a materially longer origin cooldown or a
different authorized network identity), rather than another immediate retry.

The local Chromium adversarial regression now keeps `pathological.localhost`
returning controlled `429 Retry-After: 1` responses until
`healthy.localhost` has persisted its seed plus both linked pages. It then
releases the throttle and requires both sites to finish with terminal evidence,
while checking the aggregate four-tab and per-site two-tab bounds. The test
passed in 23.57 seconds on the current source. This is deterministic fairness
evidence, not a substitute for a real paired throughput control.

The selector-level `browser_admission_round_robins_waiting_sites` check was
also mutation-verified: temporarily selecting the most recently admitted site
again made the expected peer-order assertion fail, then the round-robin
selector was restored and the check passed.

The runtime-budget fixture also now resumes its deliberately blocked slow
origin after the first bounded run. It requires the interrupted record to have
no open capture attempts and no integrity report, then requires the resumed
run to finish normally with integrity evidence. That focused Chromium test
passed in 20.95 seconds.

The closeout regression also has a busy local counterpart: 16 page workers and
64 asset workers are stopped with queued and in-flight work, then the fixture
requires an `interrupted`/`runtime-budget` run row, zero open capture attempts,
and no integrity report. It passed in 10.46 seconds after the cancellation-aware
close-watcher fix.

The four-tab aggregate-capacity fixture now also reads shared Chromium
telemetry and requires six rendered documents to create no more than six CDP
tab connections. It reached the four-tab high-water without exceeding that
churn ceiling in 19.15 seconds.

## Non-negotiable architecture

Preserve these contracts while fixing the problem:

- one managed Chromium process per `grab` invocation;
- `-j N` remains a **per-website** requested concurrency setting;
- each site keeps independent queues, SQLite state, retry state, logs, and
  finalization;
- `urlx` remains the canonical URL boundary;
- resume state remains authoritative;
- site/origin policy belongs in grab, not in shadowdriver;
- shadowdriver may be changed for genuinely generic browser transport,
  reconnect, target-lifecycle, or CDP primitives;
- the finalizer remains limited to safe WebP conversion and integrity auditing.

Do not “fix” this by launching a browser process per site, serializing all
websites, silently changing `-j16` to a global `-j16`, or dropping recoverable
429 pages.

# Development model

One iteration is:

1. state one concrete hypothesis;
2. make the smallest change that tests that hypothesis;
3. run deterministic focused tests;
4. run the local adversarial shared-browser test;
5. only if those pass, run the shortest real-world canary justified by the
   change;
6. compare the new evidence with the previous accepted iteration;
7. keep the change only if it improves the target pathology without creating a
   new one;
8. record the result and continue independently.

Do not stack several speculative scheduler/retry changes before measuring them.
A rejected hypothesis should be reverted rather than becoming permanent
complexity.

The full DigitalFire + Shop crawl is a **release gate**, not an experiment.

# First enabling change: a cooperative runtime budget

`--max-pages` already gives us a useful secondary cap, but it is not sufficient
for this work. It limits accepted page URLs; it does not bound wall-clock time
when already-accepted pages retry indefinitely. An external `kill`/Ctrl-C is
also poor experimental evidence because the current interrupt path force-stops
Chromium and can leave the crawl looking abandoned rather than intentionally
bounded.

Before doing substantive scheduler tuning, add:

```text
--max-runtime SECS
```

with `0` meaning unlimited and remaining the default.

This is an advanced operational/debugging control, not a replacement for
normal crawl completion.

## Runtime-budget semantics

The deadline applies to the whole invocation and therefore to all websites in
that invocation. Start it when site tasks are dispatched, after browser startup
and preflight.

When the deadline expires:

1. stop accepting new page discoveries and stop workers from claiming new
   queued work;
2. cooperatively cancel in-flight site work; do not wait another unbounded
   render/retry window;
3. leave unprocessed page and asset scheduler rows resumable;
4. finish or explicitly interrupt every open capture attempt so immutable
   evidence is internally consistent;
5. close each active `crawl_runs` row as an intentional bounded/interrupted
   outcome rather than leaving `status=running`;
6. record an explicit durable termination reason such as `runtime-budget`;
7. take the normal final shared-browser telemetry sample, close logs, and
   terminate the pool through the coordinator;
8. **do not run finalization/integrity auditing for a site that stopped because
   of the runtime budget**, because that mirror is intentionally incomplete.

A naturally completed site may still finalize normally even if another site is
later stopped by the batch deadline.

Keep the implementation narrow. A `termination_reason` on `crawl_runs` plus an
`interrupted`/bounded run status is preferable to teaching downstream code to
infer the reason from logs. `grab status` should make the budgeted outcome
obvious.

Add focused tests for the deadline, resumable queued work, in-flight attempt
closure, multi-site shutdown, and the rule that budgeted partial mirrors are
not finalized.

# Every experiment gets a fresh root

Never reuse a prior experimental mirror as the input to a new comparison. A
fresh `GRAB_HOME` isolates scheduler state, logs, manifests, telemetry, and
output files so results from different code revisions cannot blend together.

Use a durable experiment parent outside the repository:

```sh
export LONGCRAWL_ROOT="${LONGCRAWL_ROOT:-$HOME/.grab-longcrawl}"
SHA="$(git rev-parse --short HEAD)"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
ITER="$LONGCRAWL_ROOT/$STAMP-$SHA"
mkdir -p "$ITER"
```

Each case gets another level beneath that iteration:

```text
$ITER/
  local/        # local/synthetic integration evidence when useful
  shop/         # standalone Shop canary
  digitalfire/  # standalone DigitalFire canary, rarely needed
  pair/         # real DigitalFire + Shop paired canary
  summary.md
```

For example:

```sh
GRAB_HOME="$ITER/pair" \
  ./target/release/grab -j16 -p512 --max-runtime 360 \
  https://digitalfire.com https://shopstoriedobjects.com
```

Do not use `--force`; the root is new by construction.

`GRAB_HOME` isolates crawl evidence, **not** Chromium's persistent managed
profile, which lives under the grab cache in `$HOME/.cache`. That is intentional
for the normal canary because it matches production operation. If browser
profile/cache contamination becomes a concrete hypothesis, test it explicitly
as a separate control; do not casually vary browser identity between A/B runs.

Fresh output roots also do not reset server-side rate-limit state. DigitalFire
in particular is a stateful external system from the experiment's point of
view. Do not hammer it after every edit and then interpret a primed origin rate
limit as a code regression.

# Validation ladder

Use the cheapest gate capable of falsifying the current hypothesis. Advance to
the next level only after the previous level passes.

## Level 0 — focused deterministic tests

Target: seconds.

Run the narrowest unit/integration tests covering the code being changed. The
existing shared-browser tests in `tests/concurrent-chromium.rs` and
`tests/integration.rs` are the starting point.

Do not run formatters or linters as part of this task. Do not use an unrelated
full test suite to substitute for a missing focused regression.

## Level 1 — local adversarial shared-browser regression

Target: under 60–90 seconds.

This is the most important new test fixture. It should reproduce the *shape* of
the production failure without depending on either production website.

Use the existing local HTTP test server and one real Chromium process with two
virtual hosts:

### Healthy host

- enough linked HTML documents to keep its configured page slots busy;
- ordinary 200 responses;
- small deterministic subresources;
- short bounded document delays so concurrency is observable.

### Pathological host

- enough linked documents to keep pressure on the browser;
- an initial successful window followed by controlled HTTP 429 responses;
- `Retry-After` responses once header support is added to the test server;
- some deliberately slow document responses so target creation and navigation
  overlap;
- optionally a deterministic connection/incomplete-document fault if needed to
  exercise the browser-infrastructure circuit breaker.

The exact fixture is allowed to evolve until it reproduces the failure mode,
but it must remain deterministic and fast. Prefer a controlled local failure
over sleeping against a public website.

At minimum assert:

- the healthy site continues completing pages while the pathological site is
  throttled;
- the pathological site cannot create an unbounded per-URL retry loop;
- per-site configured browser concurrency is respected;
- aggregate active tabs never exceed the pool's current allowed capacity;
- target/CDP failure on one site does not terminate the other site's work;
- the process exits within the test deadline;
- all crawl-run and capture-attempt evidence is terminal/consistent afterward.

This test is the inner-loop oracle for fairness, origin backoff, and circuit
breaker work. If a proposed fix cannot improve this fixture, do not spend ten
minutes testing it on DigitalFire.

## Level 2 — short real paired canary

Target: about six minutes.

Only run this after Level 1 passes. Use a new root and both actual sites:

```sh
GRAB_HOME="$ITER/pair" \
  ./target/release/grab -j16 -p512 --max-runtime 360 \
  https://digitalfire.com https://shopstoriedobjects.com
```

`-p512` is a **secondary safety cap**, not the primary stopping condition. It
keeps accidental discovery growth bounded while still being high enough to get
past DigitalFire's historical early healthy period. The runtime budget is what
prevents a retry livelock from turning this into another all-day run.

Do not treat this capped mirror as a coverage or finalization acceptance test.
The canary exists to measure progress, fairness, retries, browser health, and
shutdown behavior.

If six minutes is consistently too short to reach the failure/recovery phase,
raise it deliberately to 8–10 minutes. Do not keep extending a canary merely
because a broken run has stopped making progress.

## Level 3 — controls and promotion canary

Target: tens of minutes, run occasionally rather than after every edit.

Run this when a meaningful hypothesis has survived Level 2 or when the paired
result is ambiguous.

Use fresh roots for:

1. Shop standalone;
2. DigitalFire standalone only if attribution requires it;
3. the pair.

Use the same `-j`, page cap, runtime budget, browser flags, and build for the
standalone and paired comparisons. Do not compare a 16-tab paired run to a
4-tab standalone control.

The primary fairness metric is **Shop paired throughput relative to Shop
standalone throughput over the same bounded window**. Absolute wall-clock time
on public sites is noisy; the paired/standalone ratio is more useful.

Avoid back-to-back DigitalFire runs solely to collect more samples. A fresh
filesystem root does not clear its server-side throttle window.

## Level 4 — full acceptance

Only run after the short loops are stable.

Use a fresh root, production settings, no page cap, and no runtime budget:

```sh
GRAB_HOME="$LONGCRAWL_ROOT/final-$(date -u +%Y%m%dT%H%M%SZ)-$(git rev-parse --short HEAD)" \
  ./target/release/grab -j16 \
  https://digitalfire.com https://shopstoriedobjects.com
```

This is the first stage where normal completion, finalization, integrity
reports, and complete crawl coverage are required.

# Evidence to collect on every bounded real run

Start with the human interfaces:

```sh
./target/release/grab status "$ROOT/shopstoriedobjects.com" --cpu
./target/release/grab status "$ROOT/digitalfire.com" --cpu
```

Then use `_grab/state.db` and append-only evidence for the questions `status`
does not answer directly.

For each site record at least:

- pages successfully visited during the run;
- page completions/minute over the bounded window;
- pages still queued/retry-tagged at shutdown;
- page attempt count;
- retry attempt count;
- HTTP 429 attempt count;
- browser-infrastructure/connection-dead attempt count;
- render-timeout count;
- unique page keys involved in retries;
- worst retry count for one page key;
- terminal page failures;
- peak active tabs;
- peak page/total targets;
- peak Chromium RSS;
- CDP command timeout count if exposed by telemetry;
- run status and termination reason.

Useful SQLite queries include:

```sql
SELECT outcome, COUNT(*)
FROM capture_attempts
WHERE kind='page'
GROUP BY outcome
ORDER BY outcome;

SELECT http_status, failure_kind, COUNT(*)
FROM capture_attempts
WHERE kind='page' AND outcome IN ('retry','failed')
GROUP BY http_status, failure_kind
ORDER BY COUNT(*) DESC;

SELECT key, COUNT(*) AS attempts
FROM capture_attempts
WHERE kind='page'
GROUP BY key
ORDER BY attempts DESC
LIMIT 20;

SELECT status, COUNT(*)
FROM pages
GROUP BY status
ORDER BY status;

SELECT id, status, started_at, finished_at, pages, page_errors,
       termination_reason
FROM crawl_runs
ORDER BY id DESC
LIMIT 3;
```

Adjust the last query to the final schema chosen for the runtime-budget reason.

Keep a compact per-iteration summary outside the repository, for example
`$ITER/summary.md`:

```text
SHA:
Hypothesis:
Patch:
Level 0:
Level 1:
Level 2:
Shop paired pages/min:
Shop connection-dead retries:
DigitalFire 429 retries:
DigitalFire unique throttled pages:
Peak active tabs / targets / RSS:
Shutdown evidence:
Decision: keep | revert | inconclusive
Next hypothesis:
```

The point is not paperwork. The point is to prevent an autonomous agent from
forgetting which code revision produced which external crawl evidence.

# Decision rules

A patch is not an improvement merely because the process crashes less often.
Judge the system on progress and isolation.

## Immediate rejection signals

Revert or continue debugging before promotion if any of these appear:

- Shop enters a sustained connection-dead retry loop;
- Shop makes no page progress for a long interval while the pathological site
  is consuming browser work;
- retries grow rapidly while unique retrying page keys stay nearly constant;
- a runtime-budget run leaves `crawl_runs.status='running'` or unfinished
  immutable attempts;
- active tabs exceed the configured aggregate bound;
- one site's completion still terminates the browser while another site is
  active;
- 81-byte DigitalFire rate-limit pages reappear as successful or permanently
  lost pages;
- a patch improves the paired run only by silently reducing requested
  per-website concurrency or dropping retryable work.

## Promotion signals

Promote a patch when the evidence shows all of the following:

- the deterministic pathological-host test passes repeatedly;
- Shop continues making steady progress in the real paired canary;
- Shop's paired throughput is moving toward its same-window standalone control
  rather than collapsing by orders of magnitude;
- Shop browser-infrastructure failures are absent or isolated/recovered rather
  than self-sustaining;
- DigitalFire's first 429 causes coordinated origin backoff instead of a burst
  of independent page retries;
- DigitalFire retry volume is bounded relative to the number of unique
  throttled pages and does not accelerate with runtime;
- the batch exits cleanly at the configured runtime budget and retains
  resumable state;
- browser target/CDP churn does not monotonically worsen over the canary.

Do not invent a rigid pages/min threshold before a short-window standalone
baseline exists. Prefer ratios and trend evidence. As a practical promotion
goal, paired Shop throughput should first exceed 50% of its same-window
standalone control and ultimately approach it much more closely before the full
crawl is attempted.

# Prioritized engineering hypotheses

The following is the current investigation order. It is a backlog, not a
license to implement all items at once. Test one causal hypothesis at a time.

## 1. Fair shared-browser admission/backpressure

The current site-local semaphore prevents one site from exceeding its own tab
quota, but the bad run shows that legal aggregate tab counts can still overload
target creation/CDP transport.

Investigate a coordinator-owned fair admission layer in front of render/target
creation. It should preserve per-site limits while preventing one site's target
creation or retry burst from monopolizing shared browser work. Healthy sites
must keep receiving opportunities when another site is stalled or backing off.

Do not simply raise the shared pool limit.

## 2. Browser-infrastructure circuit breaker

Repeated `ConnectionDead`/incomplete-document failures must become a site-level
recovery state, not thousands of independent URL retries.

After a small threshold of correlated browser-infrastructure failures:

- stop issuing fresh renders for the affected site;
- allow the shared browser/connection to recover or be replaced through the
  proper generic lifecycle;
- requeue affected page work without losing it;
- use bounded exponential recovery backoff;
- expose breaker open/half-open/recovered transitions in site evidence;
- keep unrelated sites running.

The breaker must distinguish an origin-specific page problem from a genuinely
dead shared browser. A shared browser replacement is process-global and must be
coordinated as such.

## 3. Origin-scoped adaptive 429 control

DigitalFire should not have sixteen workers independently discover the same
rate-limit window and then keep hammering it.

On browser main-document 429/503-style throttling:

- capture and honor `Retry-After` when present;
- maintain shared origin backoff state;
- temporarily reduce that origin's allowed in-flight navigations;
- allow cautious recovery after successful responses;
- make the backoff visible in per-site telemetry;
- never turn recoverable 429s back into permanent 81-byte loss.

This policy belongs in grab. shadowdriver should surface generic response
metadata; it should not know what DigitalFire is.

## 4. Explicit retry/liveness budget

The normal default can remain generous, but a transient condition must not be
able to create infinite useful-looking activity.

Design an explicit liveness policy for repeated transient page failure. The
runtime budget solves bounded experiments; production also needs a principled
way to stop a page/origin from spinning forever while preserving it as
resumable unresolved work rather than silently declaring success or permanent
content loss.

Use existing `--max-attempts` semantics where appropriate, but do not treat a
simple global attempt count as a substitute for origin backoff/circuit
breaking. Ten synchronized retries can still be much worse than three
well-spaced retries.

## 5. Per-site attribution

Shared Chromium snapshots are process evidence, not enough to answer which
site caused a retry/target storm.

Add the smallest useful per-site counters needed by the experiment loop:

- active/in-flight renders;
- wait time before shared-browser admission;
- target/render starts;
- browser-infrastructure failures;
- 429s and origin backoff time;
- circuit-breaker state/transitions;
- CDP timeout attribution where it can be determined honestly.

Do not duplicate the entire shared Chromium telemetry stream per site and call
that attribution.

# Full acceptance criteria

The work is complete only when all of these are true.

1. The local adversarial shared-browser regression reliably passes and fails on
   deliberately reintroduced versions of the relevant bug.
2. Runtime-budgeted experiments shut down cleanly, leave resumable state, and
   never masquerade as naturally completed/finalized mirrors.
3. Standalone Shop remains healthy.
4. In the paired workload, Shop no longer collapses into a connection-dead
   storm and its throughput remains reasonably close to the same-build
   standalone control.
5. DigitalFire produces no permanent 81-byte losses, honors adaptive origin
   backoff, and does not produce an unbounded retry stream.
6. A pathological DigitalFire origin cannot starve healthy Shop work in the
   shared browser.
7. Browser target/connection churn stays bounded enough that CDP command
   timeouts do not accumulate into a new liveness failure.
8. The uncapped two-site production run reaches normal queue drain and records
   `finished_at` correctly for both sites.
9. Both naturally completed sites run finalization and write
   `_grab/diagnostics/integrity.json`.
10. Focused tests cover fair admission, browser circuit breaking, origin 429
    control, retry/liveness behavior, runtime-budget shutdown, and resume after
    a bounded/interrupted run.

# Agent autonomy rules

An agent working from this file should proceed without asking for a human to
approve every experiment.

- Build the deterministic reproducer and bounded-run machinery first.
- Prefer local evidence over repeatedly hitting public origins.
- Make one causal change at a time.
- Keep/revert based on measured evidence, not code aesthetics.
- Preserve every experiment under a unique root; never overwrite the previous
  accepted evidence bundle.
- If a real canary is noisy, fall back to the local oracle and run a control
  rather than extending the crawl indefinitely.
- Do not wait an hour to learn that a patch failed. A known pathology appearing
  in the first few minutes is enough to reject it.
- Do not run the uncapped final workload until the promotion canaries are
  clearly healthy.
- At the end, update this document's baseline/conclusions if the diagnosis has
  materially changed; remove obsolete hypotheses rather than accumulating a
  permanent archaeology log.

The intended workflow is therefore:

```text
focused test
    ↓
local adversarial Chromium test (<90s)
    ↓
short real pair canary (~6m, fresh GRAB_HOME)
    ↓
keep or revert
    ↺
periodic standalone/pair promotion controls
    ↓
one final uncapped two-site crawl
```

That loop, not the all-day crawl, is the unit of engineering progress.
