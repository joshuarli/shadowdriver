# shadowdriver

Headless browser automation library with Python bindings. Drives Chromium and
Firefox through their native protocols (CDP and WebDriver BiDi) — no
intermediate Selenium or WebDriver server.

## Repo layout

```
├── Cargo.toml          workspace root + core Rust library crate
├── src/
│   ├── lib.rs          public API, error types, re-exports, JS entry points
│   ├── bidi.rs         WebDriver BiDi protocol (fastwebsockets, frame-level IO)
│   ├── chromium.rs     Chromium backend (CDP, launch, reconnect, render pool)
│   ├── crawler.rs      generic crawler API (sessions, tabs, network, commands)
│   ├── firefox.rs      Firefox backend (BiDi, launch, profile, render pool)
│   ├── prefs.rs        Firefox profile preferences (user.js)
│   ├── process.rs      browser process lifecycle (launch, poll, kill, cleanup)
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

### Backends

Two backends share a common trait surface through `crawler.rs`:

| | Firefox | Chromium |
|---|---|---|
| Protocol | WebDriver BiDi | CDP |
| Transport | WebSocket (fastwebsockets) | WebSocket (fastwebsockets) |
| Stealth | user.js prefs, `privacy.resistFingerprinting` | Chrome DevTools Protocol overrides + canvas noise JS |
| Process mgmt | `process.rs` (fork, poll, kill) | `process.rs` (fork, poll, kill) |
| Network layer | BiDi `network.*` events + `network.getData` | CDP `Network.*` events + `Network.getResponseBody` |

Both backends use one managed browser child process per session. A semaphore
bounds concurrent tab renders. Tabs are created through the backend protocol
and closed on drop.

### Connection model

`BidiConnection` (and the equivalent CDP connection in `chromium.rs`) is
cloneable. The pool mutex is held only while checking/replacing a dead
connection and cloning the handle. Concurrent commands share the same
WebSocket and are matched by monotonically increasing command IDs with
one-shot response channels.

On a dead connection, both backends attempt WebSocket reconnect to the same
browser process before falling back to a relaunch.

### Error types

```
CrawlerError
├── BrowserInUse(BrowserInUseError)   profile locked by another session
├── Protocol(ProtocolError)           BiDi/CDP protocol error, connection dead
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

`SHADOWDRIVER_CACHE_DIR` overrides the cache root (same as profile caches).

## Build

```bash
make build                           # cargo build
cargo build --profile dist           # optimized build (fat LTO, stripped)
cd py && uv run --with maturin maturin develop   # build + install .so for dev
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
(plus `bidi-port`/`devtools-port`). The cleanup walks known cache dirs for
these files, terminates the process group, kills any subprocess stragglers
that reference the profile directory, and only clears the tracking files
after confirming the browser PID is dead.

For isolation, `make test` sets `SHADOWDRIVER_CACHE_DIR` to a temp directory
that is removed after the run, so the user's real cache is never touched.
Running `cargo test` directly scans the real cache dirs for convenience
during development.

- Rust: `tests/zzz_cleanup.rs` (runs last, calls `kill_all_managed_browsers`)
- Python: `tests/conftest.py` (`pytest_sessionfinish` hook)

This ensures `cargo test` and `pytest` never leak dangling Chromium or Firefox
processes, even if a prior session left processes behind.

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

## Module map

| Path | Purpose |
|---|---|
| `src/bidi.rs` | WebDriver BiDi over fastwebsockets. Manual ping/close handling so `tokio::select!` can safely drop reads. |
| `src/chromium.rs` | CDP implementation, Chromium launch args, stealth JS with canvas noise, reconnect logic, orphaned tab cleanup. |
| `src/crawler.rs` | `CrawlerSession`, `CrawlerTab`, navigation, evaluate, network events, CDP-to-generic event mapping. |
| `src/firefox.rs` | Firefox render pool, BiDi-based session/tab management, profile isolation, connection restart on death. |
| `src/lib.rs` | Public API, `BrowserError`, JS `include_str!` entry points, `DEFAULT_*` paths, `managed_profile_dirs()`. |
| `src/prefs.rs` | Firefox `user.js` preferences as a const array. |
| `src/process.rs` | Process launch, port discovery, PID tracking, process-group termination, profile cache/lock cleanup. |
| `src/ublock.rs` | Downloads and caches uBlock Origin for Chromium. SHA-256 verification, unzip, versioned cache dir. |
| `py/src/lib.rs` | PyO3 wrappers: `Browser`, `Tab`, `BrowserSessionContext`, all free functions, error mapping (`to_py_err`). |
| `js/` | Browser-side scripts: stealth overrides, forced lazy-load, asset preloading, DOM settle, pre-capture fixups. |
