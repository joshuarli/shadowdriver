# Implement generated, typed CDP and harden Shadowdriver — strictly no Tokio

## Mission

Work in `~/d/shadowdriver` (`joshuarli/shadowdriver`). Implement an end-to-end migration from handwritten, stringly typed CDP to generated Rust protocol bindings, using the source of `yie1d/cdpkit-rs`'s code generator as the foundation of an in-repository workspace subcrate. Keep Shadowdriver's existing futures-lite/async-io runtime and harden its transport and lifecycle behavior using the strongest applicable ideas from cdpkit.

The largest downstream consumer is `~/d/grab` (`joshuarli/grab`). Its actual CLI, browser capture contracts, saved mirrors, diagnostics, and native Python integration are the final acceptance boundary. Small, necessary integration changes and regression tests in Grab are in scope; an unrelated Grab rewrite is not.

Implement and validate the work. A design document, generated bindings that nobody uses, or a transport scaffold is not completion. Priorities are correctness, capture fidelity, predictable lifecycle/resource behavior, maintainable typed boundaries, then measured performance and footprint.

## 1. Non-negotiable constraints

**No Tokio anywhere in the Shadowdriver workspace dependency closure.** This covers direct and transitive dependencies, renamed dependencies, normal/build/dev dependencies, generator tooling, examples, tests, Python bindings, and supported feature/target combinations. Do not introduce async-std, a second runtime, a hidden Tokio worker, or a compatibility wrapper that disguises Tokio. Cloned reference repositories are references, not workspace members or dependencies.

**Do not depend on the cdpkit runtime crate.** Adopt and adapt its generator source and useful implementation ideas. Its runtime and generator currently use Tokio; even copying only `cdpkit_codegen` without changing its dependencies violates this task.

Retain `src/rt.rs` as the runtime boundary, based on the existing `async-executor`, `async-io`, `futures-lite`, `async-channel`, `async-lock`, and `event-listener` components. Retain the existing futures-lite-compatible fastwebsockets implementation unless a demonstrated defect requires a focused change. Do not replace it with tokio-tungstenite or add a general browser framework.

Preserve supported Rust and Python public behavior: asynchronous Python browser operations, PyO3's existing bridge, type stubs, wheel installation, browser ownership, process cleanup, capture results, and provenance. Do not force Grab to understand the new low-level CDP API.

Keep Chromium-only scope. macOS is the primary development and acceptance platform; preserve existing Linux support. No Firefox, WebDriver, Playwright dependency, MCP layer, agent framework, runtime plugins, or speculative multi-backend design.

Keep site/platform/offline policies in Grab. Shadowdriver supplies generic browser and capture mechanisms. Do not move selectors, Shopify/Substack rules, JavaScript-removal policy, or mirror rewriting into Shadowdriver. Do not introduce raw CDP calls into Grab's site policies.

Use the repository's Rust toolchain and conventions. Respect both repositories' `AGENTS.md` files and existing uncommitted work. Do not commit, push, run repository-wide formatters/linters/pre-commit hooks, change global toolchains, or modify personal browser profiles. Do not run umbrella Make targets that indirectly perform prohibited lint/format operations.

Keep this focused. Two narrowly scoped workspace subcrates and coherent internal modules are sufficient; do not build a general schema platform, transport-plugin system, or a new asynchronous runtime.

## 2. Establish the actual baseline before editing

Read Shadowdriver's `AGENTS.md`, `docs/index.md`, `docs/architecture.md`, `docs/development.md`, `docs/testing.md`, `docs/debugging.md`, `docs/rendering.md`, and `docs/cdp-performance.md`. Inspect `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, the Python packaging files, and the relevant tests.

Read Grab's current `AGENTS.md`, `pyproject.toml`, `Makefile`, and the relevant CLI, Chromium, evidence, site-policy, and debugging documentation. Follow implementation and test definitions rather than treating historical documentation as authoritative.

**Important current integration detail:** Grab has been ported from Rust to Python. The inspected `pyproject.toml` requires Python 3.14 and points `shadowdriver` at `../shadowdriver/py` through `tool.uv.sources`. The old Rust implementation and test references are historical. Do not propose running nonexistent current Rust test targets in Grab. The local checkout may evolve; reconcile it before acting.

Inspect at least:

- Shadowdriver: `src/chromium.rs`, `src/crawler.rs`, `src/rt.rs`, `src/lib.rs`, `src/blocking.rs`, `src/process.rs`, `src/provenance.rs`, `py/src/lib.rs`, `py/src/pool.rs`, Python stubs, and Rust/Python browser tests.
- Grab: `src/grab/coordinator.py`, `src/grab/cloner.py`, `src/grab/errors.py`, `src/grab/chromium_telemetry.py`, `src/grab/verify.py`, `tests/test_browser_contracts.py`, `tests/test_chromium_telemetry.py`, `tools/fixture_site.py`, and the actual golden/stress fixtures discovered in the checkout.

Record both HEADs, dirty-worktree status, native-extension identity, browser version, toolchain, build profile, and baseline commands/results. Preserve a reproducible pre-change Shadowdriver build in an isolated location without resetting the working tree. Preserve relevant dirty baseline changes through a recorded patch or content digest; a HEAD alone is insufficient when the checkout is dirty.

