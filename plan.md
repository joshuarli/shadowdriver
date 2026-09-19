# Finish Shadowdriver's typed-CDP migration to a defensible standard

## 0. Mission and reviewed baseline

Work in `~/d/shadowdriver`, repository `joshuarli/shadowdriver`. Complete and repair the generated-CDP migration already implemented in **`432264292852e7c48ce19593f5718f2512ec57d9` (`finish`)**. The principal downstream acceptance application is **`~/d/grab`**, repository `joshuarli/grab`, inspected at **`a9deed98fafdaf8ca18cd8685531f2092a52d45d` (`rust -> python`)**.

This is an implementation task. Fix the defects, add regressions, validate the actual native Python integration and real Grab captures, and leave reproducible evidence. Producing another design document, making isolated unit tests green, or generating unused types is not completion.

Keep the substantive work already done: two protocol/codegen subcrates, generated methods/responses, futures-lite transport, browser/Python APIs, and current capture behavior. **Do not restart the migration or build a new orchestration framework.** The remaining problem is mostly the end-to-end contract between transport, event processing, browser lifetime, capture completion, diagnostics, and packaging.

The review supporting this task inspected source, tests, the committed report, and Actions logs. It did not execute new Rust/Chrome reproductions. Reproduce each cited failure before fixing it. A source-derived race is a regression-test target, not permission to claim an observed failure without running it. A newer checkout may have fixed an item; verify that with a focused test and record the result instead of mechanically reintroducing changes.

### Non-negotiable constraints

- **No Tokio anywhere in Shadowdriver's resolved workspace closure**, including renamed/transitive/default-off dependencies, normal/build/dev dependencies, codegen, examples, tests, Python bindings, and supported feature/target combinations. No async-std or hidden compatibility runtime. Do not depend on cdpkit's runtime.
- Retain the existing `src/rt.rs` foundation: async-executor, async-io, futures-lite, async-channel, async-lock, and event-listener. Retain the futures-lite-compatible fastwebsockets implementation unless a demonstrated framing defect requires a focused change.
- Preserve Chromium-only scope, macOS-first development/acceptance, and existing Linux support. No WebDriver, Playwright runtime, MCP server, agent layer, plugin platform, distributed queue, Kubernetes controller, or automatic fleet scheduler.
- Preserve current browser-control plus dedicated tab-role socket topology during correctness repairs. A multi-browser experiment is not needed to finish this task. Do not conceal a defect by reducing allowed concurrency.
- Preserve public Rust/Python behavior and the async-first PyO3 boundary. Intentional low-level improvements to the new CDP API are allowed; coordinate unavoidable public changes, stubs and adapters rather than exposing internal churn to Grab.
- Keep site rules, crawl policy, script removal, mirror rewriting, persistent crawl state and offline verification in Grab. Small necessary integration fixes/tests there are in scope; unrelated Grab rewrites are not.
- Read both repositories' `AGENTS.md`. Preserve uncommitted work. Do not reset, clean, commit, push, run formatters/linters/pre-commit hooks, change global toolchains, or invoke umbrella Make targets that run those hooks. Fix existing automation definitions where necessary, but run targeted allowed validation commands locally.
- Use fresh isolated test profiles and output directories. Never kill the user's personal browser, delete unrelated tabs, broaden profile cleanup, or use an externally attached browser as disposable infrastructure.
- Prioritize capture correctness, bounded resource behavior, deterministic cleanup and a maintainable typed design before performance. No fabricated benchmark claims, relaxed goldens, diagnostic-counter suppression, arbitrary sleeps, or repeated timeout increases to manufacture a pass.

## 1. Establish a trustworthy execution baseline

Read current source and docs, particularly `AGENTS.md`, `docs/{architecture,rendering,testing,development,release,cdp-performance}.md`, both Cargo manifests/lockfiles, the new protocol/codegen crates, `src/cdp`, `src/chromium.rs`, `src/crawler.rs`, `src/rt.rs`, public error/result types, `py/src/{lib,pool}.rs`, Python stubs and packaging tools.

In Grab inspect `pyproject.toml`, `AGENTS.md`, the actual current CLI and native import, `tests/test_golden.py`, `tests/support/{golden_snapshot,golden_server}.py`, browser contracts, evidence/provenance, telemetry, and verification code. It is a Python 3.14 application using the editable sibling `../shadowdriver/py`, not the historical Rust application.

Record both HEADs, dirty status, exact relevant dirty patches/content digests, machine/OS, browser executable/version, toolchain, Python/uv/maturin versions, build flags/profile and test commands. Record the native extension's actual import path and SHA-256. A source checkout identity without the native binary identity does not identify what Grab executed.

Preserve isolated copies/builds for:

1. The reviewed/current starting implementation before this task's changes.
2. The eventual candidate.
3. Where compatible and practical, the original pre-migration Shadowdriver `e9ce7f8164635d1921367fa59a847603921494b2` (the plan-only commit `01545e0abd259b4fc43bc9dba016c785178d1bff` follows it). This third comparison completes the original migration's missing A/B evidence; it must use the same current Python Grab.

Do not reset live worktrees to obtain these baselines. Detect native path contamination: the current editable `tool.uv.sources` entry must not silently make every test use the same candidate. Use isolated sibling checkouts or isolated environments with an explicit, recorded package source.

