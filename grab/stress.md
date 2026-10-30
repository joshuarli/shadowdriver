# Shadowdriver CDP Concurrency, Contention, and 256-Tab Stress Plan

> Superseded historical plan and measurements, last updated in 2026-08. Its Grab commands target an earlier test layout; use [current Chromium docs](docs/chromium.md) and [development commands](docs/development.md).

Work across these sibling repositories:

* `shadowdriver` — browser/CDP implementation
* `grab` — real consumer and end-to-end golden crawler suite

`grab` currently depends on `shadowdriver` using a sibling path dependency, so changes should be developed and validated together.

## Goal

Harden and optimize Shadowdriver's Chromium/CDP transport so that large Grab crawls can reliably run with 32–256 simultaneous browser pages without CDP lock contention, response loss, pathological `Network.getResponseBody` behavior, or output nondeterminism.

Performance must be measured rather than assumed.

The final implementation must be validated at three levels:

1. Shadowdriver transport/unit correctness.
2. Shadowdriver real-Chromium concurrency/performance stress tests.
3. Grab's real `grab/tests/test_golden.py` end-to-end suite, including a fixture capable of actually sustaining 32–256 simultaneous Chromium tabs.

## Critical Current-State Correction

Do not begin by implementing a multi-connection CDP pool.

Current Shadowdriver already does this:

```text
Chromium process
    |
    +-- browser/control CdpConnection
    |
    +-- tab render A -> dedicated CdpConnection
    +-- tab render B -> dedicated CdpConnection
    +-- tab render C -> dedicated CdpConnection
    ...
```

`Pool::create_tab()`:

1. creates a target with the control connection,
2. reads `browser_ws_url`,
3. calls `CdpConnection::connect()` again,
4. attaches that target to the new connection,
5. uses that dedicated connection for the life of the tab.

Therefore `--browser-pages 64` can already result in roughly 64 independent tab CDP WebSockets plus the browser control connection.

Preserve this architecture unless benchmarks demonstrate a compelling reason to change it.

The observed warnings instead point at the implementation of each individual `CdpConnection`.

Current relevant state:

```rust
struct CdpInner {
    next_id: AtomicU64,
    next_handler_id: AtomicU64,
    pending: Mutex<FxHashMap<u64, Pending>>,
    handlers: Mutex<FxHashMap<String, Vec<RegisteredHandler>>>,
    dead: AtomicBool,
}
```

Every command inserts into `pending`.

Every response removes from `pending`.

More seriously, the receive path currently uses `try_lock()`, and on contention spawns a retry task which gives up after 100 ms and can literally:

```text
dropping delayed CDP response after bounded lock wait
```

Events have a similar delayed/drop path.

That is a correctness hazard and should be eliminated.

There is another important source of pressure: each tab may concurrently issue many:

```text
Network.getResponseBody
```

commands. These can carry large JSON/base64 payloads through the tab's WebSocket. The global body semaphore currently has capacity equal to browser workers, so one tab may potentially consume a large fraction of those permits and stuff many bulk responses through one ordered transport.

The work below should address both problems.

---

# Global Constraints

* Keep the current async/runtime philosophy. Do not introduce Tokio.
* Do not add `dashmap`, `parking_lot`, or another large synchronization dependency merely to solve this.
* Prefer small purpose-built stdlib synchronization structures.
* Do not change browser capture semantics or golden output merely for performance.
* Do not weaken timeout/error handling.
* A CDP response or event must never be discarded merely because an internal mutex happened to be contended.
* Preserve dedicated tab transport isolation.
* Keep the browser control connection separate from tab traffic.
* Do not increase Grab's default concurrency as part of this work. First prove 32/64 behavior; default tuning can be a subsequent decision.
* Do not optimize only microbenchmarks. Grab's golden suite is the final acceptance environment.
* Use release builds for performance comparisons.
* Record exact Shadowdriver commit, Grab commit, Chromium version, hardware, and benchmark settings with results.
* Build the performance harness before changing the synchronization implementation, so the same harness can establish the baseline.

---

# Phase 1 — Establish an Observable Baseline

Before changing `pending` or handler synchronization, add enough instrumentation to determine exactly where CDP time is being spent.

## Shadowdriver: transport metrics

Introduce focused CDP transport telemetry.

Suggested public aggregate shape:

