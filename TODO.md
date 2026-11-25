Prefix: SHD
Next: 57

### SHD-49 · P1 · Account warnings must park the whole IG job across restarts — carried into the port

- **Status:** 2026-11-25: the extensions port implements typed `auth`, `rate_limit`, `checkpoint`, `warning` and `unrecognized` failures and persists the reason in `job.json` until `--resume`. Python IG is deleted, so this ticket is closed here.

- **Area:** IG / Safety
- **Where:** ig/src/instagram/browser.py (response observation, HTTP 429); ig/src/instagram/errors.py; job and worker orchestration in ig
- **Problem:** IG observes HTTP 429, but nothing proves that a rate limit, login redirect, session invalidation, security checkpoint, automated-behavior warning or unrecognized page stops every worker and queued item, records the reason, and stays stopped across a daemon or supervisor restart. There are no explicit operation, duration or concurrency limits, and nothing keeps cookies or authorization headers out of logs.
- **Recommendation:** Add controlled fixtures for each warning shape. On any of them, park the job with its reason and the last completed item, stop queued work, and refuse to resume until a deliberate resume. Add bounded-operation limits, one controller per profile, takeover that stops automation first, and log redaction. Gates P0.6 and P1.8.
- **Fix with:** error-model
- **Effort:** M

### SHD-42 · P3 · choose one maintained browser-control implementation while preserving capture

- **Area:** Architecture
- **Where:** src/chromium.rs; src/crawler.rs; ts/src/browser.ts; ts/src/tab.ts; ts/src/pool.ts; docs/architecture.md; ig/src/instagram/browser_types.py
- **Problem:** Rust and TypeScript independently implement browser/process/tab/transport/pool lifecycle despite sharing browser-side programs. This duplicates cancellation, recovery, capture and ownership contracts. Grab needs the rendered capture engine; IG needs a much narrower session/tab boundary. A replacement or binding design has not been qualified.
- **Recommendation:** Decided 2026-11-22 (owner): Rust stays the sole browser-control, process, pool, recovery and capture owner. IG moves to the extensions repository as instagram-archive-core and instagram-archive-cli on that repository's own CDP session layer, so the Node SDK keeps no consumer. grab-ts was deleted on 2026-11-24 because Grab stays Python. Keep ts/src and ig-ts frozen as the port's raw material and delete them with Python IG in SHD-51 once the port reaches parity. Keep ts/browser/src, which holds the browser-side programs Rust embeds. Until then Python IG is the working implementation: the first supervised bctl account trial runs on it (passed on a throwaway account on 2026-11-24), and bctl's account-readiness gates qualify it, then requalify the port before it replaces daily use.
- **Fix with:** `architect`
- **Effort:** L

### SHD-44 · P3 · one TS SDK unit test fails intermittently through the expected-error helper — obsolete

- **Status:** The Node SDK and its tests were deleted in SHD-51. No remaining suite uses the helper.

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

### SHD-50 · P3 · The Chromium Pool stealth script fakes MacIntel, plugins and canvas noise

- **Area:** Browser identity
- **Where:** ts/browser/src/chromium/stealth.ts
- **Problem:** The Pool stealth script hardcodes `MacIntel`, synthesizes plugins, and randomly modifies small canvases before `toDataURL()`/`toBlob()`, writing the changed pixels back. It contradicts the honest-persona ruling, and canvas noise is itself detectable through expected pixel values and API consistency. It is not on the current Python IG path.
- **Recommendation:** The IG consumer is gone. The remaining consumer is the Rust driver and Grab, which embed this program for their own identity mode. Inventory that use, then remove the fabricated platform, plugins and canvas noise, or confine them to an explicitly named non-default mode with a recorded reason. SHD-48's capture tools were removed with IG.
- **Fix with:** delete
- **Effort:** S

### SHD-51 · P3 · Delete Python IG, ig-ts and the Node SDK once IG's extensions port reaches parity — done

- **Status:** Completed 2026-11-25. Removed `ig/`, `ig-ts/`, the Node SDK (`ts/src`, `ts/tests`, `ts/mod.ts`, `ts/tools`, SDK config and docs), the IG install/CI targets, the `instagram` uv workspace member, and the SHD-48 capture tools. Kept `ts/browser/src` and `ts/browser/generated`, which the Rust driver embeds for Grab. `ts/` is now only the browser-program build toolchain. Parity against Python IG passed on 123 posts using the same signed-in browser through `--backend cdp`; audio and duration were not compared because Instagram retired the v1 media-info endpoint for both implementations.

- **Area:** Architecture
- **Where:** ig/; ig-ts/; ts/src and ts/tests (keep ts/browser/src); Makefile install targets; docs/architecture.md; docs/typescript.md; ts/browser/src/crawler/stealth.ts and ts/browser/src/chromium/stealth.ts
- **Problem:** After the 2026-11-22 decision, IG is ported to ~/repos/extensions (instagram-archive-core and instagram-archive-cli) and Grab is the only Shadowdriver application. Python IG, the ig-ts prototype and the Node SDK then duplicate maintained code with no consumer, and the IG stealth scripts (SHD-48, SHD-50) only serve the departing path. grab-ts had no consumer and was deleted on 2026-11-24 ahead of the port; ig-ts and the SDK stay because the extensions port ticket uses ig-ts as raw material.
- **Recommendation:** When the extensions port passes its parity spike and replaces daily use, delete these trees, their install and CI targets, and the stealth scripts no remaining consumer uses. Keep ts/browser/src and anything Grab or the Rust driver embeds. Close SHD-47, SHD-48 and SHD-50 against the deletion if the port attaches without stealth; carry SHD-49's account-warning parking into the port before deleting.
- **Fix with:** delete
- **Effort:** M

### SHD-52 · P3 · get-post on a logged-in bctl session files a carousel under username unknown — obsolete

- **Status:** The `ig get-post` path was deleted in SHD-51. No remaining application files posts from an IG scrape.

- **Area:** IG
- **Where:** ig/src/instagram/post.py:225 (username fallback); ig/src/instagram/scraper.py (post author extraction)
- **Problem:** On 2026-11-24, `ig get-post https://www.instagram.com/p/DgCltrokj3X` on a freshly logged-in bctl Hydrogen profile scraped the 6-image carousel and saved all six originals, but the scrape returned no author, so the post was recorded as `unknown` and filed under site/images/by-profile/unknown/. Neither the database nor an earlier scan had the author either.
- **Recommendation:** Reproduce with the same post on the bctl backend and on native Chromium to see whether author extraction fails only on bctl or on the current page layout. Fix the extractor rather than the fallback, and add a fixture test with that page's author markup.
- **Fix with:** root-cause
- **Effort:** S

