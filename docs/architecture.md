# Architecture

Shadowdriver is a Chromium-only browser automation library. The Rust crate
owns browser startup, CDP transport, page rendering, crawler sessions, and
process cleanup. By default it starts Hydrogen in a bctl Reactor VM; see
[Browser backends](#browser-backends). Two workspace members produce the typed CDP protocol
boundary; see [CDP protocol generation](cdp-protocol.md).

The `py/` package exposes the Rust session and pool APIs through PyO3. Its
public package and Python 3.15 setup are described in the
[Python SDK guide](../py/README.md).

Async PyO3 entry points use `relay_wakes` (`py/src/wake.rs`).
PyO3's asyncio waker takes the GIL, and the async primitives under the runtime
wake tasks while holding their own locks. If a waker ran directly on a runtime
thread, that thread could hold such a lock while it waited for the GIL, and the
event-loop thread would hold the GIL while it waited for that lock. The two
threads would deadlock. `relay_wakes` passes wakes to a dedicated thread,
keeping Python's GIL acquisition off the runtime thread that holds the lock.
Cancelling a pooled Python operation signals its owning worker to drop the
native future; termination continues independently once started.

Rust is the only maintained browser-control implementation (owner decision,
2026-11-22). The Node SDK in `ts/src`, with `grab-ts` and `ig-ts`, is frozen and
is deleted once IG's port to the extensions repository reaches parity;
`ts/browser/src` stays, because it holds the browser-side programs Rust embeds.
The `ts/` package implements the browser, tab, and pooled-render APIs in
Node.js. It speaks CDP over WebSockets and starts Chromium through Node's
process APIs. Its public operations return promises, while Effect 4 scopes
browser and tab lifetimes inside the implementation. The SDK shares browser capture
programs with Rust. Its runtime boundary and checks are in
`typescript.md`.

## Browser backends

Two backends serve every SDK. The choice is made once, when a session starts.

| Caller specifies | Backend |
| --- | --- |
| a control URL | attach to that browser; nothing is started or stopped |
| `backend` native | host Chromium: the given binary, else `SHADOWDRIVER_CHROMIUM_BINARY`, else `default_chromium_binary()` discovery |
| `backend` bctl | bctl session |
| a binary path, or `SHADOWDRIVER_CHROMIUM_BINARY` set and non-empty | host Chromium |
| nothing | bctl session |

`ChromiumSessionOptions::new(binary, profile)` stays native; `ChromiumSessionOptions::default()` follows the table. Pool options carry `backend: Option<BrowserBackend>` where `None` follows the table.

A bctl session is started with `bctl up NAME --profile NAME --headless|--headed --allow-private 127.0.0.1/32`, attached through `bctl cdp-url NAME`, and released with `bctl down` and `bctl rm` when the session or pool closes or drops. Each SDK-owned session has a fresh profile. Bctl has no profile removal command, so every session leaves one small sparse profile record in the bctl home. The `bctl` executable is found on `PATH`; `make setup` installs a shim in `.venv/bin`. Because `127.0.0.1/32` is allowed, pages in the guest can reach host loopback services.

Bctl owns the guest profile, extensions, adblock, and launch flags, so these requests fail before any session starts. The error names each option and says to set `SHADOWDRIVER_CHROMIUM_BINARY` or select the native backend. Nothing falls back to native silently.

| Unsupported on bctl | Where it is rejected |
| --- | --- |
| host binary, host profile directory, host extensions, `no_sandbox`, native compatibility, `SHADOWDRIVER_RENDERER_PROCESS_LIMIT` | Rust `CrawlerSession::ensure_chromium` (`src/crawler.rs`), Rust `Pool::new` (`src/chromium.rs`), also `http_only` for pools; Python `ensure_browser`, `browser_session`, `Pool.create` through the same code; TypeScript `Browser.connect` (`ts/src/browser.ts`) |
| `file:` URLs | Rust `CrawlerTab::navigate`, `fetch_bytes`, `Pool::render_with`; TypeScript `Tab.navigate`, `fetch_bytes`, `Pool.render_with` |
| Grab `--interactive`, `--extension`, `--profile-root`, `--preserve-native-extensions`, `--no-ublock`, `--http-only`, file seeds | `grab/src/grab/coordinator.py` `run` |

Grab verification replays the mirror from a loopback HTTP server on `127.0.0.1`. Native Chromium needs its HTTP-only launch flag so the `http://` mirror is not upgraded. Chromium does not upgrade IP-literal hosts, so on bctl verification uses neither the flag nor a host profile.

## Browser lifecycle

Managed sessions use one Chromium child process and one browser-control CDP
connection. A pool semaphore bounds concurrent renders. Each render creates a
dedicated page target and closes it during teardown rather than reusing page
targets; long crawls showed renderer memory growth with target reuse even when
the target count stayed flat.

Crawler startup retains an owning child guard through blocking launch, DevTools
discovery, connection, and initial-tab creation. Errors, cancellation, and the
last owner dropping an unclosed owned session schedule termination and reaping.
Explicit persistent `close(false)` leaves Chromium warm and retains a waiter
for eventual exit; `close(true)` awaits termination and marker cleanup. Cleanup
for one profile does not delay acquisition of an unrelated profile.
Targets are tracked before attachment and throughout initialization. Failed or
cancelled closes retain tracking for retry; session teardown owns its worker.

Profile cleanup verifies the kernel-reported executable and exact
`--user-data-dir` argument before signalling a process selected by a PID marker
or process enumeration. It captures descendants before stopping the root.

Rust pools retain the managed-child guard through initialization and browser
replacement. `Pool::terminate().await` waits for a shared teardown worker; a
cancelled waiter leaves cleanup running, and dropping the pool detaches the
worker without blocking.
The TypeScript pool waits for its scoped browser and tab cleanup before a
cancelled render settles.

If a connection dies, the Rust pool first reconnects to the same browser process.
Only a real process replacement advances the browser generation and causes the
pool to capture new process provenance. A pool attached through `control_url`
never searches for or launches a replacement: a failed reconnect returns
`BrowserCrashed` naming the dead browser and its control URL. Browser statistics
remain available for evaluating future lifecycle changes. The TypeScript
recovery path still falls back to managed acquisition after an external
reconnect fails; its current limits are described in [TypeScript](typescript.md).

## Typed CDP boundary

Generated commands and events live in the runtime-neutral
`shadowdriver-cdp-protocol` crate. The maintainer-only generator, pinned
snapshots, and regeneration procedure are documented in
[CDP protocol generation](cdp-protocol.md).

`src/cdp/` is shadowdriver's own transport, built directly on `src/rt.rs`
(`async-io`/`futures-lite`/`async-channel`, no Tokio): handshake and framing
(`wire.rs`), request/response correlation with per-command absolute deadlines
(`pending.rs`), typed and raw event delivery with bounded per-subscription
queues (`subscriptions.rs`), and connection lifecycle (`connection.rs`).
`Connection` and `Session` in `src/cdp/connection.rs` implement the generated
protocol crate's `Sender` trait. Callers send typed commands with
`SomeCommand::new(..).send(&session)` and subscribe to typed events with
`session.subscribe_typed::<SomeEvent>()`. The handles share one socket when
cloned, while reader/writer tasks hold weak references so dropping the last
handle tears the connection down.
`crate::chromium::CdpConnection` is a compatibility facade used by the browser
and crawler layers. `.transport()` and `.session(id)` reach the typed API;
`.command()` and `.send_raw()` are the reviewed dynamic escape hatch (see
below).

Generated `Connection::on_event` handlers share one reliable, bounded raw
subscription and one dispatcher task per connection. The reader only routes an
envelope into that queue; the dispatcher decodes and invokes callbacks in wire
order. This keeps command correlation independent of slow application work
while preserving the `RequestWillBeSent`/`ResponseReceived`/`LoadingFinished`
ordering that render capture state requires. A decode or reliable-overflow
failure is terminal rather than a silent skipped event.

### Typed calls vs. the raw escape hatch

Every known CDP command and event that the browser (`src/chromium.rs`) and
crawler (`src/crawler.rs`) layers use goes through a generated type —
`page::methods::Navigate::new(url).send(&session)`, not a hand-built JSON
object and a string. `tests/migration_guard.rs` enforces this: it holds a
small, reviewed allowlist of the production call sites that still reach
Chromium dynamically (`CdpConnection::command`, `Connection`/`Session::send_raw`)
and fails if a new one appears anywhere else, so a future change cannot
quietly reintroduce a stringly-typed call for a command that already has a
generated equivalent. The allowlist itself documents why each surviving site
is legitimate — mainly the crawler's own public generic API
(`CrawlerSession::command`/`CrawlerTab::command`), which accepts an arbitrary
caller-chosen method name.

## CDP transport

`CdpConnection` in `src/chromium.rs` is cloneable. Concurrent callers share
its WebSocket, and monotonically increasing command IDs match responses to
one-shot waiters.
Read and write tasks own separate WebSocket halves so a cancelled read cannot
corrupt the next frame. Every command carries one absolute deadline computed
at entry, established before admission and carried through queueing, writing,
and the response wait rather than reset at each stage.

Pending command state is sharded. The shard lock is released before waking a
waiter, late responses after command timeouts are discarded rather than reused,
and event handlers run after the matching handler list has been snapshotted
outside the registry lock. A generated command with no return fields uses
`shadowdriver_cdp_protocol::EmptyResponse`, an object-shaped type: Chromium's
`{"result":{}}` and future object fields are accepted, while a missing or `null`
result is a malformed envelope that terminates the connection. Raw observation
is error-bearing; a reliable subscription reports its terminal `CdpError` once
and then remains exhausted instead of becoming a silent EOF.

Connection termination and finalization are distinct. `Connection::close()`
publishes the first terminal reason, fails pending commands and subscriptions,
and shuts down the socket without waiting for the ordinary write queue.
`Connection::closed().await` resolves only after the reader, writer, and any
ordered event dispatcher have exited, so callers can use it as the transport
cleanup barrier.

## Runtime boundary

`src/rt.rs` is the local async facade. It uses:

- `async_executor` for the shared executor and spawned tasks.
- `async_io` for `block_on`, timers, and async TCP wrappers.
- `futures-lite` for I/O traits and small future combinators.
- `async-channel`, `async-lock`, and `event-listener` for channels, mutexes,
  and the local semaphore.

Blocking process, filesystem, DevTools discovery, and WebSocket-handshake work
must use `rt::spawn_blocking` rather than parking the executor thread.
Synchronous adapters for the public Rust API live in `src/blocking.rs`.

## Rendering boundary

The render and capture contract belongs to `docs/rendering.md`. The
architecture-level rule is that shadowdriver supplies generic browser
mechanisms only: navigation, readiness observation, resource collection,
network controls, capture finalization, and diagnostics. Consumer applications
own site-specific hooks and offline or JavaScript-removal policy.

Per-page policy, readiness, diagnostics, and the browser-generation reference
carried by `RenderResult` are specified in `docs/rendering.md`.

## Errors and extensions

Crawler operations expose structured errors rather than requiring callers to
parse strings:

```text
CrawlerError
├── BrowserInUse(BrowserInUseError)
├── Protocol(ProtocolError)
└── Backend(BackendError)
```

`ProtocolErrorKind` and `BackendErrorKind` identify connection, timeout,
decode, startup, process, and filesystem failures.
`CrawlerTab::ready()` and `CrawlerTab::navigate(..., "complete", ...)` return
`ProtocolErrorKind::CommandTimeout` when readiness is not reached by the
requested deadline.

The render API uses `BrowserError` for page and infrastructure failures,
including HTTP status, timeout, connection, protocol, crash, and backend
errors. These two error surfaces remain separate because crawler sessions and
render pools expose different ownership and recovery boundaries.

`ChromiumSessionOptions::extensions` accepts unpacked extension directories
containing `manifest.json`. When extensions are requested, Chromium receives
`--load-extension`; startup also verifies a `chrome-extension://` target so an
extension-free persistent browser cannot be silently reused.

`ensure_ublock_origin()` downloads uBlock Origin `1.72.0`, verifies its
SHA-256, and caches the unpacked extension under
`<cache>/extensions/ublock-origin/1.72.0/chromium/`. The cache root defaults to
`~/.cache/shadowdriver/` and can be overridden with
`SHADOWDRIVER_CACHE_DIR`.

## Source map

| Path | Responsibility |
|---|---|
| `src/lib.rs` | Public Rust API, render types, error types, re-exports, and embedded JavaScript entry points. |
| `src/chromium.rs` | Chromium launch, render pool, target lifecycle, reconnect, capture, and browser stats — built on generated CDP commands/events via `src/cdp`. |
| `src/crawler.rs` | `CrawlerSession`/`CrawlerTab`, navigation, evaluation, cookies, fetch, input, request blocking, and generic events — same typed-command boundary as `chromium.rs`. |
| `src/cdp/mod.rs` | Transport module root: shared constants (queue/deadline/shard limits), request-id allocation, registry-lock helper. |
| `src/cdp/connection.rs` | `Connection`/`Session` handles, reader/writer tasks, command dispatch and typed decode (`send_typed`/`decode_response`), shutdown. |
| `src/cdp/wire.rs` | RFC 6455 handshake, endpoint parsing, frame-prefix carryover. |
| `src/cdp/pending.rs` | Sharded pending-request registry, absolute-deadline waiters, cancellation-safe cleanup. |
| `src/cdp/subscriptions.rs` | Typed and raw event subscriptions, bounded per-subscriber queues, overflow accounting. |
| `src/cdp/metrics.rs` | Bounded connection/command telemetry (`CdpMetricsRegistry`, `CdpTransportMetrics`). |
| `src/cdp/bridge.rs` | Structural `deser_value` ↔ `miniserde::json` conversion at the boundary between the typed transport and the still-`miniserde`-based render/crawler payloads. |
| `src/cdp/testkit.rs` (test-only) | `FakePeer`: a real RFC 6455 server for transport tests, with no browser required. |
| `crates/shadowdriver-cdp-codegen/` | Maintainer-only generator (`publish = false`); offline `generate`/`check`/`update`. See [CDP protocol generation](cdp-protocol.md) for upstream provenance. |
| `crates/shadowdriver-cdp-protocol/` | Generated, runtime-neutral CDP bindings (`Method`, `Event`, `Sender`, `CdpError`) plus `src/generated/<domain>.rs` per CDP domain. |
| `src/blocking.rs` | Blocking adapters for async browser APIs and utility entry points. |
| `src/cookies.rs` | Internal JSON and Netscape cookie-file parsing. |
| `src/process.rs` | Ports, process metrics, PID tracking, process-group termination, and managed-profile cleanup. |
| `src/provenance.rs` | Stable hashes for browser launch, extensions, and embedded capture components. |
| `src/rt.rs` | Local async runtime facade, task spawning, timers, channels, mutexes, and semaphores. |
| `src/ublock.rs` | Verified uBlock Origin download, unpacking, and versioned cache reuse. |
| `py/` | PyO3 extension and typed Python package for session and pooled-render callers. |
| `ts/browser/src/` | Canonical browser-side TypeScript sources and ambient browser-type declarations. |
| `ts/browser/generated/` | Compiler-emitted standalone browser programs embedded at compile time; never hand-edit. Includes lifecycle, readiness, preload, capture, stealth, and scroll helpers. |
| `ts/` | Node.js/TypeScript browser, tab, utility, and pooled-render implementation. |
| `ts/src/protocol.generated.ts` | Generated CDP commands, events, and Effect Schema decoders from the pinned protocol snapshots. |
| `ts/src/browser_scripts.generated.ts` | Embedded shared browser programs and their component hashes. |
| `ts/src/cdp.ts` | WebSocket CDP transport, event routing, and request correlation. |
| `ts/src/browser.ts` | Chromium launch, browser and tab operations, and utility entry points. |
| `ts/src/pool.ts` | Bounded rendering, resource collection, readiness, and TypeScript telemetry. |
| `grab/` | Python website mirror CLI and crawler application (default). |
| `ig/` | Python Instagram archive application (default). |
| `grab-ts/` | TypeScript website mirror prototype (explicitly experimental). |
| `ig-ts/` | TypeScript Instagram archive prototype (explicitly experimental). |
| `tests/` | Rust integration tests, fixtures, stress diagnostics, the migration-guard and no-Tokio audits, and managed-browser cleanup. |