Inventory every CDP command, event subscription, response decoder, session-ID handoff, and cancellation boundary. Include crawler APIs and Python-facing code, not just the render pool. Record the actual socket topology: the inspected implementation has a browser-control connection and dedicated tab-role connections. Some prose describes a shared connection more generally. Do not silently change topology as part of this migration.

Write a short execution plan and establish coherent boundaries before parallelizing work. Independent generator tests, transport regression tests, and downstream characterization can proceed concurrently after interface agreement; shared implementation files need one owner.

## 3. Research baseline and how to use it

The source corpus is listed in section 13. It is a starting point, not permission to copy claims without verification. Prefer immutable reference revisions and record the revisions actually inspected.

### Browser Use is not a hidden typed-Rust reference implementation

The inspected Python Browser Use path uses `cdp-use`: Python asyncio/WebSockets, request-ID-to-Future correlation, and generated Python `TypedDict` command/event bindings. Browser/session orchestration lives above that in BrowserSession, session management, and watchdogs. The generated hints are not Rust-style enforced wire validation.

`browser-use/browser-harness` also uses `cdp-use`; its daemon retains a persistent WebSocket, while helpers expose raw method-string calls. It is a deliberately thin agent-facing browser interface, not a reusable typed Rust transport.

The separate `browser-use/terminal` project does retain the browser connection, session/target state, ownership, and connection generation in Rust. The inspected browser crate uses `tungstenite` and `serde_json::Value`, with Python interaction helpers. It is not using cdpkit or a generated Rust CDP contract. Its approximately 547 KB browser `lib.rs` is a warning about monolithic organization, not a design to copy. These observations describe inspected source paths, not every hosted or optional Browser Use execution path.

The lesson is to separate protocol schema, transport, and browser orchestration. Neither brand adoption nor the implementation language establishes lifecycle correctness or throughput superiority.

### cdpkit provides the most relevant generator and hardening reference

Use cdpkit 0.7.2, researched at commit `4515e3f6fd235c6765bfbd8885516691d78b744c`, as the initial source baseline. Verify that revision and its contents locally. A newer upstream revision is not automatically preferable; explain any change of source baseline.

Study `cdpkit_codegen`'s parser, semantic analysis, identifier handling, generator, snapshot provenance, output/update logic, and tests. Study `cdpkit/src/{lib,inner,listeners,error}.rs` for behavioral contracts, not as a Tokio implementation to import.

Relevant improvements across the 0.5–0.7 series include pinned offline generation; collision/schema validation; input/output-aware enums; unknown incoming enum preservation; structured protocol errors; cancellation-safe request and subscription cleanup; absolute command deadlines; shutdown completion; flat sessions; ordered subscription installation; raw event observation; fair scheduling; and cooperative yielding under continuously ready input.

**Do not indiscriminately copy all upstream policies.** Version 0.6 supported explicit bounded event queues. Version 0.7 removed that API and returned to independent unbounded subscriber queues. Shadowdriver's capture workload needs an explicit, bounded failure policy instead. cdpkit 0.7.2's cooperative yield is a scheduling opportunity, not a hard latency guarantee.

The generator itself depends on Tokio and Reqwest. Remove this coupling. Preserve its useful parsing, semantic, generation, and validation work rather than wrapping its original executable or recreating it from scratch.

### Independent adoption is useful but version-specific evidence

`nklisch/krometrail` is a concrete independent adopter. Its current inspected transport feature is enabled by default, while its dependency is pinned to cdpkit `=0.4.0`. Its July research documents Linux/macOS real-Chrome qualification, flattened routing, disconnects, and sustained screencasting. Those are the author's recorded results for that version, not measurements performed for this task and not automatic qualification of 0.7.2.

Its useful boundary is: a replaceable low-level transport, with browser/session reconstruction, reconnect, capture ingestion, and higher-level backpressure owned by the consumer runtime. Its warning that a bounded downstream queue does not bound an upstream unbounded queue is directly applicable.

`yie1d/browserkit` is another useful browser-lifecycle reference, but it shares cdpkit's author and is not independent validation. The research did not establish broad independent adoption. Do not use popularity, README claims, or other projects' benchmark numbers as acceptance evidence.

### Existing Shadowdriver strengths must survive

Retain the intent of split reader/writer ownership, no cancellation-and-reuse of a partially read WebSocket frame, request correlation, pending-map sharding where useful, callbacks outside registry locks, late-response accounting, startup throttling, bounded response-body concurrency, browser-process provenance, and scoped cleanup.

The inspected `src/chromium.rs` is approximately 266 KB and mixes these concerns with browser launch, capture, and rendering. Extract responsibilities, not arbitrary equal-sized chunks. File size is a maintainability signal, not a correctness verdict or a numerical acceptance target.

## 4. Target architecture

Use this arrangement unless a concrete repository constraint justifies a simpler equivalent:

```text
crates/
  shadowdriver-cdp-codegen/      # publish=false; maintainer-only generator
    src/
    protocol/                   # pinned browser_protocol.json + js_protocol.json
    tests/                      # generator goldens and schema-error cases
  shadowdriver-cdp-protocol/     # runtime-neutral generated bindings
    src/
      lib.rs                    # small Command/Event contracts and provenance
      generated/                # generated domain types, commands, responses, events
src/
  cdp/                          # Shadowdriver-owned futures-lite transport
    mod.rs
    connection.rs
    wire.rs
    pending.rs
    subscriptions.rs
  chromium/                     # focused browser lifecycle/target modules as needed
  ...                           # existing public API, crawler, capture, Python boundary
```