```rust
pub struct CdpStats {
    pub connections_created: u64,
    pub tab_connections_created: u64,
    pub live_connections: u64,
    pub live_connections_high_water: u64,

    pub commands_started: u64,
    pub commands_completed: u64,
    pub commands_timed_out: u64,

    pub pending_commands: u64,
    pub pending_commands_high_water: u64,

    pub pending_lock_contentions: u64,
    pub pending_lock_wait_ns: u64,
    pub pending_lock_max_wait_ns: u64,

    pub handler_lock_contentions: u64,
    pub handler_lock_wait_ns: u64,
    pub handler_lock_max_wait_ns: u64,

    pub messages_sent: u64,
    pub messages_received: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub largest_received_message_bytes: u64,

    pub write_queue_depth: u64,
    pub write_queue_high_water: u64,

    pub response_body_commands: u64,
    pub response_body_bytes: u64,
    pub response_body_in_flight: u64,
    pub response_body_in_flight_high_water: u64,

    pub json_parse_ns: u64,
    pub json_parse_max_ns: u64,

    pub dropped_responses: u64,
    pub dropped_events: u64,
}
```

The precise public naming may be adjusted to fit existing conventions, but preserve the information.

Do not put a heavyweight histogram implementation into Shadowdriver.

Use counters, cumulative duration, high-water marks, and max latency. Performance harnesses can calculate elapsed throughput externally.

### Connection identity

Give each `CdpConnection` an internal monotonically increasing connection ID and role:

```rust
enum CdpConnectionRole {
    BrowserControl,
    Tab,
}
```

This should make tracing understandable:

```text
connection_id=17 role=tab
```

Pool-level statistics should aggregate completed/retired tab connections too. Do not lose all metrics when a tab connection is dropped.

A simple shared metrics registry owned by `Pool` is sufficient. Connection creation is rare enough that the registry itself does not need an exotic lock-free implementation.

### Instrument the writer

The existing unbounded write channel should have explicit queue-depth accounting:

* increment immediately before successful enqueue,
* decrement when writer consumes the item,
* track high-water,
* count bytes/messages actually written.

Do not infer transport saturation solely from command RTT.

### Instrument the reader

For every complete WebSocket message:

* count payload bytes,
* update largest message,
* separately measure JSON parse time,
* count received messages.

Large `Network.getResponseBody` responses should therefore become visible immediately.

### Categorize commands cheaply

Do not retain arbitrary method strings forever in metrics.

At minimum distinguish:

```rust
enum CdpCommandClass {
    ResponseBody,
    Other,
}
```

Store the class and command start time inside `Pending`.

This allows response-body RTT/traffic to be separated from normal control traffic without creating a cardinality explosion.

## Extend `ChromiumStats`

Add aggregate CDP transport telemetry to `ChromiumStats`.

Also add:

```rust
pub active_tab_high_water: usize
```

Maintain this from the actual active-tab lifecycle rather than hoping a 5-second sampling interval happens to catch peak concurrency.

## Grab telemetry

Grab already persists periodic Chromium resource snapshots to:

```text
_grab/chromium.log
```

Extend this existing output rather than inventing another performance-log subsystem.

Include the important aggregate CDP fields in the summary rows:

* active tab current/high-water
* live CDP transports/current/high-water
* commands
* pending high-water
* lock contention count/wait/max
* bytes sent/received
* largest message
* write queue high-water
* body commands/body bytes/body high-water
* JSON parse time/max
* command timeouts
* dropped responses/events

Also make Grab take **one final Chromium stats snapshot immediately before browser termination**. The current 5-second periodic sampler can miss short but intense crawls.

The final snapshot is essential for golden stress tests.

## Baseline benchmark

Once instrumentation exists but before synchronization changes, commit that state.

This commit is the baseline.

Run and record:

```bash
cd shadowdriver
cargo test
cargo test --release --test chromium_tabs -- --ignored --nocapture --test-threads=1
```

Then establish the new stress benchmark described later in this plan and run it against this baseline commit.

The optimization work must be compared against this instrumentation baseline, not against subjective impressions.

---

# Phase 2 — Replace the Global Per-Connection Pending Mutex Hotspot

Do not replace it with an async mutex.

The critical sections are tiny and contain no `.await`; a synchronous mutex is appropriate.

The problem is unnecessary global contention and the current drop-on-contention fallback.

## Introduce `PendingRegistry`

Replace:

```rust
Mutex<FxHashMap<u64, Pending>>
```

with a fixed power-of-two sharded structure.

For example:

```rust
const CDP_PENDING_SHARDS: usize = 32;

struct PendingRegistry {
    shards: [Mutex<FxHashMap<u64, Pending>>; CDP_PENDING_SHARDS],
}
```

If Rust initialization ergonomics make a boxed slice materially cleaner, use that instead.

Shard by command ID:

```rust
id as usize & (CDP_PENDING_SHARDS - 1)
```

Keep the shard count a power of two and assert the invariant.

Expose focused operations:

```rust
impl PendingRegistry {
    fn insert(&self, id: u64, pending: Pending);
    fn take(&self, id: u64) -> Option<Pending>;
    fn drain(&self) -> Vec<Pending>;
    fn len(&self) -> usize;
}
```

The map implementation must remain private.

