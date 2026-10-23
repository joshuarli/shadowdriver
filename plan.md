# Native macOS Chromium Campaign

**Status:** Active. Shadowdriver BrowserNative source work and non-browser checks pass, including the TypeScript SDK and Grab. The root `make test` target reaches IG and reports 13 failures that also reproduce on clean pre-campaign HEAD. Candidate-backed smoke tests remain pending. chromium-build path policy and source lock are refreshed, and Chromium 156.0.8078.47 is fetched and prepared under `chromium-build/.work/`. Kache 1.0.0 is configured with its store, config, runtime, and logs under that workroot. The bounded compile remains gated by the missing Metal Toolchain in Xcode 27.1.

**Goal:** Deliver a current unbranded arm64 macOS Chromium that keeps normal desktop and unified-headless capabilities, works with Shadowdriver through an explicit browser-native identity policy, preserves CDP and capture behavior, and carries only evidence-backed macOS changes.

**Owner order:** 1) fix Shadowdriver, 2) rebase/update chromium-build to its latest upstream and version-matched source, 3) continue browser parity, hardening, packaging, and measured optimization.

**Deliverables**

1. Add and verify an opt-in BrowserNative identity mode across Shadowdriver’s Rust and TypeScript entry points. Keep current behavior as the default for existing callers.
2. Move chromium-build’s macOS workroot, app-path checks, and Shadowdriver harness dependency to repository-local `.work/` and sibling-repository paths.
3. Refresh chromium-build’s branch and macOS source lock to the latest supported upstream inputs, after Shadowdriver’s first accepted source checkpoint.
4. Add only the smallest macOS Chromium compatibility changes that fail a same-version regression test and preserve normal CDP behavior.
5. Pass browser identity, CDP, macOS product, and consumer acceptance on the built candidate.
6. Measure performance, memory, and bundle size against an exact-input baseline; package the accepted normal Chromium.app without installing or distributing it.

**Last accepted checkpoint:** Shadowdriver BrowserNative source, Rust/TypeScript checks, and Grab's 500-test suite pass. Grab now persists `identity_mode` through a v1-to-v2 SQLite migration. The IG failures are unchanged at clean pre-campaign HEAD. Final browser acceptance remains pending. chromium-build path-policy and Kache cache tests pass. The source lock, fetch, and 110-patch preparation completed under the repository workroot. Both repositories remain uncommitted. chromium-build origin/master remains `10bf6a83`.

**Provisional work:** Candidate-backed Rust and TypeScript BrowserNative smoke tests, followed by one bounded Chromium compile and cache check. The current Kache store has no build entries yet. The small-build/cache gate is blocked by the local Xcode Metal Toolchain prerequisite. No Chromium compile or browser launch has run. No commits are authorized.

**Current steering:** The owner chose an explicit browser-native mode for the native macOS Chromium caller and asked to preserve other callers. The owner authorized source refresh, fetch, and preparation after the Shadowdriver source checkpoint. The owner also authorized one bounded Chromium build after `smoke-preflight` succeeds. Keep one Chromium build at a time. Establish compiler-cache behavior before increasing `--jobs` or widening acceptance. Run final Shadowdriver smoke only with the candidate executable from chromium-build's `.work` manifest through `SHADOWDRIVER_CHROMIUM_BINARY`; never use `/Applications/Chromium.app`.

**Next substantive milestone:** Resume the Chromium lane when a usable Xcode Metal Toolchain is available. Run the smallest useful Ninja target with one job, measure Kache activity, then run candidate-backed Shadowdriver smoke against the locally staged binary.

## Charter