Create a compact issue/acceptance matrix keyed to R1–R12 below. Each row needs: relevant function, reproduction command/test, observed baseline result, repair, final evidence, and status. Use `verified`, `failed`, `not run`, or `not applicable with reason`; do not substitute “implemented” for “verified.”

### Existing evidence to preserve accurately

`docs/cdp-performance.md` records workspace/Python/browser passes and passing Grab 32/64-tab runs, including an isolated 64-tab run of 1050.81 seconds. It also records an interrupted attempt and explicitly no A/B performance comparison. Treat those as reported results, not new measurements, and preserve failed/interrupted evidence. A 256-tab run was removed from the previous requirement by user direction; do not reintroduce it as a completion gate.

Actions run `35461114470`, job `105945037747`, failed before tests. The command was:

```
rustup toolchain install nightly-2026-07-24 --profile minimal --component rust-src llvm-tools rustfmt clippy
```

Its argument parsing reported `llvm-tools` as an invalid toolchain name. Fix the existing installation command using supported repeated/comma-separated component arguments and the repository's toolchain manifest. This is an inherited validation blocker, not proof that the migration fails Rust compilation. Do not “fix” it by unpinning the toolchain or bypassing the release gate.

## 2. Defect inventory to reproduce and close

Source paths and symbols refer to reviewed HEAD; exact line positions may move.

| ID | Priority | Required regression / outcome |
|---|---|---|
| R1 | P1 | Related Network/Target/Page events preserve required cross-method order at the capture reducer, even when consumers are deliberately delayed. |
| R2 | P1 | Critical decode/overflow/effect/drain failures cannot become a successful complete capture or silent raw-stream EOF. |
| R3 | P1 | A terminal stream never resumes delivery; it deregisters and releases retained storage. |
| R4 | P1 | Command/subscription admission linearizes with connection and session closure; no missed drain or post-close send. |
| R5 | P1 | Pending admission, outbound bytes, observer/effect work and all corresponding permits stay bounded under contention and cancellation. |
| R6 | P1 | `closed().await` is a real cleanup barrier; blocked writes/control saturation/last-owner drop cannot leave transport work alive. |
| R7 | P1 | Invalid response/error/event envelopes never masquerade as valid typed results or change session scope. |
| R8 | P2 | Exact command outcome accounting and retirement/snapshot accounting survive normal operation and concurrent transitions. |
| R9 | P1 | Every acknowledged allocated target is owned immediately; parent cancellation/deadline/ownership governs all child effects and recovery. |
| R10 | P2 | A successful codegen update atomically leaves correct snapshots, hashes, revision metadata, generated files and stale-file deletions. |
| R11 | P2 | Raw-use, dependency, workspace/codegen and packaging gates test their claimed scope and fail on deliberate regressions. |
| R12 | P2 | Grab proves independently correct CDP-derived artifacts at actual 32/64-way overlap, and A/B measurements use trustworthy identities/counters. |

### R1/R2: the actual production adapter is the problem

`Connection::on_event` in `src/cdp/connection.rs` creates one raw subscription and task per method. In `src/chromium.rs`, `ResponseReceived` inserts `ResponseMeta`; `LoadingFinished` immediately queries it and does nothing when it is absent. `RequestWillBeSent` supplies additional state consumed by both. These tasks can process a valid wire sequence in a different order. Delayed child-session attachment processing can also discard child events through `tracked_session`.

`RawSubscription` maps terminal errors to `None`, and `on_event` logs and skips typed decode errors. The renderer is not notified. `drain_bodies` returns `Ok` on deadline/dead connection with the current partial vector. Detached body tasks record failures without an operation-level error route. Repair the production path, not only the independent typed-stream API.

### R3/R4/R5: concrete state transitions

`EventQueue::take` consumes `terminal`, then sets `drained`; `deliver` ignores `drained`; queued items are popped before exhaustion is checked. Reliable overflow leaves registration installed, and the typed wrapper does not mark overflow final. Route another event after consuming the overflow error to reproduce resumed delivery.

`dispatch`, `subscribe_typed`, and `observe` check terminal state and subsequently mutate separate registries. Termination/detachment can sweep before those mutations. Session subscriptions do not reject invalidated session IDs. Test the actual `Target.detachedFromTarget` wire event; the inspected browser handler only removes bookkeeping.

`PendingRegistry::insert` does check-then-increment around a per-shard insertion, incrementing after unlocking. Concurrent producers can exceed the limit; a teardown sweep can decrement before the increment. The write queue bounds count only, and serialization precedes admission. A semaphore inside already spawned response-body tasks does not bound their backlog.

### R6/R7/R8: concrete API promises

`wait_closed` returns on the terminal flag, not reader/writer/pending/subscription completion. Ordinary commands and Pong/Close share a queue; control frames may be dropped on saturation. The writer can hold a strong owner across blocked I/O despite the weak-reference comments, and can attempt a close frame after an uncertain partial write.

`dispatch_text` accepts `{"id": n}` as a successful null result. Generated empty-return commands use `Response = ()`, making this malformed message particularly dangerous. Response/error exclusivity, error shape, scope and event-envelope validation need explicit tests.

The normal dispatch return never disarms `PendingGuard`; its drop counts cancellation even when the response already removed the entry. Metrics retirement/snapshot uses separate snapshots of the connection list and retired totals, allowing double count. Retirement can happen before shutdown's last updates. Fix outcome ownership and evidence before relying on it for acceptance.

