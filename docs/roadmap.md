# Roadmap

This is the single plan for this repository: all current and future work, and the handoff for resuming it. Campaigns are sections below, and their items interleave in **Sequence**. "Resume the roadmap" means continue from **Status**.

## Status

- State: active; Linux campaign, L0 next; no accepted Linux slice recorded.
- Last accepted repository revision: `cda86feb9efd80e28a298b76742ba28cf7e0d48d`; integration green at that revision is not recorded.
- Linux baseline: unit, clippy, and codegen passed in Ubuntu; browser and Python app baselines remain open.
- CloudFront investigation pending; interactive authentication verification was not executed in its implementation commit.
- Parked branches: none recorded.

## Sequence

- L0 · Linux · `tools/linux/Dockerfile`, `tools/linux-test.sh` · no prerequisite · `tools/linux-test.sh build`, `tools/linux-test.sh rust`, `tools/linux-test.sh browser chromium_tabs`.
- L1 · Linux · `src/process.rs`, `src/rt.rs` · no prerequisite · `tools/linux-test.sh exec 'cargo test --locked -p shadowdriver --lib process::'`.
- L2 · Linux · `src/chromium.rs`, `tests/fixtures/chromium_launch_args.json` · no prerequisite · `tools/linux-test.sh exec 'cargo test --locked --workspace chromium::tests'`.
- CF1 · CloudFront · `grab/src/grab/page/`, `grab/src/grab/cloner.py`, capture evidence · no prerequisite · compare recorded headers and request IDs for denied and successful routes against interactive Chrome as described below.
- PY2 · Python retirement · `grab/` read-only, this roadmap · no prerequisite · see the campaign below.
- AUTH1 · Interactive authentication · `grab/` · no prerequisite · `cd grab && make build && make check && make integration`, then the manual checks below.

## Campaign: Linux as a first-class platform

### Goal and state

Linux matches macOS for managed Chromium automation: launch, CDP, capture, crawler, process cleanup, telemetry, the Rust and Python SDKs and CI. Linux-specific paths must be executed by tests. L0 is next.

### Execution rules

- Decide and keep going. Record a decision only when a later slice depends on it.
- Within the execution boundary below, proceed without approval. A plan grants
  no missing permission. Park anything needing authority outside the grant.
- Hard stops park the item: an irreversible or outside-the-repo action, a
  forbidden boundary, or a loop that cannot check anything. Never push.
- Fix egregious breakage met on the way in its own commit to numeric thresholds
  below. Otherwise record it and leave it.
- Parity before optimization. One writer by default; the only parallel pair is
  L1 and L2. Worktrees live at `.work/wt/<lane>`, never `/tmp`.
- Every commit is a Conventional Commit with the workstream as its scope and the
  item ID in the body. Code comments never cite this doc.

### Decisions

- Owner 2026-10-31: CI runs on `ubuntu-latest`; macOS CI is retired
  (`874df56`). Linux CI is the gate, and macOS remains a local/owner
  verification host.
- Prescribed: Linux parity covers the headless automation surface: launch,
  discovery, CDP, capture, crawler, cleanup, telemetry, Rust and Python SDKs,
  and Grab. Reversal requires an owner order.
- Prescribed: `BrowserNative` identity works on Linux; `NativeCompatibility`
  stays a documented macOS capability. The chromium-build overlay is
  `#if BUILDFLAG(IS_MAC)` (`config/patches/macos-native/002-native-webdriver.patch`)
  and Linux preparation does not load that directory. Linux keeps failing fast
  with the existing message. Reversal: a Linux overlay exists and passes the
  signal acceptance.
- Prescribed: CI browser acceptance uses the runner's `/usr/bin/google-chrome`.
  The Helium musl archive is an owner-run gate (Needs environment), never a PR
  CI download.
- Prescribed: no default `--no-sandbox`. Tests set
  `CHROMIUM_TEST_NO_SANDBOX=1` only when the host denies user namespaces.
- Prescribed: no new runtime dependency. Linux telemetry reads `/proc` and uses
  `rustix::param::clock_ticks_per_second()`.
- Prescribed: release packaging is out of scope. There is no release workflow
  for macOS either; `py/tools/verify_wheel.py:124` and the macOS-only wheel
  classifier stay until a packaging campaign owns both platforms.