- The owner explicitly launched this campaign and authorized the listed source edits, focused checks, branch refresh, and lock update. After Shadowdriver source work and the latest lock are ready, one bounded small build and compiler-cache validation are authorized. Do not widen build concurrency or start product acceptance until those results are reviewed. Do not install or distribute Chromium. Commits and pushes remain unauthorized.
- Replace chromium-build’s `/Volumes/dev` path policy with a repository-local workroot under `chromium-build/.work/`. Keep Shadowdriver scratch and generated state under `shadowdriver/.work/`. Resolve the read-only Shadowdriver checkout from the sibling repository layout used by this campaign. Do not create a symlink or mount to preserve the old path.
- No commits or pushes are authorized. Do not run formatters, linters, pre-commit hooks, CI, or unrelated repository-wide audits. Do not change the pinned Rust nightly. Add no dependencies.
- Keep one active Shadowdriver candidate and one browser/build acceptance slot. The owner authorized one independent metadata/path lane while Shadowdriver remains primary. A single Chromium build tree is the memory ceiling; measure peak memory at the first small build before considering any concurrency increase.
- Keep all campaign worktrees and scratch under `.work/` in the repository that owns them. The Shadowdriver repository already excludes `.work/` through `.git/info/exclude`. Do not use system temporary paths or an inherited `$TMPDIR`; set `TMPDIR` explicitly to the owning repository’s `.work/tmp`.
- Before writing in either repository, ensure its `.work/` is ignored through `.git/info/exclude` and create `.work/tmp`. Set `TMPDIR` to that repository’s `.work/tmp` for commands that use temporary files. Keep chromium-build generated state inside its own `.work/` workroot.
- Keep upstream source inputs stable during a validation wave. After each completed wave, and after five attempted items if none completes, review substantive progress, blockers, and the next delivery in this file. Stop adding provisional work if review or acceptance queues grow.
- A failing item gets two focused attempts. Then establish root cause, record the failing evidence and retry condition here, and park it. Do not relabel inherited failures or weaken acceptance. A change that helps unchanged callers is valid; test both it and a genuine regression.
- Fix parity and completeness before optimization. Performance numbers are usable only when perf-gate-ready returns 0 immediately before measurement and -1 immediately after. Discard a measurement that overlaps host load. If the host stays busy, record “perf gate deferred: host busy”; that is not a pass and does not support a performance claim or release.
- The executor may revise methods within these bounds. It may not change the owner’s order, native-mode intent, proof floor, or repository-local `.work/` policy. One bounded small build and cache validation are authorized after Shadowdriver source checks and the refreshed lock; wider builds wait for review of that evidence.

## Decisions

### Owner-decided — 2026-10-22

- Add an explicit BrowserNative policy selected by the native macOS Chromium caller. Preserve current behavior for other callers by default.
- Fix Shadowdriver first, then update/rebase chromium-build, then continue the campaign.
- Keep all generated work under `.work/` in the repository that owns it; do not require `/Volumes/dev`.
- The owner authorized one bounded small Chromium build and cache validation after Shadowdriver source checks and the refreshed lock. Wider builds remain sequential and require review of the small-build evidence.

### Prescribed

- Add a closed BrowserIdentityMode with Emulated and BrowserNative variants. Default to Emulated. Do not infer the mode from the OS, executable filename, Chromium.app path, or CDP URL.
- In BrowserNative, Chromium owns identity and capabilities: do not inject either stealth script; do not send UA/platform, locale, or timezone overrides to the main target or attached targets. The mode takes precedence over legacy stealth and identity settings; document that they apply only in Emulated. Do not silently fall back to Emulated.
- Carry the mode through Rust Pool and crawler sessions, TypeScript direct connections and Pool, child-target setup, and launch-policy provenance. Add it to the policy hash. Adding fields to public Rust option and provenance structs breaks downstream exhaustive struct literals; this source-compatibility change must be documented in the API notes and examples. Runtime defaults remain Emulated.
- Keep the existing explicit CDP capture viewport as capture policy. Remove JavaScript overrides for screen and outer-window geometry from BrowserNative. Do not claim the browser’s physical screen equals the capture viewport.
- On macOS BrowserNative launches, retain hardware graphics availability: omit the default GPU-disable flag. Do not pass the automation-marker suppression, insecure-content, or mock-keychain flags in that mode. Review other launch flags individually and change only those that contradict this mode or fail product acceptance. Leave non-macOS launch behavior and Linux patch inputs unchanged.
- Preserve legacy emulation while other callers depend on it. Prove those consumers still receive the current behavior before considering any later removal. The existing stealth script’s canvas mutation remains confined to Emulated during this campaign; BrowserNative must never install that script.
- Use a local valid-certificate HTTPS fixture for cross-origin and service-worker cases when available. Otherwise use loopback HTTP where secure-context rules permit. Never disable certificate verification or enable mixed content to make fixtures pass.
- The browser reference is the same locked Chromium source and build inputs with the candidate overlay disabled, plus the same candidate executable in headed and unified-headless modes. Compare direct browser defaults with Shadowdriver BrowserNative. Do not use a different Chrome milestone or a third-party bot score as a parity oracle.
- Add no patch unless a test first reproduces a specific mismatch on the locked base and proves the patch corrects it without breaking CDP or product behavior. Do not import donor patch sets wholesale. If a browser patch is required, keep it macOS-only, ordered, exact-apply, and off by default unless acceptance proves the native product requires it. Record source/license, regression test, supported base, and removal condition for every imported patch. Include the overlay digest in preparation/build/package identities so changed patches invalidate resumable state.
- Keep one normal desktop Chromium.app for headed and unified-headless use. Do not produce headless_shell, remove PDF/extensions/media/modern graphics to reduce size, install into /Applications, alter keychains or host packages, or distribute the app.
- Dependencies are not expected. If evidence establishes a necessary dependency, stop for owner review rather than adding it under this plan.

