# RFC 0001: One maintained browser-control owner

- **Status:** Draft
- **Ticket:** SHD-42 (open)
- **Date:** 2026-11-20
- **Base commit:** cce078c

## Summary

Rust and TypeScript each implement Chromium launch, process ownership, CDP
transport, tab lifecycle, render pools, recovery and capture. Every default
consumer reaches the Rust implementation: Grab, IG, the Python SDK, bctl's
Rust crate, and the grab runs that bctl spawns. The TypeScript lifecycle and
capture code serves two frozen prototypes and one external benchmark script.
That script only attaches to a bctl browser and drives one tab.

This RFC recommends making Rust the only owner of browser processes, pools,
recovery and capture. The TypeScript SDK would become an attach-only client:
it connects to a control URL, drives tabs, and never launches, replaces or
terminates a browser. The work is staged. Duplicate expansion is frozen now,
a deprecation release follows, and code is removed only after the evidence
in [Evidence gates](#evidence-gates) passes. Grab capture and IG's adapter
are unchanged because no Rust code changes.

The recommendation rests on which code the consumers call. It does not claim
that either language gives better reliability or throughput.

## Context

The ticket (TODO.md, SHD-42) records the problem: two lifecycle
implementations share only the browser-side programs in `ts/browser/`. Grab
needs the rendered capture engine. IG needs a much narrower session and tab
boundary.

A concurrent lane is making bctl sessions the default backend, with native
Chromium as an opt-in. IG already defaults to bctl
(`ig/src/instagram/bctl.py:15`). Under bctl, the bctl daemon owns the
browser process. Shadowdriver attaches through a control URL, so the parts
it still owns are:

- the transport;
- target and tab lifecycle;
- reconnect without relaunch;
- capture.

Each option below is judged on that attach path as well as on the native
opt-in path.

## Decision criteria

These criteria were set before the options were compared.

1. **Grab capture is preserved.** Render results, collected bodies,
   readiness, diagnostics, generations and provenance keep their current
   behavior for Grab.
2. **IG's narrow boundary is preserved.** IG keeps `TabLike` plus the few
   browser calls it makes, and its policy stays in the application.
3. **The bctl attach path stays correct.** Attaching never launches,
   replaces or terminates the browser bctl owns. Close disconnects cleanly,
   and capability revocation stays with the application.
4. **Each lifecycle contract has one owner.** Cancellation, recovery, capture
   and process ownership are each defined in one place.
5. **Migration cost and blast radius are bounded.** The work must not break
   consumers that have not been inventoried, and must not add a binding
   boundary unless a consumer needs it.
6. **Evidence can confirm it.** The choice can be checked with existing
   suites and consumer workflows.

## Consumer inventory

Paths are relative to the shadowdriver repository unless they are prefixed
with `bctl:` (`/Users/developer/repos/bctl`) or `toolbox:` (`/Users/developer/repos/toolbox`).

### Grab (Python, default): pool render only

Grab calls only the Python `Pool` API, which wraps the Rust `chromium::Pool`.
It never uses `Browser`, `Tab`, `connect_browser` or `ensure_browser` in
`grab/src/grab/`. The one exception is a test fixture at
`grab/tests/test_html.py:1483`.

| SDK entry point | Grab call sites | Purpose |
|---|---|---|
| `chromium_startup_environment` | `grab/src/grab/coordinator.py:405-415` | Managed launch, skipped when `--control-url` is set |
| `default_chromium_binary` | `coordinator.py:420`, `verify.py:530` | Binary for attach and for replay |
| `BrowserOptions`, `BrowserCommonOptions`, `ChromiumBackendOptions` | `coordinator.py:433-464`, `verify.py:531-556` | Crawl options (`control_url` at `coordinator.py:456`) and replay options (`control_url=None` at `verify.py:554`) |
| `Pool.create` | `coordinator.py:467`, `verify.py:287` | Crawl pool and replay pool |
| `Pool.default_render_policy`, `RenderPolicy` fields, `stable_hash` | `cloner.py:1072-1089`, `cloner.py:1361`, `verify.py:420-427` | Per-site scroll, settle, hooks and network policy |
| `Pool.render` | `cloner.py:1396`, `verify.py:429` | Crawl capture, raced against site cancellation; offline replay |
| `Pool.provenance_for_generation`, `Pool.provenance` | `cloner.py:1422`, `verify.py:337` | Browser identity per capture attempt |
| `Pool.set_cookies_file`, `open_interactive_tab`, `cookies_json` | `coordinator.py:542`, `coordinator.py:553`, `auth.py:45` | Cookies, interactive login, HTTP fallback cookies |
| `Pool.chromium_stats`, `chromium_live_stats` | `chromium_telemetry.py:222`, `chromium_telemetry.py:233` | Telemetry TSV |
| `Pool.terminate`, `force_terminate` | `coordinator.py:529`, `:657`, `:512`, `:734`; `verify.py:298` | Unwind, shutdown, signals, `--max-runtime` |
| `ScriptHook`, `HookPhase`, `HookFailurePolicy`, `NetworkAccessPolicy` | `cloner.py:1064-1118`, `mirror_policy.py:39`, `verify.py:493-519` | Site hooks, offline reveal, loopback-only replay |
| `RenderError` | `cloner.py:1354`, `cloner.py:1398`, `verify.py:430` | Reads `.error`, `.diagnostics`, `.browser_generation` |

Grab reads these capture fields:

- `html` and `final_url`;
- `document_metadata`;
- `readiness`, including its termination and policy changes;
- `collected_responses`;
- `canvas_data_uris`;
- `browser_generation`;
- these diagnostics: stage timings, hook results, fingerprint, network
  observations and truncation.

The fields are read at `cloner.py:1185-1622`, `cloner.py:2218-2670` and
`verify.py:440-448`.

Grab branches on these error kinds:

- `http_status` 429 (`cloner.py:1178`, `:1890`);
- `not_html` (`cloner.py:1902`);
- `browser_crashed`, fatal only when attached (`cloner.py:1870-1871`,
  `:1911-1912`);
- `pool_closed` (`chromium_telemetry.py:178-187`);
- `is_infrastructure()` (`cloner.py:1412`).

Grab has no bctl backend of its own. It attaches with `--control-url`
(`cli.py:129`). bctl uses that same flag when its daemon spawns grab
(`bctl:crates/bctl/src/runs.rs:297-299`) and in its bench harness
(`bctl:tests/bench/macos_workflows.py:332-333`).

### IG (Python, default): session and tab only

IG never uses `Pool`, `render`, `RenderPolicy` or `RenderRequest`. It builds
its own media capture from tab events and `response_body`
(`ig/src/instagram/browser.py:62-180`).

- **Boundary.** `TabLike` declares eight members
  (`ig/src/instagram/browser_types.py:7-26`):
  - `context`
  - `command`
  - `add_handler`
  - `get_cookies`
  - `evaluate`
  - `activate`
  - `close`
  - `response_body`

  These are backed by `PyTab` over `CrawlerTab` (`py/src/lib.rs:127-131`,
  `src/crawler.rs:665-990`). IG also calls these members that `TabLike` does
  not declare:
  - `fetch_bytes` (`browser.py:461`)
  - `block_requests` (`browser.py:558`)
  - `clear_handlers` (`browser.py:288`)
  - `navigate` (`cli/fingerprint.py:149`)
- **bctl attach (default).** `bctl.start` runs `bctl up` and then
  `bctl cdp-url` (`ig/src/instagram/bctl.py:63-74`). IG then calls
  `shadowdriver.connect_browser(url, stealth=True)` (`browser.py:370`). That
  goes through `CrawlerSession::connect_external` (`py/src/lib.rs:440-468`,
  `src/crawler.rs:340-347`). On close, `AttachedBrowser.close` ignores
  `terminate`, disconnects, and revokes the capability
  (`bctl.py:89-98`).
- **Native opt-in.** IG calls `ensure_ublock_origin`, then
  `ensure_browser(..., persistent=True)` (`browser.py:394-410`). Login uses
  `launch_browser_window` and `wait_browser_window_exit`
  (`cli/login.py:30-35`), and cleanup uses `kill` (`browser.py:633`).
- **Recovery.** IG finds a lost connection by matching `ProtocolError`
  message substrings (`browser.py:34-52`). It restarts the browser at most
  three times (`profile_scan.py:51`, `profile_scan.py:819-828`). It never
  matches `BrowserError.kind`.

### Python SDK: PyO3 over the Rust crate

The Python SDK has no lifecycle of its own.

- `Browser` wraps `CrawlerSession` (`py/src/lib.rs:120-125`), `Tab` wraps
  `CrawlerTab`, and `Pool` wraps `chromium::Pool` (`py/src/pool.rs:2242-2391`).
- The only lifecycle logic it adds is the async bridge:
  - `relay_wakes` (`py/src/wake.rs`; `docs/architecture.md:12-20`).
  - The cancel-on-drop render worker (`py/src/pool.rs:2152-2212`).
- Other Python users:
  - bctl qualification attaches through `connect_browser`
    (`bctl:tests/qualification/shadowdriver_attach.py:22`,
    `bctl:tests/qualification/profile_modes.py:66`).
  - toolbox launches through `ensure_browser`
    (`toolbox:src/tool/movies/scraper.py:952`).

### Rust crate: consumed directly by bctl

bctl pins the crate at `b1e7b18`:

- `bctl:crates/bctl/Cargo.toml:39`
- `bctl:crates/proof/Cargo.toml:11`

It uses `CrawlerSession`, `CrawlerTab`, `ChromiumSessionOptions` and
`BrowserIdentityMode` in these places:

- `bctl:crates/proof/src/main.rs:12`
- `bctl:crates/bctl/tests/cdp.rs:10`
- `bctl:crates/bctl/tests/profiles.rs:9`
- `bctl:crates/bctl/tests/runs.rs:14`

### TypeScript SDK and its users

The SDK exports these groups (`ts/mod.ts:3-31`):

- `Browser`, `Tab` and `BrowserSessionContext`;
- the launch, process and window helpers;
- `Pool`;
- the `types.ts` render types;
- hashing utilities.

Its users:

- **bctl bench, the only known external user.**
  `bctl:tests/bench/shadowdriver_workflow.mjs` loads `ts/dist/mod.js` by
  path (`:5`; path set at `bctl:tests/bench/macos_workflows.py:320`). It
  makes these calls:
  - `Browser.connect({control_url: BCTL_CDP_URL, profile_dir, headless, identity_mode: BROWSER_NATIVE, stealth: false})` (`:6-12`)
  - `browser.new_tab(undefined, false)` (`:14`)
  - raw `tab.command` for emulation, accessibility, input and screenshot (`:16-31`)
  - `tab.navigate(..., "complete")` (`:17`)
  - `tab.evaluate` (`:20-27`)
  - `browser.command("Browser.getVersion")` (`:37`)
  - `tab.close()` (`:39`)
  - `browser.close(false)` (`:42`)

  It then calls `process.exit(0)` (`:44`) to work around SHD-43. It uses no
  launch, pool, capture or recovery API. The Linux and external-target
  harnesses use the same script (`bctl:tests/bench/linux_workflows.py:181`,
  `bctl:tests/bench/external_workflows.py:293-294`).
- **`grab-ts/` (frozen prototype).** It uses `Pool` and the render and policy
  types:
  - `grab-ts/src/coordinator.ts:6`
  - `grab-ts/src/cloner.ts:4-5`
  - `grab-ts/src/main.ts:5-10`
  - `grab-ts/src/verify.ts:7-20`
- **`ig-ts/` (frozen prototype).** It uses `Browser` and `Tab`
  (`ig-ts/src/browser.ts:3`). It also uses these launch and process helpers
  (`ig-ts/src/diagnostics.ts:4`, `ig-ts/src/main.ts:1`):
  - `kill`
  - `launch_browser_window`
  - `wait_browser_window_exit`
  - `profile_process_commands`
- **Other repositories.** No other repository under `/Users/developer/repos`
  imports the TypeScript package by name. Package-registry consumers have not
  been checked (see Q1).

## Duplicated contracts

Each row is one contract that both implementations define independently.

| Contract | Rust | TypeScript | Current divergence |
|---|---|---|---|
| CDP transport | `src/cdp/` (`connection.rs`, `pending.rs`, `subscriptions.rs`, `wire.rs`) | `ts/src/cdp.ts` | Separate deadline, correlation and subscription implementations |
| Launch arguments | `chromium_args`, `src/chromium.rs:4500-4523` | `chromium_args`, `ts/src/browser.ts:310` | Kept aligned by a shared fixture (commit 7730efc), a recurring parity cost |
| Startup environment, DevTools discovery | `src/chromium.rs:890-960`, `resolve_browser_ws_url` at `src/chromium.rs:4735-4760` | `ts/src/browser.ts:430`, `ts/src/browser_discovery.ts` | Equivalent intent |
| Process and profile cleanup | `src/process.rs:193`, `:560`, `:615`, `:732` | `parse_process_table` and `process_tree`, `ts/src/browser.ts:136-233`; `kill` at `:1608` | Two implementations of exact-`--user-data-dir` matching |
| uBlock download and cache | `src/ublock.rs` | `ts/src/ublock.ts:7-22` | Version and hash pinned in both places |
| Provenance hashing | `src/provenance.rs` | `ts/src/provenance.ts` | TypeScript must reproduce "the Rust schema" (`docs/typescript.md:147`) |
| Ownership on close | `CrawlerSession::close_owned`, `src/crawler.rs:619-658`; attached sessions only close the socket (`:630-632`) | `Browser.close`, `terminate` and `force_terminate`, `ts/src/browser.ts:929-972`; ownership is `#child !== undefined` (`:602`) | Separate ownership rules |
| Pool recovery | `Pool::connection`, `src/chromium.rs:3049-3163`; attached pools return `BrowserCrashed` (`:3098-3105`) | `#ensureBrowser`, `#recoverBrowser` and `#replaceBrowser`, `ts/src/pool.ts:725-812`; attached pools return `browser_crashed` (`:769-772`) | Same rule implemented twice. `docs/architecture.md:62-64` still describes the TypeScript fallback that SHD-27 removed |
| Reconnect | `try_reconnect`, `src/chromium.rs:3165-3191` | `#reconnect`, `ts/src/browser.ts:991-1002` | Equivalent intent |
| Pool termination | `start_termination` and `terminate`, `src/chromium.rs:3200-3252`; external targets closed one by one (`:3225`) | `terminate` and `force_terminate`, `ts/src/pool.ts:708-723` | Separate admission-stop and teardown orderings |
| Render cancellation | Deadline wraps queue wait and render (`src/chromium.rs:1376-1395`). A dropped render arms `TabCleanupGuard`, whose `Drop` detaches tab close (`:1660-1665`, `:5856-5875`). The Python worker cancels on drop (`py/src/pool.rs:2152-2212`) | An `AbortController` per render (`ts/src/pool.ts:225-227`). `acquireUseRelease` awaits tab close before settling (`:249-256`). Terminate aborts every controller (`:711`) | Rust detaches tab cleanup, while TypeScript awaits it (`docs/architecture.md:52-53`) |
| Transient-document retry | Three attempts (`src/chromium.rs:59`, `:1653`, `:1727`) | Three attempts (`ts/src/pool.ts:263-267`) | Constant duplicated |
| Body collection policy | `should_collect_body` keeps only images, fonts, media, CSS and octet streams up to 512 MiB (`src/chromium.rs:47`, `:2392`, `:3803-3837`). At most 64 pending captures per tab (`:55`, `:1971`) | Collects every non-Document body (`ts/src/pool.ts:417`). No size or backlog bound is visible in `pool.ts` | **Different capture output for the same page** |
| Body omission reporting | `NetworkObservation` has no omission field (`src/lib.rs:373-381`) | `body_collection_error` (`ts/src/pool.ts:53-62`, `:436`) | TypeScript reports failures Rust omits silently (SHD-37) |
| Body drain bound | 60 s (`src/chromium.rs:60`, `:2979-3011`) | Bounded only by the render deadline (`ts/src/pool.ts:578-593`) | Different timeout surface |
| Tab startup concurrency | `src/chromium.rs:70-80` | `ts/src/pool.ts:88` | Duplicated default and override |

Three conclusions follow from the table:

- The shared browser programs do not make capture identical. The two
  engines already choose different bodies and report omissions differently.
- Freezing new features would not remove this drift. It is in features that
  already exist.
- Lifecycle bugs land in one stack at a time. SHD-27 was TypeScript-only.
  SHD-43 is TypeScript-only and sits in the attach path that bctl uses.

## Options

The three designs differ in where the browser-control code lives and who
may own a process.

### Option A: Rust is the only implementation; TypeScript becomes a native binding

Replace `ts/src/browser.ts`, `pool.ts`, `cdp.ts` and the process, launch and
capture helpers with a Node native addon over `CrawlerSession`, `CrawlerTab`
and `chromium::Pool`. The TypeScript API surface stays the same.

- **Migration cost: high.**
  - A new binding crate is needed, with an async bridge equivalent to
    `relay_wakes` and the cancel-on-drop worker
    (`py/src/wake.rs`, `py/src/pool.rs:2152-2212`).
  - The addon must be built per platform. The bctl harness loads
    `ts/dist/mod.js` by path (`bctl:tests/bench/macos_workflows.py:320`), so
    it would need the built addon too.
  - Every TypeScript-only feature must move into Rust or be dropped:
    - `body_collection_error`
    - the `AbortSignal` parameters
    - the `network.responseStarted` handler aliases
    - Effect-scoped cleanup that awaits tab close
- **Risk to Grab: medium.** Moving TypeScript-only capture behavior into Rust
  changes the engine Grab uses. That includes omission reporting and
  possibly the body policy. Each such change needs Grab parity evidence.
- **Risk to IG: low.** `CrawlerSession` and `CrawlerTab` gain surface, but
  IG's calls do not change.
- **bctl attach path.** All attach goes through
  `CrawlerSession::connect_external` (`src/crawler.rs:340-347`) or
  `Pool` with `control_url` (`src/chromium.rs:1233`).
  - SHD-43 becomes a question about the Rust attach path. It needs the same
    extension service-worker regression on the Rust side.
  - `connect_external` collapses every attach failure into one message
    (`src/crawler.rs:343-346`, `py/src/lib.rs:462-463`). TypeScript callers
    would lose the specific attach errors they get today.
  - bctl's Rust pin (`b1e7b18`) protects bctl's crate until bctl bumps the
    pin.
- **Evidence that would confirm it.**
  - The TypeScript suite (`ts/tests/`) passes against the binding.
  - `shadowdriver_workflow.mjs` passes and exits without `process.exit`.
  - The Grab and IG suites are unchanged.
  - A Grab capture comparison is clean before and after any capture change
    moved into Rust.

### Option B: Rust owns processes, pools, recovery and capture; TypeScript is attach-only (recommended)

The TypeScript SDK keeps a WebSocket CDP client and tab-level automation, and
`Browser.connect` requires `control_url`. It removes:

- the launch, profile and process helpers;
- `Pool` and capture;
- recovery and browser replacement.

`close()` only disconnects. Processes, pools, recovery and capture each have
a single implementation, in Rust.

What is removed from TypeScript:

- **Pool and capture.** `ts/src/pool.ts` (1,187 lines), `capture.ts`,
  `visual.ts`, `debug_trace.ts`, `semaphore.ts` and the render types used
  only by `Pool`.
- **Launch and process code.** `ublock.ts`, `node_process.ts`, and these
  parts of `browser.ts`:
  - the process table and tree (`:136-233`);
  - `chromium_args` (`:310`);
  - `chromium_startup_environment` (`:430`);
  - `ensure_ublock_origin` (`:466`);
  - the launch branches of `Browser.connect` (`:638-690`);
  - `force_terminate` and `terminate` (`:937-972`);
  - `kill`, `launch_browser_window` and `wait_browser_window_exit`
    (`:1586-1900`).

What remains in TypeScript:

- the transport (`cdp.ts`);
- `Browser.connect` with a URL;
- `new_tab` and `Tab` operations;
- the attached-target setup (`_prepareChild`);
- generated protocol bindings.

This is the part of the TypeScript SDK that bctl bench uses.

Usage after the change:

```ts
const browser = await Browser.connect({ control_url, identity_mode, stealth });
const tab = await browser.new_tab();
await tab.navigate(url, "complete");
await tab.close();
await browser.close();
```

- **Migration cost: medium, mostly deletion.**
  - One release deprecates the removed exports.
  - The frozen prototypes pin the last full SDK release (Q4).
  - The transport and tab-operation duplication with `src/crawler.rs`
    remains. That is the smallest remaining surface, and it carries no
    process or capture contract.
- **Risk to Grab: none from this change.** No Rust or Python code changes.
  `grab-ts` loses `Pool` in later SDK releases and stays on its pin.
- **Risk to IG: none.** `ig-ts` loses the launch helpers in later releases
  and stays on its pin.
- **bctl attach path.** This is the only TypeScript path that remains, and
  it is the path bctl already uses (`ts/src/browser.ts:609-697`,
  `#reconnect` at `:991`).
  - SHD-43 must be fixed in TypeScript first. This change does not remove
    it.
  - Native Chromium stays available to TypeScript callers only through a
    URL they obtain elsewhere (Q2).
- **Evidence that would confirm it.**
  - A build with the removed exports deleted compiles and passes
    `shadowdriver_workflow.mjs` on the macOS and Linux bench lanes, with no
    `process.exit` after SHD-43.
  - Compile failures against that build occur only in `grab-ts/` and
    `ig-ts/`.
  - A registry check finds no other TypeScript consumers (Q1).
  - The Grab, IG and Python SDK suites are unchanged.

### Option C: keep both; freeze TypeScript lifecycle and capture features

Both stacks stay. New lifecycle or capture features are added only in Rust,
and TypeScript receives bug fixes only. Shared fixtures, like the launch
argument fixture, guard parity.

- **Migration cost: low.** The cost is a written rule plus a parity fixture
  for each duplicated contract in the table above.
- **Risk to Grab: none.**
- **Risk to IG: none.**
- **bctl attach path.** Both attach paths remain. Each one needs its own
  regression against a bctl browser and an extension service-worker target.
- **Weakness.**
  - Contract ownership stays split.
  - The capture divergence already exists, so freezing does not resolve it.
  - Every attach and lifecycle bug still has to be assessed in both stacks.
- **Evidence that would confirm it.** Over an agreed window, TypeScript-only
  lifecycle defects stay at zero and parity fixtures cover every row of the
  table. The current record does not meet this: SHD-27 and SHD-43 are both
  TypeScript-only.

### Comparison

| Criterion | A: binding | B: attach-only TS | C: freeze both |
|---|---|---|---|
| 1. Grab capture preserved | Needs parity work if capture behavior moves into Rust | Unchanged | Unchanged |
| 2. IG boundary preserved | Unchanged | Unchanged | Unchanged |
| 3. bctl attach correct | Moves to Rust; needs a new regression | Stays in TS; needs the SHD-43 fix | Two paths to qualify |
| 4. One owner per contract | Yes, for every row | Yes for process, pool, recovery and capture; transport and tab duplicated | No |
| 5. Bounded cost and blast radius | New binding boundary and per-platform builds | Deletion plus one deprecation release | Low cost, ongoing |
| 6. Confirmable | Large parity suite | Existing bench script and prototype compile | Needs a long observation window |

## Recommendation

Adopt Option B in three stages.

1. **Freeze (now).** Add no TypeScript lifecycle, pool, recovery or capture
   features. Fix SHD-43 in the TypeScript attach path, because that path
   survives.
2. **Deprecate (one release).** Mark the TypeScript launch, process, `Pool`
   and capture exports as deprecated. Make `control_url` required in
   `Browser.connect`, or warn when it is absent. Pin `grab-ts` and `ig-ts`
   to the last full release.
3. **Remove.** Delete the TypeScript code listed under Option B once the
   evidence gates pass. Correct `docs/architecture.md` and
   `docs/typescript.md` in the same change.

Option A loses because it adds a native binding boundary and a third async
bridge. It also forces TypeScript-only capture behavior into the engine Grab
depends on. No inventoried TypeScript consumer needs managed launch, pools
or capture. Option C loses because the duplication is already producing
divergent capture output and attach bugs that only one stack has.

Two decisions stay separate from this RFC:

- Whether Rust should gain structured body-omission reporting belongs to
  SHD-37.
- A later binding (Option A) remains possible if a named consumer needs
  TypeScript capture.

## Evidence gates

Before stage 3, all of these must hold:

1. `shadowdriver_workflow.mjs` passes on the bctl macOS and Linux bench
   lanes against the attach-only build, and exits without `process.exit`
   once SHD-43 is fixed.
2. A connect-and-close regression against a browser that exposes a
   `service_worker` target leaves no active socket handles (from SHD-43).
3. Building against the attach-only exports fails only in `grab-ts/` and
   `ig-ts/`, and both build against their pinned release.
4. The registry check from Q1 finds no other consumer, or the deprecation
   release has shipped.
5. `make test` and the Grab and IG checks pass unchanged. This is expected,
   because the change touches no Rust or Python code.

## Open questions

**Q1. Do TypeScript SDK consumers exist beyond this inventory?**
Options:

- (a) Treat the inventory as complete.
- (b) Ship one deprecation release before removal.
- (c) Check the package registry's publish and download state first.

*Recommendation:* (c), then (b) if the package has been published. Use (a)
only if it has never been published.

**Q2. Should TypeScript callers keep any managed native-launch path?**
Options:

- (a) None. Callers attach to bctl or to a browser they started.
- (b) Rust provides the launch, for example through the existing Python
  `ensure_browser` or a small command that prints a control URL.
- (c) Keep the TypeScript launch code frozen.

*Recommendation:* (a). Add (b) only when a named consumer asks. Option (c)
keeps the duplicated process-ownership contract.

**Q3. What happens to TypeScript `Pool` and capture?**
Options:

- (a) Remove them in stage 3.
- (b) Keep them frozen indefinitely.
- (c) Replace them with a Rust binding (Option A).

*Recommendation:* (a). The only TypeScript capture user is the frozen
`grab-ts`, and it can stay on its pin.

**Q4. What happens to `grab-ts/` and `ig-ts/`?**
Options:

- (a) Pin both to the last full SDK release and keep them frozen.
- (b) Delete both together with SHD-39.
- (c) Port them to the attach-only SDK.

*Recommendation:* (a) during stages 1 and 2. Then (b) when SHD-39 lands, if
no consumer has appeared. Option (c) cannot work for `grab-ts`, which needs
`Pool`.

**Q5. What happens to the TypeScript-only `body_collection_error` signal?**
Options:

- (a) Add a structured omission to Rust under SHD-37, with Grab parity
  evidence.
- (b) Let it disappear with TypeScript capture.

*Recommendation:* (a), tracked and qualified under SHD-37. It should not be
a precondition for this RFC.

**Q6. Should attach-only `Browser.close` keep its `terminate` argument?**
bctl bench passes `false`, and IG's attached wrapper already ignores it
(`ig/src/instagram/bctl.py:89-98`).
Options:

- (a) Keep the argument and ignore it.
- (b) Deprecate it in stage 2 and remove it in stage 3.

*Recommendation:* (b). Under attach-only, close cannot own termination, and
revoking a bctl capability stays with the application.

## Out of scope

- Changes to the Rust capture engine, to Grab or IG policy, or to the bctl
  backend lane.
- SHD-43's fix itself. It is a stage-1 dependency.
- Claims about relative reliability or throughput.