- Delegated: CI job layout. Extend `quality` when the extra steps keep the job
  under 12 minutes; otherwise add a job. Reuse the existing setup when the
  difference is under one minute.
- Delegated: `--password-store=basic` for Linux launches. Keep Chromium's
  default unless the Linux browser lane shows keyring/DBus failures; if added,
  update the launch-args fixture, the policy hash test, and `docs/rendering.md`.
- Delegated: Helium launcher shape. If `~/.local/bin/helium` execs the browser,
  discovery may name the launcher. If it forks, use the installed browser
  binary and record the path in `docs/testing.md`; never relax the exact
  executable and `--user-data-dir` ownership checks.

### Baseline

Measured 2026-10-31 on the planning host, before `e96f7ed` retired the Node SDK and the IG applications; their lanes are omitted below.

- CI: `make ci` = `browser-generated-check`, `rust-check`, `rust-test`. The
  current workflow has no browser step; the macOS release gate removed in
  `0aeff03` ran Python browser tests. The platform switch is `874df56`.
- Linux 24.04 arm64 container (Docker on an 18-vCPU Apple Silicon host, pinned
  nightly, Python 3.15.0): `cargo clippy --locked --all-targets --all-features
  --deny warnings` green; `cargo test --locked --workspace` green; codegen
  `check` green. Crate lib suite: 159 passed, 3 ignored, 6.4 s at 4 test
  threads and 2.1 s at 18.
- Flake fixed before the switch (`8a2fd66`): command-counter assertions raced
  the reader task and failed 2/10 runs at 4 threads on Linux; 20/20 subsequent
  runs green at 4 and 18 threads.
- One full-suite run hung in
  `cdp::connection::tests::a_blocked_writer_ends_the_connection_instead_of_hanging`
  under 18 test threads before that fix; not reproduced in 20 later runs. L6
  owns the stress proof.
- Python SDK in a browserless container: 112 passed, 11 skipped, 14 failed only
  because default discovery found no Chromium at `/usr/bin/chromium`; the Grab
  pytest lane was not reached.
- Platform branches: 24 `target_os = "macos"` sites and 7 `target_os = "linux"`
  sites in Rust.
- 41 ignored browser/stress tests. `grab/tests/test_local_contracts.py:305`
  asserts `--use-mock-keychain` unconditionally, so the Grab browser lane fails
  on Linux as written. `tests/fixtures/chromium_launch_args.json` has only
  macOS cases. Helium is absent from both discovery lists.
- Ubuntu runner image: Google Chrome 156.0.8078.47 at `/usr/bin/google-chrome`,
  Chromium 156.0.8078.0 at `/usr/bin/chromium`, Xvfb installed.

### Execution slices

- L0 Linux test harness. Owns `tools/linux/Dockerfile` and
  `tools/linux-test.sh`. No prereq. Builds a pinned Ubuntu 24.04 image for the
  host architecture with the repo's Rust nightly, Node 26, pnpm 12.15.0, uv
  0.13.2, a pinned Playwright Chromium, fonts, and build tools. Runs lanes with the repo mounted and named
  cache/target volumes; scratch stays under `.work/tmp`; browser tests set
  `SHADOWDRIVER_CHROMIUM_BINARY` to the image browser. Acceptance:
  `tools/linux-test.sh build` succeeds once; `tools/linux-test.sh rust` exits 0;
  a second `rust` run performs no package installs and finishes within 2x the
  first wall time; `tools/linux-test.sh browser chromium_tabs` exits 0.
  Parallel-safe with nothing; every other item uses it.
- L1 Linux process introspection. Owns `src/process.rs`, `src/rt.rs` test name.
  No prereq. Read CPU time from `/proc/<pid>/stat` at the host clock tick and
  RSS from `/proc/<pid>/status`; enumerate handled profiles from `/proc` on
  Linux instead of `ps`; keep macOS unchanged. Acceptance:
  `tools/linux-test.sh exec 'cargo test --locked -p shadowdriver --lib process::'`
  exits 0 with tests proving live self CPU and RSS are `Some`, an absent PID is
  `None`, and a fake browser is found with `PATH` empty. Parallel-safe with L2.