## Never wake a response waiter while holding the shard mutex

Current resolution conceptually does:

```text
lock map
remove pending
send oneshot
unlock map
```

Change the shape to:

```text
lock shard
remove pending
unlock shard

resolve/send pending
```

The lock protects only the map mutation.

The oneshot wakeup happens after the guard has been dropped.

Do the same for connection-failure draining.

## Delete the response-dropping retry path

Remove the entire pattern:

```rust
if let Ok(mut pending) = try_lock() {
    ...
} else {
    spawn(async {
        retry for 100 ms;
        eventually drop response;
    });
}
```

A received valid CDP response must not disappear because of temporary application lock contention.

The reader should simply perform a bounded tiny synchronous shard lookup/removal.

Instrumentation will prove whether this ever blocks for an unacceptable duration.

If, after sharding and shortening the critical section, a shard still exhibits pathological waits, investigate the cause rather than reintroducing response dropping.

## Timeout race correctness

There is a legitimate race:

1. command timeout fires,
2. pending entry is removed,
3. response arrives immediately afterward.

Define this explicitly:

* timeout removal winning means the later response is an expected orphan,
* it must not be counted as an internal "dropped response" correctness failure,
* record it separately if useful as `late_responses`,
* it must never be delivered to a different command.

Add tests around this race.

---

# Phase 3 — Fix CDP Handler Locking

The event-handler registry deserves the same treatment.

The current handler dispatch path takes the handler mutex, clones matching handlers, and dispatches from a function called while the guard is still alive.

Do not execute callbacks while holding `cdp.handlers`.

Implement the equivalent of:

```rust
fn snapshot_handlers(
    handlers: &Mutex<FxHashMap<String, Vec<RegisteredHandler>>>,
    method: &str,
) -> Vec<Arc<dyn Fn(CdpEvent) + Send + Sync>> {
    let guard = lock(...);
    guard
        .get(method)
        .map(...)
        .unwrap_or_default()
}
```

Then:

```rust
let handlers = snapshot_handlers(...);
// lock is gone

for handler in handlers {
    handler(event.clone());
}
```

Remove the current 100 ms retry-and-drop event fallback.

A CDP event must not be lost because another thread is adding/removing a handler.

This should also make handler callbacks free to trigger unrelated Shadowdriver operations without an accidental lock inversion.

## Tests

Add focused tests proving:

* registering/removing handlers concurrently is safe,
* dispatch does not hold the registry lock while executing callbacks,
* a callback can cause another handler-registry operation without deadlocking,
* all generated events are observed exactly as expected under contention,
* no event-drop counter increments.

---

# Phase 4 — Control Bulk `Network.getResponseBody` Pressure Per Tab

Do not assume that more concurrent body commands on one socket means more throughput.

Each tab already has its own independent WebSocket.

Within one tab, multiple huge `Network.getResponseBody` replies still share one ordered TCP/WebSocket stream and one serial message parser.

The correct topology is likely:

```text
64 active tabs
    x
small bounded body concurrency per tab
```

rather than:

```text
one unlucky tab consumes all 64 body permits
```

## Introduce a per-tab body limiter

Retain the existing pool/global body semaphore as an overall bound.

Add a second limiter scoped to each tab/render transport.

The body-read path should require both:

```text
global body permit
+
tab-local body permit
```

Do not expose another Grab CLI flag yet.

Make the Shadowdriver value explicit and testable in backend options or a small transport-tuning structure so the benchmark can sweep it without source edits.

Candidate values to benchmark:

```text
1
2
4
8
```

The production value must be selected from data.

I expect 2 or 4 to be sensible, but do not encode that expectation as a conclusion.

## Fairness

A page with 100 images must not monopolize every global body-read permit while unrelated tabs wait to perform small asset captures.

Per-tab bounding should naturally provide this fairness.

## Metrics

Track both:

* global body reads in flight/high-water
* per-tab maximum observed body reads in flight

This lets the benchmark prove that the limiter is actually active.

## Landing criterion

Only change the production body-concurrency default if the benchmark demonstrates a benefit.

If 1/2/4/8 are statistically indistinguishable, prefer the simplest conservative value and document the result.

---

# Phase 5 — Real Chromium Stress Harness in Shadowdriver

The existing `tests/chromium_tabs.rs` proves four independent concurrent tabs. Keep that test.

Add a separate ignored test:

```text
tests/chromium_stress.rs
```

It must use real local Chromium and the normal `Pool`.

Do not mock CdpConnection.

## Workload

Create a deterministic local fixture with:

* at least 128 distinct page URLs,
* JavaScript-rendered per-page identity,
* query-distinct image requests so Chromium cannot satisfy every page from one cache entry,
* multiple image requests per page,
* enough image payload to exercise `Network.getResponseBody`,
* a short deterministic browser-side delay so many tabs coexist rather than completing before later tabs are created.