The generator must not be a normal/build dependency of the runtime library. The protocol crate must not depend on the generator, browser lifecycle, an executor, WebSockets, or PyO3. Normal core/protocol builds compile committed generated Rust; protocol generation must not add a build-time network, Node, Python, or Curl requirement. Python wheel builds retain their existing packaging-tool prerequisites.

Adapt generated references to cdpkit's `Method`, `Sender`, `EventStream`, and error types into Shadowdriver's own minimal contracts. Do not retain upstream runtime coupling inside generated code.

Use concrete `Connection` and owned, cloneable `Session` handles with generic typed send methods. A generated command associates its wire method with its response type; a generated event associates its wire method with its payload type. Do not introduce a dynamic, object-safe transport framework merely to support generic command dispatch.

**Serialization decision:** use Serde/serde_json for this typed protocol boundary unless a demonstrably simpler compatible approach already exists. Adding focused serialization dependencies is allowed; adding Tokio is not. Do not discard cdpkit's type guarantees to preserve miniserde everywhere, and do not write a substitute serialization framework. Keep unrelated miniserde users unchanged. Avoid a Value-to-string-to-other-Value conversion for every packet. Measure the release artifact and build impact.

Generate the complete pinned protocol initially, organized by domain. Keep generated source separate from handwritten code. Do not confuse generated source size with linked runtime size. Do not add elaborate per-domain feature graphs or hand-prune definitions before measuring an actual problem.

## 5. Generator and typed-protocol requirements

### Adopt source with provenance

Preserve applicable upstream copyright/license notices and license texts. Add a concise upstream-provenance document recording the cdpkit revision, adopted files, adaptations, protocol-source revision, input hashes, and regeneration/update procedure. Keep the fork recognizable enough to review upstream fixes without importing unrelated churn.

Retain and extend upstream semantic/identifier/golden tests. Do not turn invalid schemas into generic strings or Values just to keep generation running.

### Offline, deterministic generation

Provide small documented `generate`, `check`, and explicit `update <immutable-upstream-commit>` operations. `check` regenerates in a temporary location, compares bytes, returns nonzero on drift, and does not rewrite the working tree.

Commit both official protocol inputs from the same immutable ChromeDevTools/devtools-protocol revision and record SHA-256 hashes. Expose protocol revision and generator provenance through generated constants. CDP version `1.3` alone is not provenance.

No live branch downloads, build-time network, timestamps, machine paths, or unstable map iteration in normal generated output. Repeated generation must produce identical bytes. Validate both inputs and all output before publication.

Use staged publication with rollback and interruption detection/recovery. Multiple filesystem replacements are not magically one atomic operation: document the actual consistency model and test interrupted updates. Preserve the existing good output when parsing, validation, generation, or publication fails.

Remove Tokio and Reqwest from the adapted generator. An explicit maintainer-only updater may invoke an existing system downloader with argument-safe process invocation, HTTPS verification, bounded execution, and immutable URLs; ordinary generation must remain entirely offline. Do not bring in an HTTP framework for two optional downloads.

Do not require cdpkit's historical Rust 1.75 rustfmt installation or run prohibited formatting commands. Make the emitter deterministic directly, consistent with the repository's toolchain/workflow. Keep any maintainer formatting step separate from mandatory generation unless local instructions explicitly permit it.

### Real protocol types, not renamed dynamic JSON

Generate command parameter structs, concrete associated response structs, event payload structs, nested objects/enums, arrays, optional properties, cross-domain references, and exact wire-name mappings. Preserve the upstream semantic distinction between types used only for input and types reachable from responses/events.

Represent protocol-defined identifiers with appropriate distinct types, especially target, session, frame, execution-context, object, and request identifiers. Do not arbitrarily wrap every ordinary string. Preserve aliases where the schema actually defines the same identity. Keep connection/process generations outside these wire IDs. In particular, a screencast frame acknowledgment's numeric `sessionId` is not the outer envelope's target-session string.

Preserve unknown incoming enum values, including nested/shared enum types, without killing a healthy stream merely because Chromium added a value. Input-only enums should remain closed. Unknown object properties must not make otherwise valid future responses fail. Missing required known fields and wrong known field types must produce explicit decode errors.

Preserve omitted versus supplied optional values, false/zero/empty values, and legitimate JSON null. Do not turn schema-defined required properties into optional ones to suppress errors. Allow dynamic JSON only for genuinely dynamic protocol fields, JavaScript values, extension payloads, and raw APIs; open header dictionaries and error `data` are not evidence of a failed migration.

Handle recursive types and generated-name collisions correctly. Test keywords, punctuation, post-normalization collisions, acronym casing, inline enums, recursive/cross-domain references, and rustdoc escaping. Unknown schema constructs must be surfaced rather than guessed.

Keep runtime interpretation separate from envelope success: `Page.navigate.errorText`, JavaScript `exceptionDetails`, and remote/unserializable values need correct handling. An `{id, result}` response does not by itself mean the requested navigation or JavaScript operation succeeded.