- L2 Linux discovery and launch args. Owns `src/chromium.rs`,
  `tests/fixtures/chromium_launch_args.json`. No prereq.
  Add `/usr/local/bin/helium`, `$HOME/.local/bin/helium`, and `helium` on
  `PATH` to Rust discovery; add Linux fixture cases; parse
  `platform` as a closed `macos | linux` set. No macOS-only flag may appear in a
  Linux argv. Acceptance: `tools/linux-test.sh exec 'cargo test --locked
  --workspace chromium::tests'` exits 0; the fixture test also passes on
  macOS. Parallel-safe with L1.
- L3 Full suites on Ubuntu CI. Owns `.github/workflows/ci.yml`. Prereq: L1, L2.
  Run `make test` plus `make browser-generated-check` and `make rust-check` on
  `ubuntu-latest`; keep `timeout-minutes: 15`. Acceptance:
  `tools/linux-test.sh all` exits 0 locally; the owner-run CI push is green
  (Needs environment).
- L4 Browser lane on Ubuntu CI. Owns `.github/workflows/ci.yml`,
  `grab/tests/test_local_contracts.py`. Prereq: L3. After `make py-deps
  grab-deps ts-deps`, run with
  `SHADOWDRIVER_CHROMIUM_BINARY=/usr/bin/google-chrome`:
  `cargo test --locked --test chromium_tabs --test capture_contract --test
  crawler_tabs --test browser_scripts --test extension_preflight -- --ignored`,
  `cargo test --locked --test zzz_cleanup`,
  `cd py && uv run --locked pytest -q tests`, and
  `cd grab && uv run --locked pytest -q -m browser`. Skip staged acceptance,
  persistence, stress, and internet tests. Make the mock-keychain assertion
  platform-specific: macOS asserts the flag, Linux asserts its absence and
  `--disable-dev-shm-usage`. Acceptance: `tools/linux-test.sh browser` exits 0;
  the owner-run CI job is green (Needs environment).
- L5 Platform docs. Owns `README.md`, `docs/testing.md`, `docs/debugging.md`,
  `docs/rendering.md`, `docs/development.md`, `py/README.md`, `AGENTS.md`.
  Prereq: L1-L4. Add the Linux prerequisite commands (Chrome/Chromium/Helium,
  fonts, Xvfb for headed local runs), the Linux browser lane, `/proc` and `gdb`
  debugging, and a capability matrix that marks `NativeCompatibility` as
  macOS-only and release packaging as out of scope for both platforms. Acceptance:
  `mdtool check --untracked README.md AGENTS.md docs py/README.md` reports no
  broken links or anchors; every Linux command in the new sections runs in
  `tools/linux-test.sh shell`.
- L6 Transport flake hardening. Owns `src/cdp/connection.rs` tests and, only if
  a real defect is found, the transport. Prereq: L3. Run 50 consecutive
  `cargo test --locked -p shadowdriver --lib` passes at 4 and 18 threads in the
  Linux image. If the blocked-writer hang reproduces, capture `gdb` stacks and
  fix the wakeup or liveness cause; the fix must keep `closed()` bounded by the
  existing 5 s assertion. Acceptance: 50/50 green at both thread counts and the
  suite stays under 10 s at 4 threads. Parallel-safe with L5.
- L7 Close. No new product files. Prereq: all. Run `tools/linux-test.sh all`,
  `tools/linux-test.sh browser`, `mdtool check`, and `ultrareview`; fix P1 and
  P2 findings. Acceptance: local Linux commands green, Status rewritten with
  accepted slices and the owner-run CI/probe results.

Milestones: after L2 run `tools/linux-test.sh rust` and `node`; after L4 run
`tools/linux-test.sh all` and `browser`; at close run everything.

### Acceptance

- D1 Linux telemetry: live PID CPU seconds and RSS bytes are `Some`, absent
  PIDs are `None`, and profile enumeration works with `PATH` empty. Failure:
  any Linux field is `None` or depends on `ps`.
- D2 Launch parity: Linux argv is fully pinned by the shared fixture, contains
  no macOS-only flag, and Helium is discovered from its install paths. Failure:
  a Linux case is missing or differs from the generated argv.
- D3 Full Linux suites: `make test` (Rust, Python SDK and Grab, browser-program
  check) passes on Ubuntu CI. Failure: any lane skips for a Linux-only reason.
