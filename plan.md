# Native macOS Chromium: Complete Campaign

## Status

**Goal:** A current, unbranded arm64 `Chromium.app` built from the locked source with the bundled Chromium clang. It passes Shadowdriver product acceptance and native-automation signal acceptance. It ships through a release gate bound to the exact source commit, toolchain, and acceptance evidence, with an independently verified extracted archive. macOS only.

**Accepted before this plan:** Shadowdriver `8a0ff28` (BrowserNative identity mode in Rust and TypeScript). The later native-stealth work is committed but unaccepted.

**This host cannot reuse earlier evidence.** The previous `.work` trees, the `51e713b5` candidate, its package, and the headed control observations are gone. No candidate exists. The host has no LLVM and no `deno`, and has Xcode 27.0 (27A266a); the earlier candidate used 27.1.

**Slices (all accepted 2026-10-26):** S0.1 (branches, baselines: `U` 41, lib 152+3 ignored); G1 (bundled clang only, vanilla node; `U` 44); G2 (sandbox-exec sealed/loopback profiles, NETWORK_MODE; `U` 48); G3 (build identity + stale-receipt rejection; `U` 56); G4 (package requires accepted record, experimental label; `U` 60); G5 (audit: MH_PIE on executables, uniform min OS, admissible load commands, valid signatures; entitlement preservation; `U` 65); G6 (release-manifest.json, SHA256SUMS, verify-release with extraction re-check; `U` 68); G7 (exact-SHA workflow, pinned actions, split build/publish, no host installs, experimental archive; `U` 73 + test_workflow); B1 (fetch 3 locked inputs verified; prepare 110 ungoogled + 3 native patches zero fuzz/offsets; configure 35313 GN targets, LLVM 24.0.0); B2 (`chrome`, 56641 actions, receipt carries identity `9a94e077…`); B3 (signed/audited candidate `4d425f37…`: 16 Mach-Os, uniform min OS (true floor 13.0.0), PIE on executables, admissible commands, valid post-sign signature, no helper entitlements); A1 (fresh headed+headless test-staged: uBlock ready, Metal, identity incl. service worker, waves 32+64, mv2/mv3, headed app, eight-mode stealth with compatibility_required; promoted `headed-and-headless`); A2 (red/green per patch from the A1 stealth report; README rows name the test+modes); A3 (chromium_tabs identity, full TS suite 12 passed/1 skipped/1 inherited-failure, persistence 3 passed, `make test` EXIT 0 rust/py/node, no protocol changes); A4 (ditto-relocated copy passes both stages); R1 (package 251MB archive + agreeing SHA256SUMS/manifest; verify-release passes on extracted copy incl. stealth); R2 (mutated archive/manifest copies fail verify with digest-mismatch; originals restored, backup deleted); H1 (docs/macos.md release-vs-official: allocator/V8-sandbox/partition identical by default; 14 deltas marked intentional); H2 (second candidate from same lock; 60/60 files, 44 identical, 16 Mach-O diffs = per-link UUIDs + work-root paths; no reproducibility claimed); C1 (reviewed, G1 leftovers deleted, Status rewritten, tree clean).

**Decisions made in flight (all recorded above or in docs):** bundled-only clang, vanilla node, sandbox-exec profiles with loopback bind+listen, no_sandbox opt-in (default sandboxed), pre-warmed acceptance profile, unwrapped stealth harness (ps/spawn forbidden under sandbox-exec; loopback-only by construction), `--pm-on-fail=ignore` + 600s vitest timeout, `--use-mock-keychain` in stealth spawns, release-gate hardening (min-OS field, entitlement read failures, empty source commit, package-time re-audit, verify payload/lock/overlay recompute, sealed-phase wrapper assertions).

**Root causes fixed (representative):** B3 load-command constants + MH_EXECUTE gating + unsigned pre-sign audit (`351b5cb`, `edf4c88`, `0572d7b`); loopback bind (`433b473`) and listen (`790848b`) rules; nested-sandbox impossibility → no_sandbox opt-in (`a5fdbc6`, `2a2ec1d`); uBO fresh-install self-restart orphaning unpacked extensions → profile pre-warm (`97a9120`); stealth PATH/pnpm-switch/timeout/sandbox-ps/keychain chain (`2310f73`, `027693a`, `d76c872`, `871487e`, `8c2f9b`, `d4f8652`); R1 manifest/wrapper wiring (`83e5e60`); review gaps (`88d3c04`).