### Typed production API and narrow raw escape hatch

Normal internal operations must look conceptually like `connection.send(command)` or `session.send(command)`, yielding the command's associated response, and typed event subscriptions yielding typed payloads plus scope metadata.

Flat target attachment must be the supported form; enforce or validate `flatten=true` for applicable supported operations. Do not invent universal browser-versus-session method classifications from information the protocol schema does not contain.

Retain explicit `send_raw` and raw observation only for intentional dynamic/public extension paths and diagnostics. Preserve relevant existing public generic APIs. Keep a small reviewed allowlist explaining unavoidable production raw call sites. An ordinary known CDP call cannot remain raw just because it is inconvenient to migrate.

Add positive and compile-fail tests proving mismatched parameters, responses, and distinct IDs cannot pass the typed boundary. Ensure compile-fail tests fail for the intended reason, not broken imports or setup.

## 6. Transport hardening: fix behavior, not just signatures

### A. Handshake and framing

The inspected handshake in `src/chromium.rs` accepts a status-line prefix, does not validate the complete WebSocket upgrade, and discards bytes read beyond the HTTP header terminator. It applies socket read/write timeouts after an ordinary blocking TCP connect; this is not a total connection deadline. Its response-header accumulation has no explicit size bound. Re-check the local version and turn each surviving hazard into a regression test.

Validate the HTTP upgrade according to RFC 6455: exact success status parsing, required Upgrade/Connection semantics, matching `Sec-WebSocket-Accept`, and rejection of unsupported negotiated extensions/subprotocols. Bound header size and preserve every already-read post-header byte in the subsequent WebSocket reader. Test an upgrade and first CDP message arriving in one TCP read.

Give discovery, resolution/connect, and upgrade a clearly defined deadline budget; retries must not restart it indefinitely. Keep blocking operations off the executor, but do not mistake dropping a future waiting for a blocking helper for cancelling that helper. Bound helper resources and close late-created sockets. Document any unavoidable resolver limitation honestly.

Preserve correct host/port/path/query handling, including IPv6. Keep the current ws-only scope and reject unsupported schemes such as wss before network I/O rather than silently downgrading them. This task does not add TLS support.

Verify complete WebSocket message handling, including fragmented text, multiple messages per read, interleaved control frames, invalid UTF-8, invalid/reserved framing, oversized input, EOF, and close. Use the existing WebSocket implementation's supported message-assembly mechanisms where possible; do not create a second WebSocket implementation.

### B. Command deadlines and cancellation

The inspected `command()` registers pending work, enqueues an unbounded `WriteItem::Text`, then awaits a fixed 60-second timeout. Cleanup in the timeout branch does not establish cleanup when the caller drops the whole command future. The writer receives bytes without the request's cancellation/deadline identity. Confirm and repair these boundaries with deterministic tests.

Establish one monotonic absolute deadline at command entry and carry it through admission, queueing, writing, and response waiting. Keep a compatible default but permit short injected deadlines in tests and inheritance of a render's remaining budget. Do not reset timeout budgets at each stage.

Make pending registration, cancellation cleanup, and connection closure race-safe. Closing between the initial liveness check and pending insertion must not leave a new orphan waiter. Cancellation, response arrival, timeout, writer failure, and shutdown must each lead to exactly one terminal completion and correct resource accounting.

Use a drop guard or equally explicit cancellation mechanism. Cancelled pending entries, queued payloads, and permits must not remain until an arbitrary future response or 60-second timer. Queue entries must carry enough identity to prevent a cancelled/expired command from being deliberately started later by the writer.

State the transmission boundary honestly: once sending starts, cancellation cannot retract bytes or undo browser side effects. Return an appropriate ambiguous-execution outcome where needed; do not promise exactly-once execution or automatically retry arbitrary JavaScript, input, navigation, or other side-effecting commands.

Keep IDs unique within a connection; handle exhaustion without wrapping onto live requests. Validate response session scope where required by the actual CDP contract. Do not confuse IDs across connections or new connection generations. Late/duplicate replies cannot complete a newer or unrelated request.

Do not map every command timeout to a dead browser connection. Preserve separate timeout, cancellation, target/session closure, protocol rejection, decode failure, and actual transport failure semantics. Browser supervision decides whether recovery is warranted.

### C. Reader/writer liveness and fairness

Keep independent read and write ownership. Never cancel a partial frame read and then resume parsing the same socket as if no bytes were consumed. Explicit shutdown may terminate and discard the socket; it must not wait forever merely to maintain a 'never cancel' slogan.

Do not run arbitrary user/capture callbacks or wait for slow subscribers in the reader loop. Reader progress must not depend on a handler issuing and awaiting another command on the same connection. Do not hold synchronous locks across await, wake waiters under pending locks, or invoke callbacks under registry locks.

Bound outstanding request admission and queued command memory, not merely response-body concurrency. Provide fair scheduling under continuously ready input and output, with explicit cooperative opportunities for timers, producers, and consumers on the existing runtime.

Prioritize terminal shutdown independently of ordinary command backlog. Pong/close handling must remain responsive; if the peer stops reading and a frame write cannot complete within the relevant budget, close the connection rather than hanging or reusing a partially written frame.

### D. Typed events, raw observation, and bounded memory