### R9/R10/R11/R12: integration and proof

`TabCleanupGuard` is created after `create_tab` finishes; acknowledged targets are unguarded across several awaits. Render semaphore waiting lies outside the render timeout. Typed deadlines start after parameter materialization. Reconnect can fall through to managed launch even when the lost browser was unowned.

Codegen downloads `update <sha>` but the generator emits the compiled `PROTOCOL_REVISION`; its CLI asks for manual revision/hash updates. Stale-file pruning is outside the replacement lock/transaction.

The raw-call guard checks counts in four named files only. The no-Tokio audit does default-feature resolution only. The non-virtual workspace's Makefile runs root-package `cargo test`, and has no explicit CDP drift gate.

Grab's stress test asserts peak tabs, output agreement, marker/asset counts and some counters, but does not assert each asset's CDP provenance and independent expected body hash. `assert_manifest` rejects non-browser pages, not fallback assets. Do not repeat the committed report's stronger provenance claim until the tests actually enforce it.

## 3. Implementation strategy: repair invariants, do not stack workarounds

Before parallel implementation, agree on a small set of shared contracts: request terminal transition, connection/session lifecycle, error-bearing scoped observation, ordered render reducer/effect interface, operation deadline, and byte-budget accounting. One owner should edit each shared module at a time. Parallelizing independent tests/codegen/downstream characterization is fine once those contracts are fixed.

Use simple mechanisms unless a benchmark proves they are inadequate. A short, correct lifecycle/admission lock can be preferable to an assortment of unsynchronized atomics and sharded maps. Sharding is not a requirement if it defeats auditability; neither should it be removed solely for style. Never hold these locks across I/O, awaits, callbacks, or waiter notification.

Do not solve ordering by calling application callbacks on the socket reader. The reader must remain able to deliver command responses and perform lifecycle work while application consumers are busy. Do not solve it with one global mutex that serializes unrelated tab captures.

## 4. Work package A — request, connection and session state

### A1. One winning terminal transition

Represent every admitted request with an explicit lifecycle sufficient to distinguish **queued**, **claimed for transmission**, and **terminal**. The state/map transition that wins completion owns cleanup, permit release and terminal metrics. A response, timeout, drop, session detach or transport failure must not each independently claim the same request.

Specify the semantics of a response that has arrived but whose caller is cancelled before polling it. Count wire receipt separately if useful; do not count one terminal request outcome twice. Document the uncertainty of a non-idempotent command cancelled after transmission starts. Never automatically replay such commands on reconnect.

Choose and test the cancellation linearization boundary. If cancellation wins before the writer claims the command, none of its bytes may be sent. If the writer wins, do not promise cancellation can undo execution. A `contains(id)` check followed by an unrelated write is not a complete state transition.

### A2. Atomic admission and teardown

Make request admission and event subscription installation atomic relative to connection terminal transition and session invalidation. Prevent the “checked open, close swept, inserted afterward” interleaving. Terminal sweeps must be complete and bounded, and notify outside locks.

Reserve pending slots before publishing entries and release them exactly once. Enforce the configured limit under truly concurrent producers, not only one executor task. Eliminate counter underflow by construction.

Process session closure through a real production path. An incoming detach must invalidate the right session, its pending operations, and its subscriptions without destroying unrelated sessions. Handle root-target detach and appropriate target-destruction/disconnection cases. Define parent/child invalidation explicitly. Do not invent a global registry outside connection lifetime or an ever-growing unbounded tombstone list. Repeated handles for a closed session must agree on its state.

Keep browser-process generation distinct from transport-connection generation. Reconnecting the same browser is not a browser replacement; stale transport-bound session handles must still be rejected.

### A3. Deadlines and admission budgets

Compute one absolute operation deadline at the public operation boundary, including pool admission/jitter/startup as specified by that operation. Use its remaining budget for discovery, connect, upgrade/retries, command admission, frame writes, response waits, child setup and final drain. A deliberate cleanup grace period must be a separate documented budget, not an invisible extension of the user operation.

Allow typed commands to inherit an explicit deadline as well as sensible public defaults. Do not start the timeout only after costly serialization. Validate durations with checked instant arithmetic: a huge user-provided duration must return an error rather than panic. Avoid a forest of redundant timeout knobs.

For each timeout/error, retain phase, method, connection/session identity and transmission state when meaningful. Preserve structured CDP error `code`, `message`, and optional `data`. Do not misclassify every timeout/overload as a dead connection requiring replay.

### A4. Bound retained work, not just worker count

Provide explicit outbound message-size and retained-byte limits alongside queue/pending count limits. Reserve capacity before retaining encoded payloads where possible; use a bounded serializer or conservative reservation/rejection if necessary. Avoid building multiple unlimited JSON/string copies before a queue check. Release permits on completion, rejection, cancellation and teardown. Distinguish caller-owned input memory from library-retained memory in the documented guarantee.

Use bounded shared accounting for subscriptions/observers and their configuration. Count limits per subscription alone do not limit an unlimited number of subscriptions. Define whether shared payloads are charged conservatively to each observer or once to a connection-wide allocation budget. Do not advertise a wire-byte bound as an exact heap/RSS bound.