One physical page fixture may safely serve many query variants:

```text
/page.html?id=0
/page.html?id=1
...
```

The local server can serve the same file because routing already ignores query strings for file lookup.

JavaScript should read the query parameter and produce page-specific rendered output.

Likewise create asset URLs such as:

```text
/payload.svg?page=17&slot=0
/payload.svg?page=17&slot=1
```

so each tab creates genuinely distinct browser network traffic while all requests can still resolve to one checked-in fixture file.

A moderately large textual SVG is preferable to adding large opaque binary fixtures.

## 32-tab performance test

Add:

```rust
#[test]
#[ignore = "requires local Chromium; performance stress"]
fn chromium_stress_32_tabs()
```

Requirements:

* `workers = 32`
* `collect_assets = true`
* zero artificial Shadowdriver settle unless the fixture itself requires it
* complete the entire 128-page workload
* validate every page's unique browser-generated marker
* validate captured asset bodies
* no protocol errors
* no command timeouts
* no dropped responses
* no dropped events
* pending count returns to zero
* active-tab high-water reaches the requested concurrency

If it cannot actually reach 32 active tabs, increase the fixture's deterministic hold interval. Do not weaken the assertion until a supposedly 32-tab test only reaches 12.

## 64-tab stability test

Add the equivalent:

```rust
chromium_stress_64_tabs()
```

This is primarily a robustness/soak test.

It must actually reach 64 active tabs.

It must have the same zero-loss correctness assertions.

## Benchmark output

Print a compact summary suitable for copying into the performance document:

```text
tabs=32
pages=128
elapsed_ms=...
pages_per_second=...
active_tabs_high_water=...
cdp_connections_high_water=...
commands=...
pending_high_water=...
pending_lock_contentions=...
pending_lock_wait_ms=...
pending_lock_max_wait_us=...
body_commands=...
body_bytes=...
body_inflight_high_water=...
largest_message_bytes=...
json_parse_ms=...
json_parse_max_us=...
timeouts=0
dropped_responses=0
dropped_events=0
```

Do not add Criterion solely for this.

Use `Instant` and the telemetry already being added.

## 256-tab acceptance and process-overhead baseline

256 configured workers are meaningful only when the fixture exposes at least
256 renderable pages. Both stress harnesses therefore use:

```text
pages = max(128, tabs)
```

At 256 tabs this is a 256-page workload. The fixture holds that one complete
wave with a deterministic browser-side response. A 128-page corpus at 256
tabs is invalid: it cannot reach the requested high-water mark.

The exact acceptance run can be slow because Chromium target creation and the
dedicated DevTools WebSocket attach are real work. Do not make it the first
diagnostic. Run the bounded probe first:

```bash
cd ../shadowdriver
cargo test --release --test chromium_stress chromium_stress_256_tab_capacity_probe \
  -- --ignored --exact --nocapture
```

It observes 20 seconds, uses `Pool::chromium_live_stats()` (no Chromium/CDP
command), prints active-tab and transport high-water marks, then terminates the
managed browser. `Pool::chromium_stats()` remains the rich target/process
snapshot, but now has a five-second bound so telemetry cannot stall final
shutdown under a saturated control transport.

Run the direct transport test with:

```bash
cd ../shadowdriver
cargo test --release --test chromium_stress chromium_stress_256_tabs \
  -- --ignored --nocapture
```

Run Grab's two-capture correctness test with:

```bash
cd ../grab
cargo test --release --test golden golden_cdp_stress_256 \
  -- --ignored --nocapture --test-threads=1
```

The Grab test retains the existing exact correctness contract: every rendered
marker and asset is present, both captures are deterministic, integrity is
clean, active-tab high-water is exactly 256, and final pending/timeouts/drops/
late responses are zero.

### Rustybench baseline

`tests/chromium_stress.rs` is the opt-in one-sample external-process
baseline. It runs the same 256-page/256-tab workload for a fixed 20-second
capacity window, then sends Grab SIGINT and verifies its normal interrupt exit.
Rustybench records elapsed benchmark time; the benchmark writes a companion
`chromium-256-overhead.json` in its preserved temporary output. The report
separates the Grab host process (which necessarily includes in-process
Shadowdriver) from the managed Chromium process tree. It does not pretend the
two Rust components are separable at the OS-process level, and it is a
resource baseline rather than a crawl-correctness result.

Build the executable once, then create a fast baseline:

```bash
cargo build --release --bin grab
cargo run --manifest-path ../rustybench/Cargo.toml -- baseline \
  --root . \
  --baseline /tmp/grab-chromium-256-rustybench.json \
  --fast -- \
  cargo bench --bench chromium_stress -- --ignored
```

The companion report contains:

* peak RSS and cumulative CPU seconds for `grab_plus_shadowdriver`, sampled
  from the Grab parent PID, excluding Chromium;
* peak RSS and cumulative CPU seconds for the managed Chromium PID plus its
  observable descendants on macOS;
* workload cardinality, observation window, and method notes.

On macOS, Rustybench's generic `process_resources` JSON remains explicitly
unsupported; do not reinterpret its null fields as zero. The companion report
uses the same OS resident/CPU sources as Shadowdriver's Chromium telemetry.

### Startup-stage and process-economics findings (2026-08-29)

The harness now records startup as five distinct `RenderStage` values:
`tab_startup_queue`, `target_create`, `tab_websocket_connect`,
`target_attach`, and `target_preparation`. The legacy `target_creation`
aggregate remains for compatibility. `ChromiumTabStartupStats` also exposes
the aggregate timing and occupancy from a CDP-free `chromium_live_stats()`
snapshot, so this evidence remains available when Chromium's control transport
is too busy for `SystemInfo.getProcessInfo`.

On `macos-aarch64-10-32gb`, a fresh 256-page/256-worker direct probe was held
for eight seconds at each startup-ramp point. The direct probe uses the
stress-only `--renderer-process-limit=512` setting; it does not establish
default-crawl memory economics.

| Startup ramp | Active tabs | Tab CDP connections | `Target.createTarget` cumulative | WebSocket-connect cumulative | Result |
| ---: | ---: | ---: | ---: | ---: | --- |
| 8 | 12 | 14 | 17.176 s | 23.658 s | 12 completed startups |
| 16 | 0 | 0 | 62.880 s | 0 s | no startup reached WebSocket connect |
| 24 | 0 | 0 | 63.013 s | 0 s | no startup reached WebSocket connect |
| 32 | 0 | 0 | 62.190 s | 0 s | no startup reached WebSocket connect |

All four points had zero command timeouts, dropped responses/events, and late
responses. At ramps 16–32, the pending-command high-water equalled the ramp
and the only completed startup timing was `Target.createTarget`. The first
hard bottleneck is therefore the shared browser-control target-creation path;
the dedicated tab WebSocket topology has not yet entered the failing path.
This is not sufficient evidence to call it an immutable Chromium limitation:
Shadowdriver chooses the target-creation burst size, and a bounded ramp of 8
is materially more productive on this host than 16–32.

The ramp-8 direct point used 22 Chromium processes and 2,643,181,568 bytes
(2.46 GiB) RSS for 12 active tabs—about 220,265,130 bytes (210 MiB) per active
tab at that instant. That is an instantaneous capacity figure, not a stable
per-tab allocation model.

The productive ramp of 8 is now Shadowdriver's production default, rather
than a benchmark-only environment override. `SHADOWDRIVER_TAB_STARTUP_CONCURRENCY`
remains available only to make diagnostic comparisons such as the 8/16/24/32
sweep explicit. Rustybench therefore measures the production startup policy.
It enables `GRAB_STRESS_LIVE_TELEMETRY=1`, which emits
`_grab/chromium-live.tsv` every 100 ms using only CDP-free pool state. The
external benchmark joins those samples to a 100 ms macOS process-tree sampler
and reports process/RSS economics at the highest observed active-tab count.

| Renderer policy | Active tabs observed | Chromium peak RSS | RSS at peak active tabs | Grab + Shadowdriver peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Default | 18 | 3,203,137,536 bytes (2.98 GiB) | 177,952,085 bytes/tab (170 MiB) | 56,819,712 bytes (54 MiB) |
| `--renderer-process-limit=512` | 14 | 3,135,471,616 bytes (2.92 GiB) | 49,927,899 bytes/tab at a transient 6-process sample | 45,760,512 bytes (44 MiB) |

Both samples took about 22.1 seconds. The renderer-limit comparison is not a
decision signal yet: its runs reached different active-tab counts and the
renderer process tree changed quickly around the sampled peak. It does show
that the 512 cap did not remove the target-creation bottleneck; retain it only
as a stress experiment, not as a production setting.

The production policy is fixed only when the full 256-tab correctness soak
passes with this default. Follow-up tuning may sweep around 8 (for example
4/6/8/10/12) with repeated samples, but must not replace that acceptance run.
Only after target creation is no longer the dominant stage is a
shared/multiplexed tab-CDP transport experiment justified.

### Production-default validation (2026-08-29)

`DEFAULT_CONCURRENT_TAB_STARTUPS` is now 8 in
`../shadowdriver/src/chromium.rs`. It limits only concurrent target startup;
the configured page-worker count is still 32, 64, or 256. A focused unit test
locks that default for 1, 8, 32, and 256 workers, and the Rustybench baseline
no longer injects an environment override.