**Open observations settled:** zero `outerWidth`/`outerHeight` never reproduced (real geometry in every run); no headed CDP disconnect in five retained-log headed runs. **Known flakes (transport):** ~1 fresh-browser first-navigation failure per several full runs (`ERR_EMPTY_RESPONSE`/`SOCKET_NOT_CONNECTED`/`CONNECTION_RESET`, fixture never sees the connection, browser stays alive); worker-fetch variants present the same way. Never reproduced in 50+ isolated probe navigations; every same-run retry or rerun passes. No product defect found; no test was weakened to pass.

**Follow-ups (out of scope, owner to prioritize):** (1) `browser.runtime.reload()` orphans `--load-extension` unpacked extensions in this build — if upstream confirms on the locked base, a `004` overlay patch is justified (needs a base-build regression first). (2) `ts/tests/browser/pool_recovery_test.ts` "reattaches through a saved profile" fails identically with and without campaign changes (pre-existing on this branch: `validateManagedLaunch` rejects the test's non-owned pid, so reattach can never proceed) — recorded as inherited alongside the 13 IG failures. (3) macOS `ps` cannot exec under `sandbox-exec` (Seatbelt base behavior, verified under bare `(allow default)`), which is why the TS stealth harness runs unwrapped.

**Needs environment (unchanged):** push the branch and run the workflow to confirm the published commit equals the checked-out HEAD; Apple Developer ID signing/notarization not done or required; reproducibility beyond H2's comparison not claimed.

**Campaign complete. No further slices. `U` and `cargo test -p shadowdriver --lib` pass; both working trees contain only their campaign commits plus this plan.**

## Charter

- Decide and keep going. Record a decision in the doc only when a later slice depends on it.
- Pushing, host installs (`brew`, `/Applications`, keychains, Xcode), `/tmp`, and writes outside the two repositories are forbidden. A step that needs one is parked on **Needs environment**.
- Local Conventional Commits are authorized on branch `campaign/macos-complete` in each repository: `type(scope): subject`, item ID in the body, one commit per accepted slice. Commit only paths the slice changed.
- Scratch and state live under the owning repository's `.work/` (excluded via `.git/info/exclude`). Set `TMPDIR` to that repository's `.work/tmp` for every command.
- No formatters, linters, or hooks. Do not edit the pinned Rust nightly.
- No new dependencies in either repository. TypeScript acceptance uses the existing vanilla Node via pnpm/vitest; no locked toolchain beyond the Chromium input lock.
- One Chromium build at a time, `nice -n 10`, at most 8 jobs. Preserve the build tree on failure.
- Fix parity before anything else. Performance measurement is out of scope (see Decisions); do not run perf work.
- A failing item gets two focused attempts. Then find the root cause, record the cause and a retry condition under Status, and park it on its branch. A shared blocker (toolchain, disk, display) has one owner: the earliest slice that needs it.
- Fix anything plainly broken met on the way, in its own commit, if it takes under 30 minutes and touches the macOS path; otherwise record it under Baseline.
- Write no code comments. Update tests and docs in the same commit as a contract change.
- Never use `/Applications/Chromium.app`. Browser-backed Shadowdriver runs set `SHADOWDRIVER_CHROMIUM_BINARY` to the staged candidate executable.
- After each accepted slice, update Status and check the next slice's prerequisites before continuing.

## Decisions

### Owner-decided

- 2026-10-22: BrowserNative is an explicit mode selected by the native macOS caller. Emulated remains the default for every other caller.
- 2026-10-22: Each repository keeps generated work under its own `.work/`. `/Volumes/dev` is not required.
- 2026-10-26: Linux is out of scope on this host. Performance and size measurements are out of scope for now; the existing numbers stay recorded under Reference.
- 2026-10-26: The only compiler is the clang bundled with the locked Chromium source, as upstream requires. No Homebrew or Xcode clang, no version floor, no fallback. If the bundled clang cannot build, park the build and list the exact failure under **Needs environment**.
- 2026-10-26: Local commits on `campaign/macos-complete`, no push.
- 2026-10-26: Headed Chromium windows are allowed during unattended acceptance runs.
- 2026-10-26: The two-build reproducibility check runs last and only if at least 150 GB is free; otherwise it is parked.
- 2026-10-26: The full macOS release gate is in scope, including the workflow file. This is read from "complete for macOS". Do not trigger or push anything remote.
- 2026-10-26: Upstream Shadowdriver needs no `deno`; TypeScript acceptance uses vanilla Node via pnpm/vitest. Drop the locked `deno` input and resolve `node`/`pnpm` from the host. The native-stealth harness invokes `pnpm --pm-on-fail=ignore --dir ts run test:browser --testTimeout=600000 tests/browser/native_stealth_test.ts` (no `--` separator: vitest v5 ignores post-`--` filters and runs the whole directory; the timeout covers seven browser launches; `pm-on-fail=ignore` keeps the host pnpm offline instead of downloading the pinned release).

### Prescribed

- **Binding contracts already implemented; do not weaken.** BrowserNative sends no UA, platform, locale, or timezone override and installs no stealth script on any target, and takes precedence over legacy stealth settings. Provenance hashes the mode. Passive automation publishes no library capture globals and replaces no page prototypes, and rejects unavailable instrumentation-dependent capture or readiness. Managed persistent reuse verifies the live executable and launch arguments; external launch policy stays unverified. The Chromium overlay is opt-in, macOS-only, and exact-apply; disabled behavior is unchanged.
- **Network denial uses `/usr/bin/sandbox-exec`.** Proven on this host (macOS 27.0.1): `(version 1)(allow default)(deny network*)` blocks DNS and loopback for the process and its children. Adding `(allow network* (remote ip "localhost:*"))(allow network* (remote unix-socket))` allows a local fixture and still blocks external hosts. Sealed phases (`prepare`, `configure`, `build`, `stage-runtime`, `package`) use the first profile; `test-staged` uses the loopback profile. `NETWORK_MODE` is derived from the wrapper actually applied. If the wrapper cannot start, the phase fails.
- **Superseded 2026-10-26 (vanilla node per owner):** ~~`deno` is a locked test input.~~ Upstream Shadowdriver uses vanilla Node via pnpm/vitest; there is no locked `deno` input and the harness resolves `node`/`pnpm` from the host.
- **One build identity.** A digest of the lock, overlay and profile-compatibility digest, bundled clang revision and binary hash, Xcode and SDK and linker identity, Rust toolchain, and effective GN args. Every phase receipt records it and every later phase rejects a mismatch. `bundle_fingerprint` stays the payload digest.
- **`package` requires an accepted record** whose fingerprint and build identity match the staged candidate. A build that skips acceptance (`MACOS_SKIP_ACCEPTANCE=1`) produces only an archive named `…-experimental.zip` whose report says `acceptance: skipped`; it can never carry the production name.
- **Signing never silently drops entitlements.** Capture the entitlements of every built Mach-O before re-signing and require the same set afterward. Add no hardened-runtime flag, entitlement, or library-validation change unless native execution (renderer sandbox, GPU process, V8 JIT) passes with it.
- **No notarization requirement.** Report signing status accurately: ad hoc, not notarized.
- **Safe Browsing stays off** (`safe_browsing_mode=0`); do not restore Google services or telemetry for a checklist.
- Use a loopback valid-certificate fixture where available; never disable certificate verification or allow mixed content to pass a fixture.
- Keep one normal desktop `Chromium.app` for headed and unified-headless use. No `headless_shell`; no removal of PDF, extensions, media, or modern graphics.
- Keep `use_lld=false`, `use_thin_lto=false`, and `chrome_pgo_phase=0` while the Xcode TAPI limit stands (`config/profiles/macos-release.gn`).
- Add no Chromium patch unless a regression fails on the locked base first; record source, license, test, and removal condition in `config/patches/macos-native/README.md`.

### Delegated, with bounds

- Fixture and test placement: reuse existing helpers and files; add no framework.
- Mach-O test fixtures: synthesize minimal headers or tiny binaries; check in nothing over 100 KB.
- Archive naming and manifest field names, provided the manifest records everything listed in G6.
- The admissible load-command set: derive it from the built bundle, then list it in the test so growth is deliberate.

## Baseline

- chromium-build `bf542ca` on `master`, clean. Shadowdriver `9bd663e` on `master`, clean.
- Loop timings: chromium-build `PYTHONPATH=scripts:tests python3 -m unittest tests.test_macos_backend tests.test_fetch_inputs tests.test_browser_test_support` is 41 tests in 2.6 s and passes. `cargo test -p shadowdriver --lib` is 152 passed, 3 ignored, in 11 s. Both run with `TMPDIR` under `.work/tmp`.
- `smoke-preflight` currently fails: "LLVM/Clang 23.1.0 or newer is required; inspected no usable LLVM found". G1 replaces this check.
- Host: macOS 27.0.1, Xcode 27.0 (27A266a), Metal 32023.921, 197 GiB free, rustup present, vanilla Node v26.12.1 with pnpm 11.22.0 via host PATH, no Homebrew LLVM.
- Inherited failures: 13 IG tests fail on pre-campaign HEAD (11 post/download cases use fake tabs without `_documentReady` or `activate`; 2 CLI cases run preflight without Deno run permission). Do not count them as regressions.
- Inherited failure (2026-10-26): `ts/tests/browser/pool_recovery_test.ts` "Pool reattaches through a saved profile after a non-owned control socket fails" fails identically with and without the campaign's TS changes (verified via stash): `Browser.connect` runs `validateManagedLaunch` on the saved non-owned pid and throws before any reattach can happen, so the test cannot pass as written on this branch. TS pool internals are out of campaign scope; do not count it as a regression.
- Open observations the final candidate must settle: zero `outerWidth`/`outerHeight` during first-script reload in one earlier base run, not repeated and not explained; one earlier headed run disconnected CDP without a retained browser log.
- A service-worker startup hang on `Runtime.enable` is fixed in both drivers with focused Rust and TypeScript regressions; keep them green.
- Verified gaps in chromium-build `bf542ca` (all macOS):
  - `.github/workflows/macos-26-smoke.yml` clones `--branch "$GITHUB_REF_NAME"` and publishes with `--target "$GITHUB_SHA"` and no equality check; uses `@v4` tags; the job holds `contents: write`; sets `MACOS_SKIP_ACCEPTANCE=1`; runs `brew install` and `brew upgrade` for LLVM and rustup.
  - `select_llvm` (`scripts/macos_backend.py:736`) accepts any LLVM at or above 23.1.0 from Xcode or Homebrew.
  - `isolated_environment` (`:458`) exports `NETWORK_MODE` and enforces nothing.
  - `audit_bundle` (`:3304`) checks symlinks, `otool -L`, and RPATHs only; no `MH_PIE`, deployment target, or load-command checks.
  - `sign_bundle` (`:3409`) runs `codesign --force --sign -` per object and records, but does not enforce, entitlements.
  - `bundle_fingerprint` (`:3460`) hashes the payload only; no toolchain or GN identity.
  - `package_bundle` (`:3573`) requires a complete candidate and audit, not an accepted record.

## Sequence

Commands run from `/Users/developer/d/chromium-build` unless stated. `U` means `PYTHONPATH=scripts:tests python3 -m unittest tests.test_macos_backend tests.test_fetch_inputs tests.test_browser_test_support tests.test_workflow`.

One writer at a time. No slice pair runs in parallel: every chromium-build slice shares `scripts/macos_backend.py`, and the Shadowdriver slices need the one candidate.

### P0 — Ground

**S0.1 — Branches and baseline.** Create `campaign/macos-complete` in both repositories from `master`. Confirm `.work/` is ignored in both. Run `U` without `tests.test_workflow`, and `cargo test -p shadowdriver --lib`; both must match Baseline. Owns: nothing.

### P1 — Toolchain, receipts, release gate (chromium-build; no Chromium build)

P1 owns `scripts/macos_backend.py`, `scripts/verify_macos_ci.py`, `config/macos.inputs.lock`, `docs/macos.md`, `tests/`, and `.github/workflows/macos-26-smoke.yml`. Acceptance for each slice is `U` passing, with a failing test written first for each defect.

**G1 — Bundled clang only; vanilla node.** Prerequisite: S0.1. `select_llvm` considers only `third_party/llvm-build/Release+Asserts` in the prepared source and drops the floor, Xcode, and Homebrew candidates, `brew_candidates`, and `lock.llvm.minimum`/`preferred`. `doctor` and `smoke-preflight` before fetch report "run fetch" and fail cleanly. TypeScript acceptance uses vanilla Node via pnpm/vitest; no locked `deno`. Tests: no bundled clang fails; a Homebrew or Xcode clang is ignored; the native-stealth harness invokes pnpm/vitest, not deno.

**G2 — Sealed network.** Prerequisite: G1. Implement the `sandbox-exec` wrapper and profiles from Decisions; route sealed phases and `test-staged` through it; derive `NETWORK_MODE` from it. Tests: a wrapped subprocess cannot reach a loopback server under the sealed profile, can under the loopback profile, and cannot reach a non-loopback address under either; a phase that records `network=none` without the wrapper fails.

**G3 — Build identity and stale receipts.** Prerequisite: G2. Implement the build identity digest. `configure`, `build`, `stage-runtime`, `test-staged`, and `package` check the predecessor's status and identity. Tests: a stale report, an altered lock, an altered overlay file, a wrong source version, a mismatched clang or Xcode identity, and an altered GN arg each reject; an unchanged identity preserves incremental state.

**G4 — Package gate and experimental label.** Prerequisite: G3. Implement the `package_bundle` requirement and experimental naming from Decisions; update `verify_package` in `scripts/verify_macos_ci.py`. Tests: no accepted record, a fingerprint mismatch, and an identity mismatch each fail; skipped acceptance yields only an experimental archive.

**G5 — Mach-O audit and entitlement preservation.** Prerequisite: G3. Extend `audit_bundle`: `MH_PIE` on every executable, a uniform minimum OS not above the GN deployment target, an admissible load-command set, no host-path dylibs or RPATHs, valid signatures. Extend `sign_bundle` to compare entitlements before and after re-signing. Tests use synthesized Mach-O headers and fail for each prohibited state; entitlement loss fails.

**G6 — Release manifest, assembly, extraction check.** Prerequisite: G4, G5. `package` writes `release-manifest.json` and `SHA256SUMS` through a temporary directory and one atomic move. The manifest records: source commit and clean-tree status; Chromium, ungoogled, and clang revisions; lock, overlay, and build-identity digests; host OS, architecture, Xcode, SDK, linker, and Rust identities; effective GN args digest; acceptance scope and result with the Shadowdriver revision and test-source digest; skipped or unverified capabilities (including fresh headed when a historical reference is used); signing status; archive and extracted-payload digests; compressed and unpacked size. Add `verify-release`: extract the exact ZIP into a new, differently named directory under `.work/macos-arm64/verify/`, then repeat `codesign --verify --deep --strict`, `audit_bundle`, the version check, and a `test-staged --app` smoke subset (CDP, PDF, one extension, local HTTPS) against it. Tests: a mutated archive, a missing manifest field, or a digest mismatch fails and leaves no partial release directory.

**G7 — Workflow.** Prerequisite: G4. Edit `.github/workflows/macos-26-smoke.yml`: check out the exact `GITHUB_SHA` and compare `git rev-parse HEAD` with it before compiling and again before publishing; pin every `uses:` to a 40-character commit SHA resolved with read-only `gh api`; separate build and publish jobs holding `contents: read` and `contents: write` respectively; drop the Homebrew LLVM and rustup installs (the toolchain comes from the lock); label the CI archive experimental. Add `tests/test_workflow.py` asserting those properties by parsing the YAML. The workflow cannot run here; see Needs environment.

### P2 — Build the candidate

Pre-reported cost: source fetch and preparation are tens of GB and about an hour on a good link; the `chrome` build is tens of thousands of Ninja actions, hours at 8 jobs and nice 10, with 80 GB or more free required by the workflow and 197 GB available. Run each command once, in order, resuming a failed build in place. Use `CHROMIUM_WORK_ROOT="$PWD/.work/macos-arm64"` and `TMPDIR="$PWD/.work/tmp"` throughout.

**B1 — Fetch, prepare, configure.** Prerequisite: G1–G3. Run `fetch`, `prepare`, `configure`, then `smoke-preflight`. Acceptance: phase reports complete; the overlay applies with zero fuzz and zero offsets; the bundled clang is selected and runs natively; GN generation lists the effective args. If the bundled clang cannot compile Chromium on this Xcode, park B2 and record the exact error under Needs environment.

**B2 — Build.** Prerequisite: B1. `nice -n 10 ./chromium-build --platform macos --arch arm64 --profile macos-release --jobs 8 --native-automation-compatibility build`. Acceptance: the `chrome` target completes and the build receipt carries the build identity. If a link-time symbol is missing because an ungoogled patch removed a source (as `managed_profile_creation_controller.cc` was before), fix it in source preparation with a failing test first.

**B3 — Stage.** Prerequisite: B2, G5. `stage-runtime`. Acceptance: signed and audited candidate under `.work`; entitlements preserved; `MH_PIE` and deployment checks pass on the real bundle. Record any helper whose entitlements the audit flags and whether re-signing changed them.

### P3 — Acceptance

**A1 — Native product and signal acceptance, headed and headless.** Prerequisite: B3, G2. Run `test-staged` with the compatibility switch and no `--headed-reference` (fresh headed control). Acceptance: both stages pass and the candidate is promoted with scope `headed-and-headless`. The signal stage covers first-inline-script values across network frames, opaque frames, workers (dedicated, shared, service), reload, new targets, and restart; keeps the disabled-overlay behavior; and its report contains all eight named controls. The geometry assertions hold. Settle the two open observations: record each as reproduced with cause, or not reproduced across three runs.

**A2 — Overlay regression evidence.** Prerequisite: A1. For each of `001`–`003` in `config/patches/macos-native`, show the red result on the base controls and the green result with the overlay, using the existing differential controls (do not build a second base tree). Acceptance: each README row in `config/patches/macos-native/README.md` names its test.

**A3 — Shadowdriver consumer checks.** Prerequisite: A1. From `/Users/developer/d/shadowdriver`, with `SHADOWDRIVER_CHROMIUM_BINARY` set to the candidate executable: `cargo test -p shadowdriver --test chromium_tabs browser_native_identity -- --ignored --exact --nocapture`, `pnpm --dir ts run test:browser`, `cargo test -p shadowdriver --test chromium_persistence -- --ignored`, then `make test` once. Acceptance: all pass except the 13 inherited IG failures, unchanged. Run `cargo run -p shadowdriver-cdp-codegen -- check` only if protocol bindings changed.

**A4 — Relocation.** Prerequisite: A1. `ditto` the accepted app into `.work/macos-arm64/tmp/relocated/Chromium.app` and run `test-staged --app` on it. Acceptance: same fingerprint and both stages pass.

### P4 — Release product

**R1 — Package and verify.** Prerequisite: A1, A4, G6. `package`, then `verify-release`. Acceptance: archive, `SHA256SUMS`, and `release-manifest.json` agree; the extracted copy passes signature, audit, version, and smoke checks; the manifest lists fresh headed as verified. The package is not installed or distributed.

**R2 — Tamper check on the real archive.** Prerequisite: R1. Alter one byte of a copy of the archive and of a copy of the manifest and confirm `verify-release` fails for each with a specific message. Delete the copies.

### P5 — Hardening and close

**H1 — Configuration comparison.** Prerequisite: R1. Compare the effective macOS GN args with Chromium's official release configuration, read-only. Record each security-relevant difference (allocator mitigations, V8 sandbox, pointer compression, partition allocation, diagnostics) in `docs/macos.md`, marked intentional or not. Change no default.

**H2 — Reproducibility (disk-gated).** Prerequisite: R2 and at least 150 GB free. Build a second candidate in `.work/macos-arm64-repro` from the same lock and compare payload files. Record byte differences and classify nondeterminism by file; claim no reproducibility guarantee. Otherwise park with the command.

**C1 — Close.** Prerequisite: all of the above accepted or parked. Delete the dead code G1 left (Homebrew candidate code, old LLVM constants, unused CI env). Run the `review` skill over the combined diffs of both repositories and fix its P1 and P2 findings. Rewrite Status, then stop. Acceptance: `U` and `cargo test -p shadowdriver --lib` pass; no uncommitted campaign changes remain.

## Acceptance

| Deliverable | Command or evidence | Pass condition |
|---|---|---|
| D1 BrowserNative contract | A3 commands; Rust and TS unit suites | Emulated stays default; native sends no identity override or stealth script on any target; the mode changes the policy hash |
| D2 Toolchain and sealed phases | `U`; B1 | Bundled clang only; a wrapped phase cannot reach the network; vanilla Node harness uses pnpm/vitest with no locked input |
| D3 Build identity | `U`; B2 | Stale or altered inputs are rejected; unchanged identity preserves incremental state |
| D4 Candidate product | A1 | Product and signal stages pass headed and headless; eight controls present; geometry assertions hold; disabled behavior retained |
| D5 Hardened bundle | B3 | `MH_PIE`, deployment target, load commands, signatures, entitlements all checked on the real bundle |
| D6 Release gate | G4, G6, G7 tests; R1; R2 | Package needs an accepted record; extracted archive passes; tampering fails; workflow has the SHA check and pinned actions |
| D7 Overlay evidence | A2 | Every overlay patch has a red-before and green-after test |
| D8 Consumers | A3; A4 | Rust, TypeScript, Grab, and IG results match Baseline apart from the 13 inherited failures; relocation passes |
| D9 Configuration record | H1 | Differences recorded; no default changed |

## Needs environment

- Run the workflow: push `campaign/macos-complete`, then `gh workflow run macos-26-smoke.yml --ref campaign/macos-complete`, and confirm the published commit equals the checked-out HEAD. Pushing is forbidden here.
- If the bundled clang cannot build on Xcode 27.0, the owner decides whether to change the compiler policy or the Xcode.
- Headed runs and the native-screen overlay need a logged-in GUI session with a display, which the executor cannot create.
- H2 below 150 GB free: run `build` with `CHROMIUM_WORK_ROOT` set to a second root, then compare payloads.
- Apple Developer ID signing and notarization: not required; recorded as not done.

## Execution boundary and non-goals

**Authorized:** reads; edits in both repositories on `campaign/macos-complete`; local commits; fetching locked inputs and the Chromium source; one Chromium build at a time; headed and headless runs of the staged candidate; `sandbox-exec`; read-only `gh api`.

**Forbidden:** push, release creation, workflow dispatch, installing or modifying host software, `/Applications`, keychains, distributing the app, generated state outside `.work/`, repository-wide audits.

**Contract changes for the owner:** `NETWORK_MODE` reports an enforced mode; `package` refuses a candidate without an accepted record; the CI archive is named experimental; TypeScript acceptance uses vanilla Node via pnpm/vitest with no locked input; the compiler is the bundled clang only and `lock.llvm` loses its minimum and preferred fields. The public Rust option and provenance fields added for BrowserNative break downstream exhaustive struct literals; the API notes and examples document this.

**Non-goals:** Linux backend or patches; synthetic personas, fake GPU, font, or plugin data, third-party bot-score gates, fingerprint frameworks, TLS impersonation; migrating other callers off Emulated; `headless_shell`, a second launcher, a browser manager, or a new test framework; ThinLTO, PGO, linker, scheduling, or stripping changes; performance and size budgets (deferred); and, deferred until a Linux host is in use, the external audit's Linux ELF auditor, sandbox audit, source refresh, and Gate D/F repairs.

## Reference

- chromium-build code: `scripts/macos_backend.py` (`select_llvm` :736, `isolated_environment` :458, `configure_source` :2918, `audit_bundle` :3304, `sign_bundle` :3409, `bundle_fingerprint` :3460, `package_bundle` :3573, `run_native_stealth_harness` :3782, `test_staged` :3842); `scripts/verify_macos_ci.py` (`verify_package` :167); `config/macos.inputs.lock`; `config/profiles/macos-release.gn`; `config/patches/macos-native/`; `docs/macos.md`.
- Shadowdriver code: `tests/chromium_acceptance.rs`, `tests/chromium_stress.rs`, `ts/tests/browser/native_stealth_test.ts`, `src/chromium.rs`, `src/provenance.rs`, `ts/src/browser.ts`, `ts/src/pool.ts`, `docs/testing.md`, `docs/typescript.md`.
- The external audit graded chromium-build B+ (build engineering) and C− (release assurance); its macOS findings are the verified gaps under Baseline.
- Earlier same-executable measurements (Emulated vs BrowserNative, five alternating pairs per count, candidate `51e713b5`, medians; capture ms, pages/s, max RSS MiB): 1 page 1445 vs 1454, 0.69 vs 0.69, 445 vs 381; 8 pages 3247 vs 3360, 2.46 vs 2.38, 442 vs 440; 32 pages 14288 vs 13098, 2.24 vs 2.44, 454 vs 457; 64 pages 40082 vs 34160, 1.60 vs 1.87, 475 vs 466. Ranges overlap, so no speedup is claimed. The package was 251,083,965 bytes and the staged app 803,288 KiB. They describe a candidate that no longer exists here and do not transfer to the rebuilt one.
- The historical [CDP performance report](docs/cdp-performance.md) is context only.