Avoid allocating one task per event merely to await a semaphore. Bound body-read/interception/child-setup backlog before work is spawned. Keep urgent protocol effects from getting indefinitely stuck behind bulk body work without inventing a generic scheduler framework.

### A5. Shutdown is independent and observable

Separate these states:

- Terminal initiation / first terminal reason.
- Finalized shutdown: pending operations/subscriptions settled, tasks stopped, socket ownership released, permits and final metrics settled.

`closed().await` must mean the latter. It must work for early, concurrent and late waiters; cancelling one waiter must not affect cleanup. Provide a separate terminal notification only if a concrete caller needs it.

Shutdown must not depend on successfully enqueuing Close into a full command queue. Use independent shutdown signalling and bounded control handling. Wake a blocked reader through safe socket shutdown; do not cancel a partially read frame and resume reading the same stream. A partially written frame makes the stream unusable—abort instead of writing another frame into it.

Audit task ownership across every await. Reader/writer/finalization tasks must not accidentally become the final user-visible owners of their own connection. Test dropping the last Connection/Session during a blocked write and while handler/effect cleanup is active, not just an idle connection. Track task completion without ownership cycles.

### A6. Correct telemetry at transition boundaries

Publish a documented accounting equation, for example:

```
admitted = responded + timed_out + caller_cancelled + scope_closed + transport_failed + live
```

The exact categories may differ, but they must be disjoint terminal outcomes. Rejected-before-admission is separate. Expected late replies after a cancellation may be diagnostic evidence without making that fault test fail; a healthy capture should have no unexplained gaps.

Update queue count/byte gauges through enqueue/dequeue ownership, not post-enqueue increment races. Include control traffic consistently. Do not use saturating gauges as a replacement for balanced ownership.

Construct aggregate snapshots consistently with connection retirement. Only freeze/fold metrics when no further update can occur, or use a scheme that safely accounts for remaining deltas. Prove correctness beyond the 256-completed-connection retention boundary while new connections close concurrently.

Expose cancellation/rejection/overload/decode/stream-failure evidence through supported Rust and Python telemetry and Grab's schema/tests where required. Existing consumers must not silently omit the very failures the acceptance harness needs to detect. Preserve compatibility deliberately rather than renaming every existing field.

## 5. Work package B — strict wire validation and typed results

Keep the improved WebSocket handshake, prefix replay and frame library. Add focused boundary regressions for:

- Correct accept digest; wrong/missing/duplicate accept; tokenized Connection/Upgrade fields.
- No unrequested extension or subprotocol negotiation.
- Header terminator exactly at and just beyond the size limit, including the terminator and first frame in one read.
- Legal horizontal whitespace versus illegal control bytes; valid IPv4/IPv6/path/query handling.
- Fragmented text with interleaved Ping/Pong, partial writes and peer disconnects, validated whole-message limits as well as individual frame limits.
- Bounded failed/cancelled connection and DNS work. Reject unsupported schemes explicitly; do not add TLS unless needed by an existing supported contract.

Validate a CDP envelope before response completion or event routing. A response must have an appropriately typed ID, exactly one valid result/error branch, and valid optional scope. An event must have a valid method/scope/params shape according to CDP's envelope contract. Preserve unknown legal fields and unknown legitimate methods; do not use `deny_unknown_fields` indiscriminately.

In particular reject a live response with no result/error, both branches, malformed error code/message, invalid ID types, malformed session IDs and mismatched session scope. Decide explicitly how absent empty event params are normalized based on the actual protocol contract. Do not let malformed scope become browser scope. Test duplicate JSON discriminator keys if the parser otherwise erases the ambiguity.

Replace the empty-result `()` encoding with a generated object-shaped empty response. A legitimate `{}` result and a result with future optional fields should work; a missing result or `null` must not become a successful empty command by a generic retry. Remove the `{}`-to-null workaround once the generator emits the proper type.

Add compile-positive/negative and round-trip tests for representative commands, ID newtypes, enums, optional/required fields and nested inline schema definitions. Preserve input-only enum closure and unknown received enum values. Do not restore ordinary stringly typed calls to accommodate drift; keep the deliberate raw escape hatch separate.

## 6. Work package C — ordered, supervised render state

### C1. One ordered state machine for coupled events

Replace per-method task scheduling for related render state with one bounded, ordered observation stream/reducer per appropriate render/connection scope. Retain the raw semantic envelope long enough to preserve wire method, session identity and connection identity; optionally stamp an arrival sequence for auditing/fences. Decode into a small typed application event enum or equivalent. The protocol schema must remain generated, not duplicated by hand.

Apply RequestWillBeSent, ResponseReceived, LoadingFinished, LoadingFailed, relevant Target attach/detach, and lifecycle transitions in the order needed for their shared state. Handle legitimate CDP variations such as redirects, cached responses, extra-info ordering and absent events through documented state transitions—not invented reordering waits. IDs such as RequestId are scoped to their owning connection/session where necessary.

Preserve concurrent operation across unrelated renders. The connection reader parses/routes and completes protocol requests; it must never await application work. The reducer applies state changes and schedules effects; it must not block on an effect whose response arrives through the same reader.

Install observation before enabling domains, auto-attach, interception or navigation. Events emitted during enablement must not be lost. Child setup/resume ordering must be explicit, including failure to configure a paused child. Do not hide child preparation errors with `let _`.