With no `SHADOWDRIVER_TAB_STARTUP_CONCURRENCY` override, a fresh 256-worker,
eight-second bounded probe recorded an effective limit of 8, eight active
tabs, eight completed startups, and no startup failures. Chromium reported
zero command timeouts, dropped responses/events, and late responses. A
32-worker, 60-second bounded probe reached the exact 32-tab high-water with
38 completed startups and the same zero transport-error counters. At that
point its Chromium process tree was 38 processes and 4,731,224,064 bytes
(4.41 GiB) RSS, or 147,850,752 bytes (141 MiB) per active tab.

The apparent 32-tab completion tail was traced to the harness, not Chromium:
it applied `pages = max(128, tabs)` to exact runs as well as bounded probes. A
requested 32-tab correctness run therefore queued 128 pages and waited through
four fixture-hold waves. Exact runs now use exactly one page per requested tab;
only bounded probes retain the fixed 128-page pressure corpus.

Under that corrected contract, the exact 32-tab capture passed with the
test-only `SHADOWDRIVER_STRESS_HOLD_SECONDS=90` hold: 32 pages completed in
109.569 seconds, `active_tabs_high_water` was exactly 32, 937 CDP commands
ran, 181 body reads transferred 12,705,097 bytes, and every timeout, dropped
response/event, and late-response counter was zero. The direct harness no
longer injects `SHADOWDRIVER_RENDERER_PROCESS_LIMIT=512`; the same 32-tab run
under the normal renderer policy also passed in 112.163 seconds with a 32-tab
high-water, 939 commands, 183 body reads / 12,876,293 bytes, and zero timeout,
dropped-response/event, or late-response counters. The full 256-tab exact soak
was started under those same production policies, but was stopped after two
minutes before its first fixture hold could release: 245 matching Chromium
processes already consumed 27,732,576 KiB (26.45 GiB) RSS on the 32 GiB host.
The test cleanup confirmed no browser process remained. It is therefore an
unpassed capacity limit, not a 256-tab correctness result or a browser timeout.
This is not yet a complete 256-tab correctness fix.

---

# Phase 6 — Upgrade Grab's Existing Golden Harness for Concurrency

`grab/tests/test_golden.py` is the final acceptance surface.

Existing captures currently hardcode:

```text
--workers 1
--asset-workers 1
--browser-pages 1
```

Refactor this without changing the default golden behavior.

## Introduce explicit golden concurrency

Use a small type such as:

```rust
#[derive(Clone, Copy)]
struct GoldenConcurrency {
    page_workers: usize,
    asset_workers: usize,
    browser_pages: usize,
}
```

with:

```rust
const SERIAL_GOLDEN: GoldenConcurrency = GoldenConcurrency {
    page_workers: 1,
    asset_workers: 1,
    browser_pages: 1,
};
```

Existing correctness goldens continue using `SERIAL_GOLDEN`.

`run_capture()` must take concurrency explicitly instead of hiding worker settings internally.

## Allow whole-suite high-concurrency replay

Support an opt-in environment override for the existing frozen fixtures, for example:

```text
GRAB_GOLDEN_JOBS=32
GRAB_GOLDEN_JOBS=64
```

When present, set:

```text
page_workers = N
browser_pages = N
asset_workers = N
```

Do not use Grab's `-j` multiplication behavior because that would make 64 page workers implicitly become 256 asset workers and muddy the test.

The ordinary environment with no variable must remain exactly 1/1/1.

This lets the entire existing suite be replayed under a highly concurrent scheduler while retaining the same expected snapshots.

Because the existing largest fixture has only 15 pages, this is useful for concurrency correctness but is **not sufficient as the real 64-tab stress workload**.

---

# Phase 7 — Add a Dedicated High-Fanout Grab Golden Stress Fixture

Add a new fixture under the existing golden fixture tree specifically for concurrency stress.

Suggested name:

```text
tests/fixtures/golden/cdp-stress/
```

Follow the repository's actual fixture naming/layout conventions.

## Fixture topology

Use one seed page containing at least 128 distinct links:

```text
/page.html?id=000
/page.html?id=001
...
/page.html?id=127
```

A single checked-in `page.html` serves all query variants.

Each page must execute JavaScript that:

1. reads its own `id`,
2. injects a visible unique marker such as:

```text
Rendered stress page 073
```

3. creates at least two query-distinct image URLs,
4. keeps the page logically active for a short deterministic period.

Example conceptual asset URLs:

```text
/assets/payload.svg?page=073&slot=0
/assets/payload.svg?page=073&slot=1
```

The SVG should be large enough that the aggregate test transfers tens of MiB through `Network.getResponseBody`, not just a few kilobytes.

Do not make the fixture hundreds of MiB on disk. Query variation lets one checked-in payload generate distinct network responses.

## Explicit proof that Chromium was used

The stress test must not merely infer browser usage from configuration.