### Delegated within bounds

- The executor may select the smallest fixture and test placement that cover the stated frames, workers, navigation phases, and failure modes. Reuse current harness helpers first; add no second test framework.
- The executor may add a single macOS-only browser compatibility switch only if the parity pilot proves a native Chromium change is needed and the mode can be wired without changing browser identity implicitly. The switch must be opt-in, default off, and have one tested purpose. Otherwise add no switch or Chromium patch.
- PGO, ThinLTO, linker changes, and launch scheduling changes are optional measured investigations in the final phase. The documented Xcode 27 TAPI limitation is the tie-break: keep use_lld=false and use_thin_lto=false unless a compatible toolchain is demonstrated on the exact build inputs.

## Baseline

### Shadowdriver

- Shadowdriver code baseline e37dfb12de640fb4f7efdafa0aea0f17ad17be73. The planning file was committed at 22c88af; the source baseline remains unchanged.
- Rust page setup always sends UA with MacIntel platform, locale, timezone, and CDP viewport overrides; the stealth script is separately controlled at [src/chromium.rs](src/chromium.rs#L340) and [src/chromium.rs](src/chromium.rs#L1594).
- Rust attached child targets repeat UA/platform, locale, and timezone overrides at [src/chromium.rs](src/chromium.rs#L340). The separate crawler API installs its own stealth script at [src/crawler.rs](src/crawler.rs#L28) and [src/crawler.rs](src/crawler.rs#L924).
- TypeScript direct and pooled sessions apply locale/timezone overrides and conditionally inject stealth; child targets repeat those settings at [ts/src/browser.ts](ts/src/browser.ts#L174), [ts/src/browser.ts](ts/src/browser.ts#L753), and [ts/src/browser.ts](ts/src/browser.ts#L868). Pool defaults also synthesize a Mac UA at [ts/src/pool.ts](ts/src/pool.ts#L155).
- The browser stealth script patches webdriver, language/platform, plugin lists, WebGL, canvas contents, and screen/window properties at [js/src/chromium/stealth.ts](js/src/chromium/stealth.ts#L25), [js/src/chromium/stealth.ts](js/src/chromium/stealth.ts#L214), [js/src/chromium/stealth.ts](js/src/chromium/stealth.ts#L381), and [js/src/chromium/stealth.ts](js/src/chromium/stealth.ts#L434). Canvas serialization currently writes random pixel changes into the page’s backing canvas.
- Headless launch currently disables GPU and sets a 1680×1050 window; page capture uses 1920×947 headless and 1920×1080 headed. These values are in [src/chromium.rs](src/chromium.rs#L770) and [src/chromium.rs](src/chromium.rs#L4040).
- Provenance hashes identity settings but has no mode field: [src/provenance.rs](src/provenance.rs#L49), [ts/src/provenance.ts](ts/src/provenance.ts#L5). Rust tests currently assert canvas-noise code and script behavior at [src/chromium.rs](src/chromium.rs#L5948) and [tests/browser_scripts.rs](tests/browser_scripts.rs#L378); retain the legacy contract and add native-mode assertions.
- The JS sources are under js/src and generated into js/generated. Change source, regenerate with the existing command, and verify generated output; do not edit generated output by hand. See [docs/typescript.md](docs/typescript.md).

### chromium-build

- The sibling checkout is clean at master 10bf6a83d67edbd39779ebed120113b4b7545d79. A read-only remote query returned the same origin/master commit, so no branch rebase is currently indicated. Recheck when the campaign reaches that phase.
- At campaign start, the macOS arm64 lock was Chromium 153.0.8010.52 with matching ungoogled release 153.0.8010.52-1 and a macOS reference at 152.0.7977.82. The path lane refreshed the lock with `update-lock --latest` to matching Chromium and ungoogled 156.0.8078.47; the reference commit is current but its version remains unknown and it is not imported.
- On 2026-10-22, the latest published ungoogled source release observed was 155.0.8059.84-1; its release page identifies Linux artifacts. Google Chrome stable was 156.0.8078.47/.48. These are distinct versions and do not imply that ungoogled’s latest source is the current Chrome security baseline or an available macOS binary. The supported refresh is update-lock --latest, which must be rerun at execution time. See [Google Chrome stable release](https://chromereleases.googleblog.com/2026/10/stable-channel-update-for-desktop_02018666648.html) and [ungoogled Chromium 155 release](https://github.com/ungoogled-software/ungoogled-chromium/releases/tag/155.0.8059.84-1).
- The macOS profile builds a non-component arm64 desktop app with extensions/PDF, one locale, and no ThinLTO or PGO. It sets safe_browsing_mode=0, so do not claim that the build retains every stock Chrome protection. Its current linker restriction is documented in the chromium-build AGENTS.md; do not flip those switches without exact-toolchain evidence.
- The current staged harness checks 32 distinct pages, but does not prove full GUI behavior, separate MV2/MV3 operation, actual uBlock request blocking, semantic screenshot fidelity, or relocation. Its generated manifest now points to the sibling Shadowdriver checkout, and the harness requests BrowserNative mode.
- The macOS backend confines workroots and supplied apps to `chromium-build/.work/` and resolves reference paths from sibling checkouts. No sibling `helium` directory exists; full `doctor` still requires it. `smoke-preflight` is the available host-only check. The source archive is fetched and prepared under `.work`; no Chromium app has been built.

### Measurements and inherited failures

- No build time, startup time, throughput, CPU, energy, peak-memory, or bundle-size baseline was measured. No browser was launched. Do not cite the historical [CDP performance report](docs/cdp-performance.md) as a comparable baseline; it covers a different revision and Chromium 150.
- `make test` passed the Rust workspace and CDP binding check, TypeScript typecheck plus 102 tests, and Grab typecheck plus 500 tests. IG typecheck passed; its suite ended with 141 passed and 13 failed.
- All 13 IG test failures reproduced in a clean worktree at pre-campaign HEAD. Eleven post/download cases use fake tabs without `_documentReady` or `activate`; two CLI cases run preflight without Deno run permission, so Chromium and ffmpeg version checks are denied. The campaign changed no IG files.
- The focused Grab persistence and coordinator test files passed 33 tests. The v1-to-v2 migration preserves session rows, defaults old rows to `emulated`, and rolls back malformed state. `git diff --check` passed.
- Candidate-backed identity, CDP, and product behavior remain unverified. The final smoke uses `SHADOWDRIVER_CHROMIUM_BINARY` pointing inside the staged candidate app.
- Chromium-build's 28 focused macOS backend tests pass, and the generated Shadowdriver acceptance harness passes `cargo check --offline` against the changed public API. Xcode 27.1 (Build 27A9275) still has no usable Metal Toolchain. Repository instructions prohibit modifying Xcode. `cache-stats` selects Kache and finds no GN output to inspect; the source archive is fetched and prepared under `.work`.
- The strongest current evidence is the passing Shadowdriver crate suite, focused fake-CDP tests, and independent review with no demonstrated findings. Candidate runtime identity and performance remain unverified.

## Sequence

### P0 — Ground and minimum Shadowdriver gate

**S0.1 — Establish the cheap loop and baseline.** Record repository revision/status, run only non-browser checks needed for the first Rust/TypeScript policy edit, and time those checks once. Inspect existing tests before adding coverage. Use the focused compiler/type-check/test nearest the changed code; do not run make test yet. If a focused check takes more than five minutes or is not runnable, identify why and choose one bounded repair that unblocks the BrowserNative pilot.

**Exit:** baseline command results distinguish existing failures from campaign regressions. No browser process starts. This item does not require Chromium source or a browser binary.

### P1 — Shadowdriver first

**S1.1 — Add the BrowserNative identity contract end to end.** Own the Rust/TypeScript API types, option threading, target setup, launch policy/provenance, browser script generation, focused tests, and API docs in one lane because these paths implement one shared policy. Cover Rust Pool, Rust crawler sessions, TypeScript direct Browser connections and Pool, and all attached page/frame/worker targets. Emulated remains the default and preserves the old behavior.

BrowserNative assertions:

- Main target and attached targets receive no UA/platform, locale, timezone, or stealth-script overrides.
- Browser-owned UA request headers, JavaScript identity, and UA Client Hints stay consistent across the main frame, a cross-origin iframe, dedicated/shared workers, and service workers.
- navigator.webdriver, screen/window properties, plugins, WebGL, and canvas behavior come from Chromium without Shadowdriver stealth patches. Serializing a page canvas does not mutate the page’s backing pixels.
- First navigation, reload, new target, and browser restart all use the selected mode. CDP evaluation, execution contexts, console events, exceptions, document-start hooks, and capture viewport remain functional.
- Emulated mode continues to satisfy current tests and consumers. The mode itself changes the launch-policy hash; provenance reports effective policy rather than identity overrides that were not sent.

Do not broaden into global stealth cleanup or change consumer defaults.

**Focused non-browser proof:**

    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver browser_native -- --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver launch_policy_hash_includes_identity_mode
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver component_and_capture_hashes_are_order_independent
    TMPDIR="$(pwd -P)/.work/tmp" ./.work/pnpm/bin/pnpm --dir ts run typecheck
    (cd ts && TMPDIR=../.work/tmp ../.work/pnpm/bin/pnpm exec deno test --allow-net --allow-env --allow-read --allow-write --allow-run=unzip tests/browser_test.ts tests/provenance_test.ts tests/types_test.ts)

Candidate-backed proof follows the bounded build and cache review. Set the override to the executable inside chromium-build's staged candidate app before either browser suite. The Rust test helper resolves this environment variable and stores profiles under `shadowdriver/.work/`.

    workroot="$(cd ../chromium-build && pwd -P)/.work/macos-arm64"
    candidate_app=$(jaq -r '.app' "$workroot/stage/candidate.json")
    export SHADOWDRIVER_CHROMIUM_BINARY="$candidate_app/Contents/MacOS/Chromium"
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver --test chromium_tabs browser_native_identity -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" ./.work/pnpm/bin/pnpm --dir ts run test:browser

Never use `/Applications/Chromium.app` for this final smoke. The staged executable path is the acceptance input.

**Exit:** focused tests prove default Emulated behavior and policy hashing; browser tests prove the identity assertions above on the same candidate browser before this item is accepted.

### P2 — Rebase and refresh chromium-build

This phase may start after Shadowdriver source changes and focused non-browser checks are complete. Candidate-backed browser acceptance remains deferred until chromium-build has produced a local candidate executable.

**S2.1 — Refresh the chromium-build branch.** Verify both worktrees are clean and preserve all user changes. Fetch chromium-build origin. Rebase local macOS work on current origin/master only if origin advanced; the surveyed branch was already equal.

**S2.2 — Move the macOS backend to repository-local work state.** On the refreshed branch, update the macOS backend, its focused path tests, and active setup instructions together. Accept the repository at its checkout path and keep its workroot within `repo_root/.work/`, defaulting to `repo_root/.work/macos-arm64`. Replace the global path-prefix assumptions in repository/workroot validation, compiler-cache executable checks, doctor disk reporting, and supplied-app validation with checks rooted in this repository’s `.work/`. Keep `/tmp` forbidden and preserve the existing ownership checks. Test acceptance of the default repository-local root and rejection of `/tmp`, the repository root, paths outside `.work/`, and symlink escapes. Resolve the Shadowdriver dependency and read-only reference checkouts relative to the sibling repository layout; keep missing optional references visible, and do not weaken any required-reference check. Generate the acceptance harness manifest with the resolved sibling Shadowdriver path instead of a fixed absolute path. Update the active macOS instructions to use the default repository-local workroot. Keep Linux paths and behavior unchanged. Adapt the backend path tests to create scratch beneath chromium-build’s `.work/tmp` rather than `/Volumes/dev` or the system temporary directory.

The current sibling Shadowdriver checkout is `../shadowdriver`; no sibling `helium` checkout was present during preflight. If the full doctor still requires Helium, record that as a separate reference-checkout prerequisite rather than restoring a global path requirement.

**S2.3 — Update the source lock.** Run the supported macOS arm64 `update-lock --latest` command, review the exact lock diff, and confirm source version, immutable source commit, version-matched ungoogled inputs, hashes, and macOS patch selection. Keep the Linux inputs and patch inventory unchanged. Record the observed Chrome stable version separately from the ungoogled lock version.

    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release update-lock --latest

After the Shadowdriver source checkpoint and lock review, the owner authorized fetching and preparing the multi-gigabyte source under chromium-build's `.work/`. Keep source inputs fixed during the validation wave. The owner has authorized one small build/cache validation after `smoke-preflight` succeeds; pause before widening build concurrency or acceptance.

**Exit:** local branch is current with origin/master; macOS backend writes stay under `chromium-build/.work/`; focused path and cache tests pass; the lock exactly identifies the latest supported version-matched inputs; locked Chromium source is fetched and prepared under the workroot; only intended macOS lock data changed.

**S2.4 — Run one bounded compile and inspect cache behavior.** After `smoke-preflight` succeeds, choose the smallest useful Chromium Ninja target, build it with one job, and inspect compiler-cache statistics before and after. Do not install Xcode components, Homebrew packages, or a compiler-cache tool as part of this campaign. Kache 1.0.0 is available; chromium-build now keeps its store, config, runtime, and logs under `.work`. The initial cache baseline is empty. Do not widen the build if the cache misses or writes outside the workroot.

**Current result:** `smoke-preflight` failed because Xcode 27.1 has no usable Metal Toolchain. `cache-stats` selects Kache 1.0.0, reports an empty local store under `.work`, and marks Ninja state unavailable until GN configuration. The locked source archive and acceptance dependencies are present under `.work`; preparation applied 110 ungoogled patches. No Chromium compile or browser launch has run.

### P3 — Same-version parity and minimal native changes

**S3.1 — Establish the exact-input reference and patch only proven gaps.** After reviewing the small-build/cache evidence, build the unmodified locked base and run the Shadowdriver harness in BrowserNative against the local staged executable. Set `SHADOWDRIVER_CHROMIUM_BINARY` to `$candidate_app/Contents/MacOS/Chromium`; never use `/Applications/Chromium.app` for final smoke. Capture browser identity from requests and JavaScript across all required contexts. Compare the base and candidate on identical source, GN args, toolchain, host, and fixture. Audit donor patches only where they map to a reproduced mismatch. Do not carry Clark, Clearcote, or other donor changes by default. These builds and the later five-sample measurement wave are expensive; report the expected run cost before starting them.

    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release build
    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release stage-runtime
    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release test-staged

If a change is required, write a regression test first. For a headless UA, test the actual desktop browser path used by Chromium.app, not only headless_shell; derive version and UA-CH data from Chromium rather than hardcoding a milestone or persona. For automation markers, preserve the native property and normal Runtime/CDP behavior. Keep real macOS UA-CH architecture/platform metadata. Reject a patch that disables Runtime, hides execution-context or console events, fabricates graphics, changes canvas backing data, weakens TLS, or causes a mismatch between request headers and JavaScript identity.

**Exit:** every applied patch has a focused red-before/green-after test on the exact locked base; patch application is exact with no fuzz or skips; the unpatched reference and patched candidate remain reproducible.

### P4 — Product and consumer acceptance

**S4.1 — Complete the native macOS matrix.** Expand the existing acceptance harness rather than adding a second runner. Keep its network isolated to a local fixture. Verify:

- Browser identity for first navigation, reload, a newly created target, restart, main frame, cross-origin iframe, dedicated/shared/service workers, request headers, JavaScript, and UA-CH.
- CDP evaluation, execution-context events, console messages, exceptions, bindings, network response bodies, request interception, screenshots, and document-start hooks in BrowserNative.
- One normal Chromium.app supports headed GUI and unified headless. Verify actual GPU backend/acceleration rather than process presence or spoofed renderer text, PDF rendering, MV2 and MV3 extensions independently, actual uBlock request blocking, sandboxing, signed helpers, and relocation through the existing staged-app path.
- Existing capture goldens retain semantic content and geometry. Do not regenerate expected output merely to hide a mismatch. Use structural assertions for text/data and compare screenshots only against approved references.
- 32 and 64 concurrent distinct pages complete with bounded admission, no cross-tab identity contamination, no lost captures, correct cleanup, and visible failure accounting.

Use same-binary headed/headless observations and the unpatched locked build as controls. A changed UA string alone is not a pass; headers, JavaScript, and UA-CH must agree with Chromium’s selected policy.

For the patched candidate, repeat the build, stage-runtime, and test-staged commands listed under S3.1 after applying any proven compatibility changes.

For relocation, use the current configured workroot, or its default `.work/macos-arm64`. Copy the staged Chromium.app with `/usr/bin/ditto` into its `tmp/relocated` directory. Then run `test-staged` with `--app` pointing to that absolute relocated path. This exercises the existing supplied-app acceptance path without installing the app.

    workroot="$(pwd -P)/.work/macos-arm64"
    candidate_app=$(jaq -r '.app' "$workroot/stage/candidate.json")
    mkdir -p "$workroot/tmp/relocated"
    /usr/bin/ditto "$candidate_app" "$workroot/tmp/relocated/Chromium.app"
    TMPDIR="$workroot/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release --app "$workroot/tmp/relocated/Chromium.app" test-staged

**Exit:** all rows pass on the exact staged candidate; relocation starts from the relocated app; the candidate fingerprint matches the lock and overlay; candidate is promoted only after staged acceptance succeeds.

### P5 — Measure, optimize, package, close

**S5.1 — Measure the delivered build before optional tuning.** With identical lock, toolchain, profile, host, fixture, and workloads, take five alternating baseline/candidate runtime samples per workload for startup and 1/8/32/64-page capture throughput, per-page tail latency, CPU time, peak memory, energy where available, and packaged bundle size. Extend the existing chromium_stress test into four fixed page-count cases and record per-page completion times rather than adding a benchmark framework. Set its existing hold duration to one second for measurements, identically for baseline and candidate, so the test’s default 240-second hold does not dominate capture throughput. For Shadowdriver’s mode cost, compare Emulated and BrowserNative on the same executable. For a Chromium overlay, compare the unmodified and patched builds from the same updated lock with the same Shadowdriver revision and mode. Run the repository perf gate immediately before and after timed measurements. Record medians for typical throughput and a tail percentile for latency; discard overlapped samples. Do not claim an improvement unless it exceeds observed spread. Always report peak memory and bundle size. No absolute speed or size target was supplied, so do not invent one or remove browser capabilities to hit one.

Run each fixed case five times per revision, alternating baseline/candidate for each page count:

    TMPDIR="$(pwd -P)/.work/tmp" SHADOWDRIVER_STRESS_HOLD_SECONDS=1 cargo test -p shadowdriver --test chromium_stress chromium_stress_1_tabs -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" SHADOWDRIVER_STRESS_HOLD_SECONDS=1 cargo test -p shadowdriver --test chromium_stress chromium_stress_8_tabs -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" SHADOWDRIVER_STRESS_HOLD_SECONDS=1 cargo test -p shadowdriver --test chromium_stress chromium_stress_32_tabs -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" SHADOWDRIVER_STRESS_HOLD_SECONDS=1 cargo test -p shadowdriver --test chromium_stress chromium_stress_64_tabs -- --ignored --exact --nocapture

Use /usr/bin/time -l for peak memory and du -sk on the packaged app for bundle size. Build the baseline and candidate once each, then alternate runtime samples; do not rebuild between samples.

Investigate native graphics first. Consider PGO/ThinLTO or scheduling changes only when measurements identify a bottleneck and the exact toolchain supports them. Reuse completed measurements only while the source, dependencies, environment, effective policy, and workload match. Keep one build at a time.

**S5.2 — Package and close.** Package only after staged acceptance. Keep the normal desktop app and existing signing/bundle audit. Do not install or distribute it. At close, run the narrow changed-area checks, the codegen check only if protocol bindings changed, and the repository consumer suite once because the public policy spans Rust, TypeScript, Grab, and IG. Run browser-backed suites with `SHADOWDRIVER_CHROMIUM_BINARY` set to the staged local candidate executable.

    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release package

**Exit:** required correctness and product rows pass; performance, memory, and bundle measurements are reported with comparable inputs; no unsupported performance claim remains; all unresolved items are parked with evidence and a retry condition.

## Acceptance gates

| Deliverable | Proof | Pass condition |
|---|---|---|
| D1 BrowserNative policy | Rust policy tests; JS and TS typechecks; browser-backed Rust and TypeScript tests against the staged app | Emulated remains default and behaviorally unchanged. Native sends no identity overrides or stealth script on any target; native-observed request/JS/UA-CH identity agrees; provenance hash differs by mode; capture/CDP behavior passes. |
| D2 macOS path policy | Focused backend path tests and generated harness inspection | Chromium-build generated state stays inside its own `.work/`; Shadowdriver dependency resolves from the sibling checkout; Linux paths and behavior remain unchanged. |
| D3 current source base | Origin status/rebase and update-lock --latest under `chromium-build/.work/` | Branch current; exact current supported ungoogled source inputs locked; only intended macOS inputs change; Linux remains unchanged. |
| D4 Chromium compatibility | Same-lock red/green regression test and exact patch application | Each patch fixes a reproduced mismatch, preserves CDP/product tests, and has no fuzz/skip. No patch is acceptable if no mismatch exists. |
| D5 candidate product | Existing test-staged path and expanded harness | Identity/context matrix passes; 32 and 64-page workloads pass; GUI/headless, GPU, PDF, MV2/MV3, uBlock, signing, sandbox, screenshot, and relocation conditions above pass. |
| D6 measured package | Five interleaved baseline/candidate samples; size and memory reports; final package audit | Results are comparable and within observed spread unless an improvement is claimed; any claim exceeds observed noise; accepted app remains uninstalled and undistributed. |

At the campaign close, run the narrow commands for changed areas first. Run make test once for the shared public API and consumer integration, after browser tests are permitted. It includes Rust, TypeScript, Grab, and IG suites. Do not run unrelated CI or formatters.

## Execution boundary

The owner launched the campaign. Shadowdriver source changes and named focused checks are in scope now. Chromium-build origin refresh, its macOS path-policy update, and lock refresh may proceed in the assigned isolated worktree while Shadowdriver remains the primary delivery. After those inputs and the Shadowdriver code checkpoint are ready, one small source build and cache validation are authorized. Later widened builds and browser/product acceptance remain sequential and evidence-gated. All generated state belongs under `.work/` in its owning repository. Commits, pushes, installation, and distribution remain unauthorized.

The public Rust option/provenance fields and TypeScript options change. The campaign must update API docs and examples with the default and mode precedence. The Rust field additions can break downstream exhaustive struct literals and must be surfaced in the completion report.

## Non-goals

- Linux backend or Linux patch changes.
- Synthetic personas, fake GPU/font/plugin/permission data, third-party bot-score gates, fingerprint frameworks, or TLS/network-stack impersonation.
- Global migration away from Emulated defaults during this campaign.
- headless_shell, a browser manager, a second launcher, special AppKit background windows, or a new test framework.
- PGO/ThinLTO, linker, scheduling, or bundle-stripping changes without measured need and compatible exact inputs.
- Chromium installation, host configuration changes, keychain changes, external publishing, or application distribution.

## Reference and source map

- Browser identity path: [src/lib.rs](src/lib.rs#L372), [src/chromium.rs](src/chromium.rs#L302), [src/chromium.rs](src/chromium.rs#L1575), [src/crawler.rs](src/crawler.rs#L28).
- TypeScript API and target path: [ts/src/browser.ts](ts/src/browser.ts#L174), [ts/src/browser.ts](ts/src/browser.ts#L753), [ts/src/browser.ts](ts/src/browser.ts#L868), [ts/src/types.ts](ts/src/types.ts#L369), [ts/src/pool.ts](ts/src/pool.ts#L149).
- Provenance: [src/provenance.rs](src/provenance.rs#L49), [ts/src/provenance.ts](ts/src/provenance.ts#L5).
- Script generation and browser tests: [js/src/chromium/stealth.ts](js/src/chromium/stealth.ts#L381), [tests/browser_scripts.rs](tests/browser_scripts.rs#L378), [docs/testing.md](docs/testing.md), [docs/typescript.md](docs/typescript.md).
- chromium-build rules and implementation: sibling repository AGENTS.md; scripts/macos_backend.py path guard, update-lock, test-staged, and acceptance harness; config/macos.inputs.lock; config/profiles/macos-release.gn. Current repo-local guidance keeps the macOS backend separate from Linux and forbids changing host Xcode, Homebrew, keychains, or /Applications.
- The historical [CDP performance report](docs/cdp-performance.md) is context only; its revision and Chromium version do not match this campaign.

## Decision and campaign log

- 2026-10-22 — Owner selected explicit BrowserNative mode for the native macOS caller, preserving existing callers’ default behavior.
- 2026-10-22 — Owner ordered Shadowdriver fixes before chromium-build branch/source refresh and remaining campaign work.
- 2026-10-22 — Owner overruled the `/Volumes/dev` requirement and directed each repository to use its own `.work/` for generated work.
- 2026-10-22 — Owner initially asked to keep the host quiet; that hold was later superseded by authorization for one bounded small build/cache validation. No Chromium build or browser runtime evidence has been gathered yet.
- 2026-10-22 — Survey found chromium-build origin/master equal to local master; no rebase was needed. Its initial macOS lock was 153.0.8010.52.
- 2026-10-22 — Owner launched the campaign, prioritized Shadowdriver, authorized a parallel chromium-build refresh lane, and authorized a small build/cache validation after Shadowdriver source work and lock refresh.
- 2026-10-22 — `git fetch origin` found chromium-build `origin/master` still at `10bf6a83`; created isolated worktree `.work/wt/chromium-refresh` for path-policy and lock work. `perf-gate-ready -s` reported ready with 18 cores, 40.8/48.0 GiB memory free, and 1455 GiB disk free.
- 2026-10-22 — Chromium-build path tests passed (23); `update-lock --latest` resolved Chromium and ungoogled 156.0.8078.47. The updated Shadowdriver staged harness passed `cargo check --offline`.
- 2026-10-22 — Host preflight failed because Xcode 27.1 (Build 27A9275) lacks a usable Metal Toolchain. `cache-stats` selects Kache. The Chromium archive is fetched and prepared; no Chromium compilation or browser launch occurred.
- Current accepted campaign revision: no commits. Shadowdriver source, crate tests, and focused checks are accepted; final candidate smoke waits on a locally built app. Chromium-build path policy and lock are accepted; the small compile waits on the host Metal Toolchain. Final Shadowdriver smoke must set `SHADOWDRIVER_CHROMIUM_BINARY` to the executable named by the staged candidate manifest under `.work`, never `/Applications/Chromium.app`.

## For the owner afterwards

The independent BrowserNative review found no demonstrated defects. The public Rust source-compatibility note and BrowserNative precedence rule are documented. No commits or cherry-picks exist. The owner authorized the small build/cache validation after Shadowdriver source review and lock refresh. Final browser tests must use the locally staged Chromium executable via `SHADOWDRIVER_CHROMIUM_BINARY`.