Parse and validate the outer envelope before optional typed payload decoding. Route unknown but structurally valid event methods to raw observers when requested; do not require the entire evolving protocol to deserialize into one closed event enum first.

Support typed subscriptions and a minimal raw observer with exact names, a documented trailing-prefix pattern, and all-events observation. Raw events retain method, optional session ID, parameters, and local connection identity. Raw observer preservation means preserving the semantic envelope; byte-for-byte packet recording is not required.

Subscription completion must mean registration is installed before the next command can trigger events. Register before enabling a domain or navigating. Handle cancellation between installation and acknowledgment without leaking a listener. Keep domain enablement explicit rather than secretly enabling Network or Page when a subscriber appears.

Do not inherit cdpkit 0.7's unbounded queues. Use a simple, documented bounded subscription design with count and retained-byte limits. Sharing immutable raw payload storage is preferable to repeatedly cloning large event bodies.

For correctness-critical capture/lifecycle subscriptions, overflow must terminate the affected operation with a structured error and explicit incomplete-capture evidence, not silently discard events and report success. Terminal errors must remain observable even when the data queue is full. A slow optional observer must not unnecessarily kill unrelated healthy sessions. Optional lossy telemetry is acceptable only with an explicit choice and observable gap/drop counters.

Do not block the reader on a full subscriber queue, as this can block responses needed to drain that queue. Do not replace one unbounded queue with an unbounded set of detached callback tasks. Explicitly document the overload tradeoff: bounded memory cannot guarantee unlimited lossless progress for a permanently stalled consumer.

Dropping a stream releases its listener and queued memory promptly. Preserve arrival order per subscription. Typed payload decode failures must be visible rather than logged and skipped. For structurally malformed envelopes, fail the connection and pending requests promptly; a decode error in an otherwise valid known payload need not automatically kill unrelated sessions.

### E. Closure, handles, and resource ownership

Provide synchronous close initiation and awaitable durable close completion. Completion means terminal state, pending requests, subscriptions, and transport tasks have been finalized—not merely that a shutdown request was queued. Late and concurrent waiters must observe completion without lost wakeups.

Retain the first terminal reason. Make cleanup idempotent and independent of the command queue. Dropping the final owning handle must initiate cleanup. Define whether Session and subscription handles retain connection ownership, and test those semantics. Avoid task/Arc/handler cycles that keep a socket alive forever.

Failures of either transport half must promptly resolve relevant waiters and stop the other half. Session detach/target destruction should invalidate the corresponding session without indiscriminately terminating other sessions on a healthy connection.

Bound diagnostic retention too. Audit connection-metric registries, completed-request evidence, and event/handler bookkeeping over repeated tab creation and reconnects. Aggregate historical totals without retaining every dead connection forever or making snapshots proportional to all tabs ever visited.

## 7. Browser-runtime migration and compatibility

Move low-level CDP transport/protocol responsibilities out of `src/chromium.rs`. Separate coherent browser-launch, target/session, rendering/capture, and diagnostics responsibilities enough to remove the present coupling. Do not simply replace one monolith with another or force a crate per concept.

Migrate every library-owned known command and event consumer to generated types. This includes bootstrap/domain enablement, navigation, evaluation, request interception, response-body collection, cookies, input, screenshot/capture, target operations, provenance queries, and crawler operations. Replace handwritten response-key extraction, not just method-string construction.

Remove superseded internal CDP JSON helpers and parallel old transport implementations once callers have moved. Keep dynamic JavaScript/hook payload handling where it is genuinely dynamic. Add a focused migration guard that checks reviewed production call sites without blanket-banning all strings or JSON.

Preserve current browser-control/tab-connection topology, startup ramp limits, and global/per-tab body-drain controls initially. Do not conflate command throughput, response-body concurrency, and tab startup. Propose any topology change separately, backed by isolated evidence.

Reconnect belongs to browser supervision, not an invisible WebSocket retry. Re-establish the actual required attachments, domains, subscriptions, and capture configuration explicitly. Do not silently reuse stale session, object, request, or execution-context IDs.

Separate connection-generation invalidation from browser-process provenance. A socket reconnect to the same Chromium process must not automatically create a new browser-process generation. A real replacement must. Concurrent recovery requests must not start competing replacement browsers.

Preserve ownership of external browsers and other applications' tabs. Cleanup and orphan handling must be limited to demonstrably owned resources. Never use a blanket Chrome kill command.

Preserve the rendering contract: readiness, lazy loading, response-body collection, redirects, error responses, cache/service-worker behavior where supported, frames, canvas/shadow DOM capture, scripts/hooks, and finalization boundaries. Test cross-origin/out-of-process frames relevant to existing capture behavior; do not expand this into a promise to implement every browser-automation feature.

Library-owned browser code stays in `js/src/**/*.ts`, with generated JS embedded at compile time. Do not introduce inline ad hoc scripts in Rust. Preserve the top-level Promise completion semantics used by `Runtime.evaluate(awaitPromise=true)`.

Carry structured errors through existing Rust and Python boundaries. Preserve public distinctions between render, crawler, backend, and protocol failures; add targeted compatibility coverage when correcting a bad classification. Keep Python re-exports, `_native.pyi`, and awaitable behavior aligned. Do not broadly change persisted Grab schema or output formats to accommodate an internal transport refactor.