The source HTML must **not** contain the final rendered marker.

After Grab completes, every captured page must contain the JavaScript-generated marker.

Also verify the captured output has undergone the same script removal/finalization expected by ordinary golden tests.

That proves the path passed through actual Chromium rendering.

## Stress tests in `grab/tests/test_golden.py`

Add:

```rust
#[test]
#[ignore = "requires Chromium; 32-tab stress"]
fn golden_cdp_stress_32()
```

and:

```rust
#[test]
#[ignore = "requires Chromium; 64-tab stress"]
fn golden_cdp_stress_64()
```

Run with:

```text
workers       = 32 / 64
browser_pages = 32 / 64
asset_workers = 32 / 64
```

Use BFS so the seed fanout fills the queue immediately.

Do not use the ordinary 1500 ms Grab settle delay for this synthetic stress fixture. The fixture itself should provide the deterministic overlap interval.

## Preserve the golden philosophy

Each stress run should still validate:

* expected page count
* expected asset count
* no live-origin references
* integrity/finalization success
* no fixture egress
* no browser failures
* no asset failures
* deterministic output
* `grab diff --check`

Run two captures at the same concurrency and require:

```text
capture A == capture B
```

using the existing snapshot normalization and `grab diff --check` machinery.

The stress workload does not need a huge manually checked-in `expected/` directory if doing so would duplicate 128 near-identical pages. It is acceptable for this particular stress test to use structural expectations plus A/B deterministic comparison. Keep the existing small golden fixtures as the canonical checked-in expected-output corpus.

## Prove actual concurrency

Read the final `_grab/chromium.log` snapshot and assert:

For the 32-tab test:

```text
active_tab_high_water == 32
```

For the 64-tab test:

```text
active_tab_high_water == 64
```

If the fixture finishes too quickly to hit the requested value, fix the fixture so it sustains the overlap.

Do not merely assert that `--browser-pages 64` appeared in config.

Also require approximately the expected number of tab CDP connections to have existed.

This is the key test that proves we truly exercised the intended transport topology.

---

# Phase 8 — Performance Comparison

Performance validation must be done against the instrumentation-baseline commit produced in Phase 1.

Do not compare debug builds.

## Shadowdriver matrix

Run the same real Chromium stress workload at:

```text
tabs: 1, 8, 32, 64
```

The primary optimization comparison is 32.

64 is primarily a stability/scaling boundary.

For each candidate implementation, run enough repetitions to avoid trusting one noisy sample. Use the median wall-clock result.

Record:

* total elapsed
* pages/sec
* p50/p95 page duration if easily available
* CDP commands
* CDP bytes
* pending high-water
* pending contention count
* cumulative pending wait
* max pending wait
* writer queue high-water
* body concurrency high-water
* JSON parsing cost
* command timeouts
* dropped response/event counts
* peak browser RSS
* active tab high-water

## Body-concurrency sweep

At 32 tabs, test per-tab body limits:

```text
1
2
4
8
```

Choose the production value based on measured end-to-end throughput and control-command latency.

A value that makes bulk bodies a few percent faster while badly worsening normal CDP command tail latency is not a win.

## Performance acceptance

Required correctness:

```text
command_timeouts   = 0
dropped_responses  = 0
dropped_events     = 0
pending_at_end     = 0
```

Required lock behavior:

* no `cdp.pending` acquisition delayed by tens of milliseconds under the controlled stress workload,
* no response/event retry tasks because those code paths should no longer exist,
* pending-lock cumulative wait should fall dramatically from baseline.

Performance gates:

* single-tab median throughput must not regress by more than 5% versus baseline,
* 32-tab median throughput must not regress by more than 5% versus baseline,
* preferably demonstrate a measurable improvement at 32 tabs,
* if a claimed optimization does not improve either throughput, tail latency, or contention metrics, do not describe it as a performance optimization,
* 64 tabs must complete reliably even if throughput plateaus because Chromium itself becomes the bottleneck.

A synchronization change that delivers little wall-clock improvement but removes response loss and reduces lock wait to near zero is still worth keeping as a correctness/hardening improvement. Document it accurately.

Do not invent a performance victory.

---

# Phase 9 — Evaluate WebSocket Reuse Only if the Data Justifies It

Current Shadowdriver creates a fresh dedicated WebSocket for each fresh tab/render.

That means a 10,000-page crawl can perform roughly 10,000 WebSocket handshakes even though only `browser_pages` tabs are active simultaneously.

Instrument connection creation/handshake time during Phase 1.

If and only if the measurements show connection churn is material — e.g. a meaningful fraction of total browser acquisition/target creation time — evaluate reusable tab transport slots.

Possible later architecture:

```text
Pool
  control connection
  reusable tab transport slots, max = browser_pages

render:
  acquire slot
  create target
  attach target on slot connection
  render
  detach/close target
  prove zero handlers/pending work remain
  return healthy connection to slot pool
```

