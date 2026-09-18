# Architecture

shadowdriver is a Chromium-only browser automation library. The Rust crate
owns Chromium launch, CDP transport, page rendering, crawler sessions, and
process cleanup. The `py` workspace member exposes the public browser and tab
APIs through PyO3.

## Browser lifecycle

Managed sessions use one Chromium child process and one browser-control CDP
connection. A pool semaphore bounds concurrent renders. Each render creates a
dedicated page target and closes it during teardown rather than reusing page
targets; long crawls showed renderer memory growth with target reuse even when
the target count stayed flat.

If a connection dies, the pool first reconnects to the same browser process.
Only a real process replacement advances the browser generation and causes the
pool to capture new process provenance. Browser statistics remain available
for evaluating future lifecycle changes.

## CDP transport

`CdpConnection` is cloneable. Concurrent callers share its WebSocket, and
monotonically increasing command IDs match responses to one-shot waiters.
Read and write tasks own separate WebSocket halves so a cancelled read cannot
corrupt the next frame. Every command is bounded by a timeout.

Pending command state is sharded. The shard lock is released before waking a
waiter, late responses after command timeouts are discarded rather than reused,
and event handlers run after the matching handler list has been snapshotted
outside the registry lock.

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
| `src/chromium.rs` | Chromium launch, CDP transport, render pool, target lifecycle, reconnect, capture, and browser stats. |
| `src/crawler.rs` | `CrawlerSession`/`CrawlerTab`, navigation, evaluation, cookies, fetch, input, request blocking, and generic events. |
| `src/blocking.rs` | Blocking adapters for async browser APIs and utility entry points. |
| `src/cookies.rs` | Internal JSON and Netscape cookie-file parsing. |
| `src/process.rs` | Ports, process metrics, PID tracking, process-group termination, and managed-profile cleanup. |
| `src/provenance.rs` | Stable hashes for browser launch, extensions, and embedded capture components. |
| `src/rt.rs` | Local async runtime facade, task spawning, timers, channels, mutexes, and semaphores. |
| `src/ublock.rs` | Verified uBlock Origin download, unpacking, and versioned cache reuse. |
| `js/src/` | Canonical browser-side TypeScript sources and ambient browser-type declarations. |
| `js/generated/` | Compiler-emitted standalone browser programs embedded at compile time; never hand-edit. Includes lifecycle, readiness, preload, capture, stealth, and scroll helpers. |
| `py/src/lib.rs` | PyO3 wrappers and Python error mapping. Browser-touching methods are async-first. |
| `tests/` | Rust integration tests, fixtures, stress diagnostics, and managed-browser cleanup. |
| `py/tests/` | Python smoke, error-path, extension, and cleanup tests. |
