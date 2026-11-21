Prefix: SHD
Next: 51

### SHD-47 · P1 · ig fingerprint's checker assumes a Mac and misreads navigator.webdriver

- **Area:** IG / Diagnostics
- **Where:** ig/src/instagram/cli/fingerprint.py:32-113; ig/src/instagram/js/fingerprint.js (collector, keep)
- **Problem:** The checker expects `navigator.platform === "MacIntel"`, a 1920x1080 viewport and screen, devicePixelRatio 1, `en-US` languages and a PDF plugin on every backend, including bctl's Linux Hydrogen. It warns whenever `navigator.webdriver` is non-null, but WebDriver defines `false` as the normal value. On the default bctl backend its warnings indict the checker, not the browser.
- **Recommendation:** Derive expectations from the backend and browser under test: bctl Hydrogen (Linux, with its actual architecture and renderer) or native host Chromium. Warn on `webdriver === true` or a non-native descriptor, not on `false`. Report each surface as expected, unsupported, intentionally altered, unexpectedly inconsistent or not measured. Keep the collector. Gate P0.2 of bctl's account readiness campaign (bctl docs/CAMPAIGN-ACCOUNT-READINESS.md).
- **Fix with:** reference-parity
- **Effort:** S

### SHD-48 · P1 · Measure and minimize what the IG controller changes in browser observables

- **Area:** IG / Browser identity
- **Where:** ig/src/instagram/browser.py:370,407 (`connect_browser(..., stealth=True)`); ts/browser/src/crawler/stealth.ts; src/chromium.rs:415,1126 (identity mode Emulated and stealth); src/lib.rs:53
- **Problem:** The Python IG path attaches with stealth enabled. The crawler stealth script overrides webdriver, notification permission, visibility and screen/window geometry (fixed 1920x1080), and the Emulated identity mode may override UA, platform, locale and timezone. A browser that is coherent on its own can become incoherent when only part of its observable state is changed. No measurement separates the appliance's own differences from the ones the controller introduces.
- **Recommendation:** On one bctl Hydrogen session, collect `fingerprint.js` output bare, after the IG controller attaches, after a new tab and navigation, and after a reconnect, then diff property values, descriptors, headers and worker values. Remove each override that native behavior already satisfies. Keep only those that fix a measured inconsistency, and record why. Gate P0.3.
- **Fix with:** reference-parity
- **Effort:** M

### SHD-49 · P1 · Account warnings must park the whole IG job across restarts

- **Area:** IG / Safety
- **Where:** ig/src/instagram/browser.py (response observation, HTTP 429); ig/src/instagram/errors.py; job and worker orchestration in ig
- **Problem:** IG observes HTTP 429, but nothing proves that a rate limit, login redirect, session invalidation, security checkpoint, automated-behavior warning or unrecognized page stops every worker and queued item, records the reason, and stays stopped across a daemon or supervisor restart. There are no explicit operation, duration or concurrency limits, and nothing keeps cookies or authorization headers out of logs.
- **Recommendation:** Add controlled fixtures for each warning shape. On any of them, park the job with its reason and the last completed item, stop queued work, and refuse to resume until a deliberate resume. Add bounded-operation limits, one controller per profile, takeover that stops automation first, and log redaction. Gates P0.6 and P1.8.
- **Fix with:** error-model
- **Effort:** M

### SHD-50 · P3 · The Chromium Pool stealth script fakes MacIntel, plugins and canvas noise

- **Area:** Browser identity
- **Where:** ts/browser/src/chromium/stealth.ts
- **Problem:** The Pool stealth script hardcodes `MacIntel`, synthesizes plugins, and randomly modifies small canvases before `toDataURL()`/`toBlob()`, writing the changed pixels back. It contradicts the honest-persona ruling, and canvas noise is itself detectable through expected pixel values and API consistency. It is not on the current Python IG path.
- **Recommendation:** Inventory its consumers. Remove the fabricated platform, plugins and canvas noise, or confine them to an explicitly named non-default mode with a recorded reason. Measure with SHD-48's diff.
- **Fix with:** delete
- **Effort:** S

### SHD-41 · P3 · compare one ig read operation with agent-browser saved flows