## 8. Deterministic regression suite

Use the existing runtime, an injected clock/deadline seam where useful, and a controllable fake CDP/WebSocket peer. Do not import upstream Tokio test helpers. Synchronize using barriers/channels and observed protocol progress, not long sleeps. Keep production defaults independent of short test deadlines.

Cover at least these scenario groups:

| Area | Required evidence |
|---|---|
| Generator | Mini-protocol byte goldens; full-snapshot deterministic check; nested/cross-domain/recursive typing; enum direction/unknown values; exact wire names; invalid references/collisions; interrupted publication; compile-positive and compile-fail contracts. |
| Handshake/framing | Incorrect accept/status/headers; oversized/slow headers; total deadline; upgrade plus first frame together; fragmented text; interleaved ping; multiple frames; malformed input; unsupported scheme. |
| Correlation | Concurrent out-of-order replies; session isolation; duplicate/late replies; unknown IDs; overflow handling; valid protocol errors preserving code/message/data. |
| Cancellation | Before admission; queued; writer-start boundary; while awaiting response; response/cancel/close races; no orphan entries or permits; no cancelled queued command subsequently started. |
| Events | Registration before enable-time events; cancelled registration acknowledgment; unknown event/raw observation; unknown enum value; payload decode errors; per-subscriber order; unsubscribe; slow/full subscriber with visible terminal failure. |
| Liveness | Event flood cannot starve command producers/timers; blocked writer cannot hang shutdown; a consumer can issue a command without reader deadlock; no work lost on lock contention. |
| Lifecycle | Last-handle drop; explicit close; reader/writer failure; repeated/concurrent/late closed waiters; session detach; reconnect invalidation; same-process versus replacement provenance; long-run metric/handler retention. |

Healthy fixtures must have zero unexplained timeouts, lost responses, lost correctness-critical events, and late responses. Fault-injection tests must instead assert the exact expected failures and counters; an intentionally late response is not required to disappear from telemetry.

For each confirmed pre-existing defect, demonstrate the failing baseline behavior with a focused test or controlled trace where practical, then show the repaired behavior. Do not merely add tests that only exercise the new happy path.

## 9. End-to-end validation, especially Grab

### Stage 1: build, generation, and dependency proof

Run the existing narrow Rust suites and the new generator/protocol/transport tests. Execute the explicit generated-output check. Build supported release artifacts with the existing production profile.

Audit Cargo metadata and the resolved graph, including build/dev edges, all workspace members, supported target-specific dependencies, and feature combinations. Assert on actual package identity, not a substring search of source or dependency aliases. Tokio, tokio-util, tokio-stream, tokio-tungstenite, and any runtime bridge introducing Tokio must be absent from the applicable closure. Do not hide unwanted dependencies behind disabled defaults. Preserve the audit as a runnable regression check.

Compare direct/transitive dependency changes and release artifact size. Keep generator-only dependencies out of the runtime graph. Verify ordinary builds do not regenerate or download protocol definitions.

### Stage 2: Shadowdriver Rust and Python behavior

Use the current documented commands and explicitly select ignored real-browser tests. `cargo test` alone does not run most live Chromium/stress coverage. Run targeted capture-contract, crawler/tab, lifecycle, and cleanup suites; inspect current test names rather than copying obsolete commands.

Rebuild the native package using the documented flow:

```sh
cd ~/d/shadowdriver
uv --directory py sync --reinstall-package shadowdriver
uv --directory py run pytest
```

Ensure the new subcrates and committed generated sources work in wheel/sdist packaging. Build and install the exact optimized wheel into a fresh environment outside the checkout. Smoke-test without Rust, Cargo, Node, or source-tree imports on the runtime path. Chromium remains a prerequisite. Verify asynchronous operations, cancellation, and cleanup through the Python boundary, not only native Rust tests.

Inspect `make release-py` before use: run its permitted component checks rather than accidentally invoking lint/format stages forbidden by repository instructions. This task does not publish a package.

### Stage 3: current Grab with the rebuilt extension

Refresh Grab's actual local native dependency, then verify the import locations:

```sh
cd ~/d/grab
uv sync --reinstall-package shadowdriver
uv run python -c 'import shadowdriver, shadowdriver._native as native; print(shadowdriver.__file__); print(native.__file__)'
uv run pytest
uv run python tools/check_test_parity.py
uv run pytest -m 'browser and not network and not stress' -x -q
uv run pytest -m 'stress and not network' -q
```

Record the loaded extension's path and SHA-256, build profile, source revision/dirty digest, and test environment. An editable install alone does not prove the loaded native code was rebuilt. Keep baseline and candidate artifacts in separate environments where needed.

Discover and run the actual golden/differential capture contracts as well. The commands above are not a substitute for inspecting test collection and checking that intended cases actually ran; zero selected tests is not success.

Preserve current CLI behavior, mirrors, asset rewriting, capture evidence, provenance, telemetry schemas consumed by `status`, multi-site shared-browser ownership, resume/update behavior, and interruption semantics.

### Stage 4: deterministic high-concurrency acceptance

Build or extend a loopback fixture with at least 128 distinct rendered pages, JavaScript-generated per-page markers, query-distinct resource URLs, and at least two identifiable SVG responses per page. Include representative binary/base64 bodies and controlled larger payloads. The existing four-page concurrency smoke test is not a 32/64-tab acceptance test.

