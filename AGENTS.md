# shadowdriver

Headless Chromium automation library with Python bindings. Drives Chromium
through CDP — no intermediate Selenium or WebDriver server.

## Repo layout

```
├── Cargo.toml          workspace root + core Rust library crate
├── src/
│   ├── lib.rs          public API, error types, re-exports, JS entry points
│   ├── chromium.rs     Chromium backend (CDP, launch, reconnect, render pool)
│   ├── crawler.rs      session/tab API (sessions, tabs, network, commands)
│   ├── process.rs      browser process lifecycle (poll, kill, cleanup)
│   └── ublock.rs       uBlock Origin extension download, verification, and unpacking
├── js/                 browser-side JS (stealth, scroll, lazy-load, DOM settle)
├── py/                 Python bindings (PyO3 + maturin)
│   ├── Cargo.toml      workspace member, lints inherit from root
│   ├── pyproject.toml  maturin config, profile = "dist"
│   ├── src/lib.rs      PyO3 wrappers for all public types and functions
│   ├── tests/          pytest suite (smoke, error paths, cleanup)
│   └── README.md       Python API reference
├── tests/              Rust integration tests
│   └── zzz_cleanup.rs  kills leftover browser processes
├── clippy.toml
├── Makefile            lint, test, build
└── AGENTS.md
```

## Architecture

Chromium is the only supported backend. One managed browser child process per
session, driven over CDP through a fastwebsockets WebSocket. A semaphore
bounds concurrent tab renders. Tabs are created as page targets through CDP
and closed on drop.

Chromium deliberately creates and closes a page target for every render. An
earlier implementation reused targets to avoid `Target.createTarget` and
`Target.closeTarget` overhead, but sustained navigation caused Chromium
renderer memory to grow substantially even while the target count stayed flat.
Per-render target teardown gives Chromium a reliable page and renderer
lifecycle reset and has been more stable for long crawls.

The Chromium stats API remains available for measuring this tradeoff. It
reports target, process, RSS, JavaScript heap, and DOM metrics so a future
reuse implementation can be evaluated against long-running crawl data.

### Connection model

The CDP connection in `chromium.rs` is cloneable. The pool mutex is held only while checking/replacing a dead
connection and cloning the handle. Concurrent commands share the same
WebSocket and are matched by monotonically increasing command IDs with
one-shot response channels.

On a dead connection, the backend attempts WebSocket reconnect to the same
browser process before falling back to a relaunch.

### Provenance and render policy

`Pool` assigns a monotonic browser generation to each managed Chromium
process. A CDP WebSocket reconnect retains that generation; a real process
replacement advances it. The immutable `BrowserSessionProvenance` snapshot is
captured once when a generation starts and can be resolved later through
`Pool::provenance_for_generation()`. Render results retain only the generation
reference, so capture callers never need a per-page `Browser.getVersion` call.

Use `Pool::render_with(RenderRequest)` for per-page capture behavior. A
`RenderPolicy` carries its stable hash, named hooks, generic network access
rules, and capture toggles. `RenderDiagnostics` contains bounded stage timing,
hook, network, readiness, and fingerprint evidence. Shadowdriver executes only
generic browser mechanisms; consumer policy decides site or offline behavior.
See `docs/rendering.md` for the detailed public contract and bounds.

### Error types

```
CrawlerError
├── BrowserInUse(BrowserInUseError)   profile locked by another session
├── Protocol(ProtocolError)           CDP protocol error, connection dead
└── Backend(BackendError)             process/filesystem error
```

`ProtocolError` and `BackendError` carry structured `kind` enums
(`ProtocolErrorKind`, `BackendErrorKind`) so callers can match on specific
failure modes without string-parsing.

### Extensions (uBlock Origin)

`ChromiumSessionOptions` accepts an `extensions: Vec<PathBuf>` field. Each
path must point to an unpacked Chrome extension directory (containing
`manifest.json`).

