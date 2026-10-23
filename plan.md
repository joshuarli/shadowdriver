# Native macOS Chromium Campaign

**Status:** Ready for a staged campaign launch. Shadowdriver changes and the chromium-build branch/source refresh can proceed in the stated order after launch. Chromium source fetch/prepare, compilation, browser launches, and browser acceptance remain on hold until the owner lifts the quiet-host hold.

**Goal:** Deliver a current unbranded arm64 macOS Chromium that keeps normal desktop and unified-headless capabilities, works with Shadowdriver through an explicit browser-native identity policy, preserves CDP and capture behavior, and carries only evidence-backed macOS changes.

**Owner order:** 1) fix Shadowdriver, 2) rebase/update chromium-build to its latest upstream and version-matched source, 3) continue browser parity, hardening, packaging, and measured optimization.

**Deliverables**

1. Add and verify an opt-in BrowserNative identity mode across Shadowdriver’s Rust and TypeScript entry points. Keep current behavior as the default for existing callers.
2. Move chromium-build’s macOS workroot, app-path checks, and Shadowdriver harness dependency to repository-local `.work/` and sibling-repository paths.
3. Refresh chromium-build’s branch and macOS source lock to the latest supported upstream inputs, after Shadowdriver’s first accepted source checkpoint.
4. Add only the smallest macOS Chromium compatibility changes that fail a same-version regression test and preserve normal CDP behavior.
5. Pass browser identity, CDP, macOS product, and consumer acceptance on the built candidate.
6. Measure performance, memory, and bundle size against an exact-input baseline; package the accepted normal Chromium.app without installing or distributing it.

**Last accepted checkpoint:** Survey only; no implementation edits, tests, browser launches, or Chromium builds have been made. Shadowdriver is at e37dfb12; chromium-build is at 10bf6a83.

**Provisional work:** One integrated candidate group. No parallel writers.

**Current steering:** The owner chose an explicit browser-native mode for the native macOS Chromium caller and asked to preserve other callers. The owner also instructed that Chromium must not be built while the host needs to stay quiet. Do not start a Chromium build, source fetch/prepare, browser launch, or browser acceptance until the owner lifts that hold. Small Shadowdriver source edits and non-browser checks may proceed only after an explicit campaign launch.

**Next substantive milestone:** A Rust/TypeScript BrowserNative pilot whose default emulation path remains unchanged and whose provenance distinguishes the two modes.

## Charter

- This is a plan, not execution authority. An explicit launch of this campaign authorizes the listed local source edits, focused checks, branch refresh, and lock update. It does not authorize Chromium compilation, large source fetches, browser launches, package installation, distribution, commits, or pushes while the current hold applies. The owner must explicitly lift the quiet-host hold before any of those build/runtime actions.
- Replace chromium-build’s `/Volumes/dev` path policy with a repository-local workroot under `chromium-build/.work/`. Keep Shadowdriver scratch and generated state under `shadowdriver/.work/`. Resolve the read-only Shadowdriver checkout from the sibling repository layout used by this campaign. Do not create a symlink or mount to preserve the old path.
- No commits or pushes are authorized. Do not run formatters, linters, pre-commit hooks, CI, or unrelated repository-wide audits. Do not change the pinned Rust nightly. Add no dependencies.
- The initial lane width and ceiling are both one. Keep one active Shadowdriver candidate and one browser/build acceptance slot. A single Chromium build tree is the memory ceiling; measure peak memory at the first permitted build before considering any concurrency increase. There is no measured host memory budget yet.
- Keep all campaign worktrees and scratch under `.work/` in the repository that owns them. The Shadowdriver repository already excludes `.work/` through `.git/info/exclude`. Do not use system temporary paths or an inherited `$TMPDIR`; set `TMPDIR` explicitly to the owning repository’s `.work/tmp`.
- Before writing in either repository, ensure its `.work/` is ignored through `.git/info/exclude` and create `.work/tmp`. Set `TMPDIR` to that repository’s `.work/tmp` for commands that use temporary files. Keep chromium-build generated state inside its own `.work/` workroot.
- Keep upstream source inputs stable during a validation wave. After each completed wave, and after five attempted items if none completes, review substantive progress, blockers, and the next delivery in this file. Stop adding provisional work if review or acceptance queues grow.
- A failing item gets two focused attempts. Then establish root cause, record the failing evidence and retry condition here, and park it. Do not relabel inherited failures or weaken acceptance. A change that helps unchanged callers is valid; test both it and a genuine regression.
- Fix parity and completeness before optimization. Performance numbers are usable only when perf-gate-ready returns 0 immediately before measurement and -1 immediately after. Discard a measurement that overlaps host load. If the host stays busy, record “perf gate deferred: host busy”; that is not a pass and does not support a performance claim or release.
- The executor may revise methods within these bounds. It may not change the owner’s order, native-mode intent, proof floor, repository-local `.work/` policy, or quiet-host hold. The plan does not grant missing authority.