This is more subtle than the pending-map work because connection reuse requires proving session/handler cleanup.

Do **not** implement it speculatively.

If handshake cost is negligible, explicitly record that finding and leave the current one-socket-per-render lifecycle alone.

---

# Phase 10 — Documentation

Update Shadowdriver's durable architecture documentation, especially `ASYNC.md` or the appropriate existing document.

Document these invariants:

```text
1. One browser/control CDP transport exists per Chromium process.
2. Each simultaneously rendered page receives an independent tab CDP transport.
3. Command IDs are unique within one CdpConnection.
4. Pending response state is sharded and never held across waiter wakeups.
5. Valid incoming responses/events are never dropped because of application lock contention.
6. Event callbacks execute outside the handler-registry lock.
7. Bulk Network.getResponseBody commands are bounded globally and per tab.
8. Browser concurrency and CDP transport concurrency are intentionally related but not identical concepts.
```

Add a small performance report, for example:

```text
docs/cdp-performance.md
```

Include:

* date
* hardware
* OS
* Chromium product/version/revision
* baseline Shadowdriver commit
* optimized Shadowdriver commit
* Grab commit
* workload definition
* 1/8/32/64 results
* body-concurrency sweep
* before/after contention metrics
* conclusions
* any remaining bottleneck

Do not leave benchmark conclusions buried only in terminal output.

---

# Required Verification

Run normal Shadowdriver verification first:

```bash
cd shadowdriver
cargo fmt --check
cargo clippy --all-targets --all-features
cargo test
```

Then real Chromium tests serially:

```bash
cargo test --release --test chromium_tabs \
  -- --ignored --nocapture --test-threads=1

cargo test --release --test chromium_stress \
  -- --ignored --nocapture --test-threads=1
```

Then Grab:

```bash
cd ../grab
cargo fmt --check
cargo clippy --all-targets
cargo test
```

Run the ordinary frozen Chromium goldens exactly as before:

```bash
cargo test --release --test golden \
  -- --ignored --nocapture --test-threads=1
```

Replay the existing golden corpus at 32:

```bash
GRAB_GOLDEN_JOBS=32 \
cargo test --release --test golden \
  golden_ \
  -- --ignored --nocapture --test-threads=1
```

Replay it at 64:

```bash
GRAB_GOLDEN_JOBS=64 \
cargo test --release --test golden \
  golden_ \
  -- --ignored --nocapture --test-threads=1
```

Then run the dedicated real-concurrency acceptance tests individually:

```bash
cargo test --release --test golden \
  golden_cdp_stress_32 \
  -- --ignored --nocapture --test-threads=1

cargo test --release --test golden \
  golden_cdp_stress_64 \
  -- --ignored --nocapture --test-threads=1
```

Inspect their resulting Chromium statistics and ensure the high-water assertions prove that the tests really reached 32 and 64 simultaneous tabs.

Also inspect test stderr/logs and fail the work if any of these appear:

```text
dropping delayed CDP response
dropping delayed CDP event
command timed out
CDP reader loop exited
synchronous mutex acquisition was delayed
```

A simple incidental `try_lock()` contention diagnostic should itself be reconsidered after the synchronization redesign; warnings should represent actionable pathological waits rather than harmless nanosecond-scale races.

---

# Completion Criteria

This project is complete only when all of the following are true:

* current dedicated-per-tab CDP architecture is preserved or any deviation is justified by benchmark data;
* received CDP responses can no longer be discarded because the pending registry was temporarily locked;
* received CDP events can no longer be discarded because the handler registry was temporarily locked;
* callbacks execute outside the handler mutex;
* pending command synchronization is measurably low-contention at 32/64 tabs;
* bulk response-body traffic has explicit per-tab fairness/bounding;
* Shadowdriver has real Chromium 32- and 64-tab stress coverage;
* Grab's normal golden tests still pass unchanged at their default serial configuration;
* Grab's existing golden corpus passes when replayed with high configured concurrency;
* the dedicated Grab stress golden demonstrably reaches 32 and 64 simultaneous real Chromium tabs;
* two high-concurrency captures remain byte/semantically deterministic according to the existing golden normalization and `grab diff --check`;
* no page, response, or event is lost under stress;
* performance has been benchmarked before and after using the same harness;
* no claimed performance improvement is made without numbers;
* durable architecture and benchmark findings are documented.

The priority order is:

```text
correctness under contention
    >
observability
    >
32/64-tab stability
    >
measured throughput improvement
    >
further architectural complexity
```

Do not add complexity simply because 64 is a large number. Shadowdriver already has the major transport-level parallelism mechanism. The job now is to make that implementation extremely robust, observable, and efficient enough that Grab can actually exploit it.