- D4 Linux browser parity: the named Rust browser tests,
  Python SDK browser tests, and Grab browser marker pass against Chrome in CI
  and Playwright Chromium locally. Failure: a shared assertion encodes a
  macOS-only launch flag.
- D5 Docs: the capability matrix matches runtime behavior, links resolve, and
  documented Linux commands run. Failure: a shared feature is documented as
  macOS-only or a Linux command fails.
- D6 Helium: the published archive's digest and acceptance sidecar verify, and
  the browser suite passes with the installed Helium. Failure: identity checks
  reject the launcher without a documented reason or the browser lane fails.
- D7 Stability: 50 transport lib runs pass at both thread counts. Failure: a
  hang or ordering failure.

### Needs environment

Owner-run; never blocks local completion. Record outputs in Status.

- Push the campaign commits and report two consecutive green
  `ubuntu-latest` CI runs, including the browser job.
- When `laputa-systems/chromium-build` publishes the Linux archive: verify
  `<archive>.sha256` and `.acceptance.json`, install with its installer, then
  run `tools/linux-test.sh browser` with
  `SHADOWDRIVER_CHROMIUM_BINARY` pointing at the installed Helium. Record
  version, architecture, digest, and launcher path.
- macOS native signal acceptance and staged Chromium product acceptance remain
  on the macOS arm64 host; this campaign does not move them to Linux.

### Execution boundary and non-goals

- Authorized: local Docker pulls, apt/npm/cargo/uv downloads for the test
  image, source and test edits, documentation edits, commits.
- Forbidden: pushing; release or publish changes; a Linux
  `--native-automation-compatibility` flag; a general Chromium downloader in
  the SDK; default `--no-sandbox`; weakening executable/profile identity
  checks; changing the pinned Rust nightly; editing CI workflows beyond the
  changes this doc names.
- Contract changes to surface: CI platform (landed); Linux
  `NativeCompatibility` rejection remains; Linux launch discovery adds Helium
  paths; if the delegated password-store condition fires, Linux launch argv and
  the policy hash change.
- Non-goals with reason: Helium prebuilt on Linux arm64 (chromium-build is
  amd64-only; system Chromium on arm64 stays supported); Linux wheels and
  publishing (no release pipeline for either platform); Windows; a Linux
  native-compatibility overlay (chromium-build owns patches); performance
  tuning (no Linux baseline exists until D1 lands).

### Reference

- Launch and identity: `src/chromium.rs:809`, `:4374`, `:4434`, `:4471`.
- Process lifecycle: `src/process.rs:77`, `:97`, `:140`, `:376`, `:622`,
  `:801`; `tests/support/chromium.rs:61`.
- Browser tests: `tests/chromium_tabs.rs`, `tests/capture_contract.rs`,
  `tests/crawler_tabs.rs`, `tests/browser_scripts.rs`,
  `tests/extension_preflight.rs`, `tests/zzz_cleanup.rs`;
  `grab/tests/test_local_contracts.py`.
- CI: `.github/workflows/ci.yml`, `.github/workflows/lint.yml`, `Makefile`.
- Docs: `docs/testing.md:70`, `docs/debugging.md:11`,
  `docs/rendering.md:56`, `py/README.md:13`.