Exercise browser-page concurrency at 1, 8, 32, and 64. The 32- and 64-tab gates are required on a suitable machine. Use deterministic fixture-controlled overlap and observed high-water evidence, not a workers flag or a sleep as proof of concurrency. Avoid fixture barriers that deadlock while holding the startup throttle. Keep production startup limits unchanged just to make a test count look good.

For a controlled single-site fixture, demonstrate that the intended number of rendering tabs really overlaps. Distinguish site-local `active_tabs_high_water` from browser-global targets/connections. Grab's worker overrides are per website; multi-site tests must validate aggregate limits separately.

At each gate, assert complete and correctly associated HTML, expected markers, correct resource bytes/hashes, no query-variant cross-contamination, and no unexplained failures/timeouts. Ensure selected assets actually came from CDP: make chosen fixture responses unrecoverable by ordinary HTTP fallback and assert the recorded capture source. A correct-looking mirror rebuilt through fallback can conceal a broken CDP collector.

Inspect final `_grab/chromium.log`, relevant live telemetry, `_grab/diagnostics/integrity.json`, and persisted state/evidence. Validate `capture_manifest`, `capture_attempts`, `crawl_runs`, and `browser_sessions` through semantic queries, not raw SQLite-file equality. Use the documented `grab status`, `grab explain`, and `grab verify` flows for diagnostics and offline replay.

Compare two deterministic captures and baseline-versus-candidate output. Normalize only documented nondeterminism such as temporary origins, run IDs, timestamps, and deliberately changed build/protocol provenance. Do not hide missing resources, changed page content, or unexplained state differences by widening normalization rules.

Include multi-site concurrency, same-process reconnect, true browser replacement, a closed tab, render cancellation, and mid-crawl Ctrl-C with resumable state. Prove temporary profiles/processes, native tasks, pending entries, listeners, and file descriptors are released within bounded cleanup. Do not touch the user's normal Chrome session.

Run 128-tab capacity and longer create/destroy/reconnect probes when the host supports them; treat them as additional qualification rather than pretending 64 tabs proves arbitrary scale. Report an unavailable capacity test as not run, with the concrete constraint—not as a passing smaller substitute.

Network-dependent tests are a separate lane. Prefer controlled local fixtures for decisive gates; real-site probes may supplement them but must not make correctness depend on public-site variability or valuable saved crawls.

## 10. Performance and evidence rules

Compare pre-change versus candidate Shadowdriver through the **same current Python Grab implementation**, fixture, browser version, configuration, build profile, and comparable fresh profiles. Do not compare old Rust Grab to new Python Grab and attribute the difference to this CDP migration.

`tools/stress_compare.py` is useful historical context but currently compares a legacy Rust oracle with the Python port and samples a process PID. It is not already the right native-transport A/B harness. Extend a focused harness or add a small one that measures this change directly; do not rewrite the performance-tooling ecosystem.

Collect multiple alternating baseline/candidate release samples after correctness passes. Record elapsed time/pages per second, driver/native-process memory, browser process-tree memory separately, connection/target counts, pending/queue count and byte high-water marks, body-drain concurrency, parse/decode cost where available, failure/timeout/late-response/overflow counters, and resource state after teardown.

Use at least three samples per side for claims about a stable difference. Do not claim hard percentile or latency guarantees from an insufficient sample. Treat repeatable material slowdowns or memory growth as regressions to investigate; establish an explicit comparison budget before selecting favorable runs. Do not require or promise a speculative speedup from typing alone.

The historical `docs/cdp-performance.md` explicitly records failed acceptance attempts and no clean comparative throughput result. Preserve it as history and add current, reproducible results. A failed baseline is not a performance number; show correctness repair separately and compare throughput only where both runs complete the same required work.

Keep small bounded, sanitized evidence artifacts with commands, versions, hashes, gate outcomes, and useful summaries. Do not commit giant packet dumps, generated browser profiles, cookies, tokens, or private page content. Diagnostic protocol samples must be bounded/redacted rather than logging full malformed messages or evaluated expressions by default.

## 11. Implementation order

1. Characterize current call sites, integration, topology, ownership, and baseline failures; add focused regressions for confirmed hazards.
2. Adopt the generator source, remove runtime/network coupling, establish offline snapshots, provenance, and generator tests.
3. Generate runtime-neutral protocol bindings and the typed send/subscription boundary; demonstrate one complete typed operation/event path without hiding legacy production calls.
4. Harden the existing transport's handshake, envelopes, cancellation, deadlines, queue limits, events, fairness, and shutdown, using narrow independently testable changes.
5. Migrate all known internal CDP calls and event consumers; split coherent modules and remove obsolete machinery.
6. Validate public Rust/Python contracts and packaging, rebuild Grab's dependency, and complete current Grab browser/golden/32-/64-tab acceptance.
7. Complete repeatable measurement, dependency audit, documentation, and the final acceptance matrix.

Maintain one production transport at completion. Temporary migration adapters are acceptable while work proceeds, but do not leave a permanent second backend, a feature-flagged raw implementation, or a supposedly typed wrapper around a dynamic-only core API.

## 12. Definition of done and final report