### C2. Error-bearing typed and raw delivery

Raw observation must expose terminal errors/gaps with enough identity to explain the affected scope. Raw does not mean unreliable. A critical decode failure must reach its owner. Deliberately lossy diagnostics may drop with observable counts under an explicitly different policy.

Make terminal state durable independently of whether the terminal error has been consumed. Both typed and raw wrappers must remain exhausted after termination and release their registrations/queued allocations promptly. Final stream handles retained by a caller must not continue receiving/refilling queues.

Define teardown versus cancellation of a handler callback. Dropping a guard must prevent new work from being scheduled after the relevant barrier; an already running callback/effect must be joined or its cancellation observed by the owner. Do not claim instantaneous interruption of arbitrary synchronous user code.

### C3. Supervised effects and finalization

Track response-body reads, interception continuations/failures and child setup as owned render/session work. Bound queue count/bytes before spawning and cancel or join this work when its parent fails or finishes. Balance all counters with guards, including panic/error/cancellation paths appropriate to the build's panic policy.

Introduce an explicit capture-completion barrier/fence over already admitted event processing and required effects. A 200 ms quiet interval or 25 ms polling loop cannot prove a delayed event-consumer task has completed. Page readiness remains a separate policy: do not equate protocol drainage with a web page that can never change again.

A render must not return a complete success while required body work is pending, a critical subscription has overflowed, a necessary event failed decoding, or the required drain expired. Preserve legitimate best-effort exceptions through explicit policy/structured diagnostics. Required missing work is not repaired by changing logs, silently returning a smaller vector, or relying on Grab's fallback.

Extract a coherent render-session state/reducer/effect owner from `chromium.rs` as part of this repair. Further lifecycle/capture module extraction is appropriate when it follows real ownership boundaries. Do not chase a numeric line count or split the monolith into equally large arbitrary pieces.

## 7. Work package D — browser allocation and operation lifetime

Create a target ownership guard immediately after receiving a successful `CreateTarget` acknowledgement, before any await for state locks, sockets, attachment, preparation or registration. Transfer ownership explicitly to the established tab handle/cleanup owner only when startup succeeds. Guard both returned errors and future cancellation.

Test cancellation at every startup boundary with synchronization gates. For the case where target creation may have occurred but its response was lost, report uncertain allocation and use only an ownership-safe reconciliation strategy. Never close all targets to make the test green.

Keep one operation deadline across admission and startup. Cancellation while waiting for a pool permit should consume no target or browser slot. Structured cleanup can use a separate bounded grace period, but it must remain owned and visible, not a detached leak.

On connection loss, keep these distinctions:

- Same owned browser process, new transport: invalidate stale sessions and restore only required current state.
- Owned process replacement: record new process generation/provenance.
- External browser gone: report the failure or follow an explicitly authorized attach/recovery policy. Do not silently launch or kill a managed replacement just because connection retries failed.

Exercise page crash, root session detach, child/OOPIF detach, browser exit, canceled render, shutdown during reconnect, and external attach/drop. Preserve unrelated tabs and sessions. Run equivalent cancellation/error checks through the real Python async API, including its native future/task handoff.

## 8. Work package E — codegen provenance and transaction completion

Keep the adapted cdpkit parser, semantic analysis, identifier mapping and generator. Use upstream `yie1d/cdpkit-rs` 0.7.2 at `4515e3f6fd235c6765bfbd8885516691d78b744c` as reference, not a runtime dependency. Do not import its unbounded event-queue policy or Tokio-based tooling.

Replace split compiled-in/manual provenance with one authoritative input manifest or equally simple source of truth carrying immutable upstream revision and exact snapshot hashes. Thread provenance into generation explicitly. A successful `update <sha>` must write correct headers/constants for that SHA in the same invocation. No follow-up manual hash edits; no regenerate/rebuild dance that temporarily lies about the source.

Normal offline `generate` and read-only `check` must verify snapshot hashes/provenance before generating. Define whether hashes describe original downloaded bytes or normalized committed bytes; use it consistently and retain upstream provenance as required. A local snapshot edit with unchanged provenance must fail rather than laundering the edit into trusted generated source.

Make update, replacement, stale-file deletion, metadata changes and recovery one locked transaction. Lock around the read/plan/commit phase where necessary to avoid generating from mixed snapshots or pruning a competing run's outputs. Include removals in rollback, not as an unlocked afterthought.

Do not claim multi-file renames are physically atomic. Implement a documented consistency/recovery model: either the old complete set, the new complete set, or an explicitly detected interrupted state that cannot pass `check`. Preserve enough durable information to recover or roll back. Bounded deterministic fault injection is required for each transaction phase, including deletion and metadata failure.

Tests must use the production generate/check/update path with injected local downloaded snapshots, not a parallel test-only transaction implementation. Cover two distinct valid revisions in sequence, tampered hashes, invalid upstream revision, download/parse/semantic failure, concurrent processes, stale output, interrupted commit, rollback and recovery. Verify an update is immediately followed by a successful no-write check.

Retain upstream licensing/attribution in source and distributed artifacts. Ordinary runtime builds/wheels must consume checked-in generated Rust and need no protocol download, Node-based CDP generator, or codegen execution.

## 9. Work package F — make the gates prove their scope

### F1. Migration guard