- Helium packaging:
  [chromium-build Linux guide](https://github.com/laputa-systems/chromium-build/blob/master/docs/linux.md)
  (musl amd64, installer at `$HOME/.local/bin/helium`) and
  [macOS native patches](https://github.com/laputa-systems/chromium-build/blob/master/config/patches/macos-native/README.md).

## Campaign: CloudFront investigation

### Goal and state

CF1 is pending: determine why particular routes receive CloudFront 403s without treating the generated error page as site content. The [technical evidence](../grab/CLOUDFRONT.md) records the analoguelife.com run and its unrelated font integrity failure.

### Decisions

Preserve main-document response headers and CloudFront request IDs for successful and rejected attempts. Compare known blocked and successful URLs in ordinary interactive Chrome on the same network, with comparable egress and timing. If only Grab fails, compare headless and `--headful` and check UA, client hints, language, platform, timezone and graphics signals. Evaluate a patched browser only if a controlled comparison identifies a browser-native cause. If Chrome also fails, investigate route or edge policy with the site operator.

### Acceptance and needs environment

Capture comparable evidence for both routes and distinguish a browser-mode difference from route or network policy. This requires access to the affected site and possibly its operator; a generated 403 alone does not identify a WAF rule.

## Campaign: Interactive authentication verification

### Goal and state

AUTH1 verifies the implemented interactive login and authenticated asset fallback. The implementation commit recorded the following handoff as unexecuted; see [usage and limitations](../grab/docs/interactive-auth.md).

### Acceptance and needs environment

1. Run `cd grab && make build`, `make check`, and `make integration`; `test_auth.py` covers cookie scope, expiry, refresh, CLI and HTTP fallback.
2. On an authenticated site compare `--cookies` with `--interactive`, checking `grab verify` and `_grab/diagnostics/integrity.json`. Confirm the headed login tab and that the crawler retains the same Chromium PID and profile after Enter.
3. For same-host protected CSS or images absent from the CDP cache, verify matching cookies reach fallback GET and HEAD, while unrelated CDNs receive none.
4. Exercise multiple seeds, EOF/no-TTY rejection, cancellation while waiting, remote `--control-url` and profile reuse. Investigate Cloudflare or CloudFront failures separately; no challenge success is guaranteed.

### Execution boundary and non-goals

Do not introduce a login framework without failed examples. No automatic mid-crawl re-prompt, generic sessionStorage replication, browser-native asset fallback or credential propagation to unrelated CDNs is currently provided.

## Campaign: Retire Python

### Goal and state

Approved 2026-12-26. No Python remains in this repository: the `tools/` scripts, the
`grab` application and the `py/` SDK. The browser core stays Rust, and the embedded
browser programs stay TypeScript. PY1 is done. PY3a and PY3b are in progress on
branch `port/grab`.

**Blocked: merging `port/grab`.** The crate mirror lacks six crates it needs:
cssparser 0.36.0, idna_adapter 1.1.0, idna_mapping 1.1.0, lol_html 3.0.0, selectors
0.37.0 and webpx 0.4.0. The owner unblocks it by running
`stuff publish cargo --lockfile Cargo.lock` in a checkout of that branch, which
changes a shared registry. Until then `cargo --locked` cannot build the branch from
inside the checkout.

### Slices

- PY1 · `tools/`: done. Setup, its test, the fingerprint comparison and the
  `shadowdriver-tab` test are XSH, and the CI sandbox helper is POSIX sh. Not run:
  the sandbox helper on Linux.
- PY2 · Parity corpus for `grab`. Six golden sites under
  `grab/tests/fixtures/golden/` already pair inputs with expected mirrors. Add what
  they miss: the `--events` and `--control` streams, the text of `status`, `explain`,
  `diff` and `verify`, updates and retries, rate limits, and a saved schema 1
  `_grab/state.db` that must resume.
- PY3 · Rust `grab`, in `crates/grab` until it replaces `grab/`:
  - PY3a · Import the September source and tests and build them on the current
    `shadowdriver` API.
  - PY3b · Bring over each behavior added to the Python version since, with its test.
  - PY3c · Pass the PY2 corpus, resume a mirror the Python version started, then
    delete `grab/` and move the crate's command into its place.
- PY4 · Move the two outside users of the SDK, the qualification tests in bctl and
  the workload client in Manganese, then delete `py/` and its CI. Each move needs
  that repository's own plan to allow it.

### Decisions

- `grab` returns to Rust. A complete Rust `grab` with its tests is at `a9deed9^` in
  the archived `joshuarli/grab` repository, 34,700 lines that match the Python
  modules one to one. It calls the browser pool directly, so `py/` loses its
  consumer here. The cost is a compile after each edit, which was the reason for the
  move to Python in September. XSH would avoid that cost but needs a second, much
  larger driver protocol for the pool, render policies, cookies and telemetry, and
  Rust helpers for host names, images and HTML.
- The Python version stays the reference until the port gives the same mirrors on the
  corpus. Existing mirrors must resume.
- Do not start new Python. The Linux campaign's Python SDK and Grab items (part of
  its D3) are not worth finishing first; its Rust and Chromium items still are.

## Later campaign: Music catalog transport support (owner-triggered)

**State: deferred / conditional (2026-12-18).** Separate personal media
initiative outside the current fleet concentration; not in the active Sequence.
The [Extensions music catalog roadmap](https://github.com/joshuarli/extensions/blob/main/docs/roadmap.md)
owns acquisition, normalization, persistence and source-specific policies.
The [Toolbox roadmap](https://github.com/joshuarli/toolbox/blob/main/docs/roadmap.md)
coordinates consumer ownership. No Shadowdriver work is required for official
bulk imports, reconciliation or offline catalog queries.

Trigger only if the owner activates this initiative and Extensions establishes
an authorized browser-dependent metadata/export workflow with a concrete
transport deficiency. Prefer published dumps, supported APIs and normal
exports; do not use this campaign to bypass access controls, service quotas
or source restrictions.

- S0: Inspect the reproducible consumer failure and existing Rust/Python SDK,
  bctl/native backends and capture interfaces. First qualify the existing
  transport with local synthetic fixtures; if adequate, close without changes.
- S1 (conditional): Fix only reusable transport gaps evidenced by S0, such as
  bounded session lifecycle, cancellation, backpressure, response capture,
  resource cleanup and diagnostics. Keep source selectors, identity,
  parsing, persistence, authorization and rate policy in Extensions.
  Preserve default bctl and explicit native backend contracts; no new
  site-specific SDK or stealth/access-control features.
- S2: Qualify generic behavior with fixture tests: bounded memory and queues,
  disconnect/cancel/restart, explicit refusal/error propagation, no credential
  leakage, and no orphan browser sessions. Live validation is optional,
  owner-authorized and subject to the source's rules. Report throughput,
  RSS and failure counts against a reproducible baseline; no unsupported
  live-coverage claims.

Do not alter Linux campaign status, current Sequence, CI or existing
priorities. Start no new browser infrastructure or always-on workers for
this initiative.

## Later

- SHD-47: closed with SHD-51; no IG fingerprint path remains.
- SHD-48: closed with SHD-51; the IG capture tools were removed with the application.
- SHD-49: closed here; the extensions port carries the parking behavior.
- SHD-42: fulfilled; Rust is the sole browser-control owner and the TypeScript consumers are retired.
- SHD-44: obsolete; the Node SDK and its test helper are deleted.
- SHD-45: Address SDK-owned bctl profile records.
- SHD-46: Resolve interactive and extension availability on bctl.
- SHD-50: Reassess the Chromium Pool stealth script's fabricated signals. Its remaining consumer is the Rust driver and Grab.
- SHD-51: done; Python IG, ig-ts and the Node SDK were deleted after port parity.
- Untracked follow-up: after a clean 32-tab capture acceptance, alternate release samples at 1, 8 and 32 tabs against the baseline and sweep per-tab body limits 1, 2, 4 and 8; measure median elapsed, throughput, contention, queues, body high-water, parsing, RSS and timeout/drop/late-response counts. See [historical performance evidence](cdp-performance.md).
- Untracked follow-up: qualify long-crawl liveness with fresh isolated paired and standalone controls before claiming both sites complete; distinguish origin 429 backoff from shared-browser starvation and require natural completion and integrity reports.

Ticket details and priorities are in [TODO.md](../TODO.md).

## XSH browser callers

The first consumer is the [Extensions X profile archive](https://github.com/joshuarli/extensions/tree/main/x-profile).
Shadowdriver owns the Chromium session, page lifetime and CDP transport.
Extensions owns account identity, timeline pagination, media selection and archive checks.

The [evaluation example](../examples/evaluate.xsh) opens a local archive in a new native
profile and returns the browser's JSON result to XSH. It exercises the public Rust
API without changing the default backend.

[shadowdriver-tab](../src/bin/shadowdriver-tab.rs) serves the archive's live requests.
It attaches to a trusted local CDP endpoint and drives one hidden tab; the
[README](../README.md#drive-one-tab-from-another-process) has its contract. The
browser closes a hidden tab when its CDP session ends, so a killed driver leaves
nothing behind.

Build it with `cargo build --locked --bin shadowdriver-tab`. Set
`SHADOWDRIVER_CHROMIUM_BINARY` to a local Chrome executable and run
`sh tools/xsh tools/test-shadowdriver-tab.xsh` with a writable scratch TMPDIR. The
fixture covers held requests, ordered response capture, oversized and failed
operations, leaving the origin, and tab cleanup after a cancelled navigation and
after SIGKILL.

Chromium can report `Network.loadingFinished` before `Network.responseReceived`.
A listener that waits for the response first can miss the end of loading.