Completion requires an in-tree cdpkit-derived codegen subcrate; pinned offline deterministic generation; genuine generated Rust command/response/event types used throughout library-owned CDP paths; no Tokio anywhere in the applicable workspace closure; tested transport/lifecycle hardening; preserved Rust/Python/capture contracts; packaging that includes all required generated/runtime sources; and real current-Grab acceptance including required concurrency gates.

Update the relevant architecture, development, testing, debugging, and performance documentation. Keep `AGENTS.md` a short router; put durable implementation knowledge in the appropriate documents. Record raw escape-hatch exceptions, buffering/overflow semantics, cancellation/transmission boundaries, closure semantics, generator update procedure, and protocol-drift behavior.

The final implementation report must identify adopted revisions/licenses and local adaptations; changed boundaries and files; concrete bugs reproduced/fixed; before/after dependency and artifact impact; exact commands, selected test counts, outcomes, and evidence locations; the exact native extension/wheel tested by Grab; concurrency actually observed; remaining raw call sites; and genuine limitations.

Distinguish verified source analysis, executed tests, upstream-reported behavior, and untested assumptions. Do not fabricate benchmark results, treat skipped tests as passed, loosen assertions to conceal regressions, or call the migration complete while ordinary internal operations still use handwritten dynamic CDP. Continue through implementation and integration rather than stopping at a recommendation. Do not commit or push.

## 13. Reference source corpus

Clone/read these repositories as implementation references where useful. Do not add them as Git submodules, runtime dependencies, or workspace members. For moving links, resolve and record the exact source commit before relying on them.

```text
Primary project:
https://github.com/joshuarli/shadowdriver
~/d/shadowdriver
AGENTS.md
Cargo.toml
src/chromium.rs
src/crawler.rs
src/rt.rs
src/lib.rs
src/provenance.rs
py/src/lib.rs
py/src/pool.rs
py/pyproject.toml
py/python/shadowdriver/_native.pyi
docs/architecture.md
docs/development.md
docs/testing.md
docs/debugging.md
docs/rendering.md
docs/cdp-performance.md

Decisive downstream consumer:
https://github.com/joshuarli/grab
~/d/grab
AGENTS.md
pyproject.toml
Makefile
src/grab/coordinator.py
src/grab/cloner.py
src/grab/errors.py
src/grab/chromium_telemetry.py
src/grab/verify.py
tests/test_browser_contracts.py
tests/test_chromium_telemetry.py
tools/fixture_site.py
tools/check_test_parity.py
tools/stress_compare.py

Generator and protocol/lifecycle reference:
https://github.com/yie1d/cdpkit-rs/tree/4515e3f6fd235c6765bfbd8885516691d78b744c
https://github.com/yie1d/cdpkit-rs/blob/4515e3f6fd235c6765bfbd8885516691d78b744c/CHANGELOG.md
cdpkit_codegen/Cargo.toml
cdpkit_codegen/src/parser.rs
cdpkit_codegen/src/semantic.rs
cdpkit_codegen/src/ident.rs
cdpkit_codegen/src/generator.rs
cdpkit_codegen/src/output.rs
cdpkit_codegen/src/update.rs
cdpkit_codegen/src/snapshot.rs
cdpkit_codegen/protocol/README.md
cdpkit_codegen/tests/
cdpkit/src/lib.rs
cdpkit/src/inner.rs
cdpkit/src/listeners.rs
cdpkit/src/error.rs
cdpkit/tests/integration.rs

Independent integration/qualification reference:
https://github.com/nklisch/krometrail
https://github.com/nklisch/krometrail/blob/main/docs/research/rust-cdp-transport-2026-07.md
https://github.com/nklisch/krometrail/blob/main/crates/krometrail-cdp/Cargo.toml
https://github.com/nklisch/krometrail/blob/main/crates/krometrail-cdp/src/transport/cdpkit.rs
crates/krometrail-cdp/src/targets/
crates/krometrail-cdp/tests/production_transport.rs
crates/krometrail-cdp/tests/session_supervision.rs
crates/krometrail-cdp/tests/chrome_session_real.rs
crates/krometrail-cdp/tests/capture_real.rs

Same-author higher-level lifecycle reference:
https://github.com/yie1d/browserkit

Browser Use comparison sources:
https://github.com/browser-use/cdp-use/blob/main/cdp_use/client.py
https://github.com/browser-use/cdp-use/blob/main/pyproject.toml
https://github.com/browser-use/browser-use/blob/main/browser_use/browser/session.py
https://github.com/browser-use/browser-use/blob/main/browser_use/browser/session_manager.py
https://github.com/browser-use/browser-harness/blob/main/pyproject.toml
https://github.com/browser-use/browser-harness/blob/main/src/browser_harness/daemon.py
https://github.com/browser-use/browser-harness/blob/main/src/browser_harness/helpers.py
https://github.com/browser-use/terminal/blob/main/crates/browser-use-browser/Cargo.toml
https://github.com/browser-use/terminal/blob/main/crates/browser-use-browser/src/lib.rs
https://github.com/browser-use/terminal/blob/main/crates/browser-use-browser/src/browser_script_helpers.py

Authoritative wire/schema sources:
https://github.com/ChromeDevTools/devtools-protocol
https://chromedevtools.github.io/devtools-protocol/
https://datatracker.ietf.org/doc/html/rfc6455
```