- **Area:** Architecture
- **Where:** ig/src/instagram/browser_types.py; ig/src/instagram/js/profile_posts_query.js; ig/src/instagram/profile_timeline.py; docs/architecture.md; agent-browser saved-flow model/send/page implementation at b06e253
- **Problem:** Saved flows overlaps with request reuse but does not provide archive pagination, durable state or completeness. IG persisted-query POSTs may be conservatively treated as writes, and generic in-page fetch does not reproduce application-aware request preparation. No representative comparison establishes equivalent outcomes or lower maintenance cost.
- **Recommendation:** After correctness and live login acceptance, compare one authorized read with the current adapter and optional saved flows: exact results, pagination, session expiry, drift, write classification, cleanup and code size. Preserve conservative write/uncertain-outcome handling. Keep capture and application policy; adopt only on demonstrated parity and meaningful simplification.
- **Fix with:** `reference-parity`
- **Effort:** M

### SHD-42 · P3 · choose one maintained browser-control implementation while preserving capture

- **Area:** Architecture
- **Where:** src/chromium.rs; src/crawler.rs; ts/src/browser.ts; ts/src/tab.ts; ts/src/pool.ts; docs/architecture.md; ig/src/instagram/browser_types.py
- **Problem:** Rust and TypeScript independently implement browser/process/tab/transport/pool lifecycle despite sharing browser-side programs. This duplicates cancellation, recovery, capture and ownership contracts. Grab needs the rendered capture engine; IG needs a much narrower session/tab boundary. A replacement or binding design has not been qualified.
- **Recommendation:** Inventory concrete consumers and choose one maintained browser-control owner. Preserve Grab capture and IG's narrow adapter and application-owned policy; freeze duplicate expansion, then propose the smallest consolidation with caller/parity evidence before implementation. Do not infer reliability or throughput advantage from language choice. Draft design: [RFC 0001](docs/rfc/0001-browser-control-owner.md) (Status: Draft; recommends Rust as sole process/pool/recovery/capture owner and an attach-only TypeScript client, staged behind evidence gates).
- **Fix with:** `architect`
- **Effort:** L

### SHD-44 · P3 · one TS SDK unit test fails intermittently through the expected-error helper

- **Area:** Tests
- **Where:** ts/tests/support.ts:24
- **Problem:** On 2026-11-20 `make ts-check` at f5c4ac9 on macOS reported 1 failed of 110 tests, failing inside the expected-error helper (`assert(check(error), \`unexpected error: ...\`)` at ts/tests/support.ts:24), while another lane was running live bctl VMs on the same host. Eight later runs at the same commit passed 110/110 (`pnpm --dir ts run test` once, `pnpm exec vitest run` six times, plus the lane's own run). The failing test's name was not captured, so the test and the unexpected error are unknown.
- **Recommendation:** Run the TS unit suite repeatedly under CPU contention (for example alongside a busy loop per core) with `--reporter=verbose` saved to a log until it fails, identify the test and the unexpected error, then fix the race or the timing assumption rather than raising a timeout.
- **Fix with:** root-cause
- **Effort:** S

### SHD-45 · P3 · every SDK-owned bctl session leaves a profile record because bctl cannot remove profiles

- **Area:** Lifecycle
- **Where:** src/backend.rs `BctlSession::start`; ts/src/browser.ts `Browser.connect`
- **Problem:** The default backend starts each session with a fresh profile named after the session. `bctl down` and `bctl rm` keep the profile, and the released bctl has no profile removal command, so every run adds an empty record (about 3 MiB of the sparse 2 GiB image) to the bctl home. Observed with a scratch `BCTL_HOME` on 2026-11-20.
- **Recommendation:** When bctl ships profile removal, call it after `bctl rm` in both SDKs; until then consider a small pool of reusable profile names so repeated runs do not accumulate records.
- **Fix with:** `design-cli`
- **Effort:** S

### SHD-46 · P3 · grab --interactive and --extension are unavailable on the default bctl backend

- **Area:** Grab
- **Where:** grab/src/grab/coordinator.py `run`
- **Problem:** Grab rejects `--interactive`, `--extension`, `--profile-root`, `--preserve-native-extensions`, `--no-ublock`, and `--http-only` on bctl and asks for native Chromium. bctl main has `bctl control resume NAME` (bctl 0eced7a7) for handing a headed session back to automation, but Shadowdriver pins a released bctl that may not have it.
- **Recommendation:** After the pinned bctl release includes `bctl control resume`, run `--interactive` on a headed bctl session through it and drop that option from the rejected list.
- **Fix with:** `do`
- **Effort:** M