Replace four-file raw-call counting with a reviewed recursive inventory of all production Rust source roots and generated/source exceptions. Bind allowances to named public dynamic entry points or a narrowly owned raw module, not a count that can be satisfied by moving a different raw call into the file.

Prefer structural enforcement at API/module boundaries plus a small lexical/AST check where necessary. No need for a general static-analysis framework. Account for ordinary whitespace, qualified calls, comments, strings, new modules, raw method aliases and actual test configuration. Add mutation fixtures: a new module with a known raw CDP call must fail; the existing allowed generic public escape hatch must pass. Demonstrate that a runtime JSON wrapper around known methods is rejected, not merely a particular spelling of `.send_raw(`.

### F2. Dependency and workspace coverage

Resolve the default and all supported feature selections for all workspace members and supported target families, including build/dev closures. Cargo metadata includes target information, but inactive optional features are not activated by default. Do not let an unsupported audit argument or intentionally skipped feature make the gate appear successful. A renamed Tokio package must still be identified by resolved package identity.

Use `--all-features` where applicable, plus explicitly enumerated supported feature combinations if some are mutually exclusive; document the matrix and prove a default-off forbidden-runtime mutation fails. Retain lockfile stability checks. Do not add an unsupported runtime behind a feature and then label that feature “not tested.”

Ensure routine allowed test targets explicitly include the new protocol/codegen packages and their doc/compile tests. The root is a non-virtual workspace; `cargo test --locked` alone does not execute each member's tests. Add an explicit read-only CDP generation/hash drift check. Preserve the distinction between `--all-targets` and doctest coverage.

### F3. Packaging and installed-native verification

Build the wheel and source distribution using targeted commands that do not invoke prohibited local formatting/lint hooks. Verify the sdist contains the protocol crate, generated Rust, embedded JavaScript, licenses, and the necessary runtime dependency closure; maintainer-only codegen can be excluded if the trimmed workspace is consistent.

Do not assume `--offline` is equivalent to `--locked`. If workspace trimming requires a lockfile transformation, make the source artifact's resolved dependency graph reproducible and inspectable. Record and explain any permitted transformation; do not depend on arbitrary warmed local registry state to decide versions.

Build a wheel from the sdist in isolation, not merely alongside it from the working checkout. Test installation from outside both repositories with `PYTHONPATH` removed and isolated Python import semantics. Prove the native module is the newly built artifact and that rebuilding the sdist needs neither Node nor a live protocol download. Inspect native dynamic dependencies using the platform tools already used by the repository.

For Grab reinstall/resolve the actual sibling native package as appropriate, then report its loaded path, artifact hash and build identity. Run Python type-stub/interface tests and cancellation/error tests. Do not treat `uv sync` alone as proof the extension was rebuilt.

Repair the inherited CI component-install command and wire the corrected coverage into existing automation. Keep workflow changes narrow. Do not claim remote CI passed unless an actual run of the candidate did; local validation and unrun remote jobs must be reported separately. Do not push a commit merely to manufacture such a run.

## 10. Work package G — deterministic regressions before expensive browser tests

Use the fake peer and lightweight test seams. Prefer channels/barriers/latches and controllable clocks where practical. Tiny sleeps may be used only as an outer liveness bound, not to force the race. Exercise multi-threaded producers where the bug is cross-thread. Do not introduce Tokio-based concurrency test frameworks.

Minimum regression matrix:

| Area | Required adversarial cases |
|---|---|
| Requests | Immediate/out-of-order/duplicate replies; response vs timeout vs caller drop; cancel queued before claim; cancel after transmission starts; malformed envelope; protocol error; session mismatch. |
| Admission | Limit boundary with simultaneous producers; close between check and insertion; detach between check and insertion; exact pending/byte permits after all outcomes. |
| Subscriptions | Install vs close/detach; enable-time events; independent observers; reliable count/byte overflow; typed decode error; raw error propagation; delivery attempted after error and after EOF; immediate deregistration. |
| Ordering | One scripted request/response/finish burst with processing deliberately paused; child attach then child network events in the same burst; detach during outstanding body capture; redirect reuse of request identity. |
| Shutdown | Peer stops reading; queue saturated; Ping interleaved; half-written frame; last Connection/Session dropped during write; simultaneous close; early/late/cancelled `closed` waiters. |
| Metrics | One successful actual dispatch has no cancellation; N successful requests conserve totals; each fault has exactly one terminal outcome; controls preserve queue accounting; >256 retirements interleaved with snapshots. |
| Browser ownership | Cancel after target acknowledgement at each await; known/uncertain target allocation; root/child detach; borrowed browser failure never starts/kills an unapproved managed browser. |
| Capture | Critical stream/decode/body/drain failure cannot produce a complete success; bounded body backlog; finalization waits for admitted reducer/effect work. |
| Generator | Real update path with revision/hash changes, failure/deletion rollback, concurrent update, immediate check, tamper refusal, canonical regeneration. |
| Gates | New-module raw call, forbidden optional/renamed runtime, deliberately stale generated file, missing protocol file in sdist. |

At least the central R1, R2, R3, R4, R6, R7 and R8 regressions must be demonstrated failing on the starting implementation and passing on the candidate. Where an isolated test cannot compile on the old API, provide an equivalent baseline test adaptation and explain it; do not use API incompatibility as evidence of the behavior being fixed.