When extensions are present, Chromium is launched with `--load-extension`
instead of `--disable-extensions`. The connection layer verifies that a
`chrome-extension://` target appears before accepting a persistent browser,
preventing silent reuse of an extension-free browser that was launched before
extensions were requested.

**`ensure_ublock_origin()`** downloads uBlock Origin 1.72.0 from GitHub,
verifies its SHA-256 checksum, unzips it into a versioned cache directory
(`~/.cache/shadowdriver/extensions/ublock-origin/1.72.0/chromium/`), and
returns the path. Subsequent calls reuse the cached directory. The cache key
is namespaced by version so bumping `UBLOCK_ORIGIN_VERSION` triggers a fresh
download.

`SHADOWDRIVER_CACHE_DIR` overrides the cache root (same as the profile cache).

## Build

```bash
make build                           # cargo build
cargo build --profile dist           # optimized build (fat LTO, stripped)
cd py && uv run pytest                         # build the extension as needed and run Python tests
cd py && uv sync --reinstall-package shadowdriver # force a clean extension rebuild
cd py && uv run --with maturin maturin build     # wheel
```

## Test

```bash
make test                            # cargo test + pytest
```

`make test` runs the Rust unit/integration tests followed by the Python smoke
tests. Both suites use temporary profile directories so the managed profile
cache (`~/.cache/shadowdriver/`) is never touched.

Cleanup hooks are **deterministic** — they walk tracking files, not `ps`
heuristics. Every browser shadowdriver launches writes a `browser-pid` file
(plus `devtools-port`). The cleanup walks known cache dirs for
these files, terminates the process group, kills any subprocess stragglers
that reference the profile directory, and only clears the tracking files
after confirming the browser PID is dead.

For isolation, the Rust test support module uses a disposable cache directory
under the system temp directory, while the Python `conftest.py` creates its
own temporary cache directory. Both are removed by their respective test
cleanup hooks, so the user's real cache is never touched by browser tests.

- Rust: `tests/zzz_cleanup.rs` (runs last, calls `kill_all_managed_browsers`)
- Python: `tests/conftest.py` (`pytest_sessionfinish` hook)

This ensures `cargo test` and `pytest` never leak dangling Chromium
processes, even if a prior session left processes behind.

## Debugging hung browser processes

Stalls typically manifest as a test or `block_on` caller that never
returns. The runtime is single-threaded per `block_on` entry point
(`futures::executor::block_on` parks one OS thread; `rt::spawn`/
`spawn_blocking` run on their own threads), so a stall almost always
means a future parked in the kernel on the executor thread — every
other ready future is then starved. Find that parked frame first.

Do not reach for `lldb`/`dtrace` by default — `lldb` attach and `dtrace`
require SIP disabled on this host and will fail. Use `sample`, which
works on any process you own.

Workflow:

```bash
# 1. Launch the hanging test in the background, capturing logs.
nohup cargo test --test chromium_persistence -- --ignored --nocapture \
  > /tmp/chrom_persist_test.log 2>&1 &
echo "launcher pid: $!"

# 2. Give it time to reach the hung state (Chromium launch ~5-8s).
sleep 8

# 3. Locate the test binary's pid (not cargo's, not Chromium's).
TESTPID=$(pgrep -f 'target/debug/deps/chromium_persistence' | head -1)
echo "test pid: $TESTPID"

# 4. Sample all threads for 5s. -mayDie keeps sample from erroring if
#    the process exits mid-sample. Output is human-readable text.
sample $TESTPID 5 -mayDie -file /tmp/chrom_persist_sample.txt

# 5. Filter for the interesting frames. Demangled Rust symbols show
#    up as `_R…` prefixes; the human-readable path components
#    (e.g. `12shadowdriver8chromium13poll_devtools`) are searchable.
rg -n 'shadowdriver|recvfrom|park|semaphore_timedwait|__ps' \
  /tmp/chrom_persist_sample.txt | head -60

# 6. Clean up the hung test and any Chromium it spawned.
kill $TESTPID
pkill -f chromium_persistence
pkill -f 'Ungoogled-Chromium.*shadowdriver-'
```