## Decisions

### Owner-decided — 2026-10-22

- Add an explicit BrowserNative policy selected by the native macOS Chromium caller. Preserve current behavior for other callers by default.
- Fix Shadowdriver first, then update/rebase chromium-build, then continue the campaign.
- Keep all generated work under `.work/` in the repository that owns it; do not require `/Volumes/dev`.
- Do not build Chromium while the host needs to stay quiet.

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
- The macOS arm64 lock is Chromium 153.0.8010.52 with matching ungoogled release 153.0.8010.52-1; the locked macOS reference is 152.0.7977.82. Recheck all values at execution.
- On 2026-10-22, the latest published ungoogled source release observed was 155.0.8059.84-1; its release page identifies Linux artifacts. Google Chrome stable was 156.0.8078.47/.48. These are distinct versions and do not imply that ungoogled’s latest source is the current Chrome security baseline or an available macOS binary. The supported refresh is update-lock --latest, which must be rerun at execution time. See [Google Chrome stable release](https://chromereleases.googleblog.com/2026/10/stable-channel-update-for-desktop_02018666648.html) and [ungoogled Chromium 155 release](https://github.com/ungoogled-software/ungoogled-chromium/releases/tag/155.0.8059.84-1).
- The macOS profile builds a non-component arm64 desktop app with extensions/PDF, one locale, and no ThinLTO or PGO. It sets safe_browsing_mode=0, so do not claim that the build retains every stock Chrome protection. Its current linker restriction is documented in the chromium-build AGENTS.md; do not flip those switches without exact-toolchain evidence.
- The current harness checks 32 distinct pages, but does not prove full GUI behavior, separate MV2/MV3 operation, actual uBlock request blocking, semantic screenshot fidelity, or relocation. The macOS acceptance harness is under chromium-build/scripts/shadowdriver_acceptance.rs; its generated manifest hard-codes the Shadowdriver checkout path.
- The macOS backend currently rejects this checkout because its repository and workroot guards, disk check, app validation, and reference paths assume `/Volumes/dev`. The planned path-policy change must confine generated state to `chromium-build/.work/` and resolve the sibling Shadowdriver source path. The current checkout also has no sibling `helium` directory, while full `doctor` requires both reference trees; determine whether that full preflight is needed and report the missing Helium reference separately. No browser build or macOS acceptance has been run.

### Measurements and inherited failures

- No build time, startup time, throughput, CPU, energy, peak-memory, or bundle-size baseline was measured. The host is being kept quiet and no browser was launched. Do not cite the historical [CDP performance report](docs/cdp-performance.md) as a comparable baseline; it covers a different revision and Chromium 150.
- No tests were run in this planning task. Existing tests that assert emulation are known requirements, not known failures. Establish current test reds and the non-browser edit loop after a campaign launch; record exact commands/results here before changing behavior.
- The strongest currently available evidence is source inspection, the locked-input state, the matching origin commit, the backend’s path guard, and the user’s explicit quiet-host instruction. Runtime identity and performance claims remain unverified.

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

**Focused proof after a launch, before any browser launch is allowed:**

    cargo test -p shadowdriver identity_mode
    make js-build
    ./.work/pnpm/bin/pnpm --dir js run typecheck
    make ts-deps
    ./.work/pnpm/bin/pnpm --dir ts run typecheck

Browser-backed proof is deferred by the quiet-host hold. Add it to the existing browser harness and run the named Rust and TypeScript tests after the owner lifts the hold. Do not treat the focused non-browser checks as runtime acceptance.

Point Shadowdriver browser tests at the staged app executable through SHADOWDRIVER_CHROMIUM_BINARY so the proof uses the exact candidate.

    cargo test -p shadowdriver --test browser_scripts browser_native_identity -- --ignored --exact
    pnpm --dir ts run test:browser

**Exit:** focused tests prove default Emulated behavior and policy hashing; browser tests prove the identity assertions above on the same candidate browser before this item is accepted.

### P2 — Rebase and refresh chromium-build

This phase may start after S1.1’s Shadowdriver source changes and focused non-browser checks are complete. Browser-backed Shadowdriver acceptance remains deferred until the quiet-host hold is lifted; it does not block the requested branch and lock refresh.

**S2.1 — Refresh the chromium-build branch.** Verify both worktrees are clean and preserve all user changes. Fetch chromium-build origin. Rebase local macOS work on current origin/master only if origin advanced; the surveyed branch was already equal. Do not fetch or prepare Chromium source.

**S2.2 — Move the macOS backend to repository-local work state.** On the refreshed branch, update the macOS backend, its focused path tests, and active setup instructions together. Accept the repository at its checkout path and keep its workroot within `repo_root/.work/`, defaulting to `repo_root/.work/macos-arm64`. Replace the global path-prefix assumptions in repository/workroot validation, compiler-cache executable checks, doctor disk reporting, and supplied-app validation with checks rooted in this repository’s `.work/`. Keep `/tmp` forbidden and preserve the existing ownership checks. Test acceptance of the default repository-local root and rejection of `/tmp`, the repository root, paths outside `.work/`, and symlink escapes. Resolve the Shadowdriver dependency and read-only reference checkouts relative to the sibling repository layout; keep missing optional references visible, and do not weaken any required-reference check. Generate the acceptance harness manifest with the resolved sibling Shadowdriver path instead of a fixed absolute path. Update the active macOS instructions to use the default repository-local workroot. Keep Linux paths and behavior unchanged. Adapt the backend path tests to create scratch beneath chromium-build’s `.work/tmp` rather than `/Volumes/dev` or the system temporary directory.

The current sibling Shadowdriver checkout is `../shadowdriver`; no sibling `helium` checkout was present during preflight. If the full doctor still requires Helium, record that as a separate reference-checkout prerequisite rather than restoring a global path requirement.

**S2.3 — Update the source lock.** Run the supported macOS arm64 `update-lock --latest` command, review the exact lock diff, and confirm source version, immutable source commit, version-matched ungoogled inputs, hashes, and macOS patch selection. Keep the Linux inputs and patch inventory unchanged. Record the observed Chrome stable version separately from the ungoogled lock version.

    TMPDIR="$(pwd -P)/.work/tmp" ./chromium-build --platform macos --arch arm64 --profile macos-release update-lock --latest

Do not fetch or prepare the multi-gigabyte Chromium source while the quiet-host hold applies. Do not build yet.

**Exit:** local branch is current with origin/master; macOS backend writes stay under `chromium-build/.work/`; focused path tests pass; the lock exactly identifies latest supported version-matched inputs at execution time; only intended macOS lock data changed; no source archive was downloaded.

### P3 — Same-version parity and minimal native changes

**S3.1 — Establish the exact-input reference and patch only proven gaps.** After the owner lifts the hold, build the unmodified locked base and run the Shadowdriver harness in BrowserNative. Capture browser identity from requests and JavaScript across all required contexts. Compare the base and candidate on identical source, GN args, toolchain, host, and fixture. Audit donor patches only where they map to a reproduced mismatch. Do not carry Clark, Clearcote, or other donor changes by default. These builds and the later five-sample measurement wave are expensive; report the expected run cost before starting them.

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

**S5.2 — Package and close.** Package only after staged acceptance. Keep the normal desktop app and existing signing/bundle audit. Do not install or distribute it. At close, run the narrow changed-area checks, the codegen check only if protocol bindings changed, and the repository consumer suite once because the public policy spans Rust, TypeScript, Grab, and IG. Run browser-backed suites only after the owner lifts the quiet-host hold.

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

The planning request authorizes editing this supplied plan only. It authorizes no code changes, tests, builds, fetches, branch changes, lock changes, or browser launches in this turn.

After an explicit campaign launch, source changes and named non-browser checks are in scope. Refreshing chromium-build origin and its lock is in scope after S1.1. Chromium source fetch/prepare, compilation, browser launch/acceptance, and packaging stay prohibited until the owner explicitly lifts the quiet-host hold. All generated state belongs under `.work/` in its owning repository. Commits, pushes, installation, and distribution remain unauthorized.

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
- 2026-10-22 — Owner placed a quiet-host hold on Chromium builds. No build or browser runtime evidence was gathered.
- 2026-10-22 — Survey found chromium-build origin/master equal to local master; no rebase was needed at survey time. The macOS lock was 153.0.8010.52. The supported latest-lock update must be reevaluated when the campaign reaches P2.
- Current accepted campaign revision: none. Current provisional work: none. Current blocker: quiet-host hold prevents Chromium build and browser proof; the path policy adaptation is planned work rather than an external prerequisite.

## For the owner afterwards

Review the public Rust source-compatibility note and the BrowserNative precedence rule before launching the executor. No commits or cherry-picks exist at planning time.

Suggested launch request, once the owner wants implementation to begin:

    Execute plan.md. Start with the Shadowdriver-only BrowserNative pilot. Then refresh chromium-build and its source lock with all generated state under each repository's .work/. Keep Chromium source fetch/prepare, builds, and browser launches on hold until I explicitly lift the quiet-host hold.