Keep tests narrow enough to diagnose the invariant. A screenshot navigation smoke is not evidence of cancellation safety; a direct `guard.settle()` test is not a substitute for the actual request/reader/drop path.

## 11. Work package H — actual Grab acceptance

### H1. Retain existing coverage

Run the appropriate existing Shadowdriver Rust/Python suites and actual Grab browser/golden suites discovered in the checkout. Preserve the existing golden expectations; regenerate them only for a separately explained intentional output-contract change, never to accommodate missing assets or nondeterminism.

Retain the 32/64 stress tests and their actual high-water/clean-state assertions. They use 128 pages for both rungs, two captures per rung, and parser holds of 30/60 seconds respectively at the reviewed revision. Do not describe these as independent pre/post implementation benchmarks.

### H2. Add proof that cannot be repaired by HTTP fallback

Build or extend a deterministic local origin fixture with per-page markers, query-distinct resources, known payload bytes and expected hashes independent of the implementation. Include same URL paths with different queries and distinct frame/session sources; prove each saved body belongs to its expected request, not merely that the total asset count is correct.

For a selected non-transforming asset class such as SVG or binary data, make a missing browser body unrecoverable by Grab's ordinary HTTP fallback. A per-run one-shot resource whose second GET is refused, or a browser-request-bound token with an independently checked server log, is acceptable. Design this so Chrome's own valid retry/cache behavior is understood; do not accidentally make the fixture nondeterministic.

Assert both source/provenance and bytes. A manifest claiming `cdp` without the correct hash is insufficient; a correct hash fetched by fallback is insufficient. Retain server request logs and negative-control proof: deliberately disable/drop the selected CDP body in a test seam and show the strengthened acceptance fails, despite a generally healthy crawler. Do not add a production shortcut solely to make this test pass.

For each 32/64 capture verify:

- Every required page has its independently expected rendered marker/content, and every required asset has the expected identity and bytes.
- Selected assets were actually collected by CDP, with no hidden HTTP salvage; query variants and session associations remain correct.
- Evidence is complete, source/hash consistency holds, no unexplained required-body/decode/overflow failure occurred, and offline integrity/replay verification succeeds under Grab's script-free output policy.
- The final native/CDP state has no pending operations, leaked handlers/effects/targets, or orphan processes owned by the test.
- Actual concurrent rendering reaches the requested rung. Supplement allocated-target high-water with intervals/latches or equivalent proof of simultaneous active render work; a configured `--browser-pages 64` value is not evidence.

Do not blindly add a barrier requiring 64 same-origin requests while Grab's per-origin ramp intentionally begins at one: that deadlocks the fixture, not the product. Use controlled multiple local origins, measured render overlap, or an explicit test-only admission arrangement with its differences documented. Keep production per-origin fairness/rate controls intact.

Exercise multiple sites sharing the browser, cancellation and Ctrl-C/resume, same-browser transport reconnect, browser replacement, an individual renderer crash, and a failed critical event stream. The saved mirror/evidence and user-facing error must agree. Use scoped local fixtures; external live sites are optional supplemental observation, not deterministic acceptance gates.

### H3. Resource and sustained-lifetime qualification

Exercise enough short renders/connections to cross diagnostic retention limits and reveal monotonic resource growth. Include a sustained, controlled run at meaningful concurrency after correctness tests pass. Record native-process and entire owned Chrome-process-tree RSS/CPU separately, descriptors, targets, tasks, handler counts, queue/effect count and bytes, and cleanup duration.

Do not judge memory solely by the library process or a single final sample. Compare equivalent steady-state phases, distinguish expected browser caches from retained per-render state, and investigate growth that does not stabilize. All resource observers must avoid mutating the state they are supposed to measure.

## 12. Performance evidence, after telemetry and correctness are trustworthy

Use the **same current Python Grab revision and same fixture/output contract** for each Shadowdriver build. The old Rust-to-Python `stress_compare.py` is not an appropriate A/B comparison without being changed to hold Grab constant.

Use a separate controllable throughput fixture rather than dominated-by-hold-time correctness fixtures. Keep browser version, viewport, fonts, locale, extension configuration, network policy, resource bytes, body limits, startup policy, build profile and machine as constant as practical. Never compare a partial capture to a full capture as if they did the same work.

Measure rungs 1, 8, 32 and 64. Run at least three alternating baseline/candidate samples per rung under an idle-enough documented environment; predefine warm/cold-cache treatment. Retain every failed/interrupted sample with its cause or unresolved status. Do not discard unfavorable results or call a busy-host hypothesis a proven explanation.

Record elapsed time, verified complete captures/second, median and tail page latency, admission/startup/response-body/drain time, byte/count high-water, command outcomes, native and browser-tree CPU/RSS, descriptors, task/target cleanup, and native binary size/build footprint. Only successful captures meeting the common fidelity contract count as throughput.

Compare candidate against the starting typed implementation, and complete the original pre-migration comparison where the historical Shadowdriver can support the same current-Grab contract. If it cannot, specify the actual incompatibility, use an explicitly narrow adapter only when fair, and do not fabricate parity. A result with a concrete incompatible baseline is a disclosed limitation, not a speedup claim.

Investigate material regressions rather than assuming generated typing is faster. Correctness fixes may impose a measurable cost; quantify it and remove accidental overhead without weakening the invariants. There is no arbitrary percentage speedup requirement.