Interpretation notes:

- A frame in `__recvfrom` / `read` / `__psynch_cvwait` on the test's
  main thread is the actual blockage. Walk up the symbol stack to find
  the shadowdriver function that issued the blocking call — that's the
  bug site. (See `HANDOFF.md` for the canonical example:
  `resolve_browser_ws_url` doing synchronous `read_to_end` on the
  executor thread.)
- `semaphore_timedwait_trap` on `run_tests_console`'s helper thread is
  normal — that's libtest waiting for the test to finish, not the bug.
- `rt::sleep` uses a background thread + `oneshot`; if the executor
  never wakes it, the stall is *upstream* (the executor thread is
  parked in the kernel on something else), not in `rt::sleep` itself.
  Validate with `cargo test --lib block_on_tests` before chasing unpark
  hypotheses.

## Conventions

- **Prefer serial investigation over explore agents.** Do not spawn explore/research subagents to look through this codebase. Read files directly, inline in the conversation. The overhead of agent dispatch and context duplication outweighs any parallelism benefit when files are a few keystrokes away. Regular coding subagents (for independent implementation tasks) are fine.
- **No banner/separator comments.** No `// ---`, `// ====`, `// ── Section ──`.
- **Comments document why, not what.** Tricky constants, workarounds, and
  non-obvious behavior must have comments. Don't silently drop existing
  comments during refactors.
- **Lints are workspace-level.** `[workspace.lints.clippy]` in root
  `Cargo.toml`. `py/` inherits via `[lints] workspace = true`.
- **The core crate is dependency-lean.** No large framework crates. JSON via
  `miniserde`, hashing via `rustc-hash`, randomness via `fastrand`.
- **`HashMap`/`HashSet` are disallowed.** Use `FxHashMap`/`FxHashSet` from
  `rustc-hash` instead (enforced by `clippy.toml`).
- **No site-specific logic in shadowdriver.** Instagram selectors, GraphQL
  envelopes, rate-limit policy belong in the consuming app. Shadowdriver
  provides generic tabs, events, request blocking, cookies, fetch, and input
  helpers.
- **Browser-side JS is embedded at compile time.** `include_str!` in
  `lib.rs` — no runtime file I/O for scripts.
- **Python bindings are async-first.** Every browser-touching function returns
  an awaitable so callers stay on one event loop.
- **The `dist` profile is for production builds.** `lto = "fat"`,
  `codegen-units = 1`, `strip = true`. maturin uses it by default
  (`pyproject.toml` `profile = "dist"`).
- **Chromium is the only backend.** There is no browser-selection parameter
  anywhere in the API; do not reintroduce one without a second backend to
  support.

## Module map

| Path | Purpose |
|---|---|
| `src/chromium.rs` | CDP implementation, Chromium launch args, stealth JS with canvas noise, reconnect logic, orphaned tab cleanup. |
| `src/crawler.rs` | `CrawlerSession`, `CrawlerTab`, navigation, evaluate, network events, CDP-to-generic event mapping. |
| `src/lib.rs` | Public API, `BrowserError`, JS `include_str!` entry points, default binary path. |
| `src/provenance.rs` | Stable browser, extension, launch-policy, and embedded capture-component provenance hashing. |
| `src/process.rs` | Port discovery, PID tracking, process-group termination, managed-profile cleanup walk. |
| `src/ublock.rs` | Downloads and caches uBlock Origin for Chromium. SHA-256 verification, unzip, versioned cache dir. |
| `py/src/lib.rs` | PyO3 wrappers: `Browser`, `Tab`, `BrowserSessionContext`, all free functions, error mapping (`to_py_err`). |
| `js/` | Browser-side scripts: stealth overrides, forced lazy-load, asset preloading, DOM settle, pre-capture fixups. |
