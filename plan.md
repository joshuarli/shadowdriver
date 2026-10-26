# Native macOS Chromium Campaign

**Status:** Native stealth follow-up is in progress. The prior compatibility campaign is historical evidence, not stealth completion. Current staged baseline exposes `HeadlessChrome`; explicit `--enable-automation` makes native `navigator.webdriver` true. Ordinary headless on this executable already returns false. New passive and native compatibility policies are under implementation; final candidate verification remains open.

**Follow-up acceptance:** Require native opt-in UA normalization and a native false webdriver getter under explicit automation flags, with the disabled behavior retained. Require first-inline-script observations across network frames, opaque frames, workers, reload, new targets, and restart. Passive automation must publish no library capture globals or replace page prototypes, and must reject unavailable instrumentation-dependent capture/readiness. Managed persistent reuse must verify the live executable and launch arguments; external launch policy remains unverified. Keep product compatibility and signal acceptance separate.

**Current execution:** The owner paused the Chromium build to use the computer. Ninja was interrupted; completed incremental outputs remain in the existing build tree. Browser tests and heavy checks are held until resumption. The immutable staged base and its manifest at chromium-build `.work/tmp/native-base-candidate.json` remain available. The macOS-only overlay has applied with zero fuzz and zero offsets. No native candidate result is claimed yet. The last build used 14 jobs at nice 10; this was an unmeasured throughput adjustment, not a speedup claim. Toolbox's Luna high worker finished its backlog branch.

**Next milestone:** Finish and stage the native overlay build, then run headless product and strict native signal acceptance, persistent native-policy reuse, Rust/TypeScript/Python consumer checks, relocation, and packaging on that staged candidate. The owner requires all remaining browser runs to stay headless. Reuse the recorded same-version headed baseline; a fresh headed candidate check remains unverified. No native candidate pass is claimed yet.

**Follow-up evidence:** The initial staged base exposed `HeadlessChrome` and returned true under `--enable-automation`. Ordinary headless with a fixed debugging port already returned false. The new eight-control fixture passed baseline observation with first-inline-script values, negotiated hints, network OOPIF, all worker kinds, reload, fresh targets, restart, and decoded pixels/HTML. A deterministic fake-peer regression reproduced service-worker startup blocked on `Runtime.enable`; both drivers now queue initialization before releasing startup and preserve interception first. The focused Rust and TypeScript regressions pass. One pre-overlay headed run disconnected its CDP socket without a retained browser stderr log. Its cause is unverified and is not claimed fixed; subsequent fixture failures retain browser stderr and partial observations.

**Open geometry observation:** An earlier base run returned zero outerWidth/outerHeight during first-script reload observations in headless-base, native-automation-control, and passive restart. Later observations did not repeat it. The native display patch does not establish a causal window-initialization fix; this remains unresolved, and the final candidate must still satisfy the recorded geometry assertions.

**Verification state:** Python package and wheel checks pass (32), and the extension was rebuilt after the service-worker change. Rust unit checks pass (152 passed, 3 ignored), TypeScript unit checks pass (105), and macOS backend checks pass (31). The affected TypeScript browser unit file passes after the probe-cleanup correction (30). Rust and TypeScript service-worker interception browser regressions pass. Rust and TypeScript persistent identity checks pass, including missing/stale rendezvous metadata; the Rust regression fails on the pre-fix source. A headless-only baseline run reuses the completed headed observations and includes popup first-script values and passive native descriptor checks. The product harness compiles with headless-only execution. No Chromium build remains active; three native patches await final candidate proof. Toolbox finished on `backlog-2026-10-23`; `TOOL-1` through `TOOL-14` are closed, with the final CI correction at `133a759`. Its Python integration edits remain unstaged.

**Goal:** Deliver a current unbranded arm64 macOS Chromium that keeps normal desktop and unified-headless capabilities, works with Shadowdriver through an explicit browser-native identity policy, preserves CDP and capture behavior, and carries only evidence-backed macOS changes.

**Owner order:** 1) fix Shadowdriver, 2) rebase/update chromium-build to its latest upstream and version-matched source, 3) continue browser parity, hardening, packaging, and measured optimization.

**Deliverables**

1. Add and verify an opt-in BrowserNative identity mode across Shadowdriver’s Rust and TypeScript entry points. Keep current behavior as the default for existing callers.
2. Move chromium-build’s macOS workroot, app-path checks, and Shadowdriver harness dependency to repository-local `.work/` and sibling-repository paths.
3. Refresh chromium-build’s branch and macOS source lock to the latest supported upstream inputs, after Shadowdriver’s first accepted source checkpoint.
4. Add only the smallest macOS Chromium compatibility changes that fail a same-version regression test and preserve normal CDP behavior.
5. Pass browser identity, CDP, macOS product, and consumer acceptance on the built candidate.
6. Measure performance, memory, and bundle size against an exact-input baseline; package the accepted normal Chromium.app without installing or distributing it.