## 13. Deliverables and definition of done

Leave:

1. Focused source changes closing the reviewed defects, with coherent transport/lifecycle/render boundaries and no second runtime.
2. Deterministic regressions demonstrating the old failure and the new behavior, plus the strengthened real-Grab acceptance/negative controls.
3. Working offline codegen/check/update, source/wheel packaging and complete dependency/raw-call gates.
4. Updated architecture/testing/error/ownership docs describing implemented behavior, not aspirational comments. Correct the stress provenance claim and any “nothing is unbounded,” “process-wide request IDs,” or `closed()` statement that exceeds the actual guarantee.
5. A compact completion report and machine-readable evidence index with both repo revisions/dirty digests, native artifact hash/path, browser/toolchain, exact commands, exit status, timings, result schema, logs/artifact paths and checksums, and the R1–R12 coverage matrix.

Keep evidence storage proportionate: sanitized summaries, expected fixture hashes, decisive traces and reproducible commands belong in the project; huge browser profiles and arbitrary noisy dumps do not. Preserve necessary failed evidence without leaking cookies, credentials or personal browsing data. Do not commit or push any of it unless subsequently instructed.

Completion requires all P1 regressions fixed and verified; truthful typed/raw stream errors and ordering; no leaks after cancellation/shutdown; strict envelopes; transactionally correct provenance; no-Tokio resolved coverage; working workspace/codegen/package validation; actual strengthened 32/64-way Grab acceptance; and honest performance/resource evidence.

A passing happy-path test is not a substitute for a missing fault-path gate. Do not resolve this task by weakening error visibility, widening queue limits until failures disappear, skipping affected tests, silently changing socket topology, replacing expected bytes, accepting fallback as CDP capture, or saying “finish” in a commit message. If an environment genuinely blocks a gate, finish the implementable work and identify that exact gate as unverified; do not label the overall task complete.

## 14. Reference map

Use these as implementation references and verification sources, not as a library shopping exercise. No new adoption decision or broad ecosystem research is needed.

- **S1** — [Workspace and dependency declaration](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/Cargo.toml)
- **S2** — [Maintainer-only codegen dependencies](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/crates/shadowdriver-cdp-codegen/Cargo.toml)
- **S3** — [Runtime-neutral protocol and stream contracts](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/crates/shadowdriver-cdp-protocol/src/lib.rs)
- **S4** — [Architecture claims and intended boundaries](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/docs/architecture.md)
- **S5** — [Connection dispatch, callbacks, lifecycle and read/write loops](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/cdp/connection.rs)
- **S6** — [Pending admission, completion and guard drop](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/cdp/pending.rs)
- **S7** — [Subscriber registry, queue and stream terminal state](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/cdp/subscriptions.rs)
- **S8** — [Transport constants and stated invariants](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/cdp/mod.rs)
- **S9** — [Handshake and absolute deadline implementation](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/cdp/wire.rs)
- **S10** — [Target creation, event handlers and rendering](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/chromium.rs#L1321-L2588)
- **S11** — [Body drainage, recovery and ownership](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/chromium.rs#L2591-L2845)
- **S12** — [Telemetry aggregation and retirement](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/src/cdp/metrics.rs)
- **S13** — [Codegen CLI and manual update instructions](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/crates/shadowdriver-cdp-codegen/src/bin/generate.rs)
- **S14** — [Codegen update/check and stale-file pruning](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/crates/shadowdriver-cdp-codegen/src/update.rs)
- **S15** — [Generated headers and compiled-in revision](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/crates/shadowdriver-cdp-codegen/src/generator.rs)
- **S16** — [File replacement and lock lifetime](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/crates/shadowdriver-cdp-codegen/src/output.rs)
- **S17** — [Committed acceptance and performance report](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/docs/cdp-performance.md)
- **S18** — [Actual Grab golden/stress assertions](https://github.com/joshuarli/grab/blob/a9deed98fafdaf8ca18cd8685531f2092a52d45d/tests/test_golden.py)
- **S19** — [Grab manifest assertions](https://github.com/joshuarli/grab/blob/a9deed98fafdaf8ca18cd8685531f2092a52d45d/tests/support/golden_snapshot.py)
- **S20** — [Raw-call migration guard](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/tests/migration_guard.rs)
- **S21** — [No-Tokio dependency audit](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/tests/no_tokio_dependency.rs)
- **S22** — [Local test and release gate wiring](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/Makefile)
- **S23** — [Existing Actions workflow](https://github.com/joshuarli/shadowdriver/blob/432264292852e7c48ce19593f5718f2512ec57d9/.github/workflows/ci.yml)
- **S24** — [Observed HEAD Actions run](https://github.com/joshuarli/shadowdriver/actions/runs/35461114470/job/105945037747)
- **C1** — [Cargo metadata feature/target resolution](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html)
- **C2** — [Cargo test workspace/default-member semantics](https://doc.rust-lang.org/cargo/commands/cargo-test.html)
- **U1** — [Original cdpkit reference revision](https://github.com/yie1d/cdpkit-rs/tree/4515e3f6fd235c6765bfbd8885516691d78b744c)
- **U2** — [Authoritative CDP protocol definitions](https://github.com/ChromeDevTools/devtools-protocol)