**Last accepted checkpoint:** Shadowdriver commit `8a0ff28` contains the BrowserNative source, campaign test setup, stress test, and plan. Candidate `51e713b5` passed staged acceptance from its staged and relocated paths. Twenty gated Emulated and BrowserNative pairs passed on that candidate. Its 156.0.8078.47 package remains under `.work`, uninstalled and undistributed. The IG failures match clean pre-campaign HEAD. chromium-build remains at `origin/master` `10bf6a83`.

**Current steering:** The owner chose an explicit browser-native mode for the native macOS Chromium caller and asked to preserve other callers. The owner authorized source refresh, fetch, preparation, one bounded compile/cache check, and progression to widened builds after reviewing that evidence. Keep one Chromium build at a time. Run final Shadowdriver smoke only with the candidate executable from chromium-build's `.work` manifest through `SHADOWDRIVER_CHROMIUM_BINARY`; never use `/Applications/Chromium.app`.

**Follow-up under review:** Remove Kache from GN cache selection, move the acceptance test into Shadowdriver, and refresh both repositories' docs. Do not rebuild Chromium for these changes.

**Next substantive milestone:** Owner review of the follow-up changes.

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

### Owner-decided — 2026-10-26

- The host is macOS, so Linux work is out of scope until a Linux host is in use. Findings and campaigns that target Linux are recorded below and not executed.
- Performance measurements are out of scope for now but stay recorded. The priority is a high-quality, feature-complete build, not speed or size tuning.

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
- The browser stealth script patches webdriver, language/platform, plugin lists, WebGL, canvas contents, and screen/window properties at [ts/browser/src/chromium/stealth.ts](ts/browser/src/chromium/stealth.ts#L25), [ts/browser/src/chromium/stealth.ts](ts/browser/src/chromium/stealth.ts#L214), [ts/browser/src/chromium/stealth.ts](ts/browser/src/chromium/stealth.ts#L381), and [ts/browser/src/chromium/stealth.ts](ts/browser/src/chromium/stealth.ts#L434). Canvas serialization currently writes random pixel changes into the page’s backing canvas.
- Headless launch currently disables GPU and sets a 1680×1050 window; page capture uses 1920×947 headless and 1920×1080 headed. These values are in [src/chromium.rs](src/chromium.rs#L770) and [src/chromium.rs](src/chromium.rs#L4040).
- Provenance hashes identity settings but has no mode field: [src/provenance.rs](src/provenance.rs#L49), [ts/src/provenance.ts](ts/src/provenance.ts#L5). Rust tests currently assert canvas-noise code and script behavior at [src/chromium.rs](src/chromium.rs#L5948) and [tests/browser_scripts.rs](tests/browser_scripts.rs#L378); retain the legacy contract and add native-mode assertions.
- The JS sources are under ts/browser/src and generated into ts/browser/generated. Change source, regenerate with the existing command, and verify generated output; do not edit generated output by hand. See [docs/typescript.md](docs/typescript.md).

### chromium-build

- The sibling checkout is clean at master 10bf6a83d67edbd39779ebed120113b4b7545d79. A read-only remote query returned the same origin/master commit, so no branch rebase is currently indicated. Recheck when the campaign reaches that phase.
- At campaign start, the macOS arm64 lock was Chromium 153.0.8010.52 with matching ungoogled release 153.0.8010.52-1 and a macOS reference at 152.0.7977.82. The path lane refreshed the lock with `update-lock --latest` to matching Chromium and ungoogled 156.0.8078.47; the reference commit is current but its version remains unknown and it is not imported.
- On 2026-10-22, the latest published ungoogled source release observed was 155.0.8059.84-1; its release page identifies Linux artifacts. Google Chrome stable was 156.0.8078.47/.48. These are distinct versions and do not imply that ungoogled’s latest source is the current Chrome security baseline or an available macOS binary. The supported refresh is update-lock --latest, which must be rerun at execution time. See [Google Chrome stable release](https://chromereleases.googleblog.com/2026/10/stable-channel-update-for-desktop_02018666648.html) and [ungoogled Chromium 155 release](https://github.com/ungoogled-software/ungoogled-chromium/releases/tag/155.0.8059.84-1).
- The macOS profile builds a non-component arm64 desktop app with extensions/PDF, one locale, and no ThinLTO or PGO. It sets safe_browsing_mode=0, so do not claim that the build retains every stock Chrome protection. Its current linker restriction is documented in the chromium-build AGENTS.md; do not flip those switches without exact-toolchain evidence.
- The expanded staged acceptance test checks distinct page waves, headed and headless GUI startup, separate MV2/MV3 behavior, actual uBlock request blocking, screenshot/PDF capture, and relocation. It exercises capture operations but has no semantic screenshot golden comparison. The test lives in Shadowdriver; chromium-build invokes it from the sibling checkout in BrowserNative mode.
- The macOS backend confines workroots and supplied apps to `chromium-build/.work/` and resolves reference paths from sibling checkouts. No sibling `helium` directory exists; full `doctor` still requires it. `smoke-preflight` is the available host-only check. The source archive, staged candidate, relocated copy, and package are under `.work`.

### Measurements and inherited failures

- The same staged Chromium 156.0.8078.47 executable was measured in Emulated and BrowserNative modes. Five alternating pairs ran at 1, 8, 32, and 64 pages. All 40 samples passed, and each pair's performance gates returned ready. See P5 for medians and ranges. The timing ranges overlap, so no speedup is claimed. Energy was not measured.
- `make test` passed the Rust workspace and CDP binding check, TypeScript typecheck plus 102 tests, and Grab typecheck plus 500 tests. IG typecheck passed; its suite ended with 141 passed and 13 failed.
- All 13 IG test failures reproduced in a clean worktree at pre-campaign HEAD. Eleven post/download cases use fake tabs without `_documentReady` or `activate`; two CLI cases run preflight without Deno run permission, so Chromium and ffmpeg version checks are denied. The campaign changed no IG files.
- The focused Grab persistence and coordinator test files passed 33 tests. The v1-to-v2 migration preserves session rows, defaults old rows to `emulated`, and rolls back malformed state. `git diff --check` passed.
- Candidate `51e713b5` has complete build, candidate, accepted, package, and relocated `test-staged` reports under `chromium-build/.work`. The candidate and accepted manifests share the same fingerprint. The package is marked local-stage-only, and no install or distribution occurred. Browser-backed Shadowdriver tests used `SHADOWDRIVER_CHROMIUM_BINARY` pointing inside that candidate.
- Chromium-build remains on `master` at `origin/master` commit `10bf6a83`. Its macOS lock resolves Chromium 156.0.8078.47 and matching ungoogled release 156.0.8078.47-1. The branch needed no rebase. The macOS workroot, cache, package, candidate, and relocated app are under chromium-build's `.work`.
- Chromium-build's 28 focused macOS backend tests passed, and the generated Shadowdriver acceptance harness passed `cargo check --offline` against the changed public API. Xcode 27.1 (Build 27A9275) has a usable Metal Toolchain (`metal` 32023.921). `smoke-preflight`, GN generation, the eight-worker `chrome` build, staged acceptance, relocation acceptance, and packaging completed.
- Kache 1.0.0 is enabled in configure and build reports, and GN's `cc_wrapper` points to Kache. Its store, runtime, configuration, and logs are under `.work`. An isolated C-object compile with exact flags stored two output blobs, then a repeat restored the object byte-for-byte. Chromium's default command for that object had unmodeled flags and passed through. The local cache report showed zero hits across 129 recent Rust crate invocations during the cold build. Broad C++ and C++ module cache hits remain unproven.
- The independent BrowserNative review found no demonstrated defects. A focused delayed-response capture-contract test passed against the staged candidate. The P5 renderer and browser profiles showed mostly idle waits and did not sample GPU activity.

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
    TMPDIR="$(pwd -P)/.work/tmp" pnpm --dir ts run typecheck
    (cd ts && TMPDIR=../.work/tmp pnpm exec vitest run --config vitest.config.ts tests/browser_test.ts tests/provenance_test.ts tests/types_test.ts)

Candidate-backed proof follows the bounded build and cache review. Set the override to the executable inside chromium-build's staged candidate app before either browser suite. The Rust test helper resolves this environment variable and stores profiles under `shadowdriver/.work/`.

    workroot="$(cd ../chromium-build && pwd -P)/.work/macos-arm64"
    candidate_app=$(jaq -r '.app' "$workroot/stage/candidate.json")
    export SHADOWDRIVER_CHROMIUM_BINARY="$candidate_app/Contents/MacOS/Chromium"
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver --test chromium_tabs browser_native_identity -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" pnpm --dir ts run test:browser

Never use `/Applications/Chromium.app` for this final smoke. The staged executable path is the acceptance input.

**Exit:** focused tests prove default Emulated behavior and policy hashing; browser tests prove the identity assertions above on the same candidate browser before this item is accepted.

### P2 — Rebase and refresh chromium-build

This phase started after Shadowdriver source changes and focused non-browser checks were complete. Candidate-backed browser acceptance passed in P4 using chromium-build's local staged executable.

**S2.1 — Refresh the chromium-build branch.** Verify both worktrees are clean and preserve all user changes. Fetch chromium-build origin. Rebase local macOS work on current origin/master only if origin advanced; the surveyed branch was already equal.

**S2.2 — Move the macOS backend to repository-local work state.** On the refreshed branch, update the backend, path tests, and setup instructions together. Keep its workroot inside `repo_root/.work/`, defaulting to `repo_root/.work/macos-arm64`. Root path, cache executable, disk, and supplied-app checks in that work area. Keep `/tmp` and symlink escapes forbidden. Resolve sibling checkouts relative to chromium-build. Keep the Shadowdriver acceptance source in Shadowdriver and have `test-staged` invoke its integration test. Keep Linux paths and behavior unchanged.

The current sibling Shadowdriver checkout is `../shadowdriver`; no sibling `helium` checkout was present during preflight. If the full doctor still requires Helium, record that as a separate reference-checkout prerequisite rather than restoring a global path requirement.

**S2.3 — Update the source lock.** Run the supported macOS arm64 `update-lock --latest` command, review the exact lock diff, and confirm source version, immutable source commit, version-matched ungoogled inputs, hashes, and macOS patch selection. Keep the Linux inputs and patch inventory unchanged. Record the observed Chrome stable version separately from the ungoogled lock version.

    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release update-lock --latest

After the Shadowdriver source checkpoint and lock review, the owner authorized fetching and preparing the source under chromium-build's `.work/`. The owner later authorized a widened local build after reviewing the cache evidence.

**Exit:** local branch is current with origin/master; macOS backend writes stay under `chromium-build/.work/`; focused path and cache tests pass; the lock exactly identifies the latest supported version-matched inputs; locked Chromium source is fetched and prepared under the workroot; only intended macOS lock data changed.

**S2.4 — Run one bounded compile and inspect cache behavior.** After `smoke-preflight` succeeds, choose the smallest useful Chromium Ninja target, build it with one job, and inspect local compiler-cache statistics. Do not install toolchain or cache packages. GN may use ccache or sccache; do not use Kache as `cc_wrapper`. Keep cache files under `.work`.

**Current result:** Xcode 27.1 (Build 27A9275) provides Metal 32023.921, and `smoke-preflight` passes. GN generated 35,313 targets and the full `chrome` dry run contains 56,640 actions. The default Kache config passed through the selected C object because Chromium's command contains unmodeled flags. An isolated config with the exact observed flags produced one cold miss storing two blobs, followed by a local hit that restored the object byte-for-byte. Both Kache store and runtime remained under `.work`. This proves the local cache path for that C object, not broad Chromium cache coverage. C++ module compilations remain passthrough. The eight-worker build and candidate acceptance are recorded under P3 and P4.

### P3 — Same-version parity and minimal native changes

**S3.1 — Establish the exact-input reference and patch only proven gaps.** After reviewing the small-build/cache evidence, build the unmodified locked base and run the Shadowdriver harness in BrowserNative against the local staged executable. Set `SHADOWDRIVER_CHROMIUM_BINARY` to `$candidate_app/Contents/MacOS/Chromium`; never use `/Applications/Chromium.app` for final smoke. Capture browser identity from requests and JavaScript across all required contexts. Compare the base and candidate on identical source, GN args, toolchain, host, and fixture. Audit donor patches only where they map to a reproduced mismatch. Do not carry Clark, Clearcote, or other donor changes by default. These builds and the later five-sample measurement wave are expensive; report the expected run cost before starting them.

    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release build
    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release stage-runtime
    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release test-staged

If a change is required, write a regression test first. For a headless UA, test the actual desktop browser path used by Chromium.app, not only headless_shell; derive version and UA-CH data from Chromium rather than hardcoding a milestone or persona. For automation markers, preserve the native property and normal Runtime/CDP behavior. Keep real macOS UA-CH architecture/platform metadata. Reject a patch that disables Runtime, hides execution-context or console events, fabricates graphics, changes canvas backing data, weakens TLS, or causes a mismatch between request headers and JavaScript identity.

**Exit:** every applied patch has a focused red-before/green-after test on the exact locked base; patch application is exact with no fuzz or skips; the unpatched reference and patched candidate remain reproducible.

**Current result:** The eight-worker `chrome` build completed at `chromium-build/.work/macos-arm64/out/macos-release/Chromium.app`. Its first framework link failed at action 38,861 of 38,928 because the locked ungoogled patch removed `managed_profile_creation_controller.cc` from the enterprise target while leaving its caller. The macOS source preparation restores that source entry. The focused preparation test failed before the repair and passed after it, including a second idempotent application. GN regenerated, compiled the controller, and completed the incremental build. Kache stats show only the isolated C-object cache hit, so broad Chromium cache coverage remains unproven. The staged app passed the expanded P4 matrix and was promoted under `.work`. The direct Rust BrowserNative test and all 11 TypeScript browser tests passed on the staged executable. P4 acceptance and relocation are complete; see below.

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

**Current result:** Candidate fingerprint `51e713b5` passed the full staged harness and the same harness from `.work/macos-arm64/tmp/relocated/Chromium.app`. The relocated app has the same fingerprint. The matrix passed BrowserNative navigation, reload, new target, restart, request headers, worker identity, CDP events, response bodies, request interception, screenshot and PDF capture, 32- and 64-page waves at admission 8, MV2 and MV3 extension checks, actual uBlock blocking, headless and headed Metal rendering, and the bundle audit. The harness uses an opaque data URL for its final cross-origin frame check. Chromium reports the native UA and platform there and omits UA-CH for that opaque origin. A prior successful candidate run with a loopback HTTP cross-origin frame verified full UA-CH parity. One relocated run returned an empty dedicated-worker result; the immediate full rerun passed, and the earlier staged run also passed. A same-port `frame.localhost` probe timed out twice. Retry that probe only if a future candidate loses cross-origin identity or requires high-entropy UA-CH in the final fixture.

### P5 — Measure, optimize, package, close

**S5.1 — Measure the delivered build before optional tuning.** Use the same candidate executable, toolchain, profile, host, and fixture for both modes. Run five paired samples for each page count. Alternate which mode runs first in each pair. Measure startup time, pages per second, per-page p95, CPU time, peak memory, energy when available, and package size. Extend the existing `chromium_stress` test with four fixed page counts and record each page's completion time. Keep this work in the existing test rather than adding a benchmark framework. Use encoded data-URL pages so local TCP does not affect this mode comparison. This workload measures startup and DOM capture. Product acceptance covers response-body extraction. Limit each run to eight active browser workers. The selected case sets the total page count. For a Chromium overlay comparison, hold the Shadowdriver revision and mode fixed. Compare unmodified and patched builds from the same updated lock. Run `perf-gate-ready` before each pair and `perf-gate-ready -1` after it. Exclude a pair if either gate returns nonzero. Report median throughput and page p95 with the five-sample range. Claim a speedup only when the difference exceeds the observed spread. Always report peak memory and package size. No absolute speed or size target was supplied. Do not remove browser capabilities to meet an invented target.

Run each page count five times per mode. Alternate the mode order within each pair:

    workroot="$(cd ../chromium-build && pwd -P)/.work/macos-arm64"
    candidate_app=$(jaq -r '.app' "$workroot/stage/candidate.json")
    export SHADOWDRIVER_CHROMIUM_BINARY="$candidate_app/Contents/MacOS/Chromium"
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver --test chromium_stress chromium_stress_1_pages -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver --test chromium_stress chromium_stress_8_pages -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver --test chromium_stress chromium_stress_32_pages -- --ignored --exact --nocapture
    TMPDIR="$(pwd -P)/.work/tmp" cargo test -p shadowdriver --test chromium_stress chromium_stress_64_pages -- --ignored --exact --nocapture

Use `/usr/bin/time -l` for peak memory and `du -sk` on the packaged app for bundle size. For a Chromium overlay comparison, build each exact revision once. Then alternate samples without rebuilding.

Investigate native graphics first. Consider PGO/ThinLTO or scheduling changes only when measurements identify a bottleneck and the exact toolchain supports them. Reuse completed measurements only while the source, dependencies, environment, effective policy, and workload match. Keep one build at a time.

**S5.2 — Package and close.** Package after staged acceptance. Keep the normal desktop app and its signing and bundle audit. Do not install or distribute the package. Run focused checks for changed areas. Run the codegen check only if protocol bindings changed. Run the consumer suite once because BrowserNative spans Rust, TypeScript, Grab, and IG. Set `SHADOWDRIVER_CHROMIUM_BINARY` to the staged candidate executable for browser-backed suites.

    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release package

**Exit:** Required correctness and product checks pass, or inherited failures have baseline evidence. Report performance, memory, and bundle measurements from comparable inputs. Make no unsupported performance claim. Record unresolved items with evidence and a retry condition.

**Current result:** The accepted candidate package is `.work/macos-arm64/release/Chromium-156.0.8078.47-macos-arm64.zip` and contains 251,083,965 bytes. The staged app occupies 803,288 KiB. The benchmark uses encoded data URLs, captures 1, 8, 32, or 64 pages, and caps active browser workers at 8. Each page has a roughly 66 KB text payload and a script that updates a marker. This measures startup and DOM capture, not response-body extraction. Candidate acceptance covers response-body behavior separately. Earlier HTTP-fixture runs failed intermittently and are excluded.

Twenty alternating Emulated and BrowserNative pairs completed. Every pair passed its before and after performance gates, and all 40 samples passed. The table shows medians from five samples per mode and workload. Capture-time and page-p95 ranges show the minimum and maximum of those samples. Maximum resident set size and peak memory footprint come from `/usr/bin/time -l`.

| Pages | Mode | Startup ms | Capture ms median (range) | Pages/s median | Page p95 ms median (range) | CPU user+sys s median | Max RSS MiB | Peak footprint MiB |
|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 1 | Emulated | 413 | 1445 (1434–1465) | 0.69 | 1445 (1435–1465) | 2.22 | 445.4 | 7.8 |
| 1 | BrowserNative | 419 | 1454 (1436–1461) | 0.69 | 1455 (1437–1462) | 2.00 | 381.1 | 7.8 |
| 8 | Emulated | 400 | 3247 (3195–3434) | 2.46 | 3248 (3195–3435) | 3.45 | 442.4 | 30.4 |
| 8 | BrowserNative | 419 | 3360 (3211–3617) | 2.38 | 3361 (3212–3617) | 3.47 | 440.0 | 29.9 |
| 32 | Emulated | 411 | 14288 (12726–14927) | 2.24 | 13793 (12237–14867) | 11.78 | 454.1 | 42.5 |
| 32 | BrowserNative | 421 | 13098 (12510–15216) | 2.44 | 13012 (12378–14724) | 11.80 | 457.3 | 41.9 |
| 64 | Emulated | 506 | 40082 (25855–47239) | 1.60 | 38270 (24326–42835) | 25.51 | 475.1 | 48.4 |
| 64 | BrowserNative | 506 | 34160 (29140–36924) | 1.87 | 32872 (27728–36325) | 25.10 | 466.2 | 48.1 |

The timing ranges overlap across modes. The 64-page workload has the widest spread, so the median difference does not establish a stable speedup. One-second profiles of the BrowserNative browser and one renderer showed mostly idle waits. Active renderer samples were mainly HTML parsing and deferred-script execution. The profiles did not identify a graphics bottleneck, and they did not sample GPU activity. Energy use was not measured. The delayed-response capture-contract test passed against the staged candidate. The package remains under `.work`. No installation or distribution occurred.

## Acceptance gates

| Deliverable | Proof | Pass condition |
|---|---|---|
| D1 BrowserNative policy | Rust policy tests; JS and TS typechecks; browser-backed Rust and TypeScript tests against the staged app | Emulated remains default and behaviorally unchanged. Native sends no identity overrides or stealth script on any target; native-observed request/JS/UA-CH identity agrees; provenance hash differs by mode; capture/CDP behavior passes. |
| D2 macOS path policy | Focused backend path tests and generated harness inspection | Chromium-build generated state stays inside its own `.work/`; Shadowdriver dependency resolves from the sibling checkout; Linux paths and behavior remain unchanged. |
| D3 current source base | Origin status/rebase and update-lock --latest under `chromium-build/.work/` | Branch current; exact current supported ungoogled source inputs locked; only intended macOS inputs change; Linux remains unchanged. |
| D4 Chromium compatibility | Same-lock red/green regression test and exact patch application | Each patch fixes a reproduced mismatch, preserves CDP/product tests, and has no fuzz/skip. No patch is acceptable if no mismatch exists. |
| D5 candidate product | Existing test-staged path and expanded harness | Identity/context matrix passes; 32 and 64-page workloads pass; GUI/headless, GPU, PDF, MV2/MV3, uBlock, signing, sandbox, screenshot, and relocation conditions above pass. |
| D6 measured package | Five interleaved Emulated and BrowserNative samples on the same executable; size and memory reports; final package audit | Results are comparable and within observed spread unless an improvement is claimed; any claim exceeds observed noise; accepted app remains uninstalled and undistributed. |

At the campaign close, run the narrow commands for changed areas first. Run make test once for the shared public API and consumer integration, after browser tests are permitted. It includes Rust, TypeScript, Grab, and IG suites. Do not run unrelated CI or formatters.

## Chromium-build audit (2026-10-26)

An external source review of chromium-build `bf542ca` (grades: build engineering B+, release assurance C−). No GitHub Release existed, so no shipped binary was inspected. The macOS findings below were checked against a fresh clone at `bf542ca`, which descends from the `10bf6a83` recorded above and already carries the `.work/` path policy.

**Scope.** Linux work is out of scope on this macOS host. Performance and size measurements are out of scope for now; keep the records. Workflow edits touch CI, so they wait for an explicit owner request. Commits, pushes, installation, and distribution remain unauthorized.

### Verified macOS findings

| # | Finding | Evidence in `bf542ca` |
|---|---|---|
| M1 | The CI workflow builds a mutable branch and publishes a different commit. | `.github/workflows/macos-26-smoke.yml` clones `--branch "$GITHUB_REF_NAME"` and runs `gh release create --target "$GITHUB_SHA"` with no `rev-parse HEAD` comparison. |
| M2 | CI publishes with acceptance skipped. | The workflow sets `MACOS_SKIP_ACCEPTANCE=1`. `package_bundle` (`scripts/macos_backend.py:3573`) requires only a complete staged candidate with a complete bundle audit, not an accepted `test-staged` record. |
| M3 | The LLVM pin is a floor. | `select_llvm` (`:736`) accepts any LLVM at or above `MIN_LLVM`, preferring but not requiring 23.1.1. The workflow runs `brew install` and `brew upgrade`. |
| M4 | `NETWORK_MODE` enforces nothing. | `isolated_environment` (`:458`) only exports `NETWORK_MODE`. `package_bundle` and other offline phases rely on it. |
| M5 | The Mach-O audit is shallow. | `audit_bundle` (`:3304`) checks symlinks, `otool -L` dependencies, and RPATHs against host paths. It does not check `MH_PIE`, the deployment target, or load commands. |
| M6 | Signing re-signs every object ad hoc with no entitlements policy. | `sign_bundle` (`:3409`) runs `codesign --force --sign -` per object, records the app's entitlements, and enforces none. Whether `--force` drops entitlements that helpers or V8 need is unknown. |
| M7 | The workflow is loosely pinned. | Actions use `@v4` tags, and the job holds `contents: write`. |

Not verified: the Linux findings (stale 153 source, ELF hardening, privileged test container, unpinned APKs, Gate D/F staleness). Check them against `scripts/build.py`, `stage-runtime.py`, and `config/*.lock` when Linux work resumes.

### In-scope work

1. **Release gate (M1–M4, M7).**
   - Compare `git rev-parse HEAD` with `GITHUB_SHA` before compiling and publishing.
   - Replace the LLVM floor with an exact pinned toolchain identity and no Homebrew install or upgrade. Record Xcode, SDK, linker, Rust, and compiler identities.
   - Make sealed compilation actually deny network (macOS sandbox profile or equivalent) and fail if it cannot. Keep fetch as the only network phase.
   - `package` must require a passing `test-staged` record bound to the same fingerprint. Label any CI build that skips acceptance as experimental and never promote it.
   - Pin actions by commit SHA and scope `contents: write` to the publish step.
2. **Mach-O audit and signing (M5, M6).** Require `MH_PIE` on executables, check minimum OS and load commands, and add a reviewed entitlements policy. Capture the entitlements of the built helpers before re-signing and confirm they survive. Do not add hardened-runtime flags until native execution proves V8 JIT, the GPU process, and the renderer sandbox still work. Notarization is not required for internal artifacts; state signing status accurately.
3. **Fingerprint and stale receipts.** Fold source, lock, overlay, toolchain, and effective GN args into the one fingerprint; find what `bundle_fingerprint` (`:3460`) and the candidate manifest omit. Add tests for a stale report, an altered lock, an altered overlay, a wrong source version, and a mismatched toolchain.
4. **Release manifest and consumer test.** Emit `SHA256SUMS` and a manifest recording commit and tree cleanliness, Chromium and ungoogled versions, lock and overlay digests, toolchain and GN identities, acceptance results, skipped capabilities, and archive and payload digests. Assemble transactionally. After packaging, extract the exact ZIP into a clean, differently named directory and repeat signature, audit, version, and a CDP/PDF/extension/HTTPS smoke from there. Keep the controller in Python stdlib.
5. **Reproducibility check.** Two independent builds with byte differences classified. This costs two full builds; report the expected cost before starting.

Items 1 and 2 first, since they close real defects. Item 3 may already be partly covered by the `51e713b5` fingerprint match.

### Deferred (recorded, not scheduled)

- Size budgets for the runtime closure, resource packs, fonts, and duplicate libraries.
- Optimization campaign: ThinLTO, PGO, official-build switches, CFI, and macOS optimization within the Xcode 27 TAPI limit. Benchmarks: cold startup, CDP readiness, 32- and 64-page waves, screenshot and PDF throughput, JavaScript, real-page rendering, RSS, and artifact size. Compare only against a same-version reference, record hardware, GN args, repeats, and spread, and verify any claimed protection in the final binary.
- Safe Browsing stays a separate privacy decision. The profile sets `safe_browsing_mode=0`; do not restore Google services or telemetry to satisfy a checklist.
- A read-only comparison of the macOS GN args against Chromium's official release configuration needs no build and can be done at any time.

### Linux (recorded, not executed)

Resume only on a Linux host: a fail-closed ELF auditor on the packaged runtime (PIE, full RELRO, non-executable stack, no text relocations or W+X segments, no glibc), a sandbox audit without weakening it, a non-`--privileged` qualification container, a current Linux source with byte-pinned APKs, repaired Gate D/F and `ensure-source` invalidation, and a relocatable Linux archive qualified by a native workflow.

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
- Script generation and browser tests: [ts/browser/src/chromium/stealth.ts](ts/browser/src/chromium/stealth.ts#L381), [tests/browser_scripts.rs](tests/browser_scripts.rs#L378), [docs/testing.md](docs/testing.md), [docs/typescript.md](docs/typescript.md).
- chromium-build owns the sibling macOS workroot and path guard, lock update, and staged-app runner. Its input lock and macos-release profile define the pinned app build. The acceptance test lives in Shadowdriver's `tests/chromium_acceptance.rs`.
- The historical [CDP performance report](docs/cdp-performance.md) is context only; its revision and Chromium version do not match this campaign.

## Decision and campaign log

- 2026-10-22 — Owner selected explicit BrowserNative mode for the native macOS caller, preserving existing callers’ default behavior.
- 2026-10-22 — Owner ordered Shadowdriver fixes before chromium-build branch/source refresh and remaining campaign work.
- 2026-10-22 — Owner overruled the `/Volumes/dev` requirement and directed each repository to use its own `.work/` for generated work.
- 2026-10-22 — Owner initially asked to keep the host quiet. The owner later authorized a refreshed source lock, one bounded build/cache check, and then a widened build after reviewing the cache evidence.
- 2026-10-22 — Survey found chromium-build origin/master equal to local master; no rebase was needed. Its initial macOS lock was 153.0.8010.52.
- 2026-10-22 — Owner launched the campaign, prioritized Shadowdriver, authorized a parallel chromium-build refresh lane, and authorized a small build/cache validation after Shadowdriver source work and lock refresh.
- 2026-10-22 — `git fetch origin` found chromium-build `origin/master` still at `10bf6a83`; created isolated worktree `.work/wt/chromium-refresh` for path-policy and lock work. `perf-gate-ready -s` reported ready with 18 cores, 40.8/48.0 GiB memory free, and 1455 GiB disk free.
- 2026-10-22 — Chromium-build path tests passed (23); `update-lock --latest` resolved Chromium and ungoogled 156.0.8078.47. The updated Shadowdriver staged harness passed `cargo check --offline`.
- 2026-10-22 — Host preflight failed because Xcode 27.1 (Build 27A9275) lacks a usable Metal Toolchain. `cache-stats` selects Kache. The Chromium archive is fetched and prepared; no Chromium compilation or browser launch occurred.
- 2026-10-22 — Metal became available and `smoke-preflight` passed. GN generated 35,313 targets. The default Kache config passed through a C object with unmodeled flags; an isolated exact-flag config stored it and returned a byte-identical local hit. Kache's C++ module support remains a known limit. The `chrome` dry run has 56,640 actions; the owner authorized one four-worker widened build after review.
- 2026-10-23 — The eight-worker Chromium build reached the framework link and exposed the missing enterprise controller object removed by the locked ungoogled patch. A focused test failed before the source-preparation repair and passed afterward. The incremental build regenerated GN files, compiled the controller, and completed 77 actions. Kache reported no hit from the widened build; only the earlier isolated C-object hit remains.
- 2026-10-23 — `test-staged` passed on the signed, audited local candidate with 32 pages and one extension, then promoted it under `.work`. Rust BrowserNative identity passed. The TypeScript BrowserNative test first failed because it requested layout-only readiness while asserting screenshot dimensions; it now requests strict screenshot capture, and the full 11-test browser suite passes. Both direct Shadowdriver runs set `SHADOWDRIVER_CHROMIUM_BINARY` to the staged candidate executable.
- 2026-10-23 — Candidate fingerprint `51e713b5` passed the expanded staged acceptance and the same acceptance from its relocated copy. The candidate package was created under `.work` and was not installed or distributed. Chromium-build's campaign edits remain uncommitted. P4 is complete; gated P5 measurements remain.
- 2026-10-23 — P5 completed 20 gated Emulated and BrowserNative pairs across 1, 8, 32, and 64 pages on candidate `51e713b5`. All 40 samples passed. Timing ranges overlap, including the noisy 64-page workload, so no mode speedup is claimed. The package remains under `.work` and was not installed or distributed.
- 2026-10-26 — Recorded an external chromium-build audit. Owner scoped it: Linux work is out of scope on this macOS host, and performance measurements are out of scope for now but recorded; the goal is a high-quality, feature-complete build. See the audit section for the macOS-applicable work.
- Current accepted campaign revision: Shadowdriver commit `8a0ff28`; chromium-build remains at `10bf6a83` with campaign changes in the working tree. The accepted candidate and package stay under `.work`. Browser-backed smoke must use `SHADOWDRIVER_CHROMIUM_BINARY` pointed at the staged executable, never `/Applications/Chromium.app`.

